//! `cargo xtask scorecard [--check]`: generate `docs/scorecard.md` (#221).
//!
//! Sources, all committed, so the output is deterministic and CI can check it:
//! - `perf/budgets.toml` + `perf/baseline.json`: the performance table (the baseline's full-run
//!   numbers against the budgets). A fresh `cargo xtask perf` result in `target/` is not used:
//!   publish it with `cargo xtask perf --update-baseline`.
//! - `crates/io/tests/it/corpus.rs`: the corpus floors (`Source { .. }` constants).
//! - `xtask/*-corpus.sha256`: file counts for the pinned corpora.
//! - `scorecard/*.toml`: per-area checklists (id, target, status, issue, note).
//! - the prefs audit: `Preferences` leaves (nested settings structs walked to their fields) that
//!   no code outside the prefs model reads.
//! - counted from the tree: never-crash attribute coverage, `docs/parity-checklist.md`'s live count.
//!
//! `--check` fails when `docs/scorecard.md` differs from what would be generated; the CI step only warns.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::perf;

pub const OUT: &str = "docs/scorecard.md";
const CORPUS_RS: &str = "crates/io/tests/it/corpus.rs";
const PREFS_RS: &str = "crates/engine-core/src/prefs.rs";

// ---- checklists ------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ItemStatus {
    Done,
    Partial,
    Missing,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub target: String,
    pub status: ItemStatus,
    pub issue: Option<u32>,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checklist {
    pub area: String,
    pub title: String,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub item: Vec<Item>,
}

impl Checklist {
    pub fn counts(&self) -> (usize, usize, usize) {
        let n = |s| self.item.iter().filter(|i| i.status == s).count();
        (n(ItemStatus::Done), n(ItemStatus::Partial), n(ItemStatus::Missing))
    }
}

pub fn parse_checklist(name: &str, text: &str) -> Result<Checklist, String> {
    let c: Checklist = toml::from_str(text).map_err(|e| format!("{name}: {e}"))?;
    for i in &c.item {
        if i.id.trim().is_empty() || i.target.trim().is_empty() {
            return Err(format!("{name}: every item needs an id and a target"));
        }
        if i.target.contains('|') || i.note.as_deref().is_some_and(|n| n.contains('|')) {
            return Err(format!("{name}: {}: `|` breaks the Markdown table", i.id));
        }
    }
    Ok(c)
}

fn load_checklists(root: &Path) -> Result<Vec<Checklist>, String> {
    let dir = root.join("scorecard");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("read {}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    let mut ids = BTreeSet::new();
    for f in files {
        let name = format!("scorecard/{}", f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let text = std::fs::read_to_string(&f).map_err(|e| format!("read {name}: {e}"))?;
        let c = parse_checklist(&name, &text)?;
        for i in &c.item {
            if !ids.insert(i.id.clone()) {
                return Err(format!("{name}: duplicate item id {}", i.id));
            }
        }
        out.push(c);
    }
    out.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.area.cmp(&b.area)));
    Ok(out)
}

// ---- corpus floors ---------------------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub struct Corpus {
    pub label: String,
    /// Directory under `corpus/`, as the corpus tests and `corpus_pins` name it.
    pub dir: String,
    pub files: Option<u32>,
    pub pass_floor: Option<u32>,
    pub roundtrip_floor: Option<u32>,
    pub doc: String,
}

/// Every `const X: Source = Source { .. };` in `corpus.rs`, with its doc comment. Fields are
/// read by name, so new fields or new sources (more corpora) need no change here.
pub fn parse_corpus(src: &str) -> Vec<Corpus> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        if !(t.starts_with("const ") && t.contains(": Source")) {
            continue;
        }
        // The literal may continue on the next lines.
        let mut lit = String::new();
        for l in lines.iter().skip(i) {
            lit.push_str(l.trim());
            lit.push(' ');
            if l.contains("};") {
                break;
            }
        }
        let Some(body) = lit.split_once("Source {").map(|(_, b)| b.split('}').next().unwrap_or("")) else { continue };
        let mut c = Corpus::default();
        for field in body.split(',') {
            let Some((k, v)) = field.split_once(':') else { continue };
            let v = v.trim().trim_matches('"').to_string();
            match k.trim() {
                "label" => c.label = v,
                "dir" | "default_dir" => c.dir = v,
                "pass_floor" => c.pass_floor = v.parse().ok(),
                "roundtrip_floor" => c.roundtrip_floor = v.parse().ok(),
                _ => {}
            }
        }
        let mut doc: Vec<&str> =
            lines.iter().take(i).rev().take_while(|l| l.trim_start().starts_with("///")).map(|l| l.trim_start().trim_start_matches('/').trim()).collect();
        doc.reverse();
        c.doc = doc.join(" ");
        c.files = c
            .doc
            .split_whitespace()
            .collect::<Vec<_>>()
            .windows(2)
            .find(|w| w.get(1).is_some_and(|x| x.starts_with("files")))
            .and_then(|w| w.first()?.trim_start_matches('(').parse().ok());
        out.push(c);
    }
    out
}

// ---- prefs audit -----------------------------------------------------------------------------

/// A preference leaf: a `Preferences` field (`parent` is `None`), a field of a settings struct
/// held by `parent` (`section.field`), or deeper (`section.disks.path`). Settings structs are
/// walked down to their leaves, `Vec<..>` and `Option<..>` included, so every leaf counts as one
/// setting; a type the audit can't see (one from craft-libs, an enum, a JSON value) is a leaf.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PrefField {
    pub parent: Option<Box<PrefField>>,
    pub field: String,
    /// Methods of the parent's type that read this field through `self.field`: calling
    /// `parent.method()` reads it too.
    pub helpers: BTreeSet<String>,
}

impl PrefField {
    pub fn path(&self) -> String {
        match &self.parent {
            Some(p) => format!("{}.{}", p.path(), self.field),
            None => self.field.clone(),
        }
    }
}

/// `pub struct` name → its `pub` fields `(name, type)`, for structs written at column 0.
fn structs(src: &str) -> BTreeMap<String, Vec<(String, String)>> {
    let mut out = BTreeMap::new();
    let mut cur: Option<(String, Vec<(String, String)>)> = None;
    for line in src.lines() {
        if let Some(rest) = line.strip_prefix("pub struct ")
            && let Some(name) = rest.strip_suffix(" {")
        {
            cur = Some((name.trim().to_string(), Vec::new()));
            continue;
        }
        if line == "}" {
            if let Some((n, f)) = cur.take() {
                out.insert(n, f);
            }
            continue;
        }
        if let Some((_, fields)) = cur.as_mut()
            && let Some(rest) = line.trim_start().strip_prefix("pub ")
            && let Some((name, ty)) = rest.split_once(':')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            fields.push((name.to_string(), ty.trim().trim_end_matches(',').trim().to_string()));
        }
    }
    out
}

/// Top-level blocks (`header {` at column 0 up to the next `}` at column 0): `(header, body)`.
fn blocks<'a>(src: &'a str, starts: &str) -> Vec<(&'a str, String)> {
    let mut out = Vec::new();
    let mut cur: Option<(&str, String)> = None;
    for line in src.lines() {
        if cur.is_none() && line.starts_with(starts) && line.ends_with('{') {
            cur = Some((line.trim_end_matches('{').trim(), String::new()));
            continue;
        }
        if line == "}" {
            if let Some(b) = cur.take() {
                out.push(b);
            }
            continue;
        }
        if let Some((_, body)) = cur.as_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

/// Methods of `impl <ty>` blocks → the `self.` fields each one reads.
fn helper_methods(src: &str, ty: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (_, body) in blocks(src, "impl ").into_iter().filter(|(h, _)| *h == format!("impl {ty}")) {
        let mut name: Option<String> = None;
        for line in body.lines() {
            let t = line.trim_start();
            if let Some(rest) = t.strip_prefix("pub fn ").or_else(|| t.strip_prefix("fn ")) {
                name = Some(rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect());
            }
            if let Some(n) = &name {
                let a = accesses(line);
                out.entry(n.clone()).or_default().extend(a.pairs.iter().filter_map(|p| p.strip_prefix("self.")).map(str::to_string));
            }
        }
    }
    out
}

/// How deep the walk follows settings structs inside `Preferences` (today: 3 levels, e.g.
/// `raw_defaults.workflow_presets.name`); a deeper or cyclic type stays one leaf.
const MAX_PREF_DEPTH: usize = 6;

/// Settings struct types the walk can resolve: the prefs model (`prefs.rs` and `prefs/*.rs`),
/// and, for a type written `photocraft_<crate>::Name`, that workspace crate's sources.
struct PrefTypes<'a> {
    model: TypeSource<'a>,
    external: BTreeMap<&'a str, TypeSource<'a>>,
}

/// A struct's `pub` fields `(name, type)`.
type Fields = Vec<(String, String)>;
/// A source and its structs (see [`structs`]).
type TypeSource<'a> = (&'a str, BTreeMap<String, Fields>);
/// Where a struct is declared: `None` for the prefs model, else the `photocraft_<crate>` it comes from.
type Origin<'a> = Option<&'a str>;
/// A resolved settings struct: where it is declared, its source, its name and its fields.
type Resolved<'a> = (Origin<'a>, &'a str, String, Fields);

impl<'a> PrefTypes<'a> {
    fn new(model: &'a str, external: &'a BTreeMap<String, String>) -> Self {
        Self { model: (model, structs(model)), external: external.iter().map(|(k, v)| (k.as_str(), (v.as_str(), structs(v)))).collect() }
    }

    /// `ty` (as written in a field of a struct declared in `from`, wrappers like `Vec<..>`
    /// removed) → where it is declared, its source, struct name and fields, when it is a struct
    /// with `pub` fields. A `photocraft_<crate>::` path names that crate's type of the path's last
    /// segment. A bare name, or a path through `crate`, `self`, `super` or a module the declaring
    /// source declares ([`local_module`]), names the declaring source's type of that last segment
    /// (the sources of a crate are joined, so its module tree is flat here). Any other path
    /// (`std::time::Duration`) is from outside the workspace and resolves to nothing: one setting.
    fn resolve(&self, ty: &str, from: Origin<'a>) -> Option<Resolved<'a>> {
        let ty = elem_type(ty);
        let name = ty.rsplit("::").next()?.trim();
        let (origin, (src, types)) = match (ty.split_once("::"), from) {
            (Some((krate, _)), _) if krate.starts_with("photocraft_") => {
                let (k, v) = self.external.get_key_value(krate)?;
                (Some(*k), v)
            }
            (_, Some(krate)) => (from, self.external.get(krate)?),
            (_, None) => (None, &self.model),
        };
        // Any other qualifier names a module of the declaring source (`timing::Duration`), or a
        // type from outside the workspace (`std::time::Duration`), which is one setting: never a
        // same-named struct of the declaring source (#26257).
        if let Some((first, _)) = ty.split_once("::")
            && !first.starts_with("photocraft_")
            && !local_module(src, first.trim())
        {
            return None;
        }
        let fields = types.get(name).filter(|f| !f.is_empty())?;
        Some((origin, *src, name.to_string(), fields.clone()))
    }
}

/// Whether `first`, the first segment of a type path written in `src`, is a module of that source:
/// `crate`, `self`, `super`, or a `mod first;` / `mod first {` it declares on a line of its own
/// (with any visibility). A line inside a comment or a string does not start with `mod`, so it
/// never counts. A module brought in under another name (`use timing as t;`) is not followed: a
/// field written `t::Duration` counts as one setting.
fn local_module(src: &str, first: &str) -> bool {
    if matches!(first, "crate" | "self" | "super") {
        return true;
    }
    // A raw identifier (`r#type`) names the same module as its bare spelling.
    let first = first.strip_prefix("r#").unwrap_or(first);
    if first.is_empty() || !first.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return false;
    }
    src.lines().any(|line| {
        let mut l = line.trim_start();
        if let Some(rest) = l.strip_prefix("pub") {
            l = match rest.strip_prefix('(') {
                Some(r) => r.split_once(')').map_or(rest, |(_, after)| after),
                None => rest,
            }
            .trim_start();
        }
        let name = l.strip_prefix("mod ").map(|r| r.trim_start()).map(|r| r.strip_prefix("r#").unwrap_or(r));
        name.and_then(|r| r.strip_prefix(first)).is_some_and(|r| r.trim_start().starts_with([';', '{']))
    })
}

/// `Vec<T>`, `Option<T>`, `Box<T>` (nested too) → `T`.
fn elem_type(ty: &str) -> &str {
    let mut t = ty.trim();
    for _ in 0..MAX_PREF_DEPTH {
        let inner = ["Vec<", "Option<", "Box<"].iter().find_map(|w| t.strip_prefix(w)).and_then(|r| r.strip_suffix('>'));
        match inner {
            Some(i) => t = i.trim(),
            None => break,
        }
    }
    t
}

/// The leaves of `pub struct Preferences` in `prefs.rs`, with the helper methods that read each
/// one. Only structs in `src` are walked; [`pref_fields_with`] also resolves other crates.
#[cfg(test)]
pub fn pref_fields(src: &str) -> Vec<PrefField> {
    pref_fields_with(src, &BTreeMap::new())
}

/// The leaves of `pub struct Preferences` in `model`. `external` maps `photocraft_<crate>` to
/// that crate's sources, for settings types written as `photocraft_doc::GlobalLight`.
pub fn pref_fields_with(model: &str, external: &BTreeMap<String, String>) -> Vec<PrefField> {
    let types = PrefTypes::new(model, external);
    let mut out = Vec::new();
    let Some((_, _, _, top)) = types.resolve("Preferences", None) else { return out };
    for (name, ty) in top {
        let field = PrefField { parent: None, field: name, helpers: BTreeSet::new() };
        walk_pref(&types, field, &ty, None, &mut vec![(None, "Preferences".to_string())], &mut out);
    }
    out
}

/// Push `field` (of type `ty`, written in a struct declared in `from`) as a leaf, or, when `ty`
/// is a settings struct, its leaves. `seen` holds the structs on the path, each with where it is
/// declared, so two sources' structs of one name are no cycle.
fn walk_pref<'a>(types: &PrefTypes<'a>, field: PrefField, ty: &str, from: Origin<'a>, seen: &mut Vec<(Origin<'a>, String)>, out: &mut Vec<PrefField>) {
    let Some((origin, src, name, fields)) =
        types.resolve(ty, from).filter(|(o, _, n, _)| seen.len() < MAX_PREF_DEPTH && !seen.iter().any(|(so, sn)| so == o && sn == n))
    else {
        out.push(field);
        return;
    };
    let helpers = helper_methods(src, &name);
    let parent = Box::new(field);
    seen.push((origin, name));
    for (f, fty) in fields {
        let child = PrefField {
            parent: Some(parent.clone()),
            helpers: helpers.iter().filter(|(_, used)| used.contains(&f)).map(|(m, _)| m.clone()).collect(),
            field: f,
        };
        walk_pref(types, child, &fty, origin, seen, out);
    }
    seen.pop();
}

/// The engine code inside `prefs.rs`: its `impl Session` blocks (e.g. `apply_prefs`, which
/// pushes preferences into live state). Everything else there is the model itself.
pub fn session_code(src: &str) -> String {
    blocks(src, "impl Session").into_iter().map(|(_, b)| b).collect()
}

fn ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Field accesses in one source file: every `.ident` and every `a.b` pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accesses<'a> {
    singles: BTreeSet<&'a str>,
    pairs: BTreeSet<&'a str>,
    mentions_prefs: bool,
}

impl<'a> Accesses<'a> {
    fn merge(&mut self, other: &Self) {
        self.singles.extend(other.singles.iter().copied());
        self.pairs.extend(other.pairs.iter().copied());
        self.mentions_prefs |= other.mentions_prefs;
    }
}

pub fn accesses(src: &str) -> Accesses<'_> {
    let b = src.as_bytes();
    let mut a = Accesses { mentions_prefs: src.contains("prefs"), ..Default::default() };
    for (i, &c) in b.iter().enumerate() {
        if c != b'.' {
            continue;
        }
        let end = b[i + 1..].iter().take_while(|&&x| ident_char(x)).count();
        let Some(name) = src.get(i + 1..i + 1 + end).filter(|n| n.bytes().next().is_some_and(|x| x.is_ascii_alphabetic() || x == b'_')) else { continue };
        a.singles.insert(name);
        let start = b[..i].iter().rev().take_while(|&&x| ident_char(x)).count();
        if start != 0 {
            a.pairs.insert(&src[i - start..i + 1 + end]);
        }
    }
    a
}

/// Whether some file reads `f`: `parent.field` appears, or both `.parent` and `.field` appear
/// in the same file (a parent bound to a variable first, or a `Vec` iterated), or a method of the
/// parent's type that reads `self.field` is called the same way. A leaf below a section
/// (`section.disks.path`) also needs its parent read. Top-level fields: `.field` in a file that
/// mentions `prefs`. Generic names (`enabled`) can be counted as read by accident, never the
/// other way round, so the count is a lower bound.
pub fn is_read(f: &PrefField, files: &[Accesses<'_>]) -> bool {
    let Some(parent) = f.parent.as_deref() else {
        return files.iter().any(|a| a.mentions_prefs && a.singles.contains(f.field.as_str()));
    };
    if parent.parent.is_some() && !is_read(parent, files) {
        return false;
    }
    let section = parent.field.as_str();
    let names: Vec<_> = std::iter::once(&f.field).chain(f.helpers.iter()).map(|name| (name.as_str(), format!("{section}.{name}"))).collect();
    files.iter().any(|a| {
        let section_accessed = a.singles.contains(section);
        names.iter().any(|(name, pair)| a.pairs.contains(pair.as_str()) || (section_accessed && a.singles.contains(*name)))
    })
}

/// `src` without its top-level `#[cfg(test)]` items (a `mod tests { .. }` block, a `mod x;`
/// line or a test helper function), so unit tests don't count as reads.
pub fn strip_tests(src: &str) -> String {
    let mut out = String::new();
    let mut lines = src.lines();
    while let Some(line) = lines.next() {
        if line != "#[cfg(test)]" {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        // Further attributes, then the item: one line (`mod x;`) or a block up to `}` at column 0.
        for item in lines.by_ref() {
            if item.starts_with("#[") {
                continue;
            }
            if !item.trim_end().ends_with(';') {
                for l in lines.by_ref() {
                    if l == "}" {
                        break;
                    }
                }
            }
            break;
        }
    }
    out
}

/// Source files the audit scans: `.rs` under `crates/` and `apps/`, minus the prefs model
/// (`prefs.rs` and its tests), tests, examples, benches and fuzz targets, with `#[cfg(test)]`
/// items removed. `prefs_ui.rs` is scanned: the dialog is schema-driven and never names a field,
/// so its field accesses are the appliers (canvas colours, autosave, history log).
fn audit_sources(root: &Path) -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if !matches!(name.as_str(), "tests" | "examples" | "benches" | "fuzz" | "target") && !name.starts_with('.') {
                    walk(&p, out);
                }
            } else if name.ends_with(".rs") && name != "tests.rs" {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&root.join("crates"), &mut files);
    walk(&root.join("apps"), &mut files);
    files.sort();
    let model = root.join(PREFS_RS);
    let prefs_dir = root.join("crates/engine-core/src/prefs");
    files
        .into_iter()
        .filter(|p| *p != model && !p.starts_with(&prefs_dir))
        .filter_map(|p| {
            let s = std::fs::read_to_string(&p).ok()?;
            Some((p, strip_tests(&s.replace("\r\n", "\n"))))
        })
        .collect()
}

/// Combine accesses from each `foo.rs` and the files under its `foo/` directory, so a section
/// in one file and a field in another count as a read. A newline between files cannot form a
/// field access, so combining scanned sets gives the same result as scanning joined source.
fn split_module_accesses<'a>(files: &[(&Path, Accesses<'a>)]) -> Vec<Accesses<'a>> {
    files
        .iter()
        .filter_map(|(path, parent)| {
            let dir = path.with_extension("");
            // The source paths are sorted by component, so descendants occupy one range.
            let first = files.partition_point(|(path, _)| *path < dir.as_path());
            let mut children = files[first..].iter().take_while(|(path, _)| path.starts_with(&dir));
            let (_, first_child) = children.next()?;
            let mut module = parent.clone();
            module.merge(first_child);
            for (_, child) in children {
                module.merge(child);
            }
            Some(module)
        })
        .collect()
}

/// `.rs` files under `dir` (sorted), skipping test files (`tests.rs`, `*_tests.rs`) and test
/// directories; each with its `#[cfg(test)]` items removed.
fn model_sources(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if p.is_dir() {
            if !matches!(name.as_str(), "tests" | "examples" | "benches" | "fuzz") && !name.starts_with('.') {
                model_sources(&p, out);
            }
        } else if name.ends_with(".rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
            && let Ok(s) = std::fs::read_to_string(&p)
        {
            out.push((p, strip_tests(&s.replace("\r\n", "\n"))));
        }
    }
}

/// The workspace crates the structs of `src` name as `photocraft_<crate>::Type`.
fn crates_named(src: &str) -> BTreeSet<String> {
    structs(src)
        .values()
        .flatten()
        .filter_map(|(_, ty)| elem_type(ty).split_once("::").map(|(k, _)| k.to_string()))
        .filter(|k| k.starts_with("photocraft_") && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
        .collect()
}

/// The sources the prefs walk resolves settings types from: the model (`prefs.rs` plus the
/// files under `prefs/`, joined), and each workspace crate a model field names as
/// `photocraft_<crate>::Type` (its `src/`, joined), then each crate those crates' structs name
/// in turn (#26257), as deep as the walk goes. Types from outside the workspace (craft-libs'
/// `AgentSettings`) are not resolved and count as one setting each.
fn pref_type_sources(root: &Path, prefs_rs: &str) -> (String, BTreeMap<String, String>) {
    let mut files = Vec::new();
    model_sources(&root.join(PREFS_RS).with_extension(""), &mut files);
    let mut model = strip_tests(prefs_rs);
    for (_, s) in &files {
        model.push('\n');
        model.push_str(s);
    }
    let mut external = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut pending = crates_named(&model);
    for _ in 0..MAX_PREF_DEPTH {
        let mut next = BTreeSet::new();
        for krate in pending {
            if !visited.insert(krate.clone()) {
                continue;
            }
            let dir = root.join("crates").join(krate.trim_start_matches("photocraft_").replace('_', "-")).join("src");
            let mut files = Vec::new();
            model_sources(&dir, &mut files);
            if !files.is_empty() {
                let src = files.into_iter().map(|(_, s)| s).collect::<Vec<_>>().join("\n");
                next.extend(crates_named(&src).into_iter().filter(|k| !visited.contains(k)));
                external.insert(krate, src);
            }
        }
        if next.is_empty() {
            break;
        }
        pending = next;
    }
    (model, external)
}

/// Preferences that nothing reads (sorted paths).
pub fn prefs_audit(root: &Path) -> Result<(usize, Vec<String>), String> {
    let src = std::fs::read_to_string(root.join(PREFS_RS)).map_err(|e| format!("read {PREFS_RS}: {e}"))?.replace("\r\n", "\n");
    let (model, external) = pref_type_sources(root, &src);
    let fields = pref_fields_with(&model, &external);
    if fields.is_empty() {
        return Err(format!("{PREFS_RS}: no `pub struct Preferences` fields found (did the struct move?)"));
    }
    let sources = audit_sources(root);
    let scanned: Vec<_> = sources.iter().map(|(p, s)| (p.as_path(), accesses(s))).collect();
    let modules = split_module_accesses(&scanned);
    let session = session_code(&strip_tests(&src));
    let files: Vec<_> = scanned.into_iter().map(|(_, a)| a).chain(modules).chain([accesses(&session)]).collect();
    let unread: Vec<String> = fields.iter().filter(|f| !is_read(f, &files)).map(PrefField::path).collect();
    Ok((fields.len(), unread))
}

// ---- counted from the tree -------------------------------------------------------------------

const NEVER_CRASH: &str = "deny(clippy::unwrap_used";

/// Crate roots (`crates/*/src/lib.rs`; an app's `lib.rs`, else its `main.rs`) and the ones
/// missing the never-crash attribute.
fn never_crash(root: &Path) -> (usize, Vec<String>) {
    let mut roots = Vec::new();
    for (dir, lib_only) in [("crates", true), ("apps", false)] {
        let Ok(rd) = std::fs::read_dir(root.join(dir)) else { continue };
        let mut pkgs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("Cargo.toml").exists()).collect();
        pkgs.sort();
        for p in pkgs {
            let lib = p.join("src/lib.rs");
            let main = p.join("src/main.rs");
            let r = if lib.exists() {
                lib
            } else if !lib_only && main.exists() {
                main
            } else {
                continue;
            };
            roots.push(r);
        }
    }
    let missing = roots
        .iter()
        .filter(|r| !std::fs::read_to_string(r).is_ok_and(|s| s.contains(NEVER_CRASH)))
        .map(|r| r.strip_prefix(root).unwrap_or(r).to_string_lossy().replace('\\', "/"))
        .collect();
    (roots.len(), missing)
}

/// `**626 of 626 menu items live (100.0%).**` from `docs/parity-checklist.md`.
fn parity_line(root: &Path) -> Option<String> {
    let s = std::fs::read_to_string(root.join("docs/parity-checklist.md")).ok()?;
    s.lines().find(|l| l.contains("menu items live")).map(|l| l.trim().trim_matches('*').trim_end_matches('.').to_string())
}

// ---- rendering -------------------------------------------------------------------------------

fn status_word(s: ItemStatus) -> &'static str {
    match s {
        ItemStatus::Done => "done",
        ItemStatus::Partial => "partial",
        ItemStatus::Missing => "missing",
    }
}

pub fn render_checklist(c: &Checklist) -> String {
    let mut s = String::from("| Id | Target | Status | Issue | Note |\n|---|---|---|---|---|\n");
    for i in &c.item {
        s.push_str(&format!("| {} | {} | {} | {} | {} |\n", i.id, i.target, status_word(i.status), perf::issue_link(i.issue), i.note.as_deref().unwrap_or("")));
    }
    s
}

/// Everything `render` needs, gathered from the tree.
pub struct Inputs {
    pub budgets: perf::Budgets,
    pub baseline: Option<Value>,
    pub corpora: Vec<Corpus>,
    pub checklists: Vec<Checklist>,
    pub prefs: (usize, Vec<String>),
    pub never_crash: (usize, Vec<String>),
    pub parity: Option<String>,
    pub panic_hunt: bool,
}

/// A pinned corpus counts the files its sha256 manifest lists (one per non-blank line), not
/// the number its doc comment in `corpus.rs` gives; other corpora keep the doc comment's count.
fn pinned_file_counts(corpora: &mut [Corpus], root: &Path) -> Result<(), String> {
    for corpus in corpora {
        let Some(pinned) = crate::corpus_pins::ALL.iter().find(|p| corpus.dir == p.dest) else { continue };
        let manifest = std::fs::read_to_string(root.join(pinned.manifest)).map_err(|e| format!("read {}: {e}", pinned.manifest))?;
        corpus.files = Some(
            u32::try_from(manifest.lines().filter(|line| !line.trim().is_empty()).count())
                .map_err(|_| format!("{}: corpus file count exceeds u32", pinned.manifest))?,
        );
    }
    Ok(())
}

pub fn gather(root: &Path) -> Result<Inputs, String> {
    let budgets = perf::parse_budgets(&std::fs::read_to_string(root.join(perf::BUDGETS)).map_err(|e| format!("read {}: {e}", perf::BUDGETS))?)?;
    let baseline = match std::fs::read_to_string(root.join(perf::BASELINE)) {
        Ok(t) => Some(serde_json::from_str(&t).map_err(|e| format!("{}: {e}", perf::BASELINE))?),
        Err(_) => None,
    };
    let mut corpora = parse_corpus(&std::fs::read_to_string(root.join(CORPUS_RS)).map_err(|e| format!("read {CORPUS_RS}: {e}"))?);
    pinned_file_counts(&mut corpora, root)?;
    Ok(Inputs {
        budgets,
        baseline,
        corpora,
        checklists: load_checklists(root)?,
        prefs: prefs_audit(root)?,
        never_crash: never_crash(root),
        parity: parity_line(root),
        panic_hunt: root.join("crates/engine/tests/panic_hunt.rs").exists(),
    })
}

fn checklist_row(c: &Checklist, key: &str) -> String {
    let (d, p, m) = c.counts();
    format!("| [{}](#{}) | {d} | {p} | {m} | {key} |\n", c.title, anchor(&c.title))
}

/// GitHub's heading anchor: lower-case, spaces to `-`, punctuation dropped.
pub fn anchor(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter_map(|c| {
            if c == ' ' {
                Some('-')
            } else if c.is_alphanumeric() || c == '-' {
                Some(c)
            } else {
                None
            }
        })
        .collect()
}

pub fn render(inp: &Inputs) -> String {
    let outcomes = perf::outcomes_from_baseline(&inp.budgets, inp.baseline.as_ref());
    let (pass, over, tracked, nm) = perf::counts(&outcomes);
    let not_run = outcomes.iter().filter(|o| o.status == perf::Status::NotRun).count();
    let full = inp.baseline.as_ref().and_then(|b| b.get("modes")?.get("full"));
    let machine = inp.baseline.as_ref().and_then(|b| b.get("machine"));
    let ms = |k: &str| machine.and_then(|m| m.get(k)).and_then(Value::as_str).unwrap_or("unknown").to_string();
    let base_date = full.and_then(|f| f.get("date")).and_then(Value::as_str).map(|d| d.get(..10).unwrap_or(d).to_string());
    let (unread_n, total_prefs) = (inp.prefs.1.len(), inp.prefs.0);
    let (roots, missing_nc) = (&inp.never_crash.0, &inp.never_crash.1);

    let mut s = String::from(
        "# PhotoCraft scorecard\n\nGenerated by `cargo xtask scorecard` from `perf/budgets.toml`, `perf/baseline.json`, \
`crates/io/tests/it/corpus.rs`, `xtask/*-corpus.sha256`, `scorecard/*.toml` and the source tree. Do not edit by hand: change the sources and \
regenerate (CI warns when this file is out of date, so it can lag behind the code). Checklist statuses are verified against the code; numbers \
here supersede estimates elsewhere.\n\n## Summary\n\n| Area | Done | Partial | Missing | Key numbers |\n|---|---:|---:|---:|---|\n",
    );
    let perf_key = match &base_date {
        Some(d) => format!(
            "{} scenarios: {pass} within budget, {over} over budget or failing, {tracked} tracked only, {not_run} not run, {nm} not measurable yet (baseline {d})",
            outcomes.len()
        ),
        None => format!("{} scenarios, not run yet (no baseline); {nm} not measurable yet", outcomes.len()),
    };
    s.push_str(&format!("| [Performance](#performance) | {pass} | {over} | {} | {perf_key} |\n", nm + not_run));
    let corpus_key = inp
        .corpora
        .iter()
        .map(|c| {
            let of = c.files.map_or_else(String::new, |f| format!("/{f}"));
            format!("{}: oracle ≥ {}{of}, round trip ≥ {}{of}", c.label, c.pass_floor.unwrap_or(0), c.roundtrip_floor.unwrap_or(0))
        })
        .collect::<Vec<_>>()
        .join("; ");
    for c in &inp.checklists {
        let key = match c.area.as_str() {
            "file" => corpus_key.clone(),
            "ui" => format!("settings that do nothing: {unread_n} of {total_prefs} (target 0)"),
            "automation" => inp.parity.clone().unwrap_or_default(),
            "reliability" => format!(
                "never-crash lints on {} of {roots} crates; panic_hunt {}",
                roots - missing_nc.len(),
                if inp.panic_hunt { "present" } else { "missing" }
            ),
            _ => String::new(),
        };
        s.push_str(&checklist_row(c, &key));
    }

    // Performance.
    s.push_str("\n## Performance\n\n");
    let class = inp.baseline.as_ref().and_then(|b| b.get("machine_class")).and_then(Value::as_str).unwrap_or("none");
    s.push_str(&format!(
        "Budgets: `perf/budgets.toml` (targets from #209, #210, #211). Numbers: the committed baseline \
(`perf/baseline.json`, full run), updated only by `cargo xtask perf --update-baseline`. The nightly \
`perf-nightly` workflow runs `cargo xtask perf` on a fixed macOS runner and fails on a broken enforced \
budget. Its p50 regression check (over {:.0} %, against the baseline's highest p50 when it was built from \
several runs) runs only on machine class `{class}`, the baseline's. \"Over budget\" rows are targets the \
code doesn't meet yet: they are reported, and only their regressions fail.\n\n",
        inp.budgets.settings.regression_pct
    ));
    match (&base_date, full) {
        (Some(d), Some(f)) => {
            let load = perf::fmt_load(f.get("load_avg_start"));
            let commit = f.get("commit").and_then(Value::as_str).map_or_else(|| "unknown".into(), |c| c.get(..10).unwrap_or(c).to_string());
            let ram = machine.and_then(|m| m.get("ram_bytes")).and_then(Value::as_u64).map_or_else(|| "?".into(), |b| format!("{} GB", b >> 30));
            let runs = f.get("runs").and_then(Value::as_u64).unwrap_or(1);
            let runs = if runs == 1 { "1 run".to_string() } else { format!("{runs} runs (median p50; the latest run's date and commit)") };
            s.push_str(&format!(
                "Baseline: {d}, {runs}, commit `{commit}`, {} ({ram}), GPU {}, {}; load average {load} (1/5/15 min) at the start of the run.\n\n",
                ms("cpu"),
                ms("gpu_adapter"),
                ms("os_version")
            ));
            let cores = f.get("cores").or_else(|| machine.and_then(|m| m.get("cores")));
            let contended = f.get("contended").and_then(Value::as_bool) == Some(true)
                || perf::run_contended(f.get("load_avg_start"), Some(&json!({"cores": cores})), inp.budgets.settings.max_load_per_core);
            if contended {
                let one = f.get("load_avg_start").and_then(|l| l.get(0)).and_then(Value::as_f64).map_or_else(|| "?".into(), |x| format!("{x:.2}"));
                let n = cores.and_then(Value::as_u64).map_or_else(|| "?".into(), |c| c.to_string());
                s.push_str(&format!("**contended baseline** (load {one} on {n} cores): these numbers measure machine load, not the code.\n\n"));
            }
        }
        _ => s.push_str("Baseline: **not run** (no `perf/baseline.json` full run yet).\n\n"),
    }
    s.push_str(&perf::render_table(&outcomes, false));

    // Corpora.
    for c in &inp.checklists {
        s.push_str(&format!("\n## {}\n\n", c.title));
        match c.area.as_str() {
            "file" => {
                s.push_str("Corpus floors (`crates/io/tests/it/corpus.rs`): the enforced minimums; the corpus tests (cargo feature `corpus`, `cargo xtask test-corpus`, always run in CI) fail below them.\n\n| Corpus | Directory | Files | Oracle pass floor | Round-trip floor |\n|---|---|---:|---:|---:|\n");
                for k in &inp.corpora {
                    let n = |v: Option<u32>| v.map_or_else(|| "–".into(), |x| x.to_string());
                    s.push_str(&format!("| {} | `corpus/{}` | {} | {} | {} |\n", k.label, k.dir, n(k.files), n(k.pass_floor), n(k.roundtrip_floor)));
                }
                s.push('\n');
            }
            "ui" => {
                s.push_str(&format!(
                    "**Settings that do nothing: {unread_n} of {total_prefs}** (target 0, #204). Counted by the prefs audit \
(`xtask/src/scorecard.rs`): a `Preferences` field counts as read when code outside the prefs model (`prefs.rs` \
except its `impl Session` blocks; tests excluded; the schema-driven dialog never names a field) accesses \
`section.field`, or `.section` and `.field` in the same file, or calls a section method that reads `self.field`. \
Settings structs are counted leaf by leaf, `Vec`s of them included (`scratch_disks.disks.path`; a leaf below a \
section also needs its parent read); a type from outside the workspace (craft-libs' `integrations.agents`) or an \
opaque JSON value counts as one setting. It is a heuristic lower bound: a generic name can look read when it isn't.\n\n"
                ));
                if !inp.prefs.1.is_empty() {
                    s.push_str(&format!("Unread: {}.\n\n", inp.prefs.1.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ")));
                }
            }
            "automation" => {
                if let Some(p) = &inp.parity {
                    s.push_str(&format!("Menu wiring (`docs/parity-checklist.md`): {p}. This counts dispatch, not behaviour.\n\n"));
                }
            }
            "reliability" => {
                s.push_str(&format!("Never-crash attribute on {} of {roots} crate roots", roots - missing_nc.len()));
                if missing_nc.is_empty() {
                    s.push_str(".\n\n");
                } else {
                    s.push_str(&format!("; missing: {}.\n\n", missing_nc.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ")));
                }
            }
            _ => {}
        }
        s.push_str(&render_checklist(c));
    }
    s
}

const STALE: &str = "docs/scorecard.md is stale: run `cargo xtask scorecard` and commit the result";

fn is_stale(path: &Path, text: &str) -> Result<bool, String> {
    let committed = std::fs::read_to_string(path).map_err(|e| format!("read {OUT}: {e}; run `cargo xtask scorecard` and commit the result"))?;
    Ok(committed.replace("\r\n", "\n") != text)
}

/// The CI step: a stale file is a warning, because pull requests that are each current can be stale once merged together.
/// A missing file, or sources the scorecard can't be generated from, are an error.
pub fn ci_step(root: &Path) -> Result<(), String> {
    let text = render(&gather(root)?);
    if !is_stale(&root.join(OUT), &text)? {
        println!("{OUT} is up to date");
    } else if std::env::var_os("GITHUB_ACTIONS").is_some() {
        println!("::warning file={OUT}::{STALE}");
    } else {
        eprintln!("warning: {STALE}");
    }
    Ok(())
}

pub fn run(root: &Path, rest: &[&str]) -> Result<(), String> {
    let check = rest.contains(&"--check");
    if let Some(bad) = rest.iter().find(|a| **a != "--check") {
        return Err(format!("scorecard: unknown option `{bad}`"));
    }
    let inp = gather(root)?;
    let text = render(&inp);
    let path = root.join(OUT);
    if check {
        if is_stale(&path, &text)? {
            return Err(STALE.to_owned());
        }
        println!("{OUT} is up to date");
        return Ok(());
    }
    std::fs::write(&path, &text).map_err(|e| format!("write {OUT}: {e}"))?;
    println!("wrote {OUT}: settings that do nothing {} of {}", inp.prefs.1.len(), inp.prefs.0);
    if let Ok(t) = std::fs::read_to_string(crate::root().join("target/perf/results.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&t)
    {
        println!(
            "note: target/perf/results.json ({} run, {}) is not in the scorecard; publish it with `cargo xtask perf --update-baseline`",
            v.get("mode").and_then(Value::as_str).unwrap_or("?"),
            v.get("date").and_then(Value::as_str).unwrap_or("?")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFS: &str = r#"
pub struct General {
    pub beep_when_done: bool,
    /// doc
    pub animated_zoom: bool,
}

pub struct Interface {
    pub ui_scale: UiScale,
    pub grid_colors: Colors,
    pub grid_size: Size,
}

impl Interface {
    pub fn colors(&self) -> [u8; 2] {
        match self.grid_colors {
            _ => [0, 1],
        }
    }
    fn size(&self) -> f32 {
        self.grid_size.px()
    }
}

impl Default for Interface {
    fn default() -> Self {
        Self { ui_scale: 1, grid_colors: x, grid_size: y }
    }
}

impl Session {
    pub fn apply_prefs(&mut self) {
        let n = self.prefs().general.beep_when_done;
    }
}

#[derive(Default)]
pub struct Preferences {
    pub general: General,
    pub interface: Interface,
    pub shortcuts: BTreeMap<String, String>,
    pub workspace_locked: bool,
}
"#;

    #[test]
    fn pref_fields_walk_sections() {
        let fields = pref_fields(PREFS);
        let f: Vec<String> = fields.iter().map(PrefField::path).collect();
        assert_eq!(
            f,
            [
                "general.beep_when_done",
                "general.animated_zoom",
                "interface.ui_scale",
                "interface.grid_colors",
                "interface.grid_size",
                "shortcuts",
                "workspace_locked"
            ]
        );
        // Section helper methods: `colors()` reads grid_colors, `size()` reads grid_size.
        let helpers: Vec<Vec<String>> = fields.iter().map(|f| f.helpers.iter().cloned().collect()).collect();
        assert_eq!(helpers[3], ["colors"]);
        assert_eq!(helpers[4], ["size"]);
        assert!(helpers[2].is_empty());
        assert!(pref_fields("pub struct Other {\n    pub x: u8,\n}\n").is_empty());
        // Only `impl Session` counts as engine code inside prefs.rs.
        let code = session_code(PREFS);
        assert!(code.contains("general.beep_when_done") && !code.contains("grid_colors"));
    }

    /// A section whose fields are settings structs, a `Vec` of one, and a top-level struct field.
    const NESTED: &str = r#"
mod formats;

pub struct Disk {
    pub path: String,
    pub enabled: bool,
}

pub struct Preset {
    pub name: String,
    pub depth: Depth,
}

impl Preset {
    pub fn label(&self) -> String {
        self.name.clone()
    }
}

pub struct Scratch {
    pub disks: Vec<Disk>,
    pub preset: Preset,
    pub size_limit_mb: u32,
}

pub struct Formats {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}

pub struct Preferences {
    pub scratch: Scratch,
    pub save_formats: formats::Formats,
    pub agents: AgentSettings,
}
"#;

    #[test]
    fn nested_settings_structs_count_each_leaf() {
        let fields = pref_fields(NESTED);
        let f: Vec<String> = fields.iter().map(PrefField::path).collect();
        assert_eq!(
            f,
            [
                "scratch.disks.path",
                "scratch.disks.enabled",
                "scratch.preset.name",
                "scratch.preset.depth",
                "scratch.size_limit_mb",
                "save_formats.enabled",
                "save_formats.disabled",
                // A type defined outside the scanned sources (craft-libs) stays one setting.
                "agents",
            ]
        );
        let files = [
            // The disks are read element by element; only `path` is used.
            accesses("for d in &prefs.scratch.disks { open(&d.path); }"),
            // The preset's name is read through its helper.
            accesses("let l = p.scratch.preset.label();"),
            accesses("let fm = &prefs.save_formats; fm.enabled.len()"),
        ];
        let unread: Vec<String> = fields.iter().filter(|f| !is_read(f, &files)).map(PrefField::path).collect();
        assert_eq!(unread, ["scratch.disks.enabled", "scratch.preset.depth", "scratch.size_limit_mb", "save_formats.disabled", "agents"]);
        // A leaf whose parent is never read is not read either, even when its name appears.
        let files = [accesses("let p = prefs.scratch; x.enabled; y.name")];
        let unread: Vec<String> = fields.iter().filter(|f| !is_read(f, &files)).map(PrefField::path).collect();
        assert!(unread.contains(&"scratch.disks.enabled".to_string()) && unread.contains(&"scratch.preset.name".to_string()));
    }

    /// The external sources of [`pref_fields_with`]: `photocraft_doc` holding `src`.
    fn doc_crate(src: &str) -> BTreeMap<String, String> {
        BTreeMap::from([("photocraft_doc".to_string(), src.to_string())])
    }

    /// CodeRabbit on #23903: a bare type name inside an external struct is that crate's type, not one of the prefs
    /// model's.
    #[test]
    fn a_nested_type_resolves_in_its_declaring_crate() {
        let model = "pub struct Preferences {\n    pub light: photocraft_doc::LightSettings,\n}\n";
        let doc = "pub struct LightSettings {\n    pub direction: Direction,\n}\n\npub struct Direction {\n    pub angle: f32,\n    pub altitude: f32,\n}\n";
        let f: Vec<String> = pref_fields_with(model, &doc_crate(doc)).iter().map(PrefField::path).collect();
        assert_eq!(f, ["light.direction.angle", "light.direction.altitude"]);
        // A model struct of the same name doesn't stand in for the crate's.
        let model = format!("{model}\npub struct Direction {{\n    pub x: u8,\n}}\n");
        let f: Vec<String> = pref_fields_with(&model, &doc_crate(doc)).iter().map(PrefField::path).collect();
        assert_eq!(f, ["light.direction.angle", "light.direction.altitude"]);
    }

    /// #26257: a qualified type from outside the workspace is one setting, never a same-named struct of the model; a
    /// type in a module the model declares still resolves.
    #[test]
    fn a_type_from_outside_the_workspace_is_one_setting() {
        let model = "mod timing;\n\npub struct Duration {\n    pub seconds: u32,\n}\n\npub struct Preferences {\n    pub timeout: std::time::Duration,\n    pub delay: timing::Duration,\n    pub wait: ::core::time::Duration,\n}\n";
        let f: Vec<String> = pref_fields(model).iter().map(PrefField::path).collect();
        assert_eq!(f, ["timeout", "delay.seconds", "wait"]);
        // A `mod` in a comment or a string declares nothing, so `std::` stays outside; a `pub(crate) mod` does.
        let model = "// mod std;\nconst NOTE: &str = \"mod std;\";\npub(crate) mod timing {}\n\npub struct Duration {\n    pub seconds: u32,\n}\n\npub struct Preferences {\n    pub timeout: std::time::Duration,\n    pub delay: timing::Duration,\n}\n";
        let f: Vec<String> = pref_fields(model).iter().map(PrefField::path).collect();
        assert_eq!(f, ["timeout", "delay.seconds"]);
        // A raw identifier names its module in either spelling.
        let model = "mod r#type;\nmod r#async {}\n\npub struct Duration {\n    pub seconds: u32,\n}\n\npub struct Preferences {\n    pub a: r#type::Duration,\n    pub b: type_::Duration,\n    pub c: r#async::Duration,\n}\n";
        let f: Vec<String> = pref_fields(model).iter().map(PrefField::path).collect();
        assert_eq!(f, ["a.seconds", "b", "c.seconds"]);
    }

    /// #26257: a workspace type named by another workspace crate's struct is loaded too, so its leaves are counted.
    #[test]
    fn workspace_types_named_by_another_workspace_crate_are_loaded() {
        let root = std::env::temp_dir().join(format!("scorecard-nested-crates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let p = root.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let prefs = "pub struct Preferences {\n    pub light: photocraft_doc::LightSettings,\n}\n";
        write(PREFS_RS, prefs);
        write("crates/doc/src/lib.rs", "pub struct LightSettings {\n    pub direction: photocraft_geom::Direction,\n}\n");
        write("crates/geom/src/lib.rs", "pub struct Direction {\n    pub angle: f32,\n    pub altitude: f32,\n}\n");
        let (model, external) = pref_type_sources(&root, prefs);
        let f: Vec<String> = pref_fields_with(&model, &external).iter().map(PrefField::path).collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(f, ["light.direction.angle", "light.direction.altitude"]);
    }

    /// CodeRabbit on #23903: a model `Settings` holding `photocraft_doc::Settings` is no cycle; a real cycle still
    /// stops.
    #[test]
    fn same_named_structs_of_two_sources_are_no_cycle() {
        let model = "pub struct Settings {\n    pub inner: photocraft_doc::Settings,\n    pub own: u8,\n}\n\npub struct Node {\n    pub next: Option<Box<Node>>,\n    pub v: u8,\n}\n\npub struct Preferences {\n    pub settings: Settings,\n    pub node: Node,\n}\n";
        let doc = "pub struct Settings {\n    pub a: u8,\n    pub b: u8,\n}\n";
        let f: Vec<String> = pref_fields_with(model, &doc_crate(doc)).iter().map(PrefField::path).collect();
        assert_eq!(f, ["settings.inner.a", "settings.inner.b", "settings.own", "node.next", "node.v"]);
    }

    #[test]
    fn prefs_audit_rules() {
        let fields = pref_fields(PREFS);
        let session = session_code(PREFS);
        let files = [
            accesses(&session),
            // Reads through a section helper.
            accesses("let [a, b] = app.session.prefs().interface.colors();"),
            // Section bound first, field read later in the same file.
            accesses("let i = &prefs.interface; let s = i.ui_scale;"),
            // A top-level field read in a file that mentions prefs.
            accesses("let p = session.prefs(); p.shortcuts.get(id)"),
            // Not prefs: `.workspace_locked` in a file that never mentions prefs doesn't count.
            accesses("state.workspace_locked = true;"),
        ];
        let unread: Vec<String> = fields.iter().filter(|f| !is_read(f, &files)).map(PrefField::path).collect();
        assert_eq!(unread, ["general.animated_zoom", "interface.grid_size", "workspace_locked"]);
        // A word inside an identifier or a string is not an access.
        let a = accesses("let animated_zoom = 1; \"general.animated_zoom\".len(); x.animated_zoomed");
        assert!(a.pairs.contains("general.animated_zoom"), "string paths look like accesses; documented lower bound");
        assert!(a.singles.contains("animated_zoom"), "and so do their parts");
        assert!(!a.singles.contains("general"), "`let animated_zoom` and `\"general` are not accesses");
        assert!(a.singles.contains("animated_zoomed"));
    }

    #[test]
    fn test_items_are_stripped() {
        let src = "fn a() { p.general.x }\n#[cfg(test)]\nfn helper() {\n    p.general.y\n}\n\nfn b() { p.general.z }\n#[cfg(test)]\nmod more;\n#[cfg(test)]\n#[allow(clippy::unreachable)]\nmod tests {\n    fn t() { p.general.w }\n}\n";
        let s = strip_tests(src);
        assert!(s.contains("general.x") && s.contains("general.z"));
        assert!(!s.contains("general.y") && !s.contains("general.w") && !s.contains("mod more"));
    }

    #[test]
    fn corpus_floors_parse() {
        let src = r#"
/// Hand-picked mix in `corpus/psd` (170 files: 121 vs the merged image + 12 vs the thumbnail).
const MIXED: Source = Source { label: "io corpus", env: "PHOTOCRAFT_CORPUS", default_dir: "psd", pass_floor: 133, roundtrip_floor: 169 };

/// The full psd-tools test set (309 files at the pinned commit):
/// 202 vs the merged image.
const PSD_TOOLS: Source =
    Source { label: "psd-tools corpus", env: "X", default_dir: "psd-tools", pass_floor: 212, roundtrip_floor: 307, extra: 5 };

/// Ours (256 files; https://github.com/storytold/photocraft-corpus), grouped by feature.
const PHOTOSHOP: Source = Source { label: "photoshop oracles", dir: "photoshop", group_depth: 2, pass_floor: 74, roundtrip_floor: 256 };
"#;
        let c = parse_corpus(src);
        assert_eq!(c.len(), 3);
        assert_eq!(
            (c[0].label.as_str(), c[0].dir.as_str(), c[0].files, c[0].pass_floor, c[0].roundtrip_floor),
            ("io corpus", "psd", Some(170), Some(133), Some(169))
        );
        assert_eq!((c[1].files, c[1].pass_floor, c[1].roundtrip_floor), (Some(309), Some(212), Some(307)));
        assert_eq!((c[2].dir.as_str(), c[2].files, c[2].pass_floor, c[2].roundtrip_floor), ("photoshop", Some(256), Some(74), Some(256)));
        assert!(parse_corpus("const X: u32 = 1;").is_empty());
    }

    /// The manifest decides, even when the doc comment says otherwise (on the tree they agree,
    /// so only a synthetic root tells the two apart).
    #[test]
    fn pinned_corpus_counts_come_from_the_manifest_not_the_doc_comment() {
        let pin = &crate::corpus_pins::ALL[0];
        let root = std::env::temp_dir().join(format!("scorecard-pinned-counts-{}", std::process::id()));
        let manifest = root.join(pin.manifest);
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        std::fs::write(
            &manifest,
            "aa  a.psd

bb  b.psd
cc  c.psd
",
        )
        .unwrap();
        let mut corpora = vec![
            Corpus { label: "pinned".into(), dir: pin.dest.to_string(), files: Some(999), ..Default::default() },
            Corpus { label: "other".into(), dir: "not-pinned".into(), files: Some(7), ..Default::default() },
        ];
        let r = pinned_file_counts(&mut corpora, &root);
        let _ = std::fs::remove_dir_all(&root);
        r.unwrap();
        assert_eq!(corpora[0].files, Some(3), "three manifest lines, not the doc comment's 999");
        assert_eq!(corpora[1].files, Some(7), "a corpus without a pin keeps its doc comment count");
    }

    #[test]
    fn scorecard_uses_pinned_corpus_file_counts() {
        let root = crate::root();
        let inp = gather(&root).unwrap();
        let rendered = render(&inp);
        for corpus in &inp.corpora {
            let pinned = crate::corpus_pins::ALL.iter().find(|p| corpus.dir == p.dest).unwrap();
            let manifest = std::fs::read_to_string(root.join(pinned.manifest)).unwrap();
            let files = manifest.lines().filter(|line| !line.trim().is_empty()).count();
            assert!(
                rendered.contains(&format!(
                    "{}: oracle ≥ {}/{files}, round trip ≥ {}/{files}",
                    corpus.label,
                    corpus.pass_floor.unwrap(),
                    corpus.roundtrip_floor.unwrap()
                )),
                "{} must use the {files} files in {} instead of a count from a doc comment",
                corpus.label,
                pinned.manifest
            );
            assert!(rendered.contains(&format!("| {} | `corpus/{}` | {files} |", corpus.label, corpus.dir)));
        }
    }

    #[test]
    fn checklists_validate() {
        let ok = "area = \"tools\"\ntitle = \"Tools\"\norder = 3\n[[item]]\nid = \"T-1\"\ntarget = \"Pencil\"\nstatus = \"partial\"\nissue = 213\n";
        let c = parse_checklist("t.toml", ok).unwrap();
        assert_eq!(c.counts(), (0, 1, 0));
        assert!(render_checklist(&c).contains("| T-1 | Pencil | partial | [#213](https://github.com/storytold/photocraft/issues/213) |  |"));
        assert!(parse_checklist("t.toml", &ok.replace("partial", "almost")).is_err(), "status must be done|partial|missing");
        assert!(parse_checklist("t.toml", &ok.replace("Pencil", "a | b")).is_err());
        assert!(parse_checklist("t.toml", &format!("{ok}bogus = 1\n")).is_err());
    }

    #[test]
    fn anchors() {
        assert_eq!(anchor("Workspace and UI"), "workspace-and-ui");
        assert_eq!(anchor("File compatibility"), "file-compatibility");
    }

    #[test]
    fn scorecard_labels_a_contended_baseline() {
        let mut inp = gather(&crate::root()).unwrap_or_else(|e| panic!("{e}"));
        let base = |load: f64, extra: Value| {
            let mut full = json!({"date": "2026-10-05T00:00:00Z", "commit": "f5d2bcb54abd", "load_avg_start": [load, 1.0, 1.0], "scenarios": {}});
            if let (Some(f), Some(x)) = (full.as_object_mut(), extra.as_object()) {
                f.extend(x.clone());
            }
            json!({"machine_class": "mac-m4", "machine": {"cores": 14, "cpu": "Apple M4 Pro"}, "modes": {"full": full}})
        };
        inp.baseline = Some(base(224.9, json!({})));
        let a = render(&inp);
        assert!(a.contains("**contended baseline** (load 224.90 on 14 cores)"), "labelled from the load the baseline already has");
        assert!(a.contains("runs only on machine class `mac-m4`"));
        assert!(a.contains("2026-10-05, 1 run,"));
        inp.baseline = Some(base(2.0, json!({"runs": 5})));
        let a = render(&inp);
        assert!(!a.contains("contended baseline"));
        assert!(a.contains("5 runs (median p50"));
        inp.baseline = Some(base(2.0, json!({"contended": true, "cores": 3})));
        assert!(render(&inp).contains("(load 2.00 on 3 cores)"), "a baseline recorded with --allow-contended");
    }

    #[test]
    fn split_module_accesses_match_the_joined_sources() {
        let parent = "s.prefs.type_; dangling.";
        let child = "separate; t.font_preview; t.font_options()";
        let nested = "prefs.other; t.preview_size";
        let sibling = "t.unrelated";
        let sources =
            [("a/prefs_view/panel/options.rs", nested), ("a/prefs_view/panel.rs", child), ("a/prefs_view.rs", parent), ("a/prefs_view_sibling.rs", sibling)];
        let mut scanned: Vec<_> = sources.into_iter().map(|(path, src)| (Path::new(path), accesses(src))).collect();
        scanned.sort_by_key(|(p, _)| *p);

        let modules = split_module_accesses(&scanned);
        let expected_panel = format!("{child}\n{nested}");
        let expected_parent = format!("{parent}\n{nested}\n{child}");
        assert_eq!(modules, [accesses(&expected_panel), accesses(&expected_parent)]);
        let section = PrefField { parent: None, field: "type_".into(), helpers: BTreeSet::new() };
        let field = PrefField { parent: Some(Box::new(section)), field: "font_preview".into(), helpers: BTreeSet::new() };
        assert!(is_read(&field, &modules));
        let unrelated = PrefField { field: "unrelated".into(), ..field };
        assert!(!is_read(&unrelated, &modules));
    }

    #[test]
    fn rendering_is_deterministic_and_complete() {
        let root = crate::root();
        let inp = gather(&root).unwrap_or_else(|e| panic!("{e}"));
        let a = render(&inp);
        assert_eq!(a, render(&gather(&root).unwrap()), "rendering is deterministic");
        // Every scenario and every checklist area shows up.
        for sc in &inp.budgets.scenario {
            assert!(a.contains(&format!("| {} |", sc.id)), "{} missing from the scorecard", sc.id);
        }
    }
}
