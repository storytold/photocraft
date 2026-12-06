//! Keep platform API calls out of runtime script hosts.

use std::path::Path;

use crate::panel_commands::{is_test_file, production_text, rust_files};

const HOSTS: &[&str] = &["powershell", "pwsh", "cscript", "wscript", "mshta", "osascript"];
const MARKERS: &[&str] = &["add-type", "dllimport", "-encodedcommand"];

struct Allowed {
    path: &'static str,
    literal: &'static str,
    reason: &'static str,
}

const ALLOWLIST: &[Allowed] = &[Allowed {
    path: "apps/photocraft/src/monitor_profile.rs",
    literal: "/usr/bin/osascript",
    reason: "macOS display-profile reader pending a native AppKit replacement (#12980)",
}];

fn production_path(path: &str) -> bool {
    !is_test_file(path) && !path.split('/').any(|part| matches!(part, "examples" | "benches"))
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Return whole names, so e.g. a reference to a file called mshta_notes.txt cannot trip the lint.
fn forbidden(text: &str) -> Vec<(usize, &'static str)> {
    let lowercase = text.to_ascii_lowercase();
    let mut matches = Vec::new();
    let bytes = lowercase.as_bytes();
    for &name in HOSTS.iter().chain(MARKERS) {
        for (offset, _) in lowercase.match_indices(name) {
            let previous_is_word = offset.checked_sub(1).is_some_and(|i| word_byte(bytes[i]));
            let next_is_word = bytes.get(offset + name.len()).copied().is_some_and(word_byte);
            if !previous_is_word && !next_is_word {
                matches.push((offset, name));
            }
        }
    }
    matches
}

fn scan(path: &str, source: &str, allowed_uses: &mut [usize]) -> Vec<String> {
    if !production_path(path) {
        return Vec::new();
    }
    let mut failures = Vec::new();
    for (line, text) in production_text(source) {
        for (offset, name) in forbidden(&text) {
            if let Some((i, _)) = ALLOWLIST.iter().enumerate().find(|(_, entry)| path == entry.path && text == entry.literal) {
                allowed_uses[i] += 1;
                continue;
            }
            let line = line + text[..offset].bytes().filter(|&b| b == b'\n').count();
            failures.push(format!("{path}:{line}: {name} is prohibited in production Rust"));
        }
    }
    failures
}

fn check_allowlist(uses: &[usize]) -> Vec<String> {
    ALLOWLIST
        .iter()
        .zip(uses)
        .filter(|(_, count)| **count != 1)
        .map(|(entry, count)| format!("{}: expected one allowlisted use of {}, found {count} ({})", entry.path, entry.literal, entry.reason))
        .collect()
}

pub(crate) fn run(root: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    for dir in ["apps", "crates"] {
        rust_files(&root.join(dir), &mut files)?;
    }
    files.sort();
    let mut violations = Vec::new();
    let mut allowed_uses = [0; ALLOWLIST.len()];
    for file in files {
        let path = file.strip_prefix(root).map_err(|err| err.to_string())?.to_string_lossy().replace('\\', "/");
        if !production_path(&path) {
            continue;
        }
        let source = std::fs::read_to_string(&file).map_err(|err| format!("{path}: {err}"))?;
        violations.extend(scan(&path, &source, &mut allowed_uses));
    }
    violations.extend(check_allowlist(&allowed_uses));
    if !violations.is_empty() {
        return Err(violations.join("\n"));
    }
    println!("Script host check passed ({} existing exception)", ALLOWLIST.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_program_names_and_runtime_markers_in_rust_text() {
        let source = r##"
fn launch() {
    Command::new(r"C:\Windows\PoWeRsHeLl.EXE").args(["-EncodedCommand", "cscript", "wscript"]).spawn();
    let script = r#"
        Add-Type @'
        [DllImport("user32.dll")]
        '@"#;
    let hosts = (b"pwsh", c"mshta", "osascript");
}
"##;
        let errors = scan("apps/app/src/main.rs", source, &mut [0]);
        assert_eq!(errors.len(), 9, "{errors:?}");
        assert!(errors.iter().any(|error| error.contains(":3: powershell")));
        assert!(errors.iter().any(|error| error.contains(":6: dllimport")));
    }

    #[test]
    fn skips_comments_and_test_only_code_but_checks_other_cfgs() {
        let source = r#"
// powershell
/* Add-Type /* nested: wscript */ cscript */
#[doc = "This deliberately mentions osascript."]
fn production() { let name = "mshta_notes.txt"; }
#[cfg(test)]
mod test_only { fn target() { launch("mshta"); } }
#[cfg(all(test, not(windows)))]
fn test_helper() { launch("pwsh"); }
#[cfg(test)]
const TEST_ONLY: &str = if cfg!(unix) { "wscript" } else { "pwsh" };
#[test]
fn test_case() { launch("wscript"); }
#[cfg(any(test, unix))]
fn still_production() { launch("cscript"); }
#[cfg(not(test))]
fn also_production() { launch("powershell"); }
"#;
        let errors = scan("crates/tool/src/lib.rs", source, &mut [0]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().any(|error| error.contains("cscript")));
        assert!(errors.iter().any(|error| error.contains("powershell")));
        assert!(scan("crates/tool/src/helpers.rs", "#![cfg(test)]\nconst TEXT: &str = \"mshta\";", &mut [0]).is_empty());
        for path in ["apps/app/tests/integration.rs", "crates/tool/src/io_tests.rs", "crates/tool/examples/show.rs", "crates/tool/benches/time.rs"] {
            assert!(scan(path, source, &mut [0]).is_empty(), "{path}");
        }
    }

    #[test]
    fn skips_test_signatures_with_const_generics_and_trailing_cfg_commas() {
        let source = r#"
#[cfg(test,)]
fn helper() -> Value<fn() -> Value<{ 1 }>> { launch("pwsh"); }
fn production() { launch("wscript"); }
"#;
        let errors = scan("crates/tool/src/lib.rs", source, &mut [0]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains(":4: wscript"));
        assert!(scan("crates/tool/src/helpers.rs", "#![cfg(test,)]\nconst TEXT: &str = \"mshta\";", &mut [0]).is_empty());
    }

    #[test]
    fn applies_inner_test_cfg_and_ignores_inner_docs_without_skipping_production() {
        let source = r#"
mod fixture {
    #![doc = "test fixture"]
    #![cfg(test)]
    fn helper() { launch("pwsh"); }
}
mod production {
    #![doc = "Mention osascript."]
    fn launch_native() { launch("cscript"); }
}
"#;
        let errors = scan("crates/tool/src/lib.rs", source, &mut [0]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains(":9: cscript"));
    }

    #[test]
    fn preserves_production_variants_and_attributes_near_test_only_code() {
        let source = r#"
#![doc = "Mentions powershell."]
#![cfg_attr(feature = "pwsh", allow(dead_code))]

fn compare() {
    #[cfg(test)]
    let _ = "mshta" < "z";
}

#[repr(usize)]
enum Mode {
    #[cfg(test)]
    Fixture,
    Production = { let _ = "cscript"; 1 },
}

#[cfg(test)]
fn generic_helper<T>()
where
    T: Default,
{
    launch("wscript");
}
"#;
        let errors = scan("crates/tool/src/lib.rs", source, &mut [0]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains(":3: pwsh"));
        assert!(errors[1].contains(":14: cscript"));
    }

    #[test]
    fn permits_only_the_one_known_launch_and_detects_stale_or_duplicate_entries() {
        let path = ALLOWLIST[0].path;
        let source = "fn detect() { launch(\"/usr/bin/osascript\"); }\nfn extra() { launch(\"osascript\"); }";
        let mut used = [0];
        assert_eq!(scan(path, source, &mut used).len(), 1);
        assert!(check_allowlist(&used).is_empty());
        assert!(!check_allowlist(&[0]).is_empty());
        assert_eq!(scan("apps/other/src/main.rs", source, &mut used).len(), 2);
        scan(path, source, &mut used);
        assert!(!check_allowlist(&used).is_empty());
    }
}
