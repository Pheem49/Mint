//! Splits a shell command into its simple commands so each can be judged alone.
//!
//! This is deliberately not a full shell. Anything whose effect cannot be read
//! off the text (substitutions, subshells, loops, unbalanced quotes) makes
//! [`parse`] return `None`, and the caller has to ask.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Word {
    pub text: String,
    /// Contains `$NAME` or a brace expansion, so the final text is unknown.
    pub dynamic: bool,
    /// Contains an unquoted `*`, `?` or `[`.
    pub glob: bool,
    pub quoted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Redirect {
    pub write: bool,
    pub target: Word,
}

/// One simple command: `NAME=value program args > file`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Part {
    pub assignments: Vec<String>,
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

impl Part {
    pub fn program(&self) -> &str {
        self.words.first().map_or("", |word| word.text.as_str())
    }

    pub fn args(&self) -> &[Word] {
        self.words.get(1..).unwrap_or_default()
    }

    pub fn text(&self) -> String {
        let words: Vec<_> = self.words.iter().map(|word| word.text.as_str()).collect();
        words.join(" ")
    }

    fn is_empty(&self) -> bool {
        self.assignments.is_empty() && self.words.is_empty() && self.redirects.is_empty()
    }
}

const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "select", "function", "coproc", "{", "}", "[[", "!",
];

struct Heredoc {
    delimiter: String,
    literal: bool,
    strip_tabs: bool,
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

/// Every simple command in `command`, or `None` when it cannot be read safely.
pub(super) fn parse(command: &str) -> Option<Vec<Part>> {
    let parts = parse_once(command)?;
    // Codex runs everything as `bash -lc '<command>'`; judge what is inside.
    if let [part] = parts.as_slice()
        && part.assignments.is_empty()
        && part.redirects.is_empty()
        && let [shell, flag, script] = part.words.as_slice()
        && matches!(
            shell.text.as_str(),
            "bash"
                | "sh"
                | "zsh"
                | "/bin/bash"
                | "/bin/sh"
                | "/bin/zsh"
                | "/usr/bin/bash"
                | "/usr/bin/sh"
                | "/usr/bin/zsh"
        )
        && matches!(flag.text.as_str(), "-c" | "-lc")
        && !script.dynamic
    {
        return parse_once(&script.text);
    }
    Some(parts)
}

fn parse_once(command: &str) -> Option<Vec<Part>> {
    let mut parser = Parser {
        chars: command.chars().collect(),
        at: 0,
    };
    let mut parts = Vec::new();
    let mut part = Part::default();
    let mut heredocs: Vec<Heredoc> = Vec::new();
    // `a &&` and `a |` need a command after them.
    let mut needs_command = false;
    while let Some(c) = parser.peek(0) {
        match c {
            ' ' | '\t' => parser.at += 1,
            '#' => {
                while parser.peek(0).is_some_and(|c| c != '\n') {
                    parser.at += 1;
                }
            }
            '\n' => {
                parser.at += 1;
                for heredoc in heredocs.drain(..) {
                    parser.skip_heredoc(&heredoc)?;
                }
                if !part.is_empty() {
                    parts.push(std::mem::take(&mut part));
                    needs_command = false;
                }
            }
            '&' if parser.peek(1) == Some('>') => {
                parser.at += 2;
                if parser.peek(0) == Some('>') {
                    parser.at += 1;
                }
                let target = parser.redirect_target()?;
                part.redirects.push(Redirect {
                    write: true,
                    target,
                });
            }
            ';' | '&' | '|' => {
                if part.is_empty() {
                    return None;
                }
                parts.push(std::mem::take(&mut part));
                parser.at += 1;
                let next = parser.peek(0);
                needs_command = match c {
                    ';' if next == Some(';') => return None,
                    '|' => {
                        if matches!(next, Some('|' | '&')) {
                            parser.at += 1;
                        }
                        true
                    }
                    '&' if next == Some('&') => {
                        parser.at += 1;
                        true
                    }
                    _ => false,
                };
            }
            '(' | ')' => return None,
            '<' | '>' => parser.redirect(&mut part, &mut heredocs)?,
            _ => {
                let word = parser.word()?;
                // `2>file`: the digits name the stream, they are not an argument.
                if !word.quoted
                    && !word.text.is_empty()
                    && word.text.chars().all(|c| c.is_ascii_digit())
                    && matches!(parser.peek(0), Some('<' | '>'))
                {
                    continue;
                }
                if part.words.is_empty() {
                    if is_assignment(&word) {
                        if word.dynamic {
                            return None;
                        }
                        part.assignments.push(word.text);
                        continue;
                    }
                    if !word.quoted && KEYWORDS.contains(&word.text.as_str()) {
                        return None;
                    }
                }
                part.words.push(word);
            }
        }
    }
    if !heredocs.is_empty() || (needs_command && part.is_empty()) {
        return None;
    }
    if !part.is_empty() {
        parts.push(part);
    }
    (!parts.is_empty()).then_some(parts)
}

fn is_assignment(word: &Word) -> bool {
    word.text.split_once('=').is_some_and(|(name, _)| {
        let name = name.strip_suffix('+').unwrap_or(name);
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '[' | ']'))
    })
}

impl Parser {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads one word, up to an unquoted blank or operator.
    fn word(&mut self) -> Option<Word> {
        let mut word = Word::default();
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' => break,
                '(' | ')' | '`' => return None,
                '\'' => {
                    word.quoted = true;
                    self.at += 1;
                    loop {
                        let c = self.peek(0)?;
                        self.at += 1;
                        if c == '\'' {
                            break;
                        }
                        word.text.push(c);
                    }
                }
                '"' => {
                    word.quoted = true;
                    self.at += 1;
                    loop {
                        match self.peek(0)? {
                            '"' => {
                                self.at += 1;
                                break;
                            }
                            '`' => return None,
                            '$' => self.dollar(&mut word, true)?,
                            '\\' => {
                                let next = self.peek(1)?;
                                self.at += 2;
                                match next {
                                    '\n' => {}
                                    '$' | '`' | '"' | '\\' => word.text.push(next),
                                    _ => word.text.extend(['\\', next]),
                                }
                            }
                            c => {
                                word.text.push(c);
                                self.at += 1;
                            }
                        }
                    }
                }
                '\\' => {
                    let next = self.peek(1)?;
                    self.at += 2;
                    if next != '\n' {
                        word.quoted = true;
                        word.text.push(next);
                    }
                }
                '$' => self.dollar(&mut word, false)?,
                _ => {
                    word.glob |= matches!(c, '*' | '?' | '[');
                    // `{}` alone is an ordinary argument (find -exec).
                    word.dynamic |= c == '{' && self.peek(1) != Some('}');
                    word.text.push(c);
                    self.at += 1;
                }
            }
        }
        Some(word)
    }

    fn dollar(&mut self, word: &mut Word, in_quotes: bool) -> Option<()> {
        match self.peek(1) {
            // The last exit status is only a number.
            Some('?') => {
                word.text.push_str("$?");
                self.at += 2;
            }
            Some(c)
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '*' | '#' | '!' | '$') =>
            {
                word.dynamic = true;
                word.text.extend(['$', c]);
                self.at += 2;
            }
            Some('{') => {
                word.dynamic = true;
                let end = self.chars[self.at..].iter().position(|c| *c == '}')? + self.at;
                let name: String = self.chars[self.at + 2..end].iter().collect();
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return None;
                }
                word.text.push_str(&format!("${{{name}}}"));
                self.at = end + 1;
            }
            Some('(' | '[') => return None,
            Some('\'' | '"') if !in_quotes => return None,
            _ => {
                word.text.push('$');
                self.at += 1;
            }
        }
        Some(())
    }

    fn redirect_target(&mut self) -> Option<Word> {
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let word = self.word()?;
        (!word.text.is_empty()).then_some(word)
    }

    fn redirect(&mut self, part: &mut Part, heredocs: &mut Vec<Heredoc>) -> Option<()> {
        let output = self.peek(0) == Some('>');
        self.at += 1;
        if !output && self.peek(0) == Some('<') {
            self.at += 1;
            if self.peek(0) == Some('<') {
                self.at += 1;
                return self.redirect_target().map(drop);
            }
            let strip_tabs = self.peek(0) == Some('-');
            if strip_tabs {
                self.at += 1;
            }
            let delimiter = self.redirect_target()?;
            heredocs.push(Heredoc {
                literal: delimiter.quoted,
                delimiter: delimiter.text,
                strip_tabs,
            });
            return Some(());
        }
        // `<>` opens for writing as well.
        let write = output || self.peek(0) == Some('>');
        if matches!(self.peek(0), Some('>' | '|')) {
            self.at += 1;
        } else if self.peek(0) == Some('&') {
            self.at += 1;
            let target = self.redirect_target()?;
            let stream = target.text.trim_end_matches('-');
            if stream.chars().all(|c| c.is_ascii_digit()) {
                return Some(());
            }
            part.redirects.push(Redirect { write, target });
            return Some(());
        }
        let target = self.redirect_target()?;
        part.redirects.push(Redirect { write, target });
        Some(())
    }

    /// Moves past a heredoc body. A body the shell would expand must be plain.
    fn skip_heredoc(&mut self, heredoc: &Heredoc) -> Option<()> {
        loop {
            if self.at >= self.chars.len() {
                return None;
            }
            let end = self.chars[self.at..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(self.chars.len(), |at| at + self.at);
            let line: String = self.chars[self.at..end].iter().collect();
            self.at = (end + 1).min(self.chars.len());
            let line = if heredoc.strip_tabs {
                line.trim_start_matches('\t')
            } else {
                &line
            };
            if line == heredoc.delimiter {
                return Some(());
            }
            if !heredoc.literal && line.contains(['$', '`', '\\']) {
                return None;
            }
        }
    }
}

/// A rough split used only for `Deny` rules, where missing a command hidden in
/// a substitution or a loop is worse than matching too much.
pub(super) fn rough_segments(command: &str) -> Vec<Vec<String>> {
    command
        .split(['\n', ';', '&', '|', '(', ')', '{', '}', '`'])
        .map(|segment| {
            let mut words: Vec<String> = segment
                .split_whitespace()
                .map(|word| word.replace(['"', '\'', '\\'], ""))
                .filter(|word| !word.is_empty())
                .collect();
            // Look past anything that only introduces the real command.
            while words.first().is_some_and(|word| {
                KEYWORDS.contains(&word.as_str())
                    || word.starts_with(|c: char| c == '-' || c.is_ascii_digit())
                    || word.contains('=')
                    || matches!(
                        word.rsplit('/').next(),
                        Some(
                            "sudo"
                                | "env"
                                | "nohup"
                                | "time"
                                | "command"
                                | "exec"
                                | "xargs"
                                | "bash"
                                | "sh"
                                | "zsh"
                                | "eval"
                                | "nice"
                                | "timeout"
                                | "$"
                        )
                    )
            }) {
                words.remove(0);
            }
            if let Some(program) = words.first_mut()
                && let Some(name) = program.rsplit('/').next()
            {
                *program = name.to_owned();
            }
            words
        })
        .filter(|words| !words.is_empty())
        .collect()
}
