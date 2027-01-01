//! What a Live model is told about the user's MCP servers.
//!
//! A chat model gets tool definitions through the agent loop, one at a time. A Live model
//! asks for them mid-conversation and waits for the answer, so it gets a short overview of
//! a server first and the details of one tool only when it needs them.

use serde_json::{Value, json};

use crate::MintConfig;

const LIST: &str = "mcp_list_tools";
const CALL: &str = "mcp_tool";
/// About 4,000 tokens.
const MAX_OVERVIEW_CHARS: usize = 16_000;
const OVERVIEW_DESCRIPTION_CHARS: usize = 160;
const DETAIL_DESCRIPTION_CHARS: usize = 3_000;
const ARGUMENT_DESCRIPTION_CHARS: usize = 300;
const MAX_TYPE_CHARS: usize = 1_500;
/// How far a type is followed, which also ends recursive schemas.
const TYPE_DEPTH: usize = 6;

pub(super) fn server_names(config: &MintConfig) -> Vec<String> {
    crate::mcp::configured_mcp_servers(config)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, server)| !server.disabled)
        .map(|(name, _)| name)
        .collect()
}

/// Names the connected servers in the MCP function declarations, or removes those
/// declarations when nothing is connected.
pub(super) fn name_servers(declarations: &mut Vec<Value>, servers: &[String]) {
    if servers.is_empty() {
        declarations.retain(|tool| tool["name"] != LIST && tool["name"] != CALL);
        return;
    }
    for tool in declarations {
        let name = tool["name"].as_str().unwrap_or_default();
        if name == LIST {
            tool["description"] = "List the tools of a connected MCP server. Add `tool` to read the full description and arguments of that one tool.".into();
            tool["parameters"]["properties"]["tool"] = json!({
                "type": "string",
                "description": "Optional: one tool to describe in full."
            });
        } else if name == CALL {
            tool["description"] = "Call a tool of a connected MCP server. Read the server's tools with mcp_list_tools first; never guess tool names or arguments.".into();
        } else {
            continue;
        }
        tool["parameters"]["properties"]["server"]["enum"] = json!(servers);
    }
}

pub(super) fn instructions(servers: &[String]) -> Option<String> {
    (!servers.is_empty()).then(|| {
        format!(
            "CONNECTED MCP SERVERS: {}\n- They add abilities beyond your built-in tools. The user may say a name loosely or in another language; match it to this list, and pick a fitting server yourself when the user only describes the task.\n- Call `mcp_list_tools` with the server once, then `mcp_tool`. Add `tool` to `mcp_list_tools` only when that overview leaves an argument unclear.\n- Images that tools return are shown to you as video frames.",
            servers.join(", ")
        )
    })
}

/// Shortens the JSON answer of `mcp_list_tools`. `tool` asks for one tool in full.
pub(super) fn describe_tools(catalog: &str, tool: &str) -> Result<String, String> {
    let Ok(catalog) = serde_json::from_str::<Value>(catalog) else {
        // Not a catalog: an error or a refusal, already written for the model.
        return Ok(catalog.to_string());
    };
    let tools = catalog["tools"].as_array().cloned().unwrap_or_default();
    let tool = tool.trim();
    if tool.is_empty() {
        return Ok(overview(&tools));
    }
    tools
        .iter()
        .find(|definition| definition["name"] == tool)
        .map(details)
        .ok_or_else(|| format!("Unknown tool '{tool}'. Available: {}", names(&tools)))
}

fn names(tools: &[Value]) -> String {
    let names: Vec<_> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    names.join(", ")
}

fn overview(tools: &[Value]) -> String {
    let render = |with_arguments: bool| {
        let lines: Vec<_> = tools
            .iter()
            .map(|tool| {
                let arguments = if with_arguments {
                    let schema = &tool["inputSchema"];
                    let arguments: Vec<_> = arguments(schema)
                        .map(|(name, _, required)| argument_name(name, required))
                        .collect();
                    format!("({})", arguments.join(", "))
                } else {
                    String::new()
                };
                format!(
                    "- {}{arguments}: {}",
                    tool["name"].as_str().unwrap_or_default(),
                    shorten(&tool["description"], OVERVIEW_DESCRIPTION_CHARS)
                )
            })
            .collect();
        lines.join("\n")
    };
    let mut text = render(true);
    if text.chars().count() > MAX_OVERVIEW_CHARS {
        text = render(false);
    }
    if text.chars().count() > MAX_OVERVIEW_CHARS {
        text = clip(&names(tools), MAX_OVERVIEW_CHARS);
    }
    format!(
        "{} tools. `?` marks optional arguments; leave them out unless needed. For argument types and full descriptions, call mcp_list_tools with `tool`.\n{text}",
        tools.len()
    )
}

fn details(tool: &Value) -> String {
    let schema = &tool["inputSchema"];
    let mut lines = vec![
        format!(
            "{}: {}",
            tool["name"].as_str().unwrap_or_default(),
            shorten(&tool["description"], DETAIL_DESCRIPTION_CHARS)
        ),
        "Arguments (`?` marks optional ones):".to_string(),
    ];
    for (name, argument, required) in arguments(schema) {
        lines.push(format!(
            "- {}: {}. {}",
            argument_name(name, required),
            clip(&type_of(argument, schema, TYPE_DEPTH), MAX_TYPE_CHARS),
            shorten(&argument["description"], ARGUMENT_DESCRIPTION_CHARS)
        ));
    }
    if lines.len() == 2 {
        lines.push("none".into());
    }
    lines.join("\n")
}

fn arguments(schema: &Value) -> impl Iterator<Item = (&str, &Value, bool)> {
    schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, argument)| {
            let required = schema["required"]
                .as_array()
                .is_some_and(|required| required.iter().any(|item| item == name));
            (name.as_str(), argument, required)
        })
}

fn argument_name(name: &str, required: bool) -> String {
    format!("{name}{}", if required { "" } else { "?" })
}

/// A type as the model would write it, such as `string`, `"png"|"jpeg"` or `[{x: integer}]`.
fn type_of(schema: &Value, root: &Value, depth: usize) -> String {
    if depth == 0 {
        return "any".into();
    }
    if let Some(target) = schema["$ref"]
        .as_str()
        .and_then(|reference| root.pointer(reference.strip_prefix('#')?))
    {
        return type_of(target, root, depth - 1);
    }
    if let Some(value) = schema.get("const") {
        return value.to_string();
    }
    let mut options: Vec<String> = if let Some(values) = schema["enum"].as_array() {
        values.iter().map(Value::to_string).collect()
    } else if let Some(variants) = schema["anyOf"].as_array().or(schema["oneOf"].as_array()) {
        variants
            .iter()
            .map(|variant| type_of(variant, root, depth - 1))
            .collect()
    } else {
        let kinds = match &schema["type"] {
            Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
            kind => vec![kind.as_str().unwrap_or("any")],
        };
        kinds
            .into_iter()
            .map(|kind| match kind {
                "array" => format!("[{}]", type_of(&schema["items"], root, depth - 1)),
                "object" if schema["properties"].is_object() => {
                    let fields: Vec<_> = arguments(schema)
                        .map(|(name, field, required)| {
                            format!(
                                "{}: {}",
                                argument_name(name, required),
                                type_of(field, root, depth - 1)
                            )
                        })
                        .collect();
                    format!("{{{}}}", fields.join(", "))
                }
                kind => kind.to_string(),
            })
            .collect()
    };
    options.retain(|option| !option.is_empty() && option != "null");
    options.dedup();
    options.join("|")
}

fn shorten(text: &Value, max_chars: usize) -> String {
    let text = text.as_str().unwrap_or_default();
    clip(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        max_chars,
    )
}

fn clip(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> String {
        json!({ "tools": [
            { "name": "click", "description": "Click\n  a point.", "inputSchema": {
                "type": "object",
                "required": ["x"],
                "$defs": {
                    "Button": { "oneOf": [{ "const": "left" }, { "const": "right" }] },
                    "Loop": { "type": "array", "items": { "$ref": "#/$defs/Loop" } }
                },
                "properties": {
                    "x": { "type": "integer", "description": "Pixels from the left." },
                    "button": { "anyOf": [{ "$ref": "#/$defs/Button" }, { "type": "null" }] },
                    "steps": { "type": "array", "items": {
                        "type": "object", "required": ["key"], "properties": {
                            "key": { "type": ["string", "null"] }, "wait": { "type": "number" }
                        }
                    } },
                    "loop": { "$ref": "#/$defs/Loop" }
                }
            }, "outputSchema": { "description": "never shown" } },
            { "name": "windows", "inputSchema": { "type": "object" } }
        ] })
        .to_string()
    }

    #[test]
    fn an_overview_names_tools_and_arguments_only() {
        let text = describe_tools(&catalog(), "").unwrap();
        assert!(
            text.contains("- click(button?, loop?, steps?, x): Click a point."),
            "{text}"
        );
        assert!(text.contains("- windows(): "));
        assert!(!text.contains("never shown") && !text.contains("Pixels"));
    }

    #[test]
    fn one_tool_is_described_with_resolved_types() {
        let text = describe_tools(&catalog(), "click").unwrap();
        for expected in [
            "- x: integer. Pixels from the left.",
            "- button?: \"left\"|\"right\".",
            "- steps?: [{key: string, wait?: number}].",
            "- loop?: [",
        ] {
            assert!(text.contains(expected), "{expected} missing from {text}");
        }
        let error = describe_tools(&catalog(), "tap").unwrap_err();
        assert!(error.contains("click, windows"));
        assert_eq!(
            describe_tools("User denied it", "").unwrap(),
            "User denied it"
        );
    }

    #[test]
    fn a_huge_server_still_fits() {
        let tools: Vec<_> = (0..1000)
            .map(|n| json!({ "name": format!("tool_{n}"), "description": "ก".repeat(500) }))
            .collect();
        let text = describe_tools(&json!({ "tools": tools }).to_string(), "").unwrap();
        assert!(text.chars().count() < MAX_OVERVIEW_CHARS + 300);
        assert!(text.contains("tool_999"));
    }
}
