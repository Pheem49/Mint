#[cfg(test)]
mod tests {
    use super::super::registry::parse_env;
    use super::super::session::*;
    use super::super::*;
    use serde_json::json;
    use std::collections::{BTreeMap, VecDeque};

    #[cfg(unix)]
    #[test]
    fn invalid_device_arguments_are_blocked_before_tools_call() {
        let marker =
            std::env::temp_dir().join(format!("mint-invalid-call-{}", uuid::Uuid::new_v4()));
        let name = format!("validation-{}", uuid::Uuid::new_v4());
        let script = format!(
            r#"
import sys,json
for line in sys.stdin:
 r=json.loads(line); m=r.get('method')
 if m=='initialize': result={{}}
 elif m=='tools/list': result={{'tools':[{{'name':'set_speed','description':'Set RPM','inputSchema':{{'type':'object','properties':{{'rpm':{{'type':'integer','minimum':0,'maximum':3000}}}},'required':['rpm'],'additionalProperties':False}}}}]}}
 elif m=='tools/call':
  open({:?},'w').close();result={{'content':[{{'type':'text','text':'accepted'}}]}}
 else: continue
 print(json.dumps({{'jsonrpc':'2.0','id':r['id'],'result':result}}),flush=True)
"#,
            marker.to_string_lossy()
        );
        let mut config = MintConfig::default();
        config.extra.insert(
            "mcpServers".into(),
            json!({name.clone():{"command":"python3","args":["-u","-c",script]}}),
        );
        config
            .extra
            .insert("allowedMcpTools".into(), json!({name.clone():["*"]}));
        let result = call_mcp_tool(&config, &name, "set_speed", json!({"rpm":"fast"}));
        close_mcp_session(&name);
        let executed = marker.exists();
        if executed {
            std::fs::remove_file(marker).unwrap();
        }
        assert!(
            result.is_err(),
            "invalid arguments must fail locally: {result:?}"
        );
        assert!(!executed, "invalid arguments reached the device");
    }

    #[test]
    fn server_timeout_survives_config_round_trip() {
        let server: McpServer =
            serde_json::from_value(json!({"command":"node","timeoutSecs":75})).unwrap();
        assert_eq!(serde_json::to_value(server).unwrap()["timeoutSecs"], 75);
    }

    #[test]
    fn rejects_timeouts_outside_the_supported_range() {
        for value in [0, 3601] {
            let mut cfg = MintConfig::default();
            cfg.extra.insert(
                "mcpServers".into(),
                json!({"server":{"command":"node","timeoutSecs":value}}),
            );
            assert!(matches!(
                configured_mcp_servers(&cfg),
                Err(McpError::InvalidTimeout)
            ));
        }
    }

    #[test]
    fn result_links_do_not_trigger_the_oauth_browser_watcher() {
        assert_eq!(
            find_url(
                r#"{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"resource_link","uri":"https://example.test/authors/model"}]}}"#
            ),
            None
        );
        assert_eq!(
            find_url("Authorize at https://example.test/oauth"),
            Some("https://example.test/oauth".into())
        );
    }

    #[test]
    fn rejects_environment_without_equals_separator() {
        assert!(matches!(
            parse_env(vec!["TOKEN".into()]),
            Err(McpError::InvalidEnvironment)
        ));
    }

    #[test]
    fn rejects_mcp_tool_not_in_allowlist() {
        let config = MintConfig::default();
        assert!(matches!(
            call_mcp_tool(&config, "fake", "ping", json!({})),
            Err(McpError::NotAllowed { .. })
        ));
    }

    #[test]
    fn classify_mcp_line_routes_response_by_id() {
        let value = json!({"jsonrpc":"2.0","id":5,"result":{}});
        assert_eq!(classify_mcp_line(&value), McpLine::Response(5, value));
    }

    #[test]
    fn classify_mcp_line_routes_notification_by_method_without_id() {
        let value = json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"});
        assert_eq!(classify_mcp_line(&value), McpLine::Notification(value));
    }

    #[test]
    fn classify_mcp_line_prefers_id_over_method_when_both_present() {
        // A response can echo the request's "method" alongside its "result" in
        // some server implementations; id-based routing must win so it still
        // reaches its pending request instead of being misfiled as a
        // notification.
        let value = json!({"id": 7, "method": "tools/call", "result": {}});
        assert_eq!(classify_mcp_line(&value), McpLine::Response(7, value));
    }

    #[test]
    fn classify_mcp_line_ignores_lines_with_neither() {
        assert_eq!(classify_mcp_line(&json!({"jsonrpc":"2.0"})), McpLine::Other);
    }

    /// A minimal MCP-ish stdio server: for every line it receives that
    /// contains an `"id":<n>`, it replies with a canned result echoing that
    /// id. Lines without an id (e.g. `notifications/initialized`) get no
    /// reply, matching real JSON-RPC notification semantics.
    fn mock_echo_server() -> McpServer {
        McpServer {
            command: "python3".into(),
            args:vec!["-u".into(),"-c".into(),r#"
import sys,json
for line in sys.stdin:
 r=json.loads(line)
 if 'id' not in r: continue
 if r.get('method')=='tools/list': result={'tools':[{'name':n,'inputSchema':{'type':'object'}} for n in ['anything','x','ping','one','two']]}
 else: result={'echo':True}
 print(json.dumps({'jsonrpc':'2.0','id':r['id'],'result':result}),flush=True)
"#.into()],
            env: BTreeMap::new(),
            icon: None,
            disabled: false,
            url: None,
            headers: None,
            transport: None,
            timeout_secs: None,
        }
    }

    fn config_with_mock_echo_server(name: &str) -> MintConfig {
        let mut config = MintConfig::default();
        config
            .extra
            .insert("mcpServers".into(), json!({ name: mock_echo_server() }));
        config
            .extra
            .insert("allowedMcpTools".into(), json!({ name: ["*"] }));
        config
    }

    #[cfg(unix)]
    #[test]
    fn review_notification_drain_does_not_block_unrelated_tool_calls() {
        let blocked_name = format!("drain-blocked-{}", uuid::Uuid::new_v4());
        let healthy_name = format!("drain-healthy-{}", uuid::Uuid::new_v4());
        let blocked_config = config_with_mock_echo_server(&blocked_name);
        let healthy_config = config_with_mock_echo_server(&healthy_name);
        let blocked = get_or_start_session(&blocked_config, &blocked_name).unwrap();
        call_mcp_tool(&healthy_config, &healthy_name, "ping", json!({})).unwrap();

        let notification = json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"});
        // A raw resource/prompt request keeps this mutex while awaiting its
        // response. Hold it here so the scheduling does not depend on a server.
        let session = blocked.lock().unwrap();
        session
            .notifications
            .lock()
            .unwrap()
            .push_back(notification.clone());
        let completed = std::thread::scope(|threads| {
            let started = Arc::new(std::sync::Barrier::new(2));
            let ready = Arc::clone(&started);
            let drain_name = &blocked_name;
            let drain = threads.spawn(move || {
                ready.wait();
                drain_mcp_notifications(drain_name)
            });
            started.wait();
            // Let the drainer reach the contended session. Old code keeps the
            // registry locked there; fixed code releases it immediately.
            let deadline = std::time::Instant::now() + Duration::from_millis(100);
            while std::time::Instant::now() < deadline {
                if SESSIONS.try_lock().is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let (tx, rx) = mpsc::channel();
            let healthy_config = &healthy_config;
            let healthy_name = &healthy_name;
            threads.spawn(move || {
                let result = call_mcp_tool(healthy_config, healthy_name, "ping", json!({}));
                let _ = tx.send(result);
            });
            let completed = rx.recv_timeout(Duration::from_secs(2));
            // Always unblock and join both workers before asserting, even on
            // the regression path, so this test cannot deadlock the test suite.
            drop(session);
            assert_eq!(drain.join().unwrap(), vec![notification]);
            completed
        });
        close_mcp_session(&blocked_name);
        close_mcp_session(&healthy_name);
        assert!(
            completed.is_ok_and(|result| result.is_ok()),
            "notification drain blocked an unrelated server's tool call"
        );
        assert!(drain_mcp_notifications(&blocked_name).is_empty());
    }

    #[test]
    fn persistent_session_is_reused_across_calls_and_respawned_after_exit() {
        let name = "mock-echo-reuse-test";
        close_mcp_session(name);
        let config = config_with_mock_echo_server(name);

        let first = call_mcp_tool(&config, name, "anything", json!({})).unwrap();
        assert_eq!(first["echo"], true);
        let pid_after_first = SESSIONS
            .lock()
            .unwrap()
            .get(name)
            .unwrap()
            .lock()
            .unwrap()
            .process_id()
            .unwrap();

        let second = call_mcp_tool(&config, name, "anything", json!({})).unwrap();
        assert_eq!(second["echo"], true);
        let pid_after_second = SESSIONS
            .lock()
            .unwrap()
            .get(name)
            .unwrap()
            .lock()
            .unwrap()
            .process_id()
            .unwrap();
        assert_eq!(
            pid_after_first, pid_after_second,
            "the same child process should be reused across calls, not respawned"
        );

        // Kill the process out from under the session to simulate it dying on
        // its own, then confirm the next call transparently respawns instead
        // of erroring.
        {
            let sessions = SESSIONS.lock().unwrap();
            let mut session = sessions.get(name).unwrap().lock().unwrap();
            session.kill_process();
        }
        let third = call_mcp_tool(&config, name, "anything", json!({})).unwrap();
        assert_eq!(third["echo"], true);
        let pid_after_respawn = SESSIONS
            .lock()
            .unwrap()
            .get(name)
            .unwrap()
            .lock()
            .unwrap()
            .process_id()
            .unwrap();
        assert_ne!(
            pid_after_second, pid_after_respawn,
            "a dead session should be respawned with a fresh process"
        );

        close_mcp_session(name);
    }

    #[test]
    fn disabled_server_is_refused_and_its_running_session_is_dropped() {
        let name = "mock-echo-disabled-test";
        close_mcp_session(name);
        let mut config = config_with_mock_echo_server(name);

        // Enabled: a call works and leaves a live session behind.
        assert_eq!(
            call_mcp_tool(&config, name, "anything", json!({})).unwrap()["echo"],
            true
        );
        assert!(SESSIONS.lock().unwrap().contains_key(name));

        // Flip the stored server to `disabled: true`, as the settings toggle does.
        config.extra.insert(
            "mcpServers".into(),
            json!({ name: { "command": "sh", "disabled": true } }),
        );

        match call_mcp_tool(&config, name, "anything", json!({})) {
            Err(McpError::Disabled(server)) => assert_eq!(server, name),
            other => panic!("expected McpError::Disabled, got {other:?}"),
        }
        // The session that predated the toggle must be gone, not left running.
        assert!(!SESSIONS.lock().unwrap().contains_key(name));

        close_mcp_session(name);
    }

    #[test]
    fn buffer_notification_evicts_oldest_past_the_cap() {
        let queue: Mutex<VecDeque<Value>> = Mutex::new(VecDeque::new());
        for i in 0..(MAX_BUFFERED_NOTIFICATIONS as i64 + 10) {
            buffer_notification(&queue, json!({ "seq": i }));
        }
        let queue = queue.lock().unwrap();
        assert_eq!(queue.len(), MAX_BUFFERED_NOTIFICATIONS);
        // The first 10 were dropped; the window is the most recent ones.
        assert_eq!(queue.front().unwrap()["seq"], 10);
        assert_eq!(
            queue.back().unwrap()["seq"],
            MAX_BUFFERED_NOTIFICATIONS as i64 + 9
        );
    }

    #[test]
    fn oauth_pending_is_per_session_not_global() {
        let (a, b) = ("mock-echo-oauth-a", "mock-echo-oauth-b");
        close_mcp_session(a);
        close_mcp_session(b);
        call_mcp_tool(&config_with_mock_echo_server(a), a, "x", json!({})).unwrap();
        call_mcp_tool(&config_with_mock_echo_server(b), b, "x", json!({})).unwrap();

        let sessions = SESSIONS.lock().unwrap();
        let a_flag = sessions
            .get(a)
            .unwrap()
            .lock()
            .unwrap()
            .oauth_pending()
            .unwrap();
        let b_flag = sessions
            .get(b)
            .unwrap()
            .lock()
            .unwrap()
            .oauth_pending()
            .unwrap();
        drop(sessions);

        assert!(
            !Arc::ptr_eq(&a_flag, &b_flag),
            "sessions must not share the flag"
        );
        assert!(!a_flag.load(Ordering::Relaxed));

        // Marking server A mid-OAuth leaves server B's timeout untouched.
        a_flag.store(true, Ordering::Relaxed);
        assert!(!b_flag.load(Ordering::Relaxed));

        close_mcp_session(a);
        close_mcp_session(b);
    }

    #[test]
    fn disabled_flag_defaults_false_and_round_trips_through_config() {
        let servers: BTreeMap<String, McpServer> = serde_json::from_value(json!({
            "plain": { "command": "x" },
            "off": { "command": "y", "disabled": true }
        }))
        .unwrap();
        assert!(!servers["plain"].disabled);
        assert!(servers["off"].disabled);

        // `disabled: false` is not written back out (keeps configs tidy).
        let reserialized = serde_json::to_value(&servers["plain"]).unwrap();
        assert!(reserialized.get("disabled").is_none());
    }

    fn config_with_one_server(name: &str, server: Value) -> MintConfig {
        let mut config = MintConfig::default();
        config
            .extra
            .insert("mcpServers".into(), json!({ name: server }));
        config
    }

    #[test]
    fn set_server_disabled_in_flips_flag_and_reports_existence() {
        let mut config = config_with_one_server("srv", json!({ "command": "x" }));

        assert!(set_server_disabled_in(&mut config, "srv", true).unwrap());
        assert!(configured_mcp_servers(&config).unwrap()["srv"].disabled);
        assert!(set_server_disabled_in(&mut config, "srv", false).unwrap());
        assert!(!configured_mcp_servers(&config).unwrap()["srv"].disabled);

        // Unknown server: reported as missing, config untouched.
        assert!(!set_server_disabled_in(&mut config, "nope", true).unwrap());
    }

    #[test]
    fn update_server_in_edits_only_the_given_fields() {
        let mut config =
            config_with_one_server("srv", json!({ "command": "old", "args": ["--keep"] }));

        let existed = update_server_in(
            &mut config,
            "srv",
            Some("new".into()),
            None,
            None,
            Some(Some("🧪".into())),
        )
        .unwrap();
        assert!(existed);

        let srv = &configured_mcp_servers(&config).unwrap()["srv"];
        assert_eq!(srv.command, "new");
        assert_eq!(srv.args, vec!["--keep".to_string()]); // untouched
        assert_eq!(srv.icon.as_deref(), Some("🧪"));

        assert!(
            !update_server_in(&mut config, "gone", Some("x".into()), None, None, None).unwrap()
        );
    }

    #[test]
    fn mcp_registry_json_is_well_formed() {
        let entries = mcp_registry();
        assert!(!entries.is_empty());

        let mut seen = std::collections::HashSet::new();
        for e in entries {
            assert!(!e.key.is_empty() && !e.name.is_empty(), "{e:?}");
            assert!(!e.command.is_empty(), "{}: empty command", e.key);
            assert!(seen.insert(&e.key), "duplicate registry key: {}", e.key);
        }
        assert!(mcp_registry_entry("filesystem").is_some());
        assert!(mcp_registry_entry("nope").is_none());
    }

    #[test]
    fn expand_registry_entry_appends_extra_args() {
        let entry = mcp_registry_entry("git").expect("git entry present");
        let mut env = BTreeMap::new();
        env.insert("X".into(), "1".into());
        let server = expand_registry_entry(&entry.clone(), &["/repo".to_string()], env);
        assert_eq!(server.command, entry.command);
        assert_eq!(server.args.last().unwrap(), "/repo");
        assert_eq!(server.args.len(), entry.args.len() + 1);
        assert_eq!(server.env["X"], "1");
        assert!(!server.disabled);
    }

    #[test]
    fn allow_and_disallow_tool_in_are_idempotent_and_honor_wildcard() {
        let mut config = MintConfig::default();

        assert!(allow_tool_in(&mut config, "srv", "read"));
        assert!(!allow_tool_in(&mut config, "srv", "read")); // already there
        assert!(allow_tool_in(&mut config, "srv", "write"));
        assert_eq!(mcp_tool_allowlist(&config)["srv"], vec!["read", "write"]);

        // A `*` already present covers any tool.
        let mut wild = MintConfig::default();
        allow_tool_in(&mut wild, "srv", "*");
        assert!(!allow_tool_in(&mut wild, "srv", "anything"));

        // `disallow "*"` clears the server's list.
        assert!(disallow_tool_in(&mut config, "srv", "read"));
        assert!(disallow_tool_in(&mut config, "srv", "*"));
        assert!(mcp_tool_allowlist(&config)["srv"].is_empty());
        assert!(!disallow_tool_in(&mut config, "srv", "read")); // nothing to remove
    }

    #[test]
    fn remote_mcp_server_serialization_and_helpers() {
        let mut headers = BTreeMap::new();
        headers.insert(
            "Authorization".to_string(),
            "Bearer secret-token".to_string(),
        );

        let remote = McpServer {
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            icon: Some("🌐".into()),
            disabled: false,
            url: Some("https://example.com/sse".into()),
            headers: Some(headers.clone()),
            transport: Some("sse".into()),
            timeout_secs: None,
        };

        assert!(remote.is_remote());
        assert_eq!(remote.remote_url(), Some("https://example.com/sse"));

        // Roundtrip JSON serialization
        let serialized = serde_json::to_string(&remote).expect("serializes");
        let deserialized: McpServer = serde_json::from_str(&serialized).expect("deserializes");
        assert!(deserialized.is_remote());
        assert_eq!(deserialized.remote_url(), Some("https://example.com/sse"));
        assert_eq!(
            deserialized
                .headers
                .as_ref()
                .and_then(|h| h.get("Authorization")),
            Some(&"Bearer secret-token".to_string())
        );
        assert_eq!(deserialized.transport.as_deref(), Some("sse"));

        // Stdio server is not remote
        let stdio = McpServer {
            command: "npx".into(),
            args: vec!["-y".into(), "test".into()],
            env: BTreeMap::new(),
            icon: None,
            disabled: false,
            url: None,
            headers: None,
            transport: None,
            timeout_secs: None,
        };
        assert!(!stdio.is_remote());
        assert_eq!(stdio.remote_url(), None);
    }

    #[test]
    fn upsert_remote_mcp_server_adds_to_config() {
        let mut config = MintConfig::default();
        let mut headers = BTreeMap::new();
        headers.insert("X-Api-Key".to_string(), "abc123xyz".to_string());

        upsert_server_in(
            &mut config,
            "remote-docs",
            McpServer {
                command: String::new(),
                args: Vec::new(),
                env: BTreeMap::new(),
                icon: Some("🌐".into()),
                disabled: false,
                url: Some("https://docs.example.com/mcp".into()),
                headers: Some(headers),
                transport: Some("sse".into()),
                timeout_secs: None,
            },
        )
        .expect("upserts remote mcp server");

        let servers = configured_mcp_servers(&config).expect("configured servers");
        let server = servers.get("remote-docs").expect("server exists");
        assert!(server.is_remote());
        assert_eq!(server.remote_url(), Some("https://docs.example.com/mcp"));
        assert_eq!(
            server.headers.as_ref().and_then(|h| h.get("X-Api-Key")),
            Some(&"abc123xyz".to_string())
        );
        assert_eq!(server.transport.as_deref(), Some("sse"));
    }
}
