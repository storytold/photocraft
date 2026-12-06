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
//! (`tests/`, `examples/`, `benches/`, `tests.rs`, `*_tests.rs` and inline `#[cfg(test)] mod … { }`
//! blocks) and refuses, outside comments, the name of a script host as a word and the markers of
//! code compiled at run time. A use that must stay for now is listed in [`ALLOWLIST`] with the
//! reason.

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

/// What `line` names: the hosts and markers it contains.
fn found_in(line: &str) -> Vec<&'static str> {
    let lower = line.to_ascii_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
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

/// The `(line number, host or marker)` pairs of `source` outside comments and inline test modules.
fn scan(source: &str) -> Vec<(usize, &'static str)> {
    let lines: Vec<&str> = source.lines().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if line == "#[cfg(test)]" {
            let next = lines[i + 1..].iter().position(|l| !l.trim().is_empty()).map(|k| i + 1 + k);
            if let Some(start) = next.filter(|&k| lines[k].contains("mod ") && lines[k].trim_end().ends_with('{')) {
                // Skip the module's block; braces in its strings could end it early, which only
                // scans more lines.
                let mut depth = 0i64;
                let mut k = start;
                while k < lines.len() {
                    depth += lines[k].matches('{').count() as i64 - lines[k].matches('}').count() as i64;
                    k += 1;
                    if depth <= 0 {
                        break;
                    }
                }
                i = k;
                continue;
            }
        }
        if !line.starts_with("//") {
            found.extend(found_in(line).into_iter().map(|what| (i + 1, what)));
        }
        i += 1;
    }
    found
}

fn skipped(path: &Path) -> bool {
    let test_dir = path.components().any(|c| matches!(c.as_os_str().to_str(), Some("tests" | "examples" | "benches" | "target")));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    test_dir || stem == "tests" || stem.ends_with("_tests")
}

fn collect(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
}

/// Every use under `root` that is not allow-listed, plus allow-list entries that no longer match.
pub fn violations(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for top in ["apps", "crates"] {
        collect(&root.join(top), &mut files);
    }
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for file in files {
        let rel = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        if skipped(Path::new(&rel)) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&file) else { continue };
        for (line, what) in scan(&source) {
            if let Some(a) = ALLOWLIST.iter().find(|a| a.file == rel && a.what == what) {
                seen.push(a.file);
                continue;
            }
            out.push(if HOSTS.contains(&what) {
                format!("{rel}:{line}: starts the script host `{what}`")
            } else {
                format!("{rel}:{line}: `{what}`: code compiled or decoded by a script host at run time")
            });
        }
    }
    for a in ALLOWLIST {
        if !seen.contains(&a.file) {
            out.push(format!("{}: allow-list entry for `{}` matches nothing; delete it from xtask/src/script_hosts.rs", a.file, a.what));
        }
    }
    out
}

pub fn run(root: &Path) -> Result<(), String> {
    let found = violations(root);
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
    use super::{scan, skipped};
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
    fn a_test_module_does_not_hide_the_code_after_it() {
        let source = "#[cfg(test)]\nmod tests {\n}\nfn later() { Command::new(\"powershell\"); }\n";
        assert_eq!(scan(source), [(4, "powershell")]);
    }
}
