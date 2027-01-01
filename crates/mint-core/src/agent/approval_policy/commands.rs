//! What a single simple command may do: read, edit the workspace, or more.
use std::path::{Component, Path, PathBuf};

use super::shell::{Part, Word};

/// How much may run without asking. Each level includes the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Level {
    Read,
    Edit,
    Auto,
}

/// Files that change how tools behave, or hold secrets, always need a decision.
const PROTECTED: &[&str] = &[
    ".git",
    ".claude",
    ".agents",
    ".mint",
    ".codex",
    ".gemini",
    ".cursor",
    ".vscode",
    ".idea",
    ".husky",
    ".devcontainer",
    ".cargo",
    ".gitconfig",
    ".gitmodules",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".mcp.json",
    ".envrc",
    ".bashrc",
    ".bash_profile",
    ".profile",
    ".zshrc",
    ".zprofile",
    ".zshenv",
    ".ripgreprc",
    "mint-config.json",
];

const SAFE_VARIABLES: &[&str] = &[
    "CI",
    "NODE_ENV",
    "RUST_BACKTRACE",
    "RUST_LOG",
    "CARGO_TERM_COLOR",
    "FORCE_COLOR",
    "NO_COLOR",
    "TERM",
    "LANG",
    "LC_ALL",
    "TZ",
    "PORT",
    "PYTHONUNBUFFERED",
    "PYTHONDONTWRITEBYTECODE",
    "DEBUG",
];

/// Programs that delete, publish, or reach other machines and processes. They
/// are never approved by a mode and never offered as a remembered pattern.
const ALWAYS_ASK: &[&str] = &[
    "rm",
    "rmdir",
    "shred",
    "unlink",
    "truncate",
    "dd",
    "sudo",
    "doas",
    "su",
    "pkexec",
    "chmod",
    "chown",
    "kill",
    "pkill",
    "killall",
    "shutdown",
    "reboot",
    "poweroff",
    "halt",
    "systemctl",
    "service",
    "crontab",
    "at",
    "ssh",
    "scp",
    "sftp",
    "rsync",
    "nc",
    "ncat",
    "eval",
    "exec",
    "source",
    ".",
    "trap",
    "alias",
    "gh",
    "mint",
    "claude",
    "codex",
];

/// Running these with other arguments can do anything, so only the exact
/// command may be remembered.
const EXACT_ONLY: &[&str] = &[
    "bash", "sh", "zsh", "fish", "python", "python3", "node", "deno", "ruby", "perl", "php", "lua",
    "env", "xargs", "find", "awk", "gawk", "sed", "curl", "wget", "docker", "podman", "kubectl",
    "npx", "bunx", "pnpx", "uvx", "tee", "timeout", "nohup", "time", "nice", "command", "builtin",
    "export", "make", "tmux", "screen", "parallel", "watch", "git",
];

pub(super) struct Workspace {
    root: PathBuf,
    /// A workspace holding the home folder is too broad to trust any path in it.
    too_broad: bool,
    blocked_names: Vec<String>,
    blocked_paths: Vec<PathBuf>,
}

impl Workspace {
    pub fn new(root: &Path, config: Option<&crate::MintConfig>) -> Self {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        Self {
            too_broad: dirs::home_dir().is_some_and(|home| home.starts_with(&root)),
            root,
            blocked_names: config.map_or_else(Vec::new, |c| c.blocked_file_names.clone()),
            blocked_paths: config.map_or_else(Vec::new, |c| c.blocked_paths.clone()),
        }
    }

    /// Follows symlinks the way the kernel does, so `link/..` cannot escape.
    fn resolve(base: &Path, text: &str) -> Option<PathBuf> {
        let text = match text.strip_prefix('~') {
            Some("") => dirs::home_dir()?,
            Some(rest) => dirs::home_dir()?.join(rest.strip_prefix('/')?),
            None => PathBuf::from(text),
        };
        let mut path = if text.is_absolute() {
            PathBuf::from("/")
        } else {
            base.to_path_buf()
        };
        for component in text.components() {
            match component {
                Component::ParentDir => {
                    path.pop();
                }
                Component::Normal(name) => {
                    path.push(name);
                    if let Ok(real) = path.canonicalize() {
                        path = real;
                    } else if path.is_symlink() {
                        return None;
                    }
                }
                _ => {}
            }
        }
        Some(path)
    }

    fn contains(&self, base: &Path, text: &str) -> Option<PathBuf> {
        if self.too_broad {
            return None;
        }
        let path = Self::resolve(base, text)?;
        let name = path.file_name()?.to_str()?;
        (path.starts_with(&self.root)
            && !name.starts_with(".env")
            && !self.blocked_names.iter().any(|blocked| blocked == name)
            && !self.blocked_paths.iter().any(|at| path.starts_with(at)))
        .then_some(path)
    }

    pub fn writable(&self, base: &Path, text: &str) -> bool {
        self.contains(base, text).is_some_and(|path| {
            path != self.root
                && path.strip_prefix(&self.root).is_ok_and(|inside| {
                    !inside.components().any(|part| {
                        let part = part.as_os_str().to_string_lossy().to_lowercase();
                        PROTECTED.contains(&part.as_str())
                    })
                })
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// Follows a command line from left to right, tracking where `cd` may have led.
pub(super) struct Walk<'a> {
    workspace: &'a Workspace,
    /// `cd a || b` may or may not have moved, so every possibility must hold.
    folders: Vec<PathBuf>,
    lost: bool,
}

impl<'a> Walk<'a> {
    pub fn new(workspace: &'a Workspace) -> Self {
        Self {
            folders: vec![workspace.root.clone()],
            workspace,
            lost: false,
        }
    }

    fn readable(&self, word: &Word) -> bool {
        if word.dynamic
            || (word.glob
                && word
                    .text
                    .rsplit('/')
                    .next()
                    .is_some_and(|n| n.starts_with('.')))
        {
            return false;
        }
        word.text == "/dev/null"
            || self
                .folders
                .iter()
                .all(|base| self.workspace.contains(base, &word.text).is_some())
    }

    fn writable(&self, word: &Word) -> bool {
        !word.dynamic
            && !word.glob
            && self
                .folders
                .iter()
                .all(|base| self.workspace.writable(base, &word.text))
    }

    /// Whether everything around the program itself (variables, redirects) is
    /// harmless at `level`. A remembered pattern still has to pass this.
    pub fn surroundings_ok(&self, part: &Part, level: Level) -> bool {
        !self.lost
            && part.assignments.iter().all(|assignment| {
                let name = assignment.split('=').next().unwrap_or_default();
                SAFE_VARIABLES.contains(&name)
            })
            && part.redirects.iter().all(|redirect| {
                redirect.target.text == "/dev/null"
                    || if redirect.write {
                        level >= Level::Edit && self.writable(&redirect.target)
                    } else {
                        self.readable(&redirect.target)
                    }
            })
    }

    /// Whether this command may run at `level` without asking.
    pub fn allows(&mut self, part: &Part, level: Level) -> bool {
        if !self.surroundings_ok(part, level) {
            return false;
        }
        let Some(words) = unwrap(&part.words) else {
            return false;
        };
        let Some((program, args)) = words.split_first() else {
            return false;
        };
        if program.dynamic || program.glob {
            return false;
        }
        let name = ["/usr/bin/", "/bin/"]
            .iter()
            .find_map(|prefix| program.text.strip_prefix(prefix))
            .unwrap_or(&program.text);
        if name == "cd" {
            return self.change_folder(args);
        }
        self.reads(name, args)
            || (level >= Level::Edit && self.edits(name, args))
            || (level >= Level::Auto && self.low_risk(name, args))
    }

    /// Records a `cd` in a command that was allowed some other way.
    pub fn follow(&mut self, part: &Part) {
        if part.program() == "cd" && !self.change_folder(part.args()) {
            self.lost = true;
        }
    }

    fn change_folder(&mut self, args: &[Word]) -> bool {
        let [target] = args else { return false };
        if target.text.starts_with('-') || target.glob || !self.readable(target) {
            return false;
        }
        let moved: Vec<_> = self
            .folders
            .iter()
            .filter_map(|base| Workspace::resolve(base, &target.text))
            .collect();
        for folder in moved {
            if !self.folders.contains(&folder) {
                self.folders.push(folder);
            }
        }
        self.folders.len() <= 16
    }

    /// Every argument that is not a flag, and every path inside a flag.
    fn arguments_readable(&self, args: &[Word]) -> bool {
        args.iter().all(|arg| match flag_path(arg) {
            Flag::No => self.readable(arg),
            Flag::Plain => !arg.dynamic && !arg.glob,
            Flag::Path(path) => {
                !arg.dynamic
                    && self.readable(&Word {
                        text: path.to_owned(),
                        ..Word::default()
                    })
            }
            Flag::Unclear => false,
        })
    }

    fn reads(&self, name: &str, args: &[Word]) -> bool {
        let has = |flags: &[&str]| args.iter().any(|arg| has_flag(&arg.text, flags));
        let fixed = args.iter().all(|arg| !arg.dynamic);
        match name {
            "pwd" | "true" | "false" | "whoami" | "uname" | "echo" | "which" | "basename"
            | "dirname" => fixed,
            // `printf -v` sets a variable.
            "printf" => fixed && !has(&["-v"]),
            "date" => {
                fixed
                    && args
                        .iter()
                        .all(|arg| arg.text == "-u" || arg.text.starts_with('+'))
            }
            "sleep" | "seq" => {
                fixed
                    && args
                        .iter()
                        .all(|a| a.text.chars().all(|c| c.is_ascii_digit() || c == '.'))
            }
            "set" => args.iter().all(|arg| {
                matches!(
                    arg.text.as_str(),
                    "-e" | "-u" | "-x" | "-eu" | "-ex" | "-euo" | "-o" | "pipefail"
                )
            }),
            "ls" | "cat" | "head" | "tail" | "wc" | "stat" | "du" | "nl" | "cmp" | "diff"
            | "realpath" | "readlink" | "md5sum" | "sha1sum" | "sha256sum" | "column" | "test"
            | "cut" => self.arguments_readable(without_numbers(args).as_slice()),
            "tr" => fixed,
            "uniq" => {
                args.iter().filter(|arg| !arg.text.starts_with('-')).count() <= 1
                    && self.arguments_readable(args)
            }
            "sort" => {
                !has(&[
                    "-o",
                    "-T",
                    "--output",
                    "--compress-program",
                    "--temporary-directory",
                ]) && !args.iter().any(|a| a.glob)
                    && self.arguments_readable(args)
            }
            "tree" => !has(&["-o", "--output"]) && self.arguments_readable(args),
            "file" => {
                !has(&["-m", "-C", "--magic-file", "--compile"]) && self.arguments_readable(args)
            }
            "grep" | "egrep" | "fgrep" | "rg" => {
                // A pattern is not a path, unless the flags say where it comes from.
                let own_pattern = !has(&["-e", "-f", "--regexp", "--file", "--files"]);
                let at = args.iter().position(|arg| !arg.text.starts_with('-'));
                let rest: Vec<_> = args
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !(own_pattern && Some(*i) == at))
                    .map(|(_, arg)| arg.clone())
                    .collect();
                let pattern = at
                    .map(|i| &args[i])
                    .is_none_or(|arg| !arg.dynamic && !arg.glob);
                pattern
                    && !has(&[
                        "--pre",
                        "--hostname-bin",
                        "--search-zip",
                        "-z",
                        "--config",
                        "--filter",
                        "--pager",
                        "--view",
                        "--save-config",
                    ])
                    && self.arguments_readable(without_numbers(&rest).as_slice())
            }
            "sed" => {
                let [flag, script, files @ ..] = args else {
                    return false;
                };
                flag.text == "-n"
                    && is_line_range(&script.text)
                    && files
                        .iter()
                        .all(|file| !file.text.starts_with('-') && self.readable(file))
            }
            "find" => {
                const ACTIONS: &[&str] = &[
                    "-exec",
                    "-execdir",
                    "-ok",
                    "-okdir",
                    "-delete",
                    "-fprint",
                    "-fprint0",
                    "-fprintf",
                    "-fls",
                    "-files0-from",
                ];
                let start = args
                    .iter()
                    .position(|a| a.text.starts_with(['-', '!']))
                    .unwrap_or(args.len());
                args.iter()
                    .all(|a| !a.dynamic && !a.glob && !ACTIONS.contains(&a.text.as_str()))
                    && args[..start].iter().all(|a| self.readable(a))
                    && args[start..]
                        .iter()
                        .all(|a| !escapes(&a.text) || self.readable(a))
            }
            "git" => self.reads_git(args),
            _ => false,
        }
    }

    fn reads_git(&self, args: &[Word]) -> bool {
        // Another folder may carry its own git configuration, which runs commands.
        if self
            .folders
            .iter()
            .any(|folder| folder != self.workspace.root())
        {
            return false;
        }
        let args = match args {
            [flag, rest @ ..] if flag.text == "--no-pager" => rest,
            _ => args,
        };
        let Some((sub, rest)) = args.split_first() else {
            return false;
        };
        if rest.iter().any(|arg| {
            arg.dynamic
                || has_flag(
                    &arg.text,
                    &[
                        "--output",
                        "--ext-diff",
                        "--textconv",
                        "--no-index",
                        "-O",
                        "--open-files-in-pager",
                    ],
                )
        }) {
            return false;
        }
        let plain = |allowed: &[&str]| rest.iter().all(|arg| allowed.contains(&arg.text.as_str()));
        match sub.text.as_str() {
            "status" | "diff" | "log" | "show" | "blame" | "rev-parse" | "ls-files"
            | "describe" | "shortlog" | "merge-base" | "rev-list" | "ls-tree" => {
                rest.iter().all(|arg| {
                    arg.text.starts_with('-') || !arg.text.contains('/') || !escapes(&arg.text)
                })
            }
            "branch" => plain(&[
                "-a",
                "-r",
                "-v",
                "-vv",
                "--all",
                "--list",
                "--show-current",
                "--no-color",
            ]),
            "remote" => plain(&["-v"]),
            "tag" => plain(&["-l", "--list"]),
            "stash" | "worktree" => matches!(rest, [only] if only.text == "list"),
            _ => false,
        }
    }

    fn edits(&self, name: &str, args: &[Word]) -> bool {
        let (flags, paths): (Vec<_>, Vec<_>) = args
            .iter()
            .partition(|arg| arg.text.starts_with('-') && arg.text.len() > 1);
        let known = |allowed: &[&str]| {
            flags
                .iter()
                .all(|flag| allowed.contains(&flag.text.as_str()))
        };
        let writable = || !paths.is_empty() && paths.iter().all(|path| self.writable(path));
        match name {
            "mkdir" => known(&["-p", "-v", "-pv"]) && writable(),
            "touch" => flags.is_empty() && writable(),
            "tee" => known(&["-a"]) && writable(),
            "mv" => known(&["-n", "-v"]) && paths.len() >= 2 && writable(),
            "cp" => {
                known(&["-r", "-R", "-p", "-n", "-v", "-a", "-rp"])
                    && paths.len() >= 2
                    && writable()
            }
            "sed" => {
                known(&["-i", "-E", "-r", "-e"])
                    && flags.iter().any(|flag| flag.text == "-i")
                    && flags.iter().filter(|flag| flag.text == "-e").count() <= 1
                    && matches!(paths.as_slice(), [script, files @ ..]
                        if !script.dynamic
                            && is_plain_substitution(&script.text)
                            && !files.is_empty()
                            && files.iter().all(|file| self.writable(file)))
            }
            _ => false,
        }
    }

    /// Everyday project commands. They run the project's own code, which is why
    /// they wait for `auto`; installs, network and unknown programs still ask.
    fn low_risk(&self, name: &str, args: &[Word]) -> bool {
        // Paths and options may only point inside the workspace.
        if !args.iter().all(|arg| match flag_path(arg) {
            Flag::Unclear => false,
            Flag::Path(path) => {
                !arg.dynamic
                    && self.readable(&Word {
                        text: path.to_owned(),
                        ..Word::default()
                    })
            }
            Flag::Plain => !arg.dynamic,
            Flag::No => !arg.dynamic && (!escapes(&arg.text) || self.readable(arg)),
        }) {
            return false;
        }
        let first = args.first().map_or("", |arg| arg.text.as_str());
        let second = args.get(1).map_or("", |arg| arg.text.as_str());
        match name {
            "cargo" => {
                matches!(
                    first,
                    "build"
                        | "check"
                        | "test"
                        | "clippy"
                        | "fmt"
                        | "doc"
                        | "run"
                        | "tree"
                        | "metadata"
                        | "nextest"
                        | "bench"
                ) && !args
                    .iter()
                    .any(|arg| has_flag(&arg.text, &["--config", "-Z"]))
            }
            "npm" | "pnpm" | "yarn" | "bun" => match first {
                "test" | "t" => true,
                "run" => is_project_script(second),
                "build" | "lint" | "typecheck" => name != "npm",
                _ => false,
            },
            "npx" => is_dev_tool(first),
            "go" => {
                matches!(first, "build" | "test" | "vet" | "fmt" | "list")
                    && !args
                        .iter()
                        .any(|arg| has_flag(&arg.text, &["-exec", "-toolexec", "-vettool"]))
            }
            "python" | "python3" => {
                first == "-m"
                    && matches!(
                        second,
                        "pytest" | "unittest" | "py_compile" | "mypy" | "ruff"
                    )
            }
            "node" => matches!(first, "--check" | "--test"),
            "make" => args.iter().all(|arg| {
                matches!(
                    arg.text.as_str(),
                    "all" | "build" | "test" | "check" | "lint" | "fmt" | "format"
                )
            }),
            "git" => match first {
                _ if self
                    .folders
                    .iter()
                    .any(|folder| folder != self.workspace.root()) =>
                {
                    false
                }
                "add" => true,
                "commit" => !args.iter().any(|arg| {
                    has_flag(&arg.text, &["--amend", "--no-verify", "-n", "-F", "--file"])
                }),
                _ => false,
            },
            _ => is_dev_tool(name),
        }
    }
}

fn is_dev_tool(name: &str) -> bool {
    matches!(
        name,
        "tsc"
            | "eslint"
            | "prettier"
            | "vitest"
            | "jest"
            | "biome"
            | "stylelint"
            | "pytest"
            | "ruff"
            | "mypy"
            | "black"
            | "rustfmt"
            | "gofmt"
    )
}

fn is_project_script(name: &str) -> bool {
    let lower = name.to_lowercase();
    !name.is_empty()
        && !name.starts_with('-')
        && ![
            "deploy", "publish", "release", "push", "upload", "clean", "reset", "drop", "delete",
            "migrate", "seed", "install",
        ]
        .iter()
        .any(|word| lower.contains(word))
}

enum Flag<'a> {
    No,
    Plain,
    Path(&'a str),
    Unclear,
}

/// Where a flag names a path: `--file=../x` does, `-f../x` is not worth guessing.
fn flag_path(arg: &Word) -> Flag<'_> {
    if !arg.text.starts_with('-') || arg.text == "-" {
        return if arg.text == "-" {
            Flag::Plain
        } else {
            Flag::No
        };
    }
    if !arg.text.contains(['/', '~']) && !arg.text.contains("..") {
        return Flag::Plain;
    }
    match arg.text.split_once('=') {
        Some((flag, path)) if !flag.contains('/') => Flag::Path(path),
        _ => Flag::Unclear,
    }
}

/// Matches `-o`, `-ofile`, `-abo` and `--output=x`.
fn has_flag(arg: &str, flags: &[&str]) -> bool {
    flags.iter().any(|flag| {
        if let Some(long) = flag.strip_prefix("--") {
            arg.strip_prefix("--").is_some_and(|arg| {
                let name = arg.split('=').next().unwrap_or_default();
                // GNU tools accept any unambiguous shortening of a long option.
                name == long || (name.len() >= 3 && long.starts_with(name))
            })
        } else if flag.len() == 2 {
            arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains(&flag[1..])
        } else {
            arg.trim_start_matches('-').split('=').next() == Some(&flag[1..])
                && arg.starts_with('-')
        }
    })
}

fn escapes(text: &str) -> bool {
    text.starts_with(['/', '~'])
        || text.split(['/', ':']).any(|part| part == "..")
        || text.contains(":/")
}

/// Drops bare counts such as the `20` in `head -n 20`.
fn without_numbers(args: &[Word]) -> Vec<Word> {
    args.iter()
        .filter(|arg| arg.text.is_empty() || !arg.text.chars().all(|c| c.is_ascii_digit()))
        .cloned()
        .collect()
}

fn is_line_range(script: &str) -> bool {
    script.split(';').all(|one| {
        one.trim().strip_suffix('p').is_some_and(|range| {
            let mut ends = range.split(',');
            let number = |end: Option<&str>| {
                end.is_some_and(|e| {
                    e == "$" || (!e.is_empty() && e.chars().all(|c| c.is_ascii_digit()))
                })
            };
            let first = number(ends.next());
            first && (range.split(',').count() == 1 || number(ends.next())) && ends.next().is_none()
        })
    })
}

/// `s/a/b/g` and nothing else: sed can also run commands and write files.
fn is_plain_substitution(script: &str) -> bool {
    let mut chars = script.chars();
    if chars.next() != Some('s') {
        return false;
    }
    let Some(delimiter) = chars
        .next()
        .filter(|c| c.is_ascii_punctuation() && *c != '\\')
    else {
        return false;
    };
    let mut fields = 0;
    let mut flags = String::new();
    while let Some(c) = chars.next() {
        if c == '\n' {
            return false;
        } else if fields == 2 {
            flags.push(c);
        } else if c == '\\' {
            chars.next();
        } else if c == delimiter {
            fields += 1;
        }
    }
    fields == 2
        && flags
            .chars()
            .all(|c| matches!(c, 'g' | 'I' | 'i') || c.is_ascii_digit())
}

/// Looks through `timeout 60`, `time`, `nohup` and `nice`.
fn unwrap(words: &[Word]) -> Option<&[Word]> {
    let mut words = words;
    loop {
        words = match words.first()?.text.as_str() {
            "time" | "nohup" => &words[1..],
            "timeout" => {
                let duration = words.get(1)?;
                let number = duration.text.trim_end_matches(['s', 'm', 'h']);
                if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    return None;
                }
                &words[2..]
            }
            _ => return Some(words),
        };
        words.first()?;
    }
}

/// Commands no mode may approve and no pattern may be offered for.
pub(super) fn always_asks(part: &Part) -> bool {
    let words = unwrap(&part.words).unwrap_or(&part.words);
    let name = words
        .first()
        .map_or("", |word| word.text.rsplit('/').next().unwrap_or_default());
    let first = words.get(1).map_or("", |word| word.text.as_str());
    ALWAYS_ASK.contains(&name)
        || (name == "git"
            && !matches!(
                first,
                "add"
                    | "commit"
                    | "status"
                    | "diff"
                    | "log"
                    | "show"
                    | "fetch"
                    | "blame"
                    | "ls-files"
                    | "rev-parse"
                    | "describe"
                    | "shortlog"
                    | "grep"
            ))
        || matches!(
            (name, first),
            (
                "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "gem" | "poetry" | "uv",
                "publish" | "login" | "logout" | "owner" | "yank" | "unpublish" | "token"
            )
        )
        || crate::classify_shell_command(&part.text()).tier == crate::SafetyTier::Blocked
}

/// What to call this command when telling the user about it: `rm`, `git push`.
pub(super) fn name(part: &Part) -> String {
    let words = unwrap(&part.words).unwrap_or(&part.words);
    let mut words = words.iter().map(|word| word.text.as_str());
    let program = words.next().unwrap_or_default();
    let program = program.rsplit('/').next().unwrap_or_default();
    match words.next() {
        Some(sub)
            if matches!(program, "git" | "npm" | "pnpm" | "yarn" | "bun" | "cargo")
                && sub.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') =>
        {
            format!("{program} {sub}")
        }
        _ => program.to_owned(),
    }
}

/// Programs that are pointless without a network, so a sandbox only fails them.
pub(super) fn needs_network(part: &Part) -> bool {
    let words = unwrap(&part.words).unwrap_or(&part.words);
    let name = words
        .first()
        .map_or("", |word| word.text.rsplit('/').next().unwrap_or_default());
    let first = words.get(1).map_or("", |word| word.text.as_str());
    matches!(
        name,
        "curl"
            | "wget"
            | "docker"
            | "podman"
            | "kubectl"
            | "ping"
            | "dig"
            | "pip"
            | "pip3"
            | "brew"
            | "apt"
            | "apt-get"
            | "dnf"
            | "flatpak"
            | "snap"
            | "xdg-open"
            | "open"
            | "npx"
    ) || name.contains("chrom")
        || name.contains("firefox")
        || matches!(
            (name, first),
            (
                "npm" | "pnpm" | "yarn" | "bun" | "uv" | "poetry" | "cargo" | "go",
                "install"
                    | "i"
                    | "ci"
                    | "add"
                    | "update"
                    | "upgrade"
                    | "get"
                    | "sync"
                    | "outdated"
                    | "audit"
            ) | ("git", "fetch" | "pull" | "clone")
        )
}

/// The pattern to offer for this command: `cargo test *`, or the exact text
/// where other arguments could mean something entirely different.
pub(super) fn pattern_for(part: &Part) -> Option<String> {
    let text = part.text();
    let words: Vec<_> = part.words.iter().map(|word| word.text.as_str()).collect();
    if part.words.iter().any(|word| word.dynamic) || text.contains('\n') {
        return None;
    }
    let plain = |at: usize| {
        words.get(at).filter(|word| {
            word.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
                && !word.starts_with('-')
        })
    };
    let program = words.first()?;
    let prefix = match *program {
        "npm" | "pnpm" | "yarn" | "bun" if matches!(words.get(1), Some(&"run")) => {
            plain(2).map(|script| format!("{program} run {script}"))
        }
        "npx" => plain(1)
            .filter(|tool| is_dev_tool(tool))
            .map(|tool| format!("npx {tool}")),
        "python" | "python3" if words.get(1) == Some(&"-m") => plain(2)
            .filter(|module| is_dev_tool(module) || **module == "unittest")
            .map(|module| format!("{program} -m {module}")),
        "git" => plain(1).map(|sub| format!("git {sub}")),
        "cargo" | "npm" | "pnpm" | "yarn" | "bun" | "go" | "uv" | "poetry" | "dotnet"
        | "flutter" | "dart" | "swift" | "mix" | "rustup" | "pip" | "pip3" => {
            plain(1).map(|sub| format!("{program} {sub}"))
        }
        // Its other subcommands install, remove and run apps.
        "flatpak" => plain(1)
            .filter(|sub| {
                matches!(
                    **sub,
                    "ps" | "list" | "info" | "search" | "remotes" | "remote-ls" | "history"
                )
            })
            .map(|sub| format!("flatpak {sub}")),
        name if !EXACT_ONLY.contains(&name) && !name.contains('/') => {
            plain(0).map(|name| name.to_string())
        }
        _ => None,
    };
    match prefix {
        Some(prefix) => Some(format!("{prefix} *")),
        // A `*` in an exact rule would match more than this command.
        None => (!text.contains('*')).then_some(text),
    }
}
