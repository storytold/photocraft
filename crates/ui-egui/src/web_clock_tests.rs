//! The web build has no `std` clock: `std::time::Instant::now` and `std::time::SystemTime::now` panic there with
//! "time not implemented on this platform" (#334, #16583). Code that runs in the browser reads `web_time` instead.

use std::path::Path;

/// Whether an attribute keeps the item under it out of the web build: test code, native-only code, or named platforms.
/// A platform under `not(...)` keeps it in: the web build's `target_os` is `unknown`, so `not(target_os = "macos")`
/// code runs there.
fn keeps_out_of_web(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("#[cfg(")
        && (line.contains("not(target_arch = \"wasm32\")")
            || (line.contains("target_os =") && !line.contains("not("))
            || (line.contains("test") && !line.contains("not(test)")))
}

/// The `use` declarations of `code` that import from `std::time`, each on one line with its spaces removed: a group
/// may span lines (`use std::time::{\n    Duration,\n    Instant,\n};`) or nest (`use std::{fs, time::Instant};`).
fn std_time_imports(code: &str) -> Vec<String> {
    code.match_indices("use std::")
        .filter_map(|(at, _)| code[at..].find(';').map(|end| code[at..at + end].split_whitespace().collect::<String>()))
        .filter(|declaration| declaration.contains("time::"))
        .collect()
}

/// The lines that read a `std` clock in code the web build can run, as `line: text`.
fn std_clock_reads(text: &str) -> Vec<String> {
    let mut kept = Vec::new();
    // While an item behind `keeps_out_of_web` is open: the brace depth it started at, and whether its body has opened.
    let mut skipping: Option<(i32, bool)> = None;
    let mut pending = false;
    let mut depth = 0i32;
    for (n, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if skipping.is_none() && keeps_out_of_web(code) {
            pending = true;
            continue;
        }
        if pending && !code.trim_start().starts_with("#[") && !code.trim().is_empty() {
            skipping = Some((depth, false));
            pending = false;
        }
        let opens = code.matches('{').count() as i32;
        let closes = code.matches('}').count() as i32;
        if let Some((at, opened)) = skipping.as_mut() {
            depth += opens - closes;
            *opened |= opens > 0;
            if (*opened && depth <= *at) || (!*opened && code.trim_end().ends_with(';')) {
                skipping = None;
            }
            continue;
        }
        depth += opens - closes;
        kept.push((n + 1, code));
    }
    let code = kept.iter().map(|(_, c)| *c).collect::<Vec<_>>().join("\n");
    let declarations = std_time_imports(&code);
    let imports = |name: &str| declarations.iter().any(|declaration| declaration.contains(name));
    let (instant, system) = (imports("Instant"), imports("SystemTime"));
    kept.iter()
        .filter(|(_, c)| {
            c.contains("std::time::Instant::now")
                || c.contains("std::time::SystemTime::now")
                || (instant && c.contains("Instant::now"))
                || (system && c.contains("SystemTime::now"))
        })
        .map(|(n, c)| format!("{n}: {}", c.trim()))
        .collect()
}

fn is_test_file(rel: &str) -> bool {
    rel.ends_with("tests.rs") || rel.split('/').any(|part| part == "tests" || part.ends_with("_tests"))
}

fn visit(dir: &Path, root: &Path, found: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            visit(&path, root, found);
            continue;
        }
        let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if rel.ends_with(".rs") && !is_test_file(&rel) {
            found.extend(std_clock_reads(&std::fs::read_to_string(&path).unwrap()).into_iter().map(|hit| format!("{rel}:{hit}")));
        }
    }
}

#[test]
fn code_the_web_build_runs_reads_no_std_clock() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    visit(&root, &root, &mut found);
    assert!(found.is_empty(), "read web_time's Instant or SystemTime here; std's panics on the web:\n{}", found.join("\n"));
}

#[test]
fn the_scan_finds_a_std_clock_and_skips_test_and_native_code() {
    let source = r#"
use std::time::Instant;
fn preview() {
    let started = Instant::now();
}
#[cfg(test)]
mod tests {
    fn wait() { let _ = std::time::Instant::now(); }
}
#[cfg(not(target_arch = "wasm32"))]
fn native() {
    let _ = std::time::SystemTime::now();
}
fn stamp() -> String {
    format!("{:?}", std::time::SystemTime::now())
}
"#;
    assert_eq!(std_clock_reads(source), ["4: let started = Instant::now();", "15: format!(\"{:?}\", std::time::SystemTime::now())"]);
    assert!(std_clock_reads("use web_time::Instant;\nfn f() { let _ = Instant::now(); }").is_empty());
}

/// An import group that spans lines, or nests `time` in a `std` group, still names the clock it brings in.
#[test]
fn the_scan_reads_imports_that_span_lines_or_nest() {
    let spanning = "use std::time::{\n    Duration,\n    Instant,\n};\nfn preview() {\n    let started = Instant::now();\n}\n";
    assert_eq!(std_clock_reads(spanning), ["6: let started = Instant::now();"]);
    let nested = "use std::{fs, time::{Duration, SystemTime}};\nfn stamp() {\n    let _ = SystemTime::now();\n}\n";
    assert_eq!(std_clock_reads(nested), ["3: let _ = SystemTime::now();"]);
    let other = "use std::{fs, path::Path};\nuse web_time::Instant;\nfn f() {\n    let _ = Instant::now();\n}\n";
    assert!(std_clock_reads(other).is_empty(), "web_time's Instant is not std's");
}

/// Code for named platforms is kept out of the web build; code for every platform but some is not, since the web build
/// is none of them.
#[test]
fn the_scan_skips_named_platforms_but_not_excluded_ones() {
    let source = r#"
#[cfg(target_os = "macos")]
fn mac() {
    let _ = std::time::Instant::now();
}
#[cfg(not(target_os = "macos"))]
fn elsewhere() {
    let _ = std::time::Instant::now();
}
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn neither() {
    let _ = std::time::SystemTime::now();
}
"#;
    assert_eq!(std_clock_reads(source), ["8: let _ = std::time::Instant::now();", "12: let _ = std::time::SystemTime::now();"]);
}

#[test]
fn a_remembered_gpu_failure_is_stamped_with_the_current_time() {
    let stamp = crate::gpu_memo::timestamp_now();
    let when = chrono::DateTime::parse_from_rfc3339(&stamp).unwrap_or_else(|e| panic!("{stamp}: {e}"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    assert!((now - when.timestamp()).abs() <= 60, "{stamp} is not the current time");
}
