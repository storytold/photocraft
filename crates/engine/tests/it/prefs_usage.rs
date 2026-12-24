//! Every preference does something, or the Preferences dialog hides it (issue #204).
//!
//! Walks every key of `Preferences::default()` serialised to JSON (`section.key`) and checks
//! the workspace sources: each one is either read outside `prefs.rs` or listed in
//! `prefs::HIDDEN_UNTIL_IMPLEMENTED`, never both. A setting that appears in the dialog but that
//! nothing reads is a control that silently does nothing.
//!
//! "Read" is a source scan (no type information), so it is deliberately simple:
//! - a member access `.<snake_key>` in a non-test source file that also names the section
//!   (`<snake_section>`), e.g. `p.file_handling.recent_files` or `let fh = &p.file_handling;
//!   … fh.autosave`;
//! - or the JSON path as a string literal (`"fileHandling.autosave"`), for code that reads
//!   preferences by path;
//! - or `self.<snake_key>` in an inherent `impl` of the section's struct in `prefs.rs` (helpers
//!   such as `TransparencyAndGamut::colors`).
//!
//! The `impl Session` blocks of `prefs.rs` (e.g. `apply_prefs`) are engine code, not the model,
//! so they are scanned like any other source, as the scorecard's prefs audit does.

use photocraft_engine::prefs::{HIDDEN_UNTIL_IMPLEMENTED, Preferences};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

fn snake(camel: &str) -> String {
    let mut out = String::new();
    for c in camel.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `needle` occurs in `text` as a whole identifier (after `prefix`, e.g. "." or "self.").
fn has_ident(text: &str, prefix: &str, ident: &str) -> bool {
    let needle = format!("{prefix}{ident}");
    text.match_indices(&needle).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + needle.len()..].chars().next();
        (!prefix.is_empty() || before.is_none_or(|c| !is_ident(c))) && after.is_none_or(|c| !is_ident(c))
    })
}

/// Production source of a file: the file without its inline unit-test modules
/// (`#[cfg(test)] mod tests { … }` at the top level, closed by `}` at column 0). A declaration
/// (`#[cfg(test)] mod tests;`) can come before the rest of the code, so it doesn't end the scan.
fn production(text: &str) -> String {
    // Windows checkouts may use CRLF; test-only reads must stay excluded.
    let marker = "#[cfg(test)]";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.match_indices(marker).map(|(i, _)| i).find(|&i| i == 0 || rest[..i].ends_with('\n')) {
        let after = &rest[at + marker.len()..];
        let item = after.trim_start();
        let item = item.strip_prefix("pub ").unwrap_or(item);
        let body = item.strip_prefix("mod ").and_then(|m| {
            let name_end = m.find(|c: char| !c.is_alphanumeric() && c != '_')?;
            m[name_end..].trim_start().strip_prefix('{')
        });
        let Some(body) = body else {
            out.push_str(&rest[..at + marker.len()]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..at]);
        let Some(end) = body.match_indices("\n}").map(|(i, _)| i + 2).find(|&e| matches!(body[e..].chars().next(), None | Some('\r' | '\n'))) else {
            return out;
        };
        let tail = &body[end..];
        rest = tail.strip_prefix("\r\n").or_else(|| tail.strip_prefix('\n')).unwrap_or(tail);
    }
    out.push_str(rest);
    out
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if p.is_dir() {
            if !matches!(name.as_str(), "tests" | "examples" | "benches" | "target") {
                rust_sources(&p, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            out.push(p);
        }
    }
}

fn sources_with_module_families(files: &[(PathBuf, String)]) -> Vec<Cow<'_, str>> {
    let mut families: HashMap<_, Vec<&str>> = files.iter().map(|(path, _)| (path.with_extension(""), Vec::new())).collect();
    for (path, text) in files {
        // A module includes all descendant files in discovery order, including nested modules.
        for ancestor in path.ancestors() {
            if let Some(children) = families.get_mut(ancestor) {
                children.push(text);
            }
        }
    }

    let mut sources: Vec<_> = files.iter().map(|(_, text)| Cow::Borrowed(text.as_str())).collect();
    for (path, text) in files {
        let children = &families[&path.with_extension("")];
        if !children.is_empty() {
            sources.push(Cow::Owned([text.as_str()].into_iter().chain(children.iter().copied()).collect::<Vec<_>>().join("\n")));
        }
    }
    sources
}

fn quoted_preference_reads<'a>(sources: &[Cow<'_, str>], paths: &'a HashSet<String>) -> HashSet<&'a str> {
    let max_len = paths.iter().map(String::len).max().unwrap_or(0);
    let mut reads = HashSet::new();
    for source in sources {
        // This is a textual search for surrounding quotes, like str::contains, even in comments.
        let mut chunks = source.split('"').skip(1).peekable();
        while let Some(chunk) = chunks.next() {
            if chunk.len() <= max_len
                && chunks.peek().is_some()
                && let Some(path) = paths.get(chunk)
            {
                reads.insert(path.as_str());
            }
        }
    }
    // A path containing a quote can span multiple chunks.
    for path in paths.iter().filter(|path| path.contains('"')) {
        let literal = format!("\"{path}\"");
        if sources.iter().any(|source| source.contains(&literal)) {
            reads.insert(path.as_str());
        }
    }
    reads
}

/// `pub struct Name { … }` field names, and the bodies of `impl Name { … }` blocks, in prefs.rs.
fn struct_fields(src: &str, name: &str) -> Vec<String> {
    let Some(start) = src.find(&format!("pub struct {name} {{")) else { return Vec::new() };
    let body = &src[start..];
    let end = body.find("\n}").unwrap_or(body.len());
    body[..end].lines().filter_map(|l| l.trim().strip_prefix("pub ")?.split_once(':').map(|(f, _)| f.trim().to_string())).collect()
}

fn inherent_impls(src: &str, name: &str) -> String {
    let marker = format!("\nimpl {name} {{");
    src.match_indices(&marker)
        .map(|(i, _)| {
            let body = &src[i + 1..];
            body[..body.find("\n}").unwrap_or(body.len())].to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Agent settings the framework's `AgentSettings` reads itself (the control link binds
/// `control_port`; `read_folder()` supplies the read root; the shared live client picks the
/// closed-app choice from `when_app_closed`), so no PhotoCraft source names the field.
const READ_BY_THE_FRAMEWORK: &[&str] = &["integrations.controlPort", "integrations.readRoot", "integrations.whenAppClosed"];

#[test]
fn every_preference_is_read_or_hidden() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    let root = Path::new(&manifest_dir).join("../..");
    let prefs_rs = std::fs::read_to_string(root.join("crates/engine-core/src/prefs.rs")).unwrap();
    let mut files = Vec::new();
    rust_sources(&root.join("crates"), &mut files);
    rust_sources(&root.join("apps"), &mut files);
    let prefs_dir = root.join("crates/engine-core/src/prefs");
    let files: Vec<(PathBuf, String)> = files
        .into_iter()
        .filter(|p| !p.ends_with("engine-core/src/prefs.rs") && !p.starts_with(&prefs_dir))
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| (p, production(&t))))
        .collect();
    // A module split into child files (`foo.rs` + `foo/*.rs`) counts as one file too, so a section
    // named in the parent and a field read in a child still count as a read.
    let mut sources = sources_with_module_families(&files);
    sources.push(Cow::Owned(inherent_impls(&production(&prefs_rs), "Session")));
    assert!(sources.len() > 100, "found only {} source files under {}", sources.len(), root.display());

    // Section key → struct name, from `pub <field>: <Type>,` in `struct Preferences`.
    let section_types: Vec<(String, String)> = {
        let start = prefs_rs.find("pub struct Preferences {").unwrap();
        let body = &prefs_rs[start..];
        body[..body.find("\n}").unwrap()]
            .lines()
            .filter_map(|l| {
                let (f, ty) = l.trim().strip_prefix("pub ")?.split_once(':')?;
                Some((f.trim().to_string(), ty.trim().trim_end_matches(',').to_string()))
            })
            .collect()
    };

    let json = serde_json::to_value(Preferences::default()).unwrap();
    let mut paths = Vec::new();
    for (section, v) in json.as_object().unwrap() {
        match v.as_object() {
            Some(o) if !o.is_empty() => paths.extend(o.keys().map(|k| (section.clone(), Some(k.clone())))),
            _ => paths.push((section.clone(), None)),
        }
    }

    let quoted_paths = paths.iter().filter_map(|(section, key)| key.as_ref().map(|k| format!("{section}.{k}"))).collect();
    let quoted_reads = quoted_preference_reads(&sources, &quoted_paths);
    let mut sources_by_section = HashMap::new();
    let mut unread = Vec::new();
    let mut stale = Vec::new();
    for (section, key) in &paths {
        let section_rs = if section == "type" { "type_".to_string() } else { snake(section) };
        let (path, read) = match key {
            None => (section.clone(), sources.iter().any(|t| has_ident(t, ".", &section_rs))),
            Some(k) => {
                let field = snake(k);
                let path = format!("{section}.{k}");
                let ty = section_types.iter().find(|(f, _)| *f == section_rs).map(|(_, t)| t.clone()).unwrap_or_default();
                let in_helpers =
                    !ty.is_empty() && struct_fields(&prefs_rs, &ty).contains(&field) && has_ident(&inherent_impls(&prefs_rs, &ty), "self.", &field);
                let read = in_helpers
                    || quoted_reads.contains(path.as_str())
                    || sources_by_section
                        .entry(section)
                        .or_insert_with(|| sources.iter().filter(|source| has_ident(source, "", &section_rs)).collect::<Vec<_>>())
                        .iter()
                        .any(|source| has_ident(source, ".", &field));
                (path, read)
            }
        };
        let read = read || READ_BY_THE_FRAMEWORK.contains(&path.as_str());
        let hidden = HIDDEN_UNTIL_IMPLEMENTED.contains(&path.as_str());
        if !read && !hidden {
            unread.push(path);
        } else if read && hidden {
            stale.push(path);
        }
    }
    for h in HIDDEN_UNTIL_IMPLEMENTED {
        assert!(
            paths.iter().any(|(s, k)| k.as_ref().map(|k| format!("{s}.{k}")).as_deref() == Some(*h)),
            "HIDDEN_UNTIL_IMPLEMENTED lists `{h}`, which is not a preference"
        );
    }
    assert!(
        unread.is_empty(),
        "these preferences are shown in Edit › Preferences but nothing reads them: wire them up or add them to prefs::HIDDEN_UNTIL_IMPLEMENTED: {unread:#?}"
    );
    assert!(stale.is_empty(), "these preferences are read now: remove them from prefs::HIDDEN_UNTIL_IMPLEMENTED so the dialog shows them: {stale:#?}");
}

#[test]
fn quoted_preference_paths_match_the_literal_search() {
    let sources = [
        Cow::Borrowed(r#"bare.path "ordinary.path" "ordinary.path.more" "longer.path.more" \"escaped.path" "with"quote.path""#),
        Cow::Borrowed("\"unterminated.path"),
    ];
    let paths = ["bare.path", "ordinary.path", "ordinary.path.more", "longer.path", "escaped.path", "with\"quote.path", "unterminated.path"]
        .map(str::to_owned)
        .into_iter()
        .collect();
    assert_eq!(quoted_preference_reads(&sources, &paths), HashSet::from(["ordinary.path", "ordinary.path.more", "escaped.path", "with\"quote.path"]));
}

#[test]
fn module_families_include_nested_sources_in_discovery_order() {
    let files = [
        ("src/panel/nested/child.rs", "settings.recent_files"),
        ("src/panel.rs", "let settings = &prefs.file_handling;"),
        ("src/panels/unrelated.rs", "unrelated"),
        ("src/panel/nested.rs", "nested module"),
        ("src/panel/other.rs", "other child"),
    ]
    .map(|(path, text)| (PathBuf::from(path), text.to_owned()));
    let sources = sources_with_module_families(&files);
    assert_eq!(
        sources,
        [
            "settings.recent_files",
            "let settings = &prefs.file_handling;",
            "unrelated",
            "nested module",
            "other child",
            "let settings = &prefs.file_handling;\nsettings.recent_files\nnested module\nother child",
            "nested module\nsettings.recent_files",
        ]
    );
}

#[test]
fn the_scanner_finds_reads() {
    assert!(has_ident("p.file_handling.recent_files.clone()", ".", "recent_files"));
    assert!(!has_ident("p.file_handling.recent_files_x", ".", "recent_files"));
    assert!(has_ident("let fh = &p.file_handling;", "", "file_handling"));
    assert!(!has_ident("my_file_handling", "", "file_handling"));
    assert_eq!(snake("recentFileCount"), "recent_file_count");
    let prefs = "pub struct Performance {\n}\nimpl Session {\n    fn apply(&self) { self.prefs().performance.effect_cache_mb; }\n}\nimpl Performance {\n    fn x(&self) { self.other; }\n}\n";
    let session = inherent_impls(prefs, "Session");
    assert!(has_ident(&session, ".", "effect_cache_mb") && has_ident(&session, "", "performance"));
    assert!(!has_ident(&session, ".", "other"));
    assert_eq!(production("fn a() {}\n#[cfg(test)]\nmod tests {\n p.x.y\n}"), "fn a() {}\n");
}

#[test]
fn production_excludes_test_modules_with_lf_or_crlf() {
    for newline in ["\n", "\r\n"] {
        for visibility in ["", "pub "] {
            let prefix = format!("// Préférences{newline}fn a() {{}}{newline}");
            let source = format!(
                "{prefix}#[cfg(test)]{newline}{visibility}mod tests {{{newline}    #[test]{newline}    fn hidden_setting() {{ let _ = \"type.smartQuotes\"; }}{newline}}}{newline}"
            );
            assert_eq!(production(&source), prefix, "newline={newline:?}, visibility={visibility:?}");
        }
    }
}

#[test]
fn production_keeps_sources_without_a_test_module() {
    for source in ["", "fn a() {}\n", "// Préférences\r\nfn a() {}\r\n"] {
        assert_eq!(production(source), source);
    }
}
