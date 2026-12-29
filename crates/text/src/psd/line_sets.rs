//! A paragraph's kinsoku and mojikumi sets in a PSD (#31542), measured in files the reference application wrote.
//!
//! EngineData: a paragraph's `/Kinsoku` and `/MojiKumi` are indices into the resource lists `KinsokuSet` (named by
//! `Name`) and `MojiKumiSet` (named by `InternalName`); a paragraph without a set has no key. Any other value there
//! makes the reference drop the whole layer, so "none" over a sheet that has a set points at a set named `None`.
//!
//! `Txt2`: a paragraph's `/27` and `/28` are indices into the lists `/0 /4` and `/0 /3`, or `/nil`. The reference reads
//! these when the file has the block. Without it, it takes the mojikumi from EngineData and no kinsoku at all.

use std::collections::HashMap;

use photocraft_doc::TextLayer;
use photocraft_doc::text::{Kinsoku, MAX_SET_NAME, Mojikumi, ParagraphRun, ParagraphStyle};

use super::E;
use super::build::set_paragraph_keys;
use super::edit::CopyBudget;
use super::import::{MAX_ENGINE_RUNS, utf16_to_byte_lengths};

/// Name of the set that stands for no set.
const NONE: &str = "None";
/// The sets the reference writes into every file, in its order.
const KINSOKU_SETS: [&str; 2] = ["PhotoshopKinsokuHard", "PhotoshopKinsokuSoft"];
const MOJIKUMI_SETS: [&str; 4] = ["Photoshop6MojiKumiSet1", "Photoshop6MojiKumiSet2", "Photoshop6MojiKumiSet3", "Photoshop6MojiKumiSet4"];

fn kinsoku_named(name: &str) -> Kinsoku {
    match name {
        NONE => Kinsoku::None,
        "Soft" | "PhotoshopKinsokuSoft" => Kinsoku::JisWeak,
        "Hard" | "PhotoshopKinsokuHard" => Kinsoku::JisMaximum,
        other => Kinsoku::Other(other.to_string()),
    }
}

fn mojikumi_named(name: &str) -> Mojikumi {
    match name {
        NONE => Mojikumi::None,
        "Photoshop6MojiKumiSet1" => Mojikumi::Set1,
        "Photoshop6MojiKumiSet2" => Mojikumi::Set2,
        "Photoshop6MojiKumiSet3" => Mojikumi::Set3,
        "Photoshop6MojiKumiSet4" => Mojikumi::Set4,
        other => Mojikumi::Other(other.to_string()),
    }
}

/// Whether the custom kinsoku set `name` is read back as itself from a PSD: not empty, not longer than a name may be, and
/// not one that stands for no set or a built-in set.
pub fn kinsoku_name_reads_back(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_SET_NAME && matches!(kinsoku_named(name), Kinsoku::Other(_))
}

/// [`kinsoku_name_reads_back`] for a custom mojikumi set.
pub fn mojikumi_name_reads_back(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_SET_NAME && matches!(mojikumi_named(name), Mojikumi::Other(_))
}

/// Whether a paragraph of `layer` has a custom kinsoku or mojikumi set whose name a PSD does not read back as that set
/// (a model that came from a project file, or from a selection, may hold one).
pub fn has_unreadable_set_name(layer: &TextLayer) -> bool {
    layer.paragraphs.iter().any(|p| {
        matches!(&p.style.kinsoku, Kinsoku::Other(n) if !kinsoku_name_reads_back(n))
            || matches!(&p.style.mojikumi, Mojikumi::Other(n) if !mojikumi_name_reads_back(n))
    })
}

/// The set's name in EngineData, or in `Txt2`, which has the kinsoku sets under other names.
fn kinsoku_name(set: &Kinsoku, txt2: bool) -> &str {
    match (set, txt2) {
        (Kinsoku::None, _) => NONE,
        (Kinsoku::JisWeak, true) => "Soft",
        (Kinsoku::JisWeak, false) => "PhotoshopKinsokuSoft",
        (Kinsoku::JisMaximum, true) => "Hard",
        (Kinsoku::JisMaximum, false) => "PhotoshopKinsokuHard",
        (Kinsoku::Other(name), _) => name,
    }
}

fn mojikumi_name(set: &Mojikumi) -> &str {
    match set {
        Mojikumi::None => NONE,
        Mojikumi::Set1 => "Photoshop6MojiKumiSet1",
        Mojikumi::Set2 => "Photoshop6MojiKumiSet2",
        Mojikumi::Set3 => "Photoshop6MojiKumiSet3",
        Mojikumi::Set4 => "Photoshop6MojiKumiSet4",
        Mojikumi::Other(name) => name,
    }
}

/// The names of one resource list by index, and the ones added to it.
#[derive(Default)]
struct Names {
    /// An unnamed entry is empty: an index to it says nothing.
    names: Vec<String>,
    /// How many of `names` the file has.
    file: usize,
    /// First index of each name, made for the first search.
    index: Option<HashMap<String, usize>>,
}

impl Names {
    fn new<'a>(names: impl Iterator<Item = Option<&'a str>>) -> Self {
        let names: Vec<String> = names.map(|n| n.filter(|n| n.len() <= MAX_SET_NAME).unwrap_or("").to_string()).collect();
        Self { file: names.len(), names, index: None }
    }

    /// The name the index `value` points at.
    fn at(&self, value: &E) -> Option<&str> {
        value.as_i64().and_then(|i| usize::try_from(i).ok()).and_then(|i| self.names.get(i)).map(String::as_str).filter(|n| !n.is_empty())
    }

    /// Whether the index `value` points past the file's own list.
    fn is_past(&self, value: &E) -> bool {
        value.as_i64().and_then(|i| usize::try_from(i).ok()).is_none_or(|i| i >= self.file)
    }

    /// The index of `name`, added to the list when it is missing; an empty list starts with `standard`.
    fn index_of(&mut self, name: &str, standard: &[&str]) -> i64 {
        if self.names.is_empty() {
            self.names = standard.iter().map(|n| (*n).to_string()).collect();
            self.index = None;
        }
        let i = self.position(name).unwrap_or_else(|| {
            let i = self.names.len();
            self.names.push(name.to_string());
            self.index.get_or_insert_default().insert(name.to_string(), i);
            i
        });
        i64::try_from(i).unwrap_or(i64::MAX)
    }

    fn position(&mut self, name: &str) -> Option<usize> {
        let names = &self.names;
        let index = self.index.get_or_insert_with(|| {
            let mut index = HashMap::new();
            for (i, n) in names.iter().enumerate() {
                index.entry(n.clone()).or_insert(i);
            }
            index
        });
        index.get(name).copied()
    }

    fn added(&self) -> &[String] {
        self.names.get(self.file..).unwrap_or_default()
    }
}

fn remove(props: &mut E, key: &str) {
    if let E::Dict(items) = props {
        items.retain(|(k, _)| k != key);
    }
}

/// The `KinsokuSet` and `MojiKumiSet` lists of an EngineData resource dictionary.
#[derive(Default)]
pub(crate) struct LineSets {
    kinsoku: Names,
    mojikumi: Names,
}

impl LineSets {
    /// The lists of `resources` (`ResourceDict` or `DocumentResources`).
    pub(crate) fn read(resources: Option<&E>) -> Self {
        let list = |key: &str, name: &str| {
            let entries = resources.and_then(|r| r.get(key)).and_then(E::as_array).unwrap_or_default();
            Names::new(entries.iter().map(|e| e.get(name).and_then(E::as_str)))
        };
        Self { kinsoku: list("KinsokuSet", "Name"), mojikumi: list("MojiKumiSet", "InternalName") }
    }

    /// The sets of the paragraph whose resolved EngineData properties `get` returns. An index to no set is none.
    pub(crate) fn of<'a>(&self, get: impl Fn(&str) -> Option<&'a E>) -> (Kinsoku, Mojikumi) {
        let kinsoku = get("Kinsoku").and_then(|v| self.kinsoku.at(v)).map(kinsoku_named).unwrap_or_default();
        let mojikumi = get("MojiKumi").and_then(|v| self.mojikumi.at(v)).map(mojikumi_named).unwrap_or_default();
        (kinsoku, mojikumi)
    }

    /// Makes the paragraph properties `props`, which inherit from `base` (nearest first), say the sets of `style`. A key that already
    /// says so stays. An index past the list, its own or an inherited one, gives way: it would name a set once the list grows.
    pub(crate) fn set(&mut self, props: &mut E, style: &ParagraphStyle, base: &[Option<&E>]) {
        let inherited = |key: &str| base.iter().flatten().find_map(|b| b.get(key));
        let inherits = |key: &str| inherited(key).is_some();
        let (kinsoku, mojikumi) = self.of(|key| props.get(key).or_else(|| inherited(key)));
        let dangling = |key: &str, list: &Names| props.get(key).or_else(|| inherited(key)).is_some_and(|v| list.is_past(v));
        let (no_kinsoku, no_mojikumi) = (dangling("Kinsoku", &self.kinsoku), dangling("MojiKumi", &self.mojikumi));
        if kinsoku != style.kinsoku || no_kinsoku {
            if style.kinsoku == Kinsoku::None && !inherits("Kinsoku") {
                remove(props, "Kinsoku");
            } else {
                props.set("Kinsoku", E::Int(self.kinsoku.index_of(kinsoku_name(&style.kinsoku, false), &KINSOKU_SETS)));
            }
        }
        if mojikumi != style.mojikumi || no_mojikumi {
            if style.mojikumi == Mojikumi::None && !inherits("MojiKumi") {
                remove(props, "MojiKumi");
            } else {
                props.set("MojiKumi", E::Int(self.mojikumi.index_of(mojikumi_name(&style.mojikumi), &MOJIKUMI_SETS)));
            }
        }
    }

    /// Writes the lists that got new names into `resources`, keeping its own entries.
    pub(crate) fn store(&self, resources: &mut E) {
        for (key, name_key, list) in [("KinsokuSet", "Name", &self.kinsoku), ("MojiKumiSet", "InternalName", &self.mojikumi)] {
            if list.added().is_empty() {
                continue;
            }
            let mut entries = resources.get(key).and_then(E::as_array).map(<[E]>::to_vec).unwrap_or_default();
            // The paragraphs' indices are into the first dictionary's list. Another one's own list, which its own sheets
            // index, only gets the added names it lacks.
            let names = if entries.is_empty() { list.names.as_slice() } else { list.added() };
            let own_length = entries.is_empty() || entries.len() == list.file;
            for name in names {
                if own_length || !entries.iter().any(|e| e.get(name_key).and_then(E::as_str) == Some(name)) {
                    entries.push(E::Dict(vec![(name_key.into(), E::String(name.clone()))]));
                }
            }
            resources.set(key, E::Array(entries));
        }
    }
}

/// The kinsoku and mojikumi lists of a `Txt2` block. A paragraph's index is into a list's order (`/1`), whose entries
/// point into its sets (`/0`).
#[derive(Default)]
pub(super) struct Txt2Sets {
    kinsoku: Names,
    mojikumi: Names,
    /// Whether this save adds a set to the list ([`Self::plan`]).
    kinsoku_grows: bool,
    mojikumi_grows: bool,
    /// What the runs this save splits may still copy, all text objects together.
    budget: CopyBudget,
}

/// The keys of the two lists in the block's resources (`/0`).
const KINSOKU_LIST: &str = "4";
const MOJIKUMI_LIST: &str = "3";

/// The name of the set that the index `index` of the list `key` of `block` points at.
fn set_name<'a>(block: &'a E, key: &str, index: &E) -> Option<&'a str> {
    let entry = |list: &str, i: &E| block.path(&["0", key, list])?.as_array()?.get(usize::try_from(i.as_i64()?).ok()?);
    entry("0", entry("1", index)?.get("0")?)?.path(&["0", "0"])?.as_str().filter(|n| !n.is_empty() && n.len() <= MAX_SET_NAME)
}

/// The sets the paragraph run `run` says, `name` giving the name behind an index of a list; `None` for one it leaves open
/// (no key, or an index to no set).
fn run_sets<'a>(run: &E, name: impl Fn(&str, &E) -> Option<&'a str>) -> (Option<Kinsoku>, Option<Mojikumi>) {
    let props = run.path(&["0", "0", "5"]);
    let named = |key: &str, list: &str| match props.and_then(|p| p.get(key))? {
        E::Name(n) if n == "nil" => Some(NONE),
        index => name(list, index),
    };
    (named("27", KINSOKU_LIST).map(kinsoku_named), named("28", MOJIKUMI_LIST).map(mojikumi_named))
}

impl Txt2Sets {
    pub(super) fn read(block: Option<&E>) -> Self {
        let list = |key: &str| {
            let sets = block.and_then(|b| b.path(&["0", key, "0"])).and_then(E::as_array).unwrap_or_default();
            let order = block.and_then(|b| b.path(&["0", key, "1"])).and_then(E::as_array).unwrap_or_default();
            let at = |o: &E| o.get("0").and_then(E::as_i64).and_then(|i| usize::try_from(i).ok());
            Names::new(order.iter().map(|o| at(o).and_then(|i| sets.get(i))?.path(&["0", "0"]).and_then(E::as_str)))
        };
        Self { kinsoku: list(KINSOKU_LIST), mojikumi: list(MOJIKUMI_LIST), ..Self::default() }
    }

    /// Notes whether a set of `layers` is missing in the lists, so that saving them makes a list longer.
    pub(super) fn plan<'a>(&mut self, layers: impl Iterator<Item = &'a TextLayer>) {
        for paragraph in layers.flat_map(|l| &l.paragraphs) {
            let (kinsoku, mojikumi) = (&paragraph.style.kinsoku, &paragraph.style.mojikumi);
            self.kinsoku_grows |= *kinsoku != Kinsoku::None && self.kinsoku.position(kinsoku_name(kinsoku, true)).is_none();
            self.mojikumi_grows |= *mojikumi != Mojikumi::None && self.mojikumi.position(mojikumi_name(mojikumi)).is_none();
        }
    }

    /// Sets the paragraph runs of the text model `model` to `layer`'s sets. A run that says them already stays; one over
    /// paragraphs with different sets is split between them. Returns whether a run could not be split (too large, or past
    /// what the save may copy): it then says no set in the block, and the export says so.
    pub(super) fn set(&mut self, model: &mut E, layer: &TextLayer) -> bool {
        let paragraphs = layer.paragraph_runs();
        let mut starts = Vec::with_capacity(paragraphs.len());
        let mut at = 0usize;
        for paragraph in &paragraphs {
            starts.push((at, &paragraph.style));
            at = at.saturating_add(paragraph.len);
        }
        let text = format!("{}\r", layer.text.replace('\n', "\r"));
        let count = |from: usize, to: usize| text.get(from..to).map_or(0, |t| t.encode_utf16().count() as i64);
        let breaks = |i: usize| i.checked_sub(1).and_then(|i| text.as_bytes().get(i)) == Some(&b'\r');
        let Some(E::Array(runs)) = model.get_mut("5").and_then(|p| p.get_mut("0")) else { return false };
        let mut refused = false;
        let lens = run_lengths(runs, &text);
        // The import reads no more runs than this.
        let most = MAX_ENGINE_RUNS.max(runs.len());
        let mut left = most - runs.len();
        let mut out = Vec::with_capacity(runs.len());
        let (mut at, mut next) = (0usize, 0usize);
        for (i, mut run) in std::mem::take(runs).into_iter().enumerate() {
            let Some(len) = lens.get(i) else {
                out.push(run);
                continue;
            };
            let end = at.saturating_add(*len);
            // The paragraph the run starts in; the last one also has the empty text after it.
            while starts.get(next).is_some_and(|(start, _)| *start <= at) {
                next += 1;
            }
            let Some((_, mut style)) = next.checked_sub(1).and_then(|i| starts.get(i)).copied() else {
                out.push(run);
                continue;
            };
            // Where the sets change inside the run.
            let mut cuts = Vec::new();
            let mut last = style;
            for (start, other) in starts.iter().skip(next).take_while(|(start, _)| *start < end) {
                if breaks(*start) && (other.kinsoku != last.kinsoku || other.mojikumi != last.mojikumi) {
                    cuts.push((*start, *other));
                    last = other;
                }
            }
            // A crafted run too large to copy that often, or past what all the runs of a save may copy, says no set, so
            // the layer's own data does.
            if cuts.len() > left || !cuts.is_empty() && !self.budget.take(&run, cuts.len() + 1, 16, 64) {
                if let Some(props) = run.get_mut("0").and_then(|r| r.get_mut("0")).and_then(|r| r.get_mut("5")) {
                    remove(props, "27");
                    remove(props, "28");
                }
                refused = true;
                out.push(run);
                at = end;
                continue;
            }
            left -= cuts.len();
            // The run's length is counted once; each piece takes its own off it, so no cut scans the rest of the text again.
            let mut remaining = count(at, end);
            for (cut, following) in cuts {
                let mut piece = run.clone();
                let head = count(at, cut);
                piece.set("1", E::Int(head));
                self.set_run(&mut piece, style);
                out.push(piece);
                remaining = (remaining - head).max(0);
                run.set("1", E::Int(remaining));
                (at, style) = (cut, following);
            }
            self.set_run(&mut run, style);
            out.push(run);
            at = end;
        }
        *runs = out;
        refused
    }

    fn set_run(&mut self, run: &mut E, style: &ParagraphStyle) {
        let list = |key: &str| if key == KINSOKU_LIST { &self.kinsoku } else { &self.mojikumi };
        let (kinsoku, mojikumi) = run_sets(run, |key, index| list(key).at(index));
        // An index past the list would name a set once the list is longer.
        let dangling = |key: &str, list: &Names| run.path(&["0", "0", "5", key]).is_some_and(|v| !matches!(v, E::Name(_)) && list.is_past(v));
        let no_kinsoku = self.kinsoku_grows && dangling("27", &self.kinsoku);
        let no_mojikumi = self.mojikumi_grows && dangling("28", &self.mojikumi);
        if kinsoku.unwrap_or_default() != style.kinsoku || no_kinsoku {
            let index = match &style.kinsoku {
                Kinsoku::None => E::Name("nil".into()),
                set => E::Int(self.kinsoku.index_of(kinsoku_name(set, true), &[NONE])),
            };
            set_paragraph_keys(run, &[("27", index)]);
        }
        if mojikumi.unwrap_or_default() != style.mojikumi || no_mojikumi {
            let index = match &style.mojikumi {
                Mojikumi::None => E::Name("nil".into()),
                set => E::Int(self.mojikumi.index_of(mojikumi_name(set), &[])),
            };
            set_paragraph_keys(run, &[("28", index)]);
        }
    }

    /// Writes the lists that got new names into `block`.
    pub(super) fn store(&self, block: &mut E) {
        for (key, list) in [(KINSOKU_LIST, &self.kinsoku), (MOJIKUMI_LIST, &self.mojikumi)] {
            if list.added().is_empty() {
                continue;
            }
            let array = |k: &str| block.path(&["0", key, k]).and_then(E::as_array).map(<[E]>::to_vec).unwrap_or_default();
            let (mut sets, mut order) = (array("0"), array("1"));
            for name in list.added() {
                order.push(E::Dict(vec![("0".into(), E::Int(sets.len() as i64))]));
                sets.push(E::Dict(vec![("0".into(), E::Dict(vec![("0".into(), E::String(name.clone()))]))]));
            }
            if !matches!(block.get("0"), Some(E::Dict(_))) {
                block.set("0", E::dict());
            }
            if let Some(resources) = block.get_mut("0") {
                if !matches!(resources.get(key), Some(E::Dict(_))) {
                    resources.set(key, E::dict());
                }
                if let Some(list) = resources.get_mut(key) {
                    list.set("0", E::Array(sets));
                    list.set("1", E::Array(order));
                }
            }
        }
    }
}

/// Gives `layer` the sets that the paragraph runs `runs` of the engine text `text` say. A paragraph run of the layer
/// is split at a paragraph where they change inside it.
pub(super) fn apply(block: &E, layer: &mut TextLayer, text: &str, runs: &[E]) {
    let mut starts = Vec::with_capacity(runs.len());
    let mut at = 0usize;
    for (run, len) in runs.iter().zip(run_lengths(runs, text)) {
        starts.push((at, run_sets(run, |key, index| set_name(block, key, index))));
        at = at.saturating_add(len);
    }
    let mut out: Vec<ParagraphRun> = Vec::with_capacity(layer.paragraphs.len());
    let (mut at, mut next) = (0usize, 0usize);
    // A layer whose own data has no paragraph runs still has the block's.
    let paragraphs = if layer.paragraphs.is_empty() { layer.paragraph_runs() } else { std::mem::take(&mut layer.paragraphs) };
    for paragraph in paragraphs {
        let end = at.saturating_add(paragraph.len);
        loop {
            while starts.get(next).is_some_and(|(start, _)| *start <= at) {
                next += 1;
            }
            let mut style = paragraph.style.clone();
            if let Some((_, (kinsoku, mojikumi))) = next.checked_sub(1).and_then(|i| starts.get(i)) {
                style.kinsoku = kinsoku.clone().unwrap_or(style.kinsoku);
                style.mojikumi = mojikumi.clone().unwrap_or(style.mojikumi);
            }
            let breaks = |i: usize| i.checked_sub(1).and_then(|i| layer.text.as_bytes().get(i)) == Some(&b'\n');
            let cut = starts.iter().skip(next).map(|(start, _)| *start).take_while(|s| *s < end).find(|s| breaks(*s)).unwrap_or(end);
            let len = cut.saturating_sub(at);
            match out.last_mut().filter(|last| last.style == style) {
                Some(last) if at > end.saturating_sub(paragraph.len) => last.len += len,
                _ => out.push(ParagraphRun { len, style }),
            }
            at = cut;
            if at >= end {
                break;
            }
        }
    }
    layer.paragraphs = out;
}

/// The byte lengths in the engine text `text` of the `Txt2` paragraph runs `runs` (`/1`, UTF-16 units).
fn run_lengths(runs: &[E], text: &str) -> Vec<usize> {
    utf16_to_byte_lengths(text, &runs.iter().map(|r| r.get("1").and_then(E::as_f64).unwrap_or(0.0)).collect::<Vec<_>>())
}

/// Whether only `Txt2` can tell the reference about a set of `layer`: it takes no kinsoku from EngineData.
pub(super) fn needs_txt2(layer: &TextLayer) -> bool {
    layer.paragraph_runs().iter().any(|p| p.style.kinsoku != Kinsoku::None)
}

#[cfg(test)]
#[path = "kinsoku_mojikumi_tests.rs"]
mod kinsoku_mojikumi_tests;
