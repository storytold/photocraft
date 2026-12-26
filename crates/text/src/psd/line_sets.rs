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
use photocraft_doc::text::{Kinsoku, Mojikumi, ParagraphRun, ParagraphStyle};

use super::E;
use super::import::utf16_to_byte_lengths;

/// Name of the set that stands for no set.
const NONE: &str = "None";
/// The sets the reference writes into every file, in its order.
const KINSOKU_SETS: [&str; 2] = ["PhotoshopKinsokuHard", "PhotoshopKinsokuSoft"];
const MOJIKUMI_SETS: [&str; 4] = ["Photoshop6MojiKumiSet1", "Photoshop6MojiKumiSet2", "Photoshop6MojiKumiSet3", "Photoshop6MojiKumiSet4"];
/// A longer name is no set's: it would be copied into every paragraph that uses it.
const MAX_SET_NAME: usize = 128;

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

    /// The index of `name`, added to the list when it is missing; an empty list starts with `standard`.
    fn index_of(&mut self, name: &str, standard: &[&str]) -> i64 {
        if self.names.is_empty() {
            self.names = standard.iter().map(|n| (*n).to_string()).collect();
            self.index = None;
        }
        let names = &mut self.names;
        let index = self.index.get_or_insert_with(|| {
            let mut index = HashMap::new();
            for (i, n) in names.iter().enumerate() {
                index.entry(n.clone()).or_insert(i);
            }
            index
        });
        let i = *index.entry(name.to_string()).or_insert_with(|| {
            names.push(name.to_string());
            names.len() - 1
        });
        i64::try_from(i).unwrap_or(i64::MAX)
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
    /// says so stays, also an index to no set, which reads as none.
    pub(crate) fn set(&mut self, props: &mut E, style: &ParagraphStyle, base: &[Option<&E>]) {
        let inherited = |key: &str| base.iter().flatten().find_map(|b| b.get(key));
        let inherits = |key: &str| inherited(key).is_some();
        let (kinsoku, mojikumi) = self.of(|key| props.get(key).or_else(|| inherited(key)));
        if kinsoku != style.kinsoku {
            if style.kinsoku == Kinsoku::None && !inherits("Kinsoku") {
                remove(props, "Kinsoku");
            } else {
                props.set("Kinsoku", E::Int(self.kinsoku.index_of(kinsoku_name(&style.kinsoku, false), &KINSOKU_SETS)));
            }
        }
        if mojikumi != style.mojikumi {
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
            // Indices are into the first dictionary's list: a shorter copy is brought to its length first.
            entries.truncate(list.file);
            for name in list.names.iter().skip(entries.len()) {
                entries.push(E::Dict(vec![(name_key.into(), E::String(name.clone()))]));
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
}

impl Txt2Sets {
    pub(super) fn read(block: Option<&E>) -> Self {
        let list = |key: &str| {
            let sets = block.and_then(|b| b.path(&["0", key, "0"])).and_then(E::as_array).unwrap_or_default();
            let order = block.and_then(|b| b.path(&["0", key, "1"])).and_then(E::as_array).unwrap_or_default();
            let at = |o: &E| o.get("0").and_then(E::as_i64).and_then(|i| usize::try_from(i).ok());
            Names::new(order.iter().map(|o| at(o).and_then(|i| sets.get(i))?.path(&["0", "0"]).and_then(E::as_str)))
        };
        Self { kinsoku: list("4"), mojikumi: list("3") }
    }

    /// The sets the paragraph run `run` says; `None` for one it leaves open (no key, or an index to no set).
    fn of(&self, run: &E) -> (Option<Kinsoku>, Option<Mojikumi>) {
        let props = run.path(&["0", "0", "5"]);
        let named = |key: &str, list: &Names| match props.and_then(|p| p.get(key))? {
            E::Name(n) if n == "nil" => Some(NONE.to_string()),
            index => list.at(index).map(str::to_string),
        };
        (named("27", &self.kinsoku).map(|n| kinsoku_named(&n)), named("28", &self.mojikumi).map(|n| mojikumi_named(&n)))
    }

    /// Sets the paragraph runs of the text model `model` to `layer`'s sets. A run that says them already stays.
    pub(super) fn set(&mut self, model: &mut E, layer: &TextLayer) {
        let paragraphs = layer.paragraph_runs();
        let text = format!("{}\r", layer.text.replace('\n', "\r"));
        let Some(E::Array(runs)) = model.get_mut("5").and_then(|p| p.get_mut("0")) else { return };
        let lens = run_lengths(runs, &text);
        let (mut at, mut next, mut end) = (0usize, 0usize, 0usize);
        for (run, len) in runs.iter_mut().zip(lens) {
            // The paragraph the run starts in; the last one also has the empty text after it.
            while end <= at && next < paragraphs.len() {
                end = end.saturating_add(paragraphs.get(next).map_or(0, |p| p.len));
                next += 1;
            }
            at = at.saturating_add(len);
            let Some(style) = next.checked_sub(1).and_then(|i| paragraphs.get(i)).map(|p| &p.style) else { return };
            let (kinsoku, mojikumi) = self.of(run);
            if kinsoku.unwrap_or_default() != style.kinsoku {
                let index = match &style.kinsoku {
                    Kinsoku::None => E::Name("nil".into()),
                    set => E::Int(self.kinsoku.index_of(kinsoku_name(set, true), &[NONE])),
                };
                set_property(run, "27", index);
            }
            if mojikumi.unwrap_or_default() != style.mojikumi {
                let index = match &style.mojikumi {
                    Mojikumi::None => E::Name("nil".into()),
                    set => E::Int(self.mojikumi.index_of(mojikumi_name(set), &[])),
                };
                set_property(run, "28", index);
            }
        }
    }

    /// Writes the lists that got new names into `block`.
    pub(super) fn store(&self, block: &mut E) {
        for (key, list) in [("4", &self.kinsoku), ("3", &self.mojikumi)] {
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
                resources.set(key, E::Dict(vec![("0".into(), E::Array(sets)), ("1".into(), E::Array(order))]));
            }
        }
    }

    /// Gives `layer` the sets that the paragraph runs `runs` of the engine text `text` say. A paragraph run of the layer
    /// is split at a paragraph where they change inside it.
    pub(super) fn apply(&self, layer: &mut TextLayer, text: &str, runs: &[E]) {
        let mut starts = Vec::with_capacity(runs.len());
        let mut at = 0usize;
        for (run, len) in runs.iter().zip(run_lengths(runs, text)) {
            starts.push((at, self.of(run)));
            at = at.saturating_add(len);
        }
        let mut out: Vec<ParagraphRun> = Vec::with_capacity(layer.paragraphs.len());
        let (mut at, mut next) = (0usize, 0usize);
        for paragraph in std::mem::take(&mut layer.paragraphs) {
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
}

/// The byte lengths in the engine text `text` of the `Txt2` paragraph runs `runs` (`/1`, UTF-16 units).
fn run_lengths(runs: &[E], text: &str) -> Vec<usize> {
    utf16_to_byte_lengths(text, &runs.iter().map(|r| r.get("1").and_then(E::as_f64).unwrap_or(0.0)).collect::<Vec<_>>())
}

/// A `Txt2` paragraph run of `len` UTF-16 units without a set.
pub(super) fn paragraph_run(len: i64) -> E {
    let mut run = E::Dict(vec![("1".into(), E::Int(len))]);
    for key in ["27", "28"] {
        set_property(&mut run, key, E::Name("nil".into()));
    }
    run
}

/// Sets `key` in the properties (`/0 /0 /5`) of the `Txt2` paragraph run `run`, making the dictionaries it lacks.
fn set_property(run: &mut E, key: &str, value: E) {
    let mut at = run;
    for (depth, step) in ["0", "0", "5"].into_iter().enumerate() {
        if !matches!(at.get(step), Some(E::Dict(_))) {
            // The sheet of a run (`/0 /0`) starts with its name.
            at.set(step, if depth == 1 { E::Dict(vec![("0".into(), E::String(String::new()))]) } else { E::dict() });
        }
        let Some(inner) = at.get_mut(step) else { return };
        at = inner;
    }
    at.set(key, value);
}

/// Whether only `Txt2` can tell the reference about a set of `layer`: it takes no kinsoku from EngineData.
pub(super) fn needs_txt2(layer: &TextLayer) -> bool {
    layer.paragraphs.iter().any(|p| p.style.kinsoku != Kinsoku::None)
}

#[cfg(test)]
#[path = "kinsoku_mojikumi_tests.rs"]
mod kinsoku_mojikumi_tests;
