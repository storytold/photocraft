//! Character and paragraph styles ⇄ the PSD text engine's style sheets (see
//! `photocraft_text::psd_styles`). Import merges the named sheets of every type layer into the
//! document's [`TextStyles`] by name and sets the runs' style references; export rewrites each
//! type layer's sheets from the document's styles. Files without named styles are left as they
//! are (byte-exact).

use std::collections::HashMap;

use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef, diff_attrs};
use photocraft_doc::{Document, LayerContent, LayerId, TextLayer, TextStyles};

use crate::IoError;

/// Builds `doc.text_styles` from the type layers' engine data and links the runs.
pub fn import(doc: &mut Document) -> Vec<String> {
    let mut warnings = Vec::new();
    let dpi = doc.resolution_dpi;
    let mut styles = std::mem::take(&mut doc.text_styles);
    let mut char_ids: HashMap<String, u32> = styles.character.iter().map(|d| (d.name.clone(), d.id)).collect();
    let mut para_ids: HashMap<String, u32> = styles.paragraph.iter().map(|d| (d.name.clone(), d.id)).collect();
    let ids: Vec<LayerId> = doc.walk().into_iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Text(_))).map(|(_, _, l)| l.id).collect();
    for id in ids {
        let Some(LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) else { continue };
        let Some(raw) = t.psd_raw.clone() else { continue };
        if !photocraft_text::psd_styles::has_named_sheets(&raw) {
            continue;
        }
        let Some(sh) = photocraft_text::psd_styles::read_style_sheets(&raw, dpi) else { continue };
        let cmap = merge_character_sheets(&sh, &mut styles, &mut char_ids, &mut warnings);
        let mut pmap: HashMap<usize, u32> = HashMap::new();
        for (((ix, name, p, cs), para_set), char_set) in sh.para_sheets.iter().zip(&sh.para_attrs).zip(&sh.para_char_attrs) {
            let id = if let Some(id) = para_ids.get(name).copied() {
                id
            } else {
                let Some(id) = styles.next_para_id() else {
                    warnings.push(format!("paragraph style {:?} was not imported: style id space exhausted", name));
                    continue;
                };
                let mut char_attrs = char_set.clone().or_else(|| cs.as_ref().map(|c| diff_attrs(c, &sh.normal_char))).unwrap_or_default();
                char_attrs.remove("postscript_name");
                let para_attrs = para_set.clone().unwrap_or_else(|| diff_attrs(p, &sh.normal_para));
                styles.paragraph.push(ParagraphStyleDef { id, name: name.clone(), para_attrs, char_attrs });
                para_ids.insert(name.clone(), id);
                id
            };
            pmap.insert(*ix, id);
        }
        link(t, &sh, &cmap, &pmap);
    }
    doc.text_styles = styles;
    warnings
}

/// Adds the named character sheets of one type layer to `styles`, a name already there keeping its style. Returns
/// each sheet's style id by its index in the layer's set.
fn merge_character_sheets(
    sh: &photocraft_text::psd_styles::PsdStyleSheets,
    styles: &mut TextStyles,
    ids: &mut HashMap<String, u32>,
    warnings: &mut Vec<String>,
) -> HashMap<usize, u32> {
    let mut map = HashMap::new();
    for ((ix, name, st), set) in sh.char_sheets.iter().zip(&sh.char_attrs) {
        let id = if let Some(id) = ids.get(name).copied() {
            id
        } else {
            let Some(id) = styles.next_char_id() else {
                warnings.push(format!("character style {name:?} was not imported: style id space exhausted"));
                continue;
            };
            let mut attrs = set.clone().unwrap_or_else(|| diff_attrs(st, &sh.normal_char));
            attrs.remove("postscript_name");
            styles.character.push(CharacterStyleDef { id, name: name.clone(), attrs });
            ids.insert(name.clone(), id);
            id
        };
        map.insert(*ix, id);
    }
    map
}

/// The character styles of the PSD or PSB file at `path`, as [`character_styles_in`] reads them. The pixels stay
/// unread, so a large file costs no more than its layer records.
#[cfg(any(unix, windows))]
pub fn character_styles_of_file(path: &std::path::Path) -> Result<Vec<CharacterStyleDef>, IoError> {
    let read_failed = |e: std::io::Error| IoError::Read(e.to_string());
    let (file, _) = photocraft_format::read::open_regular_file(path).map_err(read_failed)?;
    character_styles_in(craft_psd::Source::new(craft_psd::FileSource::new(file).map_err(read_failed)?))
}

/// The character styles of a PSD or PSB file's bytes, as [`character_styles_in`] reads them.
pub fn character_styles_of_bytes(bytes: Vec<u8>) -> Result<Vec<CharacterStyleDef>, IoError> {
    character_styles_in(craft_psd::Source::new(bytes))
}

/// The named character styles a PSD or PSB holds, in its order: the ones opening it would give the document. A file
/// without any gives an empty list.
fn character_styles_in(source: craft_psd::Source) -> Result<Vec<CharacterStyleDef>, IoError> {
    // Embedded smart objects can be most of a file and hold no styles of it: they stay unread too.
    let linked = |key: &[u8; 4], _| matches!(key, b"lnk2" | b"lnk3" | b"lnkD");
    let (file, _) = craft_psd::PsdFile::from_source_deferring(source, linked, |_| Ok(false), |_| false)?;
    // The document's resolution as the importer takes it: below 1 ppi the field is not a usable one.
    let dpi = file.resolution().map(|r| r.h_res()).filter(|x| x.is_finite() && *x >= 1.0).map_or(72.0, |x| x as f32);
    let (mut styles, mut ids, mut warnings) = (TextStyles::default(), HashMap::new(), Vec::new());
    // As in the import, a record with an adjustment's data is that adjustment, whatever type data it has.
    let is_adjustment = |layer: &craft_psd::LayerRecord| crate::adjust_map::ADJUSTMENT_KEYS.into_iter().any(|k| layer.block(k).is_some());
    for block in file.layers().iter().filter(|layer| !is_adjustment(layer)).filter_map(|layer| layer.block(b"TySh")) {
        if photocraft_text::psd_styles::has_named_sheets(&block.data)
            && crate::psd_import::text_layer_of(block, dpi).is_some()
            && let Some(sheets) = photocraft_text::psd_styles::read_style_sheets(&block.data, dpi)
        {
            merge_character_sheets(&sheets, &mut styles, &mut ids, &mut warnings);
        }
    }
    Ok(styles.character)
}

fn link(t: &mut TextLayer, sh: &photocraft_text::psd_styles::PsdStyleSheets, cmap: &HashMap<usize, u32>, pmap: &HashMap<usize, u32>) {
    let (run_char, run_char_lens, run_para, run_para_lens) = (&sh.run_char, &sh.run_char_lens, &sh.run_para, &sh.run_para_lens);
    if run_char_lens.len() == run_char.len() && !run_char.is_empty() {
        // Each model run takes the sheet of the `StyleRun` entry its first character is in.
        let (mut off, mut i, mut end) = (0usize, 0usize, run_char_lens.first().copied().unwrap_or(0));
        for r in t.runs.iter_mut() {
            while off >= end && i + 1 < run_char_lens.len() {
                i += 1;
                end = end.saturating_add(run_char_lens.get(i).copied().unwrap_or(0));
            }
            r.style.style_sheet = run_char.get(i).copied().flatten().and_then(|i| cmap.get(&i).copied());
            off = off.saturating_add(r.len);
        }
    } else if t.runs.len() == run_char.len() {
        for (r, ix) in t.runs.iter_mut().zip(run_char) {
            r.style.style_sheet = ix.and_then(|i| cmap.get(&i).copied());
        }
    }
    if !run_para_lens.is_empty() && run_para_lens.len() <= run_para.len() {
        // Each paragraph run takes the sheet of the `ParagraphRun` entry it starts in, as above; an entry past the text
        // has no length.
        let (mut off, mut i, mut end) = (0usize, 0usize, run_para_lens.first().copied().unwrap_or(0));
        for r in t.paragraphs.iter_mut() {
            while off >= end && i + 1 < run_para_lens.len() {
                i += 1;
                end = end.saturating_add(run_para_lens.get(i).copied().unwrap_or(0));
            }
            r.style.style_sheet = run_para.get(i).copied().flatten().and_then(|i| pmap.get(&i).copied());
            off = off.saturating_add(r.len);
        }
    } else if t.paragraphs.len() == run_para.len() {
        for (r, ix) in t.paragraphs.iter_mut().zip(run_para) {
            r.style.style_sheet = ix.and_then(|i| pmap.get(&i).copied());
        }
    }
}

/// The `TySh` data to write for a type layer, with its style sheets regenerated from
/// `styles`; None when neither the document nor the data has named styles (write as is).
pub fn export_tysh(data: &[u8], t: &TextLayer, styles: &TextStyles, dpi: f32) -> Option<Vec<u8>> {
    let named = !styles.character.is_empty() || !styles.paragraph.is_empty();
    if !named && !photocraft_text::psd_styles::has_named_sheets(data) {
        return None;
    }
    photocraft_text::psd_styles::write_style_sheets(data, t, styles, dpi)
}

/// Warnings for the named styles a PSD of `doc` leaves out: they are kept in the text data of the
/// type layers ([`export_tysh`]), so a document without one has no place for them (#27569).
/// `layered` is whether the file has a layer section: the Indexed, Bitmap and Multichannel
/// writers have none, so they write no type layer even when the document has one.
pub(crate) fn unsaved_style_warnings(doc: &Document, layered: bool) -> Vec<String> {
    let has_type_layer = doc.walk().into_iter().any(|(_, _, l)| matches!(l.content, LayerContent::Text(_)));
    if layered && has_type_layer {
        return Vec::new();
    }
    let why = if has_type_layer { "this color mode has no layers" } else { "this document has none" };
    [("character", doc.text_styles.character.is_empty()), ("paragraph", doc.text_styles.paragraph.is_empty())]
        .into_iter()
        .filter(|(_, none)| !none)
        .map(|(kind, _)| format!("{kind} styles were not saved: the file keeps them with its type layers, and {why}"))
        .collect()
}
