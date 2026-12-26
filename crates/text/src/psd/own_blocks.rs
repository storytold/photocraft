//! Type data that earlier PhotoCraft versions wrote without everything Photoshop needs (as the
//! author of #11296 found out in Photoshop 27), and its repair on the next save.
//!
//! A block counts as PhotoCraft's own only by what is in it: the exact dictionaries, with their
//! keys in the order this crate's writer sets them (Photoshop writes other keys, in another
//! order). A missing item alone never makes a block ours, so one that Photoshop or another program
//! wrote is kept byte for byte, whatever it lacks.

use craft_psd::descriptor::Value as D;

use super::build::{SCRIPT_SIZES, add_script_sizes};
use super::import::{TXT2_FEATURES, TXT2_STYLISTIC_SETS};
use super::{engine_data, parse_txt2, parse_tysh, write_tysh};
use crate::engine_data::{self as ed, Value as E};

/// Whether `v` is a dictionary with exactly `keys`, in that order.
fn has_keys(v: &E, keys: &[&str]) -> bool {
    matches!(v, E::Dict(items) if items.iter().map(|(k, _)| k.as_str()).eq(keys.iter().copied()))
}

/// The entries of `<< /key [ … ] >>`, a dictionary with nothing else in it.
fn only_list<'a>(v: &'a E, key: &str) -> Option<&'a [E]> {
    has_keys(v, &[key]).then(|| v.get(key).and_then(E::as_array)).flatten()
}

/// Whether the document `Txt2` block `data` is one PhotoCraft wrote from scratch before it gave
/// such blocks paragraph styles, style sheets and document settings. What such a block says of a layer (kerning mode, OpenType settings, type on a path) was read
/// into it when the file was opened, so a save writes a new block from the layers. Not carried
/// over is what the import passes by: an object no layer names, or one whose text is no longer
/// its layer's because another program changed the layer.
pub fn is_incomplete_own_txt2(data: &[u8]) -> bool {
    // Cheap for the usual large Photoshop block with another version or key order.
    if !data.starts_with(b"\n\n/98") {
        return false;
    }
    let Some(block) = parse_txt2(data) else { return false };
    own_txt2(&block).unwrap_or(false)
}

/// Two shapes: the first (until 2026-11-04) held only [`own_stub`] objects beside empty resources,
/// the later one frames, fonts and [`own_object`]s. An empty object stands for a number no layer
/// had, and alone tells nothing.
fn own_txt2(block: &E) -> Option<bool> {
    if !has_keys(block, &["98", "0", "1"]) || !has_keys(block.get("98")?, &["0"]) || block.path(&["98", "0"]) != Some(&E::Int(14)) {
        return Some(false);
    }
    let resources = block.get("0")?;
    let empty = |o: &E| has_keys(o, &[]);
    if empty(resources) {
        let objects = only_list(block.get("1")?, "1")?;
        return Some(objects.iter().all(|o| empty(o) || own_stub(o)) && !objects.iter().all(empty));
    }
    if !has_keys(resources, &["8", "1"]) {
        return Some(false);
    }
    let frames = only_list(resources.get("8")?, "0")?;
    let fonts = only_list(resources.get("1")?, "0")?;
    let objects = only_list(block.get("1")?, "1")?;
    Some(frames.iter().all(own_frame) && fonts.iter().all(own_font) && objects.iter().all(|o| empty(o) || own_object(o)) && !objects.iter().all(empty))
}

/// A frame for point type, or for a text box or type on a path as `psd_path` writes them.
fn own_frame(entry: &E) -> bool {
    let Some(frame) = entry.get("0").filter(|_| has_keys(entry, &["0"])) else { return false };
    if *entry == crate::psd_path::point_frame() {
        return true;
    }
    let Some(kind) = frame.get("2").filter(|_| has_keys(frame, &["1", "2"])) else { return false };
    // A path the import couldn't read (more segments than it takes) lives only in this block: a
    // new block, written from the layers, would lose it.
    let path = has_keys(kind, &["6", "0", "2"]) && crate::psd_path::read_shape(frame).is_ok();
    let text_box = has_keys(kind, &["0", "6", "11"]) && kind.get("11").is_some_and(|k| has_keys(k, &["4", "18", "22"]));
    path || text_box
}

fn own_font(entry: &E) -> bool {
    has_keys(entry, &["0"]) && entry.get("0").is_some_and(|f| has_keys(f, &["99", "0"]) && f.get("0").is_some_and(|f| has_keys(f, &["0", "2"])))
}

/// `<< /0 << /0 text /5 paragraph runs /6 style runs >> /1 << /0 [ << /0 frame >> ] >> >>`, every
/// paragraph run without a style.
fn own_object(object: &E) -> bool {
    let (Some(model), Some(view)) = (object.get("0"), object.get("1")) else { return false };
    let runs = |key: &str| model.get(key).and_then(|r| only_list(r, "0")).filter(|r| !r.is_empty());
    let run = |r: &E| has_keys(r, &["0", "1"]);
    has_keys(object, &["0", "1"])
        && has_keys(model, &["0", "5", "6"])
        && only_list(view, "0").is_some_and(|f| matches!(f, [f] if has_keys(f, &["0"])))
        && runs("5").is_some_and(|p| p.iter().all(|r| run(r) && r.get("0").is_some_and(|s| has_keys(s, &[]))))
        && runs("6").is_some_and(|s| s.iter().all(|r| run(r) && r.get("0").is_some_and(own_style)))
}

/// `<< /0 << /0 text /6 runs >> >>`: a text and its kerning modes (`/0 0 /11 mode`), nothing else.
/// We know of no other program that writes such an object.
fn own_stub(object: &E) -> bool {
    let run = |r: &E| {
        let data = r.path(&["0", "0"]);
        let style = data.and_then(|d| d.get("6"));
        has_keys(r, &["0", "1"])
            && r.get("0").is_some_and(|s| has_keys(s, &["0"]))
            && data.is_some_and(|d| has_keys(d, &["0", "6"]) && d.get("0").and_then(E::as_str) == Some(""))
            && style.is_some_and(|s| has_keys(s, &["0", "11"]) && s.get("0") == Some(&E::Int(0)) && matches!(s.get("11"), Some(E::Int(0..=2))))
    };
    has_keys(object, &["0"])
        && object.get("0").is_some_and(|model| {
            has_keys(model, &["0", "6"])
                && model.get("0").and_then(E::as_str).is_some_and(|t| t.ends_with('\r'))
                && model.get("6").and_then(|r| only_list(r, "0")).is_some_and(|runs| !runs.is_empty() && runs.iter().all(run))
        })
}

/// `<< /0 << /0 () /6 style >> >>`, the style's keys in the order `txt2_style_runs` adds them to
/// its base (`/0 /11 /53`, then `/1` to `/8`, then the OpenType settings).
fn own_style(style: &E) -> bool {
    let Some(E::Dict(items)) = style.path(&["0", "6"]) else { return false };
    let keys = || items.iter().map(|(k, _)| k.as_str());
    let named = ["0", "11", "53", "1", "2", "3", "4", "5", "6", "7", "8"];
    let opentype: Vec<&str> = TXT2_FEATURES.iter().map(|(k, _)| *k).chain([TXT2_STYLISTIC_SETS]).collect();
    has_keys(style, &["0"])
        && style.get("0").is_some_and(|s| has_keys(s, &["0", "6"]))
        && keys().take(named.len()).eq(named)
        && keys().skip(named.len()).eq(opentype)
        && style.path(&["0", "6", "53"]).is_some_and(|p| has_keys(p, &["99", "0"]) && p.get("0").is_some_and(|p| has_keys(p, &["0", "1"])))
}

/// `tysh` with the superscript, subscript and small caps sizes added, when it is a type layer
/// PhotoCraft made from scratch before it wrote them (see [`add_script_sizes`]); `None` for any
/// other block.
pub fn complete_own_tysh(tysh: &[u8]) -> Option<Vec<u8>> {
    let (key, _) = SCRIPT_SIZES[0];
    if tysh.windows(key.len()).any(|w| w == key.as_bytes()) {
        return None;
    }
    let mut block = parse_tysh(tysh)?;
    let mut data = engine_data(&block.text).filter(own_engine_data)?;
    for resources in ["ResourceDict", "DocumentResources"] {
        add_script_sizes(data.get_mut(resources)?);
    }
    let (_, value) = block.text.items.iter_mut().find(|(k, _)| k.is("EngineData"))?;
    *value = D::RawData(ed::write(&data));
    write_tysh(&block)
}

fn own_engine_data(data: &E) -> bool {
    let engine = ["Editor", "ParagraphRun", "StyleRun", "AntiAlias", "UseFractionalGlyphWidths", "Rendered"];
    let resources = ["FontSet", "StyleSheetSet", "ParagraphSheetSet", "TheNormalStyleSheet", "TheNormalParagraphSheet"];
    let runs = ["RunArray", "RunLengthArray", "IsJoinable"];
    has_keys(data, &["EngineDict", "ResourceDict", "DocumentResources"])
        && data.get("EngineDict").is_some_and(|e| {
            has_keys(e, &engine)
                && e.get("Editor").is_some_and(|t| has_keys(t, &["Text"]))
                && ["ParagraphRun", "StyleRun"].iter().all(|r| e.get(r).is_some_and(|r| has_keys(r, &runs)))
                && e.get("Rendered").is_some_and(|r| has_keys(r, &["Version", "Shapes"]))
        })
        && ["ResourceDict", "DocumentResources"].iter().all(|r| data.get(r).is_some_and(|r| has_keys(r, &resources)))
}
