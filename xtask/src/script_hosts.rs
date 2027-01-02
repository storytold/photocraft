//! `cargo xtask script-hosts`: the apps don't start a script host to reach the OS.
//!
//! Starting PowerShell (or `pwsh`, `cscript`, `wscript`, `mshta`, `osascript`) from the app to call
//! a system API is slow, blocked where scripts are locked down (Constrained Language Mode under
//! AppLocker or App Control), looks like malware to endpoint protection, and on Windows opens a
//! console window from the GUI app (#20944). Embedding C# for `Add-Type`/`DllImport` adds a compiler
//! run on the user's machine. OS calls that need `unsafe` go through the craft-libs platform crates
//! (craft-win32, craft-appkit, craft-wayland) behind a safe API instead.
//!
//! The check reads every `.rs` file under `apps/` and `crates/` except tests, examples and benches
//! (`tests/`, `examples/`, `benches/`, `tests.rs`, `*_tests.rs`, `#[test]`/`#[cfg(test)]` items,
//! inline test modules, and explicitly pathed support modules included only by test code) and
//! refuses, outside comments, the name of a script host as a word and the markers of code compiled
//! at run time. A use that must stay for now is listed in [`ALLOWLIST`] with the reason.

use std::path::Path;

/// Script hosts, matched as a word (case-insensitive) with or without `.exe`.
const HOSTS: [&str; 6] = ["powershell", "pwsh", "cscript", "wscript", "mshta", "osascript"];

/// Markers of code that a script host compiles or decodes at run time (case-insensitive).
const MARKERS: [&str; 3] = ["add-type", "dllimport", "-encodedcommand"];

/// A use that stays for now, with the reason.
#[derive(Debug, Clone, Copy)]
pub struct Allowed {
    /// Path relative to the workspace root, with `/` separators.
    pub file: &'static str,
    /// The host or marker allowed in that file, as in [`HOSTS`] and [`MARKERS`].
    pub what: &'static str,
    pub reason: &'static str,
}

pub const ALLOWLIST: &[Allowed] = &[Allowed {
    file: "apps/photocraft/src/monitor_profile.rs",
    what: "osascript",
    reason: "macOS display profiles through AppKit by AppleScriptObjC, until craft-appkit offers the call; endpoint protection flags it (#12980)",
}];

/// Whether `c` continues an identifier, so a host name next to it is part of a longer word.
fn word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// What `line` names: the hosts and markers it contains.
fn found_in(line: &str) -> Vec<&'static str> {
    let lower = line.to_ascii_lowercase();
    let mut found = Vec::new();
    for host in HOSTS {
        let hit = lower.match_indices(host).any(|(at, _)| {
            let before = lower[..at].chars().next_back();
            let rest = &lower[at + host.len()..];
            let rest = rest.strip_prefix(".exe").unwrap_or(rest);
            !word(before) && !word(rest.chars().next())
        });
        if hit {
            found.push(host);
        }
    }
    found.extend(MARKERS.into_iter().filter(|m| lower.contains(m)));
    found
}

/// The `(line number, host or marker)` pairs of `source` outside comments and test-only code.
fn scan(source: &str) -> Vec<(usize, &'static str)> {
    let (mut code, structure) = mask(source);
    if has_test_inner_attribute(&structure) {
        return Vec::new();
    }
    let macro_tokens = macro_token_tree_mask(&structure);
    let mut i = 0;
    while i < structure.len() {
        if macro_tokens[i] {
            i += 1;
            continue;
        }
        if structure.get(i) != Some(&'#') || structure.get(i + 1) != Some(&'[') {
            i += 1;
            continue;
        }
        let Some((attrs_end, test_only)) = leading_test_attributes(&structure, i) else {
            i += 1;
            continue;
        };
        if !test_only {
            i = attrs_end;
            continue;
        }
        let Some(end) = test_item_end(&structure, attrs_end) else {
            i = attrs_end.max(i + 1);
            continue;
        };
        blank(&mut code, i, end);
        i = end;
    }
    let code: String = code.into_iter().collect();
    code.lines().enumerate().flat_map(|(i, line)| found_in(line).into_iter().map(move |what| (i + 1, what))).collect()
}

/// Parse a run of outer attributes at `at`, returning the first item byte and whether one of
/// those attributes makes it test-only. Unknown cfg predicates remain production-visible.
fn leading_test_attributes(structure: &[char], at: usize) -> Option<(usize, bool)> {
    let mut cursor = at;
    let mut test_only = false;
    loop {
        while structure.get(cursor).is_some_and(|c| c.is_whitespace()) {
            cursor += 1;
        }
        if structure.get(cursor) != Some(&'#') || structure.get(cursor + 1) != Some(&'[') {
            break;
        }
        let close = matching_char(structure, cursor + 1, '[', ']')?;
        let attr: String = structure[cursor + 2..close].iter().collect();
        let attr = attr.trim();
        if attr == "test" {
            test_only = true;
        }
        if let Some(cfg) = attr.strip_prefix("cfg").and_then(|s| s.trim().strip_prefix('(')).and_then(|s| s.strip_suffix(')')) {
            test_only |= cfg_without_test(cfg) == Some(false);
        }
        cursor = close + 1;
    }
    Some((cursor, test_only))
}

fn has_test_inner_attribute(structure: &[char]) -> bool {
    let mut cursor = 0;
    loop {
        while structure.get(cursor).is_some_and(|c| c.is_whitespace()) {
            cursor += 1;
        }
        if structure.get(cursor) != Some(&'#') || structure.get(cursor + 1) != Some(&'!') || structure.get(cursor + 2) != Some(&'[') {
            return false;
        }
        let Some(close) = matching_char(structure, cursor + 2, '[', ']') else { return false };
        let attr: String = structure[cursor + 3..close].iter().collect();
        if attr
            .trim()
            .strip_prefix("cfg")
            .and_then(|s| s.trim().strip_prefix('('))
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(|cfg| cfg_without_test(cfg) == Some(false))
        {
            return true;
        }
        cursor = close + 1;
    }
}

fn matching_char(chars: &[char], open: usize, left: char, right: char) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in chars.iter().enumerate().skip(open) {
        if *c == left {
            depth += 1;
        }
        if *c == right {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// Mark macro token trees so attributes in tokens are not mistaken for Rust attributes.
fn macro_token_tree_mask(structure: &[char]) -> Vec<bool> {
    let mut masked = vec![false; structure.len()];
    for bang in 0..structure.len() {
        if structure[bang] != '!' || masked[bang] {
            continue;
        }

        let macro_rules = keyword_before(structure, bang, "macro_rules");
        if !macro_rules && !macro_path_segment_before(structure, bang) {
            continue;
        }

        let mut open = bang + 1;
        while structure.get(open).is_some_and(|c| c.is_whitespace()) {
            open += 1;
        }
        if macro_rules {
            if structure.get(open) == Some(&'r') && structure.get(open + 1) == Some(&'#') {
                open += 2;
            }
            while structure.get(open).is_some_and(|c| is_ident_char(*c)) {
                open += 1;
            }
            while structure.get(open).is_some_and(|c| c.is_whitespace()) {
                open += 1;
            }
        }

        let Some(left) = structure.get(open).copied() else { continue };
        let right = match left {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            _ => continue,
        };
        let Some(close) = matching_char(structure, open, left, right) else { continue };
        masked[open..=close].fill(true);
    }
    masked
}

fn keyword_before(structure: &[char], at: usize, keyword: &str) -> bool {
    let mut end = at;
    while end > 0 && structure[end - 1].is_whitespace() {
        end -= 1;
    }
    let start = end.saturating_sub(keyword.len());
    end - start == keyword.len() && structure[start..end].iter().copied().eq(keyword.chars()) && (start == 0 || !is_ident_char(structure[start - 1]))
}

fn macro_path_segment_before(structure: &[char], at: usize) -> bool {
    let mut end = at;
    while end > 0 && structure[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ident_char(structure[start - 1]) {
        start -= 1;
    }
    if start == end {
        return false;
    }
    let name: String = structure[start..end].iter().collect();
    let raw = start >= 2 && structure[start - 1] == '#' && structure[start - 2] == 'r' && (start == 2 || !is_ident_char(structure[start - 3]));
    raw || !matches!(
        name.as_str(),
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "default"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "union"
            | "unsafe"
            | "use"
            | "where"
    )
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Evaluate only the `test` part of cfg expressions. Other predicates are unknown.
fn cfg_without_test(expr: &str) -> Option<bool> {
    let expr = expr.trim();
    if expr == "test" {
        return Some(false);
    }
    if expr.is_empty() {
        return None;
    }
    let open = expr.find('(')?;
    if !expr.ends_with(')') {
        return None;
    }
    let name = expr[..open].trim();
    let args = split_cfg_args(&expr[open + 1..expr.len() - 1]);
    let values: Vec<_> = args.iter().map(|arg| cfg_without_test(arg)).collect();
    match name {
        "all" if values.contains(&Some(false)) => Some(false),
        "all" if values.iter().all(|v| *v == Some(true)) => Some(true),
        "any" if values.contains(&Some(true)) => Some(true),
        "any" if values.iter().all(|v| *v == Some(false)) => Some(false),
        "not" if values.len() == 1 => values[0].map(|v| !v),
        _ => None,
    }
}

fn split_cfg_args(expr: &str) -> Vec<&str> {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in expr.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                args.push(expr[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if !expr[start..].trim().is_empty() {
        args.push(expr[start..].trim());
    }
    args
}

/// Locate the end of a test-only item, including where clauses and nested delimiters.
fn test_item_end(structure: &[char], mut start: usize) -> Option<usize> {
    while structure.get(start).is_some_and(|c| c.is_whitespace()) {
        start += 1;
    }
    if structure.get(start) == Some(&'{') {
        return matching_char(structure, start, '{', '}').map(|i| i + 1);
    }
    let const_block = structure.get(start..start + "const".len()).is_some_and(|word| word.iter().copied().eq("const".chars()))
        && !structure.get(start + "const".len()).is_some_and(|c| is_ident_char(*c));
    if const_block {
        let mut block = start + "const".len();
        while structure.get(block).is_some_and(|c| c.is_whitespace()) {
            block += 1;
        }
        if structure.get(block) == Some(&'{') {
            let end = matching_char(structure, block, '{', '}')? + 1;
            let mut after = end;
            while structure.get(after).is_some_and(|c| c.is_whitespace()) {
                after += 1;
            }
            return Some(if structure.get(after) == Some(&';') { after + 1 } else { end });
        }
    }
    let header: String = structure.iter().skip(start).take(160).collect();
    let kind = item_keyword(&header)?;
    let semicolon_item = matches!(kind, "const" | "static" | "type" | "use" | "let");
    let (mut paren, mut bracket, mut brace, mut angle) = (0usize, 0usize, 0usize, 0usize);
    let mut i = start;
    while i < structure.len() {
        match structure[i] {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' if angle > 0 && paren == 0 && bracket == 0 => brace += 1,
            '}' if brace > 0 && paren == 0 && bracket == 0 => brace -= 1,
            // In semicolon-terminated declarations, comparisons in initializers cannot open
            // generic arguments. Braced const arguments in type positions are balanced above.
            '<' if paren == 0 && bracket == 0 && brace == 0 && !semicolon_item => angle += 1,
            '>' if paren == 0 && bracket == 0 && brace == 0 && i > 0 && structure[i - 1] != '-' => angle = angle.saturating_sub(1),
            '{' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                if semicolon_item {
                    i = matching_char(structure, i, '{', '}')? + 1;
                    continue;
                }
                return matching_char(structure, i, '{', '}').map(|end| end + 1);
            }
            ';' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

fn item_keyword(header: &str) -> Option<&str> {
    let mut rest = header.trim_start();
    if let Some(r) = rest.strip_prefix("pub") {
        rest = r.trim_start();
        if let Some(r) = rest.strip_prefix('(') {
            rest = r.get(r.find(')')? + 1..)?.trim_start();
        }
    }
    if let Some(r) = rest.strip_prefix("const").filter(|r| r.starts_with(char::is_whitespace)) {
        let r = r.trim_start();
        if starts_keyword(r, "fn") || starts_keyword(r, "unsafe") || starts_keyword(r, "extern") {
            return Some("fn");
        }
    }
    for prefix in ["async ", "unsafe ", "default ", "auto ", "extern "] {
        if let Some(r) = rest.strip_prefix(prefix) {
            rest = r.trim_start();
        }
    }
    ["const", "static", "type", "use", "let", "mod", "fn", "struct", "enum", "trait", "impl"]
        .into_iter()
        .find(|kw| rest.strip_prefix(kw).is_some_and(|r| r.starts_with(char::is_whitespace) || r.starts_with('<') || r.starts_with('!')))
}

fn starts_keyword(text: &str, keyword: &str) -> bool {
    text.strip_prefix(keyword).is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// Blanks `v[from..to]`, keeping line breaks so line numbers stay.
fn blank(v: &mut [char], from: usize, to: usize) {
    let len = v.len();
    for c in &mut v[from.min(len)..to.min(len)] {
        if *c != '\n' {
            *c = ' ';
        }
    }
}

/// Whether `text` reads `word` at `at`.
fn starts(text: &[char], at: usize, word: &str) -> bool {
    (at..).zip(word.chars()).all(|(k, w)| text.get(k) == Some(&w))
}

/// `source` twice, char for char with its line breaks: `code` with comments blanked, and
/// `structure` with the contents of string and char literals blanked as well, so the braces left
/// in it are the source's own.
fn mask(source: &str) -> (Vec<char>, Vec<char>) {
    let chars: Vec<char> = source.chars().collect();
    let mut code = chars.clone();
    let mut structure = chars.clone();
    let at = |i: usize| chars.get(i).copied();
    let mut i = 0;
    while i < chars.len() {
        if starts(&chars, i, "//") {
            let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |k| i + k);
            blank(&mut code, i, end);
            blank(&mut structure, i, end);
            i = end;
        } else if starts(&chars, i, "/*") {
            let (mut depth, mut k) = (1, i + 2);
            while k < chars.len() && depth > 0 {
                if starts(&chars, k, "/*") {
                    depth += 1;
                    k += 2;
                } else if starts(&chars, k, "*/") {
                    depth -= 1;
                    k += 2;
                } else {
                    k += 1;
                }
            }
            blank(&mut code, i, k);
            blank(&mut structure, i, k);
            i = k;
        } else if chars[i] == 'r' && raw_start(&chars, i) {
            let hashes = chars[i + 1..].iter().take_while(|&&c| c == '#').count();
            let open = i + 1 + hashes;
            let close: String = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
            let end = (open + 1..chars.len()).find(|&k| starts(&chars, k, &close)).unwrap_or(chars.len());
            blank(&mut structure, open + 1, end);
            i = end + close.len();
        } else if chars[i] == '"' {
            let mut k = i + 1;
            while k < chars.len() && chars[k] != '"' {
                k += if chars[k] == '\\' { 2 } else { 1 };
            }
            blank(&mut structure, i + 1, k);
            i = k + 1;
        } else if chars[i] == '\'' {
            // A char literal ('x' or an escape); otherwise a lifetime or label.
            let end = if at(i + 1) == Some('\\') {
                chars.get(i + 3..).and_then(|rest| rest.iter().position(|&c| c == '\'')).map(|k| i + 3 + k)
            } else {
                (at(i + 2) == Some('\'')).then_some(i + 2)
            };
            match end {
                Some(end) => {
                    blank(&mut structure, i + 1, end);
                    i = end + 1;
                }
                None => i += 1,
            }
        } else {
            i += 1;
        }
    }
    (code, structure)
}

/// Whether the `r` at `i` opens a raw string (`r"`, `r#"`, `br"`, `cr"`) rather than ending a name.
fn raw_start(chars: &[char], i: usize) -> bool {
    let before = |k: usize| k.checked_sub(1).and_then(|k| chars.get(k).copied());
    let token_start = match before(i) {
        Some('b' | 'c') => !word(before(i - 1)),
        prev => !word(prev),
    };
    let hashes = chars[i + 1..].iter().take_while(|&&c| c == '#').count();
    token_start && chars.get(i + 1 + hashes) == Some(&'"')
}

fn skipped(path: &Path) -> bool {
    let test_dir = path.components().any(|c| matches!(c.as_os_str().to_str(), Some("tests" | "examples" | "benches" | "target")));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    test_dir || stem == "tests" || stem.ends_with("_tests")
}

/// Every `.rs` file under `dir`; a directory or entry that cannot be read is an error, so a partial
/// scan never reads as clean.
fn collect(dir: &Path, files: &mut Vec<std::path::PathBuf>) -> Result<(), String> {
    let cannot = |e: std::io::Error| format!("script-hosts: cannot read {}: {e}", dir.display());
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(cannot)? {
        entries.push(entry.map_err(cannot)?.path());
    }
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, files)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// Every use under `root` that is not allow-listed, plus allow-list entries that no longer match.
fn violations(root: &Path, allowlist: &[Allowed]) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for top in ["apps", "crates"] {
        collect(&root.join(top), &mut files)?;
    }
    let mut out = Vec::new();
    let mut seen = vec![false; allowlist.len()];
    for file in files {
        let rel = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        if skipped(Path::new(&rel)) {
            continue;
        }
        let source = std::fs::read_to_string(&file).map_err(|e| format!("script-hosts: cannot read {rel}: {e}"))?;
        for (line, what) in scan(&source) {
            if let Some(entry) = allowlist.iter().position(|a| a.file == rel && a.what == what) {
                seen[entry] = true;
                continue;
            }
            out.push(if HOSTS.contains(&what) {
                format!("{rel}:{line}: starts the script host `{what}`")
            } else {
                format!("{rel}:{line}: `{what}`: code compiled or decoded by a script host at run time")
            });
        }
    }
    for (a, seen) in allowlist.iter().zip(seen) {
        if !seen {
            out.push(format!("{}: allow-list entry for `{}` matches nothing; delete it from xtask/src/script_hosts.rs", a.file, a.what));
        }
    }
    Ok(out)
}

pub fn run(root: &Path) -> Result<(), String> {
    let found = violations(root, ALLOWLIST)?;
    if found.is_empty() {
        println!("script-hosts: ok");
        for a in ALLOWLIST {
            println!("  still allowed: {} in {} ({})", a.what, a.file, a.reason);
        }
        return Ok(());
    }
    Err(format!(
        "script-hosts: call the OS API through a craft-libs platform crate (craft-win32, craft-appkit, craft-wayland) instead of a script host:\n  {}",
        found.join("\n  ")
    ))
}

#[cfg(test)]
mod tests {
    use super::{Allowed, scan, skipped, violations};
    use std::path::Path;

    #[test]
    fn refuses_script_hosts_and_run_time_code_in_app_code() {
        let source = r#"
fn windows_reply() {
    let mut cmd = std::process::Command::new(powershell());
}
fn powershell() -> PathBuf {
    root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}
const SCRIPT: &str = r"Add-Type -TypeDefinition @'
  [DllImport(""mscms.dll"")]
'@";
fn mac() { Command::new("/usr/bin/osascript"); }
fn other() { Command::new("PWSH.EXE"); Command::new("cscript"); }
"#;
        let found = scan(source);
        let lines = |what: &str| found.iter().filter(|(_, w)| *w == what).map(|(l, _)| *l).collect::<Vec<_>>();
        assert_eq!(lines("powershell"), [3, 5, 6], "the helper and the program path, not the WindowsPowerShell folder");
        assert!(!lines("add-type").is_empty() && !lines("dllimport").is_empty());
        assert!(!lines("osascript").is_empty() && !lines("pwsh").is_empty() && !lines("cscript").is_empty());
    }

    #[test]
    fn comments_tests_and_longer_words_pass() {
        let source = r#"
//! Reads the profile without PowerShell.
/// Unlike osascript, this calls AppKit.
fn read_powershell_free() {} // a longer word is not the host
#[cfg(test)]
mod tests {
    fn helper() { Command::new("powershell"); }
}
fn after() {}
"#;
        assert!(scan(source).is_empty(), "{:?}", scan(source));
        assert!(skipped(Path::new("crates/a/tests/it/x.rs")) && skipped(Path::new("crates/a/src/print_cmds_tests.rs")));
        assert!(skipped(Path::new("crates/engine/examples/abr_memory.rs")));
        assert!(!skipped(Path::new("apps/photocraft/src/monitor_profile.rs")));
    }

    #[test]
    fn trailing_and_block_comments_unicode_names_and_attributed_test_modules_pass() {
        let source = r#"
fn f() {} // powershell
/* osascript
   /* nested */ pwsh */
fn powershellλ() {}
#[cfg(test)]
#[allow(dead_code)]
// helpers
mod tests {
    fn helper() { Command::new("powershell"); }
}
"#;
        assert!(scan(source).is_empty(), "{:?}", scan(source));
        // Comment markers inside a string are not comments.
        assert_eq!(scan(r#"fn f() { run("// x", "powershell"); }"#), [(1, "powershell")]);
    }

    #[test]
    fn a_test_module_with_a_raw_identifier_name_passes() {
        let source = "#[cfg(test)]\nmod r#tests {\n    fn helper() { Command::new(\"powershell\"); }\n}\nfn later() { Command::new(\"pwsh\"); }\n";
        assert_eq!(scan(source), [(5, "pwsh")]);
    }

    #[test]
    fn a_test_module_does_not_hide_the_code_after_it() {
        let source = "#[cfg(test)]\nmod tests {\n}\nfn later() { Command::new(\"powershell\"); }\n";
        assert_eq!(scan(source), [(4, "powershell")]);
        let source = "#[cfg(test)]\nmod tests {\n    fn brace() { assert_eq!(\"{\".len(), '{'.len_utf8()); let _ = r#\"{\"#; }\n} fn production() { Command::new(\"powershell\"); }\n";
        assert_eq!(scan(source), [(4, "powershell")]);
    }

    #[test]
    fn test_only_items_are_ignored_but_production_cfg_items_remain_visible() {
        let source = r#"
#[cfg(test)]
#[allow(dead_code)]
fn r#fixture<T>() where T: Default { Command::new("powershell"); }
#[cfg(all(test, feature = "fixture"))]
const TEST_HOST: &str = "wscript";
#[cfg(all(test, not(windows)))]
fn platform_fixture() { Command::new("cscript"); }
#[test]
fn another_fixture() { Command::new("cscript"); }
#[cfg(test)] { Command::new("pwsh"); }
#[cfg(not(test))]
fn production() { Command::new("mshta"); }
#[cfg(any(test, unix))]
fn mixed() { Command::new("osascript"); }
"#;
        assert_eq!(scan(source), [(13, "mshta"), (15, "osascript")]);
    }

    #[test]
    fn test_only_const_functions_and_conditional_statements_are_ignored() {
        let source = r#"
#[cfg(test)]
const fn r#fixture() { Command::new("wscript"); }
fn production() {
    #[cfg(test)]
    let _ = { Command::new("cscript"); };
    let _ = { Command::new("powershell"); };
}
"#;
        assert_eq!(scan(source), [(7, "powershell")]);
    }

    #[test]
    fn macro_tokens_are_distinguished_from_attributes_in_expression_blocks() {
        let source = r#"
macro_rules! emit { (#[cfg(test)] $item:item) => { #[cfg(test)] $item }; }
qualified::invoke! { #[cfg(test)] fn generated() {} }
fn expressions() {
    let negated = ! { #[cfg(test)] const { true }; true };
    let compared = value != { #[cfg(test)] const { true }; true };
}
#[cfg(test)] fn real_test() {}
"#;
        let (_, structure) = super::mask(source);
        let masked = super::macro_token_tree_mask(&structure);
        let attrs: Vec<_> = source.match_indices("#[cfg(test)]").map(|(at, _)| at).collect();
        assert_eq!(attrs.len(), 6);
        assert!(masked[attrs[0]] && masked[attrs[1]] && masked[attrs[2]]);
        assert!(!masked[attrs[3]] && !masked[attrs[4]] && !masked[attrs[5]]);
    }

    #[test]
    fn inline_const_boundary_stops_before_the_neighboring_item() {
        fn end(source: &str) -> Option<usize> {
            let (_, structure) = super::mask(source);
            let (attrs_end, test_only) = super::leading_test_attributes(&structure, 0)?;
            test_only.then(|| super::test_item_end(&structure, attrs_end)).flatten()
        }

        let semicolon = "#[cfg(test)] const { true };\nfn neighbor() {}\n";
        let boundary = end(semicolon).expect("inline const statement");
        assert_eq!(semicolon.as_bytes()[boundary - 1], b';');
        assert!(semicolon[boundary..].trim_start().starts_with("fn neighbor"));

        let expression = "#[cfg(test)] const { true }\nfn neighbor() {}\n";
        let boundary = end(expression).expect("inline const expression");
        assert_eq!(expression.as_bytes()[boundary - 1], b'}');
        assert!(expression[boundary..].trim_start().starts_with("fn neighbor"));
    }

    #[test]
    fn raw_where_field_preserves_sibling_and_following_production_code() {
        let source = r#"struct Fixture {
    #[cfg(test)]
    r#where: u8,
    pwsh: u8,
}
fn production() { Command::new("powershell"); }
"#;
        assert_eq!(scan(source), [(4, "pwsh"), (6, "powershell")]);
    }

    #[test]
    fn test_item_boundary_requires_a_whole_item_and_preserves_its_neighbor() {
        fn end(source: &str) -> Option<usize> {
            let (_, structure) = super::mask(source);
            let (attrs_end, test_only) = super::leading_test_attributes(&structure, 0)?;
            test_only.then(|| super::test_item_end(&structure, attrs_end)).flatten()
        }

        // cfg(test) can guard a field or enum variant. Neither is a whole Rust item, so the
        // scanner leaves it and the surrounding production declaration visible.
        assert_eq!(end("#[cfg(test)] field: u32,\n"), None);
        assert_eq!(end("#[cfg(test)] Variant { value: u32 },\n"), None);

        let comparison = "#[cfg(test)]\nconst VALUE: bool = 1 < 2;\nfn neighbor() {}\n";
        let boundary = end(comparison).expect("complete test const");
        assert_eq!(boundary + 1, comparison.find("fn neighbor").unwrap());

        let generic = "#[cfg(test)]\nfn fixture<T: Trait<Assoc = Wrap<Inner>>>() where T: Other<Assoc = Wrap<Inner>> { }\nfn neighbor() {}\n";
        let boundary = end(generic).expect("complete generic test function");
        assert_eq!(boundary + 1, generic.find("fn neighbor").unwrap());

        let const_generic = "#[cfg(test)]\nfn fixture<T, const N: usize>() where T: Trait<{ N < 2 }> { }\nfn neighbor() {}\n";
        let boundary = end(const_generic).expect("complete const-generic test function");
        assert_eq!(boundary + 1, const_generic.find("fn neighbor").unwrap());

        let const_fn = "#[cfg(test)]\nconst\nfn fixture() { }\nfn neighbor() {}\n";
        let boundary = end(const_fn).expect("complete whitespace-separated const fn");
        assert_eq!(boundary + 1, const_fn.find("fn neighbor").unwrap());
    }

    #[test]
    fn test_only_file_guards_exclude_attributed_support_modules() {
        assert!(scan("#![cfg(test)]\nfn fixture() { Command::new(\"powershell\"); }\n").is_empty());
        assert!(scan(include_str!("../../crates/ui-egui/src/tools/move_lock_test_util.rs")).is_empty());
        assert!(scan(include_str!("../../crates/ui-egui/src/paint_test_support.rs")).is_empty());
        assert_eq!(scan("#![cfg(not(test))]\nfn production() { Command::new(\"powershell\"); }\n"), [(2, "powershell")]);
        assert_eq!(scan("#![cfg(any(test, unix))]\nfn mixed() { Command::new(\"pwsh\"); }\n"), [(2, "pwsh")]);
    }

    #[test]
    fn a_live_exception_does_not_hide_a_stale_exception_for_the_same_file() {
        let root = tempfile::tempdir().unwrap();
        let file = "apps/synthetic.rs";
        std::fs::create_dir(root.path().join("apps")).unwrap();
        std::fs::create_dir(root.path().join("crates")).unwrap();
        let allowlist = [Allowed { file, what: "osascript", reason: "synthetic fixture" }, Allowed { file, what: "powershell", reason: "synthetic fixture" }];

        std::fs::write(root.path().join(file), r#"const HOST: &str = "osascript";"#).unwrap();
        let findings = violations(root.path(), &allowlist).unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].contains("entry for `powershell` matches nothing"), "{findings:?}");

        std::fs::write(root.path().join(file), r#"const HOSTS: [&str; 2] = ["osascript", "powershell"];"#).unwrap();
        assert!(violations(root.path(), &allowlist).unwrap().is_empty());
    }

    #[test]
    fn an_unreadable_tree_is_an_error_not_a_clean_scan() {
        assert!(violations(Path::new("no/such/workspace"), &[]).is_err());
    }
}
