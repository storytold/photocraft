//! Save for Web on the framework's `HostedSaveForWeb`: the dialog keeps the settings and asks for
//! pictures; this file encodes them (`web_cmds`), answers the colour and path requests, and runs
//! the engine's `file.export.saveForWebLegacy` at OK.

use std::sync::Arc;

use craft::behavior::PixelSize;
use craft::ui::dialog::{DialogId, DialogResult, StackDialog};
use craft::ui::patterns::form_dialogs::{
    Animation, ColorTable, ColorTableEdit, Dither, HostedSaveForWeb, Resample, SaveForWebOptions, SaveForWebResult, TableMarks, TableOrder, WantedVariant,
    WebFormat, WebMetadata, WebPreset, WebSlice, WebSlices, WebVariant,
};
use craft::ui::runtime::env::Label;
use egui::load::SizedTexture;
use photocraft_doc::DocId;
use photocraft_engine::web_cmds::{self, WebSettings};
use serde_json::{Value, json};

use super::{PhotocraftApp, web_preview};

/// The engine's name of each format; the one table `options_of` and `params_of` share.
const WEB_FORMATS: [(WebFormat, &str); 6] = [
    (WebFormat::Gif, "gif"),
    (WebFormat::Png8, "png8"),
    (WebFormat::Png24, "png24"),
    (WebFormat::Jpeg, "jpeg"),
    (WebFormat::WebP, "webp"),
    (WebFormat::Wbmp, "wbmp"),
];
const PALETTES: [(ColorTable, &str); 5] = [
    (ColorTable::Perceptual, "perceptual"),
    (ColorTable::Selective, "selective"),
    (ColorTable::Adaptive, "adaptive"),
    (ColorTable::Restrictive, "restrictive"),
    (ColorTable::Exact, "exact"),
];
const DITHERS: [(Dither, &str); 4] = [(Dither::None, "none"), (Dither::Diffusion, "diffusion"), (Dither::Pattern, "pattern"), (Dither::Noise, "noise")];
const METADATA: [(WebMetadata, &str); 4] =
    [(WebMetadata::None, "none"), (WebMetadata::Copyright, "copyright"), (WebMetadata::CopyrightAndContact, "copyrightAndContact"), (WebMetadata::All, "all")];
/// The five methods Photoshop's Save for Web lists; the dialog offers no others.
const RESAMPLES: [(Resample, &str); 5] = [
    (Resample::NearestNeighbor, "nearest"),
    (Resample::Bilinear, "bilinear"),
    (Resample::Bicubic, "bicubic"),
    (Resample::BicubicSmoother, "bicubicSmoother"),
    (Resample::BicubicSharper, "bicubicSharper"),
];

pub(super) const WEB_COMMAND: &str = "file.export.saveForWebLegacy";

fn name_of<T: Copy + PartialEq>(table: &[(T, &'static str)], value: T) -> &'static str {
    table.iter().find(|(v, _)| *v == value).map_or(table[0].1, |(_, n)| n)
}

fn by_name<T: Copy>(table: &[(T, &str)], name: &str) -> Option<T> {
    table.iter().find(|(_, n)| *n == name).map(|(v, _)| *v)
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

pub(super) fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// State of the open Save for Web dialog: its source document and colour-table edits. The dialog names
/// colours by value; the engine edits palette entries by index, so the edits become a `colorTable` (without the deleted
/// colours, with the locked, added or loaded ones, in the chosen order) and `colorTableEdits` (shifted colours replaced,
/// transparent ones mapped to transparent) over the palette each encode indexes with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebTable {
    /// The dialog the edits belong to.
    dialog: Option<DialogId>,
    /// The document the user opened Save for Web for, independent of the focused window.
    source: Option<DocId>,
    /// Each shifted colour and the colour it becomes, in the order they were shifted.
    shifted: Vec<([u8; 3], [u8; 3])>,
    /// Locked colours: they stay in the table when the generated palette changes or lacks them.
    locked: Vec<[u8; 3]>,
    /// Colours mapped to transparent.
    transparent: Vec<[u8; 3]>,
    /// Colours deleted from the table: their pixels take the nearest colour left.
    deleted: Vec<[u8; 3]>,
    /// Colours New Color added, in the order they were added.
    added: Vec<[u8; 3]>,
    /// The colours Load Color Table… made the table, in place of the generated palette.
    loaded: Option<Vec<[u8; 3]>>,
    /// The order the table is sorted in.
    order: TableOrder,
    /// The panes last asked for, encoded again when the table changes.
    wanted: Vec<WantedVariant>,
    /// The table changed outside [`take`] (a loaded file): the panes encode again on the next pass.
    refresh: bool,
}

impl WebTable {
    /// Applies the edits of dialog `id`, each with the colours it applies to; a table of another dialog starts empty.
    /// New Color adds `new_color`. Returns whether the table changed. Save and Load are the host's file requests and
    /// change nothing here.
    pub(super) fn apply(&mut self, id: DialogId, edits: impl IntoIterator<Item = (ColorTableEdit, Vec<[u8; 3]>)>, new_color: [u8; 3]) -> bool {
        if self.dialog != Some(id) {
            *self = WebTable { dialog: Some(id), ..Default::default() };
        }
        let before = self.clone();
        for (edit, colors) in edits {
            let without = |list: &mut Vec<[u8; 3]>| list.retain(|color| !colors.contains(color));
            match edit {
                ColorTableEdit::Shift(to) => colors.iter().for_each(|from| self.shift(*from, to)),
                ColorTableEdit::WebShift => colors.iter().for_each(|from| self.shift(*from, web_safe(*from))),
                ColorTableEdit::Unshift => self.shifted.retain(|(from, _)| !colors.contains(from)),
                ColorTableEdit::UnshiftAll => self.shifted.clear(),
                ColorTableEdit::Lock => add_new(&mut self.locked, &colors),
                ColorTableEdit::Unlock => without(&mut self.locked),
                ColorTableEdit::UnlockAll => self.locked.clear(),
                ColorTableEdit::Transparent => add_new(&mut self.transparent, &colors),
                ColorTableEdit::Unmap => without(&mut self.transparent),
                ColorTableEdit::UnmapAll => self.transparent.clear(),
                ColorTableEdit::Delete => {
                    without(&mut self.added);
                    without(&mut self.locked);
                    without(&mut self.transparent);
                    self.shifted.retain(|(from, _)| !colors.contains(from));
                    add_new(&mut self.deleted, &colors);
                }
                ColorTableEdit::New => {
                    self.deleted.retain(|color| *color != new_color);
                    add_new(&mut self.added, &[new_color]);
                }
                ColorTableEdit::Sort(order) => self.order = order,
                // The generated table comes back; locked colours stay, as locking is for.
                ColorTableEdit::Restore => {
                    let locked = std::mem::take(&mut self.locked);
                    let wanted = std::mem::take(&mut self.wanted);
                    *self = WebTable { dialog: self.dialog, source: self.source, locked, wanted, ..Default::default() };
                }
                _ => {}
            }
        }
        *self != before
    }

    /// Makes `colors` the table of dialog `id`, in place of the generated palette, dropping the other edits. The file's
    /// `transparent` colour, when it names one, is mapped to transparent.
    pub(super) fn load(&mut self, id: DialogId, colors: Vec<[u8; 3]>, transparent: Option<[u8; 3]>) {
        if self.dialog != Some(id) {
            return;
        }
        let wanted = std::mem::take(&mut self.wanted);
        let transparent = transparent.into_iter().collect();
        *self = WebTable { dialog: self.dialog, source: self.source, loaded: Some(colors), transparent, wanted, refresh: true, ..Default::default() };
    }

    fn shift(&mut self, from: [u8; 3], to: [u8; 3]) {
        self.shifted.retain(|(shifted, _)| *shifted != from);
        if from != to {
            self.shifted.push((from, to));
        }
    }

    /// The marks the dialog's table shows.
    fn marks(&self) -> TableMarks {
        let mut marks = TableMarks::default();
        marks.shifted = self.shifted.clone();
        marks.locked = self.locked.clone();
        marks.transparent = self.transparent.clone();
        marks.order = self.order;
        marks
    }

    /// The shifts of dialog `id`; none for another dialog.
    pub(super) fn of(&self, id: DialogId) -> &[([u8; 3], [u8; 3])] {
        if self.dialog == Some(id) { &self.shifted } else { &[] }
    }

    /// Whether the encode's palette differs from the generated one: colours deleted, added, locked, mapped to
    /// transparent or loaded, or a sort order. A transparent colour reshapes too, as it takes away the entry its
    /// transparent index needs (`room`), so the preview and the file keep the same table.
    pub(super) fn reshapes(&self) -> bool {
        !self.deleted.is_empty()
            || !self.added.is_empty()
            || !self.locked.is_empty()
            || !self.transparent.is_empty()
            || self.loaded.is_some()
            || self.order != TableOrder::Unsorted
    }

    /// The table an encode uses for the `generated` palette, whose entries `uses` pixels each: the loaded colours or
    /// `generated`, without the deleted colours, with the locked and added colours it lacks, in the table's order, at
    /// most `room` entries. The locked, added and transparent colours keep their place when the table is full: the other
    /// colours give way. A table never ends up empty: when every colour was deleted, the one deleted last stays.
    pub(super) fn table(&self, generated: &[[u8; 3]], uses: &[usize], room: usize) -> Vec<[u8; 3]> {
        let base = self.loaded.as_deref().unwrap_or(generated);
        // The colours that keep a place when the table is full: the locked and added ones, and the transparent ones the
        // base holds (a mapping the user made must not be cut away).
        let mut pinned: Vec<[u8; 3]> = Vec::new();
        for color in self.locked.iter().chain(&self.added).chain(self.transparent.iter().filter(|color| base.contains(color))) {
            if !self.deleted.contains(color) && !pinned.contains(color) {
                pinned.push(*color);
            }
        }
        let mut free = room.saturating_sub(pinned.len());
        let mut table: Vec<[u8; 3]> = Vec::new();
        for color in base {
            if self.deleted.contains(color) || table.contains(color) {
                continue;
            }
            if pinned.contains(color) {
                table.push(*color);
            } else if free > 0 {
                free -= 1;
                table.push(*color);
            }
        }
        // The locked and added colours the base lacks follow it.
        for color in &pinned {
            if !table.contains(color) {
                table.push(*color);
            }
        }
        table.truncate(room);
        if table.is_empty()
            && let Some(last) = self.deleted.iter().rev().find(|color| base.contains(color))
        {
            table.push(*last);
        }
        let popularity = |color: &[u8; 3]| -> usize { generated.iter().zip(uses).filter(|(entry, _)| *entry == color).map(|(_, n)| *n).sum() };
        match self.order {
            TableOrder::Hue => table.sort_by(|a, b| hue(*a).total_cmp(&hue(*b))),
            TableOrder::Luminance => table.sort_by(|a, b| luminance(*a).total_cmp(&luminance(*b))),
            TableOrder::Popularity => table.sort_by_key(|color| std::cmp::Reverse(popularity(color))),
            _ => {}
        }
        table
    }

    /// The engine's `colorTableEdits` over `palette`: the shifted colours' entries replaced, the transparent colours'
    /// entries mapped to transparent.
    pub(super) fn edits(&self, palette: &[[u8; 3]]) -> serde_json::Map<String, Value> {
        let mut edits = shift_edits(palette, &self.shifted);
        for (at, color) in palette.iter().enumerate() {
            if self.transparent.contains(color) {
                edits.insert(at.to_string(), json!("transparent"));
            }
        }
        edits
    }

    /// The entries of `palette` mapped to transparent, as `colorTableEdits`.
    fn transparent_edits(&self, palette: &[[u8; 3]]) -> serde_json::Map<String, Value> {
        self.edits(palette).into_iter().filter(|(_, value)| value.as_str() == Some("transparent")).collect()
    }

    /// `palette` as the file holds it, for Save Color Table: the shifted colours' entries replaced, as [`WebTable::edits`]
    /// replaces them, and the indices of the entries mapped to transparent (whose colour stays).
    fn saved(&self, palette: &[[u8; 3]]) -> (Vec<[u8; 3]>, Vec<usize>) {
        let mut transparent = Vec::new();
        let colors = palette
            .iter()
            .enumerate()
            .map(|(at, color)| {
                if self.transparent.contains(color) {
                    transparent.push(at);
                    *color
                } else {
                    self.shifted.iter().find(|(from, _)| from == color).map_or(*color, |(_, to)| *to)
                }
            })
            .collect();
        (colors, transparent)
    }

    /// The most entries a table of options `transparency` holds: one index is kept for transparency.
    fn room(&self, transparency: bool) -> usize {
        if transparency || !self.transparent.is_empty() { 255 } else { 256 }
    }
}

/// Appends to `list` the colours of `colors` it does not hold yet.
fn add_new(list: &mut Vec<[u8; 3]>, colors: &[[u8; 3]]) {
    for color in colors {
        if !list.contains(color) {
            list.push(*color);
        }
    }
}

/// The hue of `rgb` in degrees; a grey sorts before every hue.
fn hue(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(f32::from);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let span = max - min;
    if span == 0.0 {
        return -1.0;
    }
    let sector = if max == r {
        ((g - b) / span).rem_euclid(6.0)
    } else if max == g {
        (b - r) / span + 2.0
    } else {
        (r - g) / span + 4.0
    };
    sector * 60.0
}

/// The luma of `rgb` (Rec. 601 weights).
fn luminance(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(f32::from);
    0.299 * r + 0.587 * g + 0.114 * b
}

/// The palette of `p`'s `colorTable`, when it has one.
fn palette_of(p: &Value) -> Option<Vec<[u8; 3]>> {
    p.get("colorTable").and_then(Value::as_array).map(|table| table.iter().filter_map(|c| c.as_str().and_then(parse_hex)).collect())
}

/// `colors` as the engine's `colorTable`.
fn table_json(colors: &[[u8; 3]]) -> Value {
    json!(colors.iter().map(|c| hex(*c)).collect::<Vec<_>>())
}

/// The nearest web-safe colour: each channel on the nearest multiple of 51.
fn web_safe(rgb: [u8; 3]) -> [u8; 3] {
    rgb.map(|v| ((f32::from(v) / 51.0).round() * 51.0) as u8)
}

/// The engine's `colorTableEdits` for `shifted` over `palette`: every entry holding a shifted colour, by index.
pub(super) fn shift_edits(palette: &[[u8; 3]], shifted: &[([u8; 3], [u8; 3])]) -> serde_json::Map<String, Value> {
    palette
        .iter()
        .enumerate()
        .filter_map(|(at, color)| shifted.iter().find(|(from, _)| from == color).map(|(_, to)| (at.to_string(), json!(hex(*to)))))
        .collect()
}

/// The dialog's options for engine parameters: remembered ones, a preset's, or the last export's. Keys the
/// parameters lack keep the dialog's defaults.
pub(super) fn options_of(p: &Value) -> SaveForWebOptions {
    let mut o = SaveForWebOptions::default();
    let text = |k: &str| p.get(k).and_then(Value::as_str);
    let num = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
    let flag = |k: &str| p.get(k).and_then(Value::as_bool);
    if let Some(v) = text("format").and_then(|n| by_name(&WEB_FORMATS, n)) {
        o.format = v;
    }
    if let Some(v) = num("quality") {
        o.quality = v.round().clamp(0.0, 100.0) as u8;
    }
    if let Some(v) = text("palette").and_then(|n| by_name(&PALETTES, n)) {
        o.color_table = v;
    }
    if let Some(v) = num("colors") {
        o.colors = v.round().clamp(2.0, 256.0) as u16;
    }
    if let Some(v) = text("dither").and_then(|n| by_name(&DITHERS, n)) {
        o.dither = v;
    }
    if let Some(v) = num("ditherAmount") {
        o.dither_amount = v.round().clamp(0.0, 100.0) as u8;
    }
    if let Some(v) = num("webSnap") {
        o.web_snap = v.round().clamp(0.0, 100.0) as u8;
    }
    o.transparency = flag("transparency").unwrap_or(o.transparency);
    o.interlaced = flag("interlaced").unwrap_or(o.interlaced);
    o.progressive = flag("progressive").unwrap_or(o.progressive);
    o.optimized = flag("optimized").unwrap_or(o.optimized);
    o.lossless = flag("lossless").unwrap_or(o.lossless);
    o.embed_profile = flag("embedIcc").unwrap_or(o.embed_profile);
    o.convert_srgb = flag("convertToSrgb").unwrap_or(o.convert_srgb);
    o.html = flag("html").unwrap_or(o.html);
    if let Some(m) = text("matte").and_then(parse_hex) {
        o.matte = m;
    }
    if let Some(v) = text("metadata").and_then(|n| by_name(&METADATA, n)) {
        o.metadata = v;
    }
    if let Some(v) = num("percent").filter(|v| *v > 0.0) {
        o.percent = v;
    }
    if let Some(v) = text("resample").and_then(|n| by_name(&RESAMPLES, n)) {
        o.resample = v;
    }
    o.slices = match text("slices") {
        Some("user") => WebSlices::User,
        Some("selected") => {
            let numbers =
                p.get("numbers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).filter_map(|n| u32::try_from(n).ok()).collect());
            WebSlices::Selected(numbers.unwrap_or_default())
        }
        _ => WebSlices::All,
    };
    o
}

/// The engine parameters of `o`. An exact size typed in the dialog (`o.size`, with Constrain Proportions on or off) is
/// sent as `width` and `height`, which replace `percent`. A document with slices adds the slice choice, its numbers and
/// `html`.
pub(super) fn params_of(o: &SaveForWebOptions, has_slices: bool) -> Value {
    let mut p = json!({
        "format": name_of(&WEB_FORMATS, o.format),
        "quality": o.quality,
        "lossless": o.lossless,
        "palette": name_of(&PALETTES, o.color_table),
        "colors": o.colors,
        "dither": name_of(&DITHERS, o.dither),
        "ditherAmount": o.dither_amount,
        "transparency": o.transparency,
        "matte": hex(o.matte),
        "interlaced": o.interlaced,
        "progressive": o.progressive,
        "optimized": o.optimized,
        "embedIcc": o.embed_profile,
        "convertToSrgb": o.convert_srgb,
        "metadata": name_of(&METADATA, o.metadata),
        "percent": o.percent,
        "resample": name_of(&RESAMPLES, o.resample),
        "webSnap": o.web_snap,
    });
    if let Some(size) = o.size {
        if let Some(map) = p.as_object_mut() {
            map.remove("percent");
        }
        p["width"] = json!(size.width);
        p["height"] = json!(size.height);
    }
    if has_slices {
        p["html"] = json!(o.html);
        match &o.slices {
            WebSlices::User => p["slices"] = json!("user"),
            WebSlices::Selected(numbers) => {
                let mut numbers = numbers.clone();
                numbers.sort_unstable();
                numbers.dedup();
                p["slices"] = json!("selected");
                p["numbers"] = json!(numbers);
            }
            _ => p["slices"] = json!("all"),
        }
    }
    p
}

/// The export parameters: `params_of`, refusing Selected Slices with nothing selected.
pub(super) fn web_params(o: &SaveForWebOptions, has_slices: bool) -> Result<Value, String> {
    if has_slices && matches!(&o.slices, WebSlices::Selected(numbers) if numbers.is_empty()) {
        return Err(tl!("No slices are selected. Click a slice in the preview to select it.").to_string());
    }
    Ok(params_of(o, has_slices))
}

/// The key of pane `index`'s indexed-encode cache and textures for document `doc_id`.
pub(super) fn pane_key(doc_id: u64, index: usize) -> egui::Id {
    egui::Id::unique(("web-pane", doc_id, index))
}

/// How a pane's picture is filtered. A picture at the export's full size magnifies without
/// smoothing, so zooming in shows each exported pixel as a hard square, not a blur (#23168); a
/// reduced proxy stands in for several pixels per texel and keeps smoothing.
fn pane_filter(pixels: [usize; 2], shown: egui::Vec2) -> egui::TextureOptions {
    let full = pixels[0] as f32 >= shown.x && pixels[1] as f32 >= shown.y;
    if full { egui::TextureOptions { magnification: egui::TextureFilter::Nearest, ..egui::TextureOptions::LINEAR } } else { egui::TextureOptions::LINEAR }
}

/// Keeps the picture alive for the context (a texture handle frees it on drop) and names it for the dialog.
fn texture(ctx: &egui::Context, key: egui::Id, image: egui::ColorImage, shown: egui::Vec2) -> SizedTexture {
    let filter = pane_filter(image.size, shown);
    let handle = Arc::new(ctx.load_texture("web-pane", image, filter));
    let sized = SizedTexture::new(handle.id(), shown);
    ctx.data_mut(|d| d.insert_temp(key, handle));
    sized
}

/// The Original pane's picture: the flattened document, reduced to at most 2048 px on its long side.
fn original_texture(ctx: &egui::Context, doc: &photocraft_doc::Document) -> SizedTexture {
    let (w, h) = (f64::from(doc.size.width).max(1.0), f64::from(doc.size.height).max(1.0));
    let k = (2048.0 / w.max(h)).min(1.0);
    let params = json!({});
    let resample = web_preview::proxy_resample(&params, k);
    let size = json!({"width": (w * k).round().max(1.0), "height": (h * k).round().max(1.0), "resample": resample});
    let settings = WebSettings::default();
    let image = web_cmds::web_document(doc, &size, &settings)
        .map(|(proxy, _, _)| {
            let (pw, ph) = (proxy.size.width as usize, proxy.size.height as usize);
            let rgba: Vec<u8> =
                photocraft_compose::flatten(&proxy).into_px().iter().flat_map(|q| q.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
            egui::ColorImage::from_rgba_unmultiplied([pw, ph], &rgba)
        })
        .unwrap_or_else(|_| egui::ColorImage::from_rgba_unmultiplied([1, 1], &[0; 4]));
    texture(ctx, egui::Id::unique(("web-original", doc.id.0)), image, egui::vec2(w as f32, h as f32))
}

/// Opens Save for Web for the active document, seeded from the engine's last export (the one copy of what is
/// remembered: it writes `Preferences.dialogs` on every run, scripted ones included). Each document starts at its
/// own full size.
///
/// `None` without a document.
pub fn open_web(app: &mut PhotocraftApp) -> Option<DialogId> {
    // An open dialog is kept only while the active document is the one it was opened for; otherwise the new dialog
    // replaces it, as opening a dialog of the same type always did.
    if let Some(id) = app.ui.web_table.dialog
        && app.ui.web_table.source == app.session.active().map(|st| st.doc.id)
        && app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).is_some()
    {
        return Some(id);
    }
    let ctx = app.ctx().clone();
    let doc = app.session.active()?.doc.clone();
    let mut seed = app.session.prefs().dialogs.get(WEB_COMMAND).cloned().unwrap_or_else(|| json!({}));
    if let Some(m) = seed.as_object_mut() {
        for key in ["path", "dir", "folder", "width", "height", "percent", "colorTable", "colorTableEdits", "numbers"] {
            m.remove(key);
        }
        if m.get("slices").and_then(Value::as_str) == Some("selected") {
            m.remove("slices");
        }
    }
    let presets = web_cmds::PRESETS
        .iter()
        .filter_map(|name| web_cmds::preset_settings(name).map(|st| WebPreset::new(name.to_string(), options_of(&st.to_params()))))
        .collect();
    let slices = if doc.slices.is_empty() {
        Vec::new()
    } else {
        photocraft_doc::slices::resolve(&doc)
            .iter()
            .map(|r| {
                WebSlice::new(
                    r.number as u32,
                    egui::Rect::from_min_max(egui::pos2(r.rect.x0 as f32, r.rect.y0 as f32), egui::pos2(r.rect.x1 as f32, r.rect.y1 as f32)),
                )
            })
            .collect()
    };
    let mut dialog = HostedSaveForWeb::new(doc.name.clone(), PixelSize::new(doc.size.width, doc.size.height), original_texture(&ctx, &doc))
        .options(options_of(&seed))
        .presets(presets)
        .slices(slices)
        .slice_warning(slice_warning(&doc))
        .table_files();
    if let Some(t) = doc.timeline.as_ref().filter(|t| t.duration >= 2) {
        dialog = dialog.animation(Animation::new(t.duration as u32, t.fps));
    }
    let id = app.framework.dialogs.open(dialog);
    app.ui.web_table = WebTable { dialog: Some(id), source: Some(doc.id), ..Default::default() };
    Some(id)
}

/// The notice under the preview captions when the document has more slices than are resolved (`overflow_warning`):
/// how many were ignored past the first [`photocraft_doc::slices::MAX_RESOLVED_SLICES`]. `None` otherwise.
pub(super) fn slice_warning(doc: &photocraft_doc::Document) -> Option<Label> {
    photocraft_doc::slices::overflow_warning(doc)?;
    let max = photocraft_doc::slices::MAX_RESOLVED_SLICES;
    let ignored = doc.slices.list.len().saturating_sub(max).to_string();
    let text =
        crate::i18n::fmt(tl!("{count} stored slices past the first {max} were ignored"), &[("count", ignored.as_str()), ("max", max.to_string().as_str())]);
    Some(Label::from(text))
}

/// Seek a preview copy, preserving any edits to the source's currently displayed frame.
pub(super) fn web_frame_document(doc: &photocraft_doc::Document, frame: Option<usize>) -> Result<photocraft_doc::Document, photocraft_engine::EngineError> {
    let Some(frame) = frame else { return Ok(doc.clone()) };
    let mut preview = photocraft_engine::Session::new();
    preview.add_document(doc.clone(), None);
    preview.execute("timeline.setFrame", json!({"frame": frame}))?;
    Ok((*preview.active().ok_or(photocraft_engine::EngineError::NoDocument)?.doc).clone())
}

/// The picture of one wanted pane: the options' encode of the document's `frame`, reduced to a proxy of at most
/// 2048 px, with the size and palette the dialog shows and the edits of `table`. A table that reshapes the palette
/// encodes twice: once for the generated palette, then with the reshaped one fixed.
fn encode(ctx: &egui::Context, app: &PhotocraftApp, source: DocId, wanted: &WantedVariant, frame: Option<usize>, table: &WebTable) -> WebVariant {
    let (index, revision) = (wanted.index, wanted.request.revision);
    let fail = |message: String| WebVariant::failed(index, revision, message);
    let Some(st) = app.session.documents().iter().find(|st| st.doc.id == source) else { return fail("no document".into()) };
    let (doc, rev) = (st.doc.clone(), st.revision);
    let p = params_of(&wanted.request.options, false);
    let (fw, fh) = match web_preview::dimensions(&doc, &p) {
        Ok(size) => size,
        Err(error) => return fail(error),
    };
    let k = (2048.0 / fw.max(fh)).min(1.0);
    let signature = format!("{}|{rev}|{frame:?}", doc.id.0);
    let source = |settings: &WebSettings| -> Result<(Vec<[f32; 4]>, u32, u32), String> {
        let doc = web_frame_document(&doc, frame).map_err(|e| e.to_string())?;
        let size = json!({"width": (fw * k).round().max(1.0), "height": (fh * k).round().max(1.0), "resample": web_preview::proxy_resample(&p, k)});
        let (proxy, _, _) = web_cmds::web_document(&doc, &size, settings).map_err(|e| e.to_string())?;
        let (w, h) = (proxy.size.width, proxy.size.height);
        Ok((photocraft_compose::flatten(&proxy).into_px(), w, h))
    };
    let key = pane_key(doc.id.0, index);
    let options = &wanted.request.options;
    let encoded = if options.format.indexed() && table.reshapes() {
        web_preview::optimized(ctx, key, &signature, &p, |_| serde_json::Map::new(), &source).and_then(|generated| {
            let mut fixed = p.clone();
            // The export reshapes the palette `prepare_table` made, which keeps room for the transparent index: so does the preview.
            let mut palette = generated.palette;
            palette.truncate(if options.transparency { 255 } else { 256 });
            let shaped = table.table(&palette, &generated.uses, table.room(options.transparency));
            fixed["colorTable"] = table_json(&shaped);
            // A transparent mapping changes the file's palette and size, so the encode itself makes it: the colour count and size
            // shown are the file's. Colour replacements stay out of it, and reuse the cached indices.
            let transparent = table.transparent_edits(&shaped);
            if !transparent.is_empty() {
                fixed["colorTableEdits"] = Value::Object(transparent);
            }
            web_preview::optimized(ctx, key.with("table"), &signature, &fixed, |palette| table.edits(palette), &source)
        })
    } else {
        web_preview::optimized(ctx, key, &signature, &p, |palette| table.edits(palette), &source)
    };
    let encoded = match encoded {
        Ok(encoded) => encoded,
        Err(message) => return fail(message),
    };
    let (w, h) = (encoded.width.max(1), encoded.height.max(1));
    let ratio = (fw * fh) / (f64::from(w) * f64::from(h)).max(1.0);
    let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &encoded.rgba);
    let picture = texture(ctx, egui::Id::unique(("web-texture", doc.id.0, index)), image, egui::vec2(fw as f32, fh as f32));
    let mut variant = WebVariant::new(index, revision, picture, (encoded.bytes as f64 * ratio) as u64).proxy(ratio > 1.001);
    if let Some(colors) = encoded.colors {
        variant = variant.colors(colors as u16);
    }
    if wanted.request.options.format.indexed() {
        variant = variant.palette(encoded.palette);
    }
    variant
}

fn report(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}

/// The extension the engine writes `options`' format with.
fn engine_ext(options: &SaveForWebOptions) -> String {
    WebSettings::from_params(&params_of(options, false), WEB_COMMAND).map_or_else(|_| options.format.extension().to_string(), |st| st.format.ext().to_string())
}

/// Answers what the open Save for Web dialog asked for since the last call: the panes to encode, the colour
/// pick (the matte and the colour-table cells), the save path, and OK. Each request is taken once, so a second
/// pass in the same frame finds nothing left.
pub(super) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let WebTable { dialog: Some(id), source: Some(source), .. } = app.ui.web_table else { return };
    if let Some(result) = app.framework.dialogs.take_by_id::<HostedSaveForWeb>(id) {
        let table = std::mem::take(&mut app.ui.web_table);
        if let DialogResult::Ok(result) = result {
            finish(app, ctx, source, result, &table);
        }
        return;
    }
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id) else { return };
    let (files, edits): (Vec<_>, Vec<_>) =
        dialog.take_table_events().into_iter().partition(|event| matches!(event.edit, ColorTableEdit::Save | ColorTableEdit::Load));
    // New Color adds the foreground colour.
    let new_color = app.session.tools.foreground.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let new_color = [new_color[0], new_color[1], new_color[2]];
    let edited = app.ui.web_table.apply(id, edits.into_iter().map(|event| (event.edit, event.colors)), new_color);
    let changed = edited | std::mem::take(&mut app.ui.web_table.refresh);
    if changed {
        let marks = app.ui.web_table.marks();
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id) {
            dialog.set_marks(marks);
        }
    }
    for event in files {
        table_file(app, id, source, &event.edit);
    }
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id) else { return };
    let mut wanted = dialog.wanted_variants();
    let (color, path, frame) = (dialog.take_color_request(), dialog.pick_path(), dialog.frame());
    let current = dialog.current().clone();
    if let Some(request) = color {
        crate::color_picker_ui::open_for_request(app, id, request);
    }
    if let Some((key, color)) = crate::color_picker_ui::answer_for(app, id)
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id)
    {
        dialog.answer_color(&key, color);
    }
    if let Some(request) = path {
        pick_save(app, id, source, request.key, &current);
    }
    // A changed table encodes the panes last asked for again, at their revision.
    if wanted.is_empty() && changed {
        wanted = app.ui.web_table.wanted.clone();
    }
    if wanted.is_empty() {
        return;
    }
    app.ui.web_table.wanted = wanted.clone();
    let animated = app.session.documents().iter().find(|st| st.doc.id == source).is_some_and(|st| st.doc.timeline.as_ref().is_some_and(|t| t.duration >= 2));
    let table = app.ui.web_table.clone();
    let variants: Vec<WebVariant> = wanted.iter().map(|w| encode(ctx, app, source, w, animated.then_some(frame as usize), &table)).collect();
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id) {
        for variant in variants {
            dialog.set_variant(variant);
        }
    }
}

/// Save… was pressed: the export policy judges the parameters (with the generated palette) before any picker
/// opens, then the save picker answers the dialog's path request `key`.
fn pick_save(app: &mut PhotocraftApp, id: DialogId, source: DocId, key: String, current: &SaveForWebOptions) {
    let refuse = |app: &mut PhotocraftApp, error: String| {
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id) {
            dialog.cancel_requests();
        }
        report(app, error);
    };
    let table = app.ui.web_table.clone();
    let asked = app.with_document(source, |app| {
        let doc = &app.session.active().ok_or("no document")?.doc;
        let slices = !doc.slices.is_empty();
        let p = web_params(current, slices)?;
        checked_params(app, &p, &table)?;
        let base = photocraft_doc::slices::base_name(doc);
        let suggested = if slices && current.html { format!("{base}.html") } else { format!("{base}.{}", engine_ext(current)) };
        // The picker also derives its initial directory from the active document.
        // PLAN: `pick_export` has no cancel hook, so a cancelled picker leaves Save… waiting until `cancel_requests`.
        app.pick_export(&suggested, move |app, path| {
            let source_open = app.session.documents().iter().any(|st| st.doc.id == source);
            if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id) {
                if !source_open {
                    dialog.cancel_requests();
                    return Err("no document".into());
                }
                dialog.answer_path(key, std::path::PathBuf::from(path));
            }
            Ok(Value::Null)
        })
    });
    if let Err(error) = asked {
        refuse(app, error);
    }
}

/// Save Color Table… or Load Color Table… was chosen in dialog `id`: Save writes the table the current options show as
/// an `.act` file; Load makes an `.act` file's colours the table.
fn table_file(app: &mut PhotocraftApp, id: DialogId, source: DocId, edit: &ColorTableEdit) {
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id) else { return };
    let (current, frame) = (dialog.current().clone(), dialog.frame() as usize);
    let asked = match edit {
        ColorTableEdit::Save => {
            let table = app.ui.web_table.clone();
            app.with_document(source, |app| {
                let shown = shown_table(app, &current, &table, frame)?;
                if shown.is_empty() {
                    return Err(tl!("The color table is empty: only GIF and PNG-8 have one.").to_string());
                }
                let (colors, transparent) = table.saved(&shown);
                // An .act file names one transparent index.
                if transparent.len() > 1 {
                    return Err(tl!("An .act file holds one transparent color: unmap the others before saving the color table.").to_string());
                }
                let transparent = transparent.first().and_then(|at| u16::try_from(*at).ok());
                let bytes = photocraft_engine::swatch_cmds::act_bytes(&colors, transparent)?;
                let doc = &app.session.active().ok_or("no document")?.doc;
                let suggested = format!("{}.act", photocraft_doc::slices::base_name(doc));
                app.pick_export(&suggested, move |app, path| {
                    let write = app.services.write.as_mut().ok_or("no writer configured")?;
                    write(path.as_str(), bytes.as_slice())?;
                    Ok(Value::Null)
                })
            })
        }
        ColorTableEdit::Load => app.pick_file_bytes_filtered(&["act"], move |app, _name, bytes| {
            let (colors, transparent) = photocraft_engine::swatch_cmds::act_table(&bytes)?;
            let colors: Vec<[u8; 3]> = colors.iter().map(String::as_str).filter_map(parse_hex).collect();
            let transparent = transparent.and_then(|at| usize::try_from(at).ok()).and_then(|at| colors.get(at).copied());
            app.ui.web_table.load(id, colors, transparent);
            Ok(Value::Null)
        }),
        _ => Ok(Value::Null),
    };
    if let Err(error) = asked {
        report(app, error);
    }
}

/// The table the options `current` show with the edits of `table`: the generated palette, reshaped, before the shifts
/// and transparent colours [`WebTable::saved`] applies. Empty for a format without a palette.
pub(super) fn shown_table(app: &PhotocraftApp, current: &SaveForWebOptions, table: &WebTable, frame: usize) -> Result<Vec<[u8; 3]>, String> {
    let mut p = params_of(current, false);
    let uses = web_preview::prepare_table(app, &mut p, Some(frame))?;
    let generated = palette_of(&p).unwrap_or_default();
    Ok(if generated.is_empty() || !table.reshapes() { generated } else { table.table(&generated, &uses, table.room(current.transparency)) })
}

/// OK: the export runs with the confirmed options and the picked path; the settings are remembered once it succeeded.
/// Done writes nothing and remembers the settings.
fn finish(app: &mut PhotocraftApp, ctx: &egui::Context, source: DocId, result: SaveForWebResult, table: &WebTable) {
    let Some(picked) = result.path.as_deref() else { return result.remember(ctx) };
    let outcome = app
        .with_document(source, |app| {
            let doc = &app.session.active().ok_or("no document")?.doc;
            let slices = !doc.slices.is_empty();
            let mut p = web_params(&result.options, slices)?;
            let path = picked.to_string_lossy().into_owned();
            let base = photocraft_doc::slices::base_name(doc);
            if slices {
                p["dir"] = json!(picked.parent().map(|d| d.to_string_lossy().into_owned()).filter(|d| !d.is_empty()).unwrap_or_else(|| ".".into()));
                // A name of the user's own names the generated slice files and the HTML page (#16662). The suggested one
                // keeps the folder alone, so a recorded action names each document's slices after that document.
                if picked.file_stem().is_some_and(|stem| stem.to_string_lossy() != base) {
                    p["path"] = json!(path);
                }
            } else {
                // The suggested name kept: only the folder, so a recorded action saves each document under its own
                // name, as in Photoshop (#5305). A document renamed since the picker opened no longer matches the
                // picked name, so the whole path is used.
                match kept_name_folder(&path, &base, &engine_ext(&result.options)) {
                    Some(folder) => p["folder"] = json!(folder),
                    None => p["path"] = json!(path),
                }
            }
            checked_params(app, &p, table)
        })
        .and_then(|p| save_for_web(app, source, p));
    match outcome {
        Ok(_) => result.remember(ctx),
        Err(error) => report(app, error),
    }
}

/// Whether the export policy lets `p` through. Checked while the control/input policy is still installed,
/// before an asynchronous picker can outlive the request.
fn authorize_web(app: &PhotocraftApp, p: &Value) -> Result<(), String> {
    if let Some(authorize) = app.session.authorize.or(if app.automation_input { app.services.automation_authorize } else { None }) {
        authorize(WEB_COMMAND, p).map_err(|e| e.to_string())?;
    }
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
    {
        authorize(WEB_COMMAND, p).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// `p` with its generated palette, after the policy approved both the request and the palette-bearing parameters.
/// The edits of `table` reshape that palette and become `colorTableEdits` over it.
fn checked_params(app: &PhotocraftApp, p: &Value, table: &WebTable) -> Result<Value, String> {
    authorize_web(app, p)?;
    let mut prepared = p.clone();
    let uses = web_preview::prepare_table(app, &mut prepared, None)?;
    if let Some(palette) = palette_of(&prepared).filter(|_| prepared.get("colorTableEdits").is_none()) {
        let transparency = prepared.get("transparency").and_then(Value::as_bool).unwrap_or(true);
        let palette = if table.reshapes() {
            // A transparent colour reshapes too: the table leaves room for the transparent index, as the preview's does.
            let reshaped = table.table(&palette, &uses, table.room(transparency));
            prepared["colorTable"] = table_json(&reshaped);
            reshaped
        } else {
            palette
        };
        let edits = table.edits(&palette);
        if !edits.is_empty() {
            prepared["colorTableEdits"] = Value::Object(edits);
        }
    }
    if prepared != *p {
        authorize_web(app, &prepared)?;
    }
    Ok(prepared)
}

/// The folder of `path` when its file is the one Save for Web suggests and writes from a folder
/// alone: `base` (a name usable on Windows as it is) with the format's own extension `ext`.
fn kept_name_folder(path: &str, base: &str, ext: &str) -> Option<String> {
    let file = std::path::Path::new(path);
    let portable = photocraft_engine::file_cmds::portable_device_name(base.to_string()) == base;
    let kept = portable && file.file_stem().is_some_and(|s| s.to_string_lossy() == base) && file.extension().is_some_and(|e| e.to_string_lossy() == ext);
    kept.then(|| file.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default())
}

/// Runs Save for Web with `p`, which says where to write.
fn save_for_web(app: &mut PhotocraftApp, source: DocId, p: Value) -> Result<Value, String> {
    #[cfg(target_arch = "wasm32")]
    let result = app.with_document(source, |app| download_for_web(app, p));
    #[cfg(not(target_arch = "wasm32"))]
    let result = app.run_web_export_for(source, p);
    let r = result.inspect_err(|error| {
        app.ui.status = error.clone();
        app.ui.status_error = true;
    })?;
    app.sync_views();
    app.ui.status =
        crate::i18n::trn(crate::i18n::current(), r["files"].as_array().map_or(0, Vec::len) as u64, "Saved for Web: {n} file", "Saved for Web: {n} files");
    // Warnings (such as ignored slices) go in the status line: the dialog closes on success.
    if let Some(w) = r["warnings"].as_array().filter(|w| !w.is_empty()) {
        app.ui.status = format!("{} ({})", app.ui.status, w.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; "));
    }
    app.ui.status_error = false;
    Ok(r)
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(super) fn download_for_web(app: &mut PhotocraftApp, mut p: Value) -> Result<Value, String> {
    // Browser downloads have no directory hierarchy. Keep the HTML's image and spacer URLs
    // beside the downloaded page, matching the names handed to the platform service.
    p["imagesFolder"] = json!("");
    let write = app.services.write.as_mut().ok_or("no download service")?;
    web_cmds::save_for_web_with_writer(&mut app.session, &p, &mut |path, bytes| write(path, bytes).map_err(photocraft_engine::EngineError::Other))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod table_tests {
    use super::*;

    /// A full-size pane picture zooms in to hard pixels; a reduced proxy keeps smoothing (#23168).
    #[test]
    fn full_size_pane_zooms_to_hard_pixels() {
        let full = pane_filter([512, 512], egui::vec2(512.0, 512.0));
        assert_eq!(full.magnification, egui::TextureFilter::Nearest);
        let proxy = pane_filter([2048, 1024], egui::vec2(4096.0, 2048.0));
        assert_ne!(proxy.magnification, full.magnification);
    }

    fn event(edit: ColorTableEdit, colors: &[[u8; 3]]) -> (ColorTableEdit, Vec<[u8; 3]>) {
        (edit, colors.to_vec())
    }

    /// The table's shifts follow the dialog's edits, and an export edits every palette entry of a shifted colour.
    #[test]
    fn table_shifts_become_palette_edits() {
        let id = egui::Id::unique("save-for-web");
        let (red, blue, off) = ([255, 0, 0], [0, 0, 255], [10, 100, 160]);
        let mut table = WebTable::default();
        assert!(table.apply(id, vec![event(ColorTableEdit::Shift([0, 255, 0]), &[red]), event(ColorTableEdit::WebShift, &[off])], BLACK));
        assert_eq!(table.of(id), &[(red, [0, 255, 0]), (off, [0, 102, 153])]);
        assert!(table.apply(id, vec![event(ColorTableEdit::Lock, &[blue])], BLACK));
        assert_eq!(table.of(id), &[(red, [0, 255, 0]), (off, [0, 102, 153])], "Lock leaves the shifts");
        assert!(table.of(egui::Id::unique("another")).is_empty(), "shifts belong to their dialog");

        let edits = shift_edits(&[red, blue, red], table.of(id));
        assert_eq!(Value::Object(edits), json!({"0": "#00ff00", "2": "#00ff00"}));

        assert!(table.apply(id, vec![event(ColorTableEdit::Unshift, &[red])], BLACK));
        assert_eq!(table.of(id), &[(off, [0, 102, 153])]);
        assert!(table.apply(id, vec![event(ColorTableEdit::Restore, &[])], BLACK));
        assert!(table.of(id).is_empty());
    }

    const BLACK: [u8; 3] = [0, 0, 0];
    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];

    /// Delete takes a colour out of the encode's table, New Color adds the colour it is given, and each order sorts
    /// the table; Restore gives the generated table back (#26518).
    #[test]
    fn delete_new_and_sort_reshape_the_table() {
        let id = egui::Id::unique("save-for-web");
        let (generated, uses) = ([RED, GREEN, BLUE], [1, 5, 3]);
        let mut table = WebTable::default();
        assert!(!table.reshapes());
        assert!(table.apply(id, vec![event(ColorTableEdit::Delete, &[GREEN])], WHITE));
        assert!(!table.table(&generated, &uses, 256).contains(&GREEN), "a deleted colour leaves the table");
        assert!(table.apply(id, vec![event(ColorTableEdit::New, &[])], WHITE));
        let added = table.table(&generated, &uses, 256);
        assert!(added.contains(&WHITE) && added.len() == 3, "New Color adds the colour it is given: {added:?}");

        assert!(table.apply(id, vec![event(ColorTableEdit::Sort(TableOrder::Luminance), &[])], WHITE));
        let by_luminance = table.table(&generated, &uses, 256);
        assert!(by_luminance.windows(2).all(|pair| luminance(pair[0]) <= luminance(pair[1])), "{by_luminance:?}");
        assert_eq!(table.marks().order, TableOrder::Luminance, "the menu checks the current order");

        assert!(table.apply(id, vec![event(ColorTableEdit::Sort(TableOrder::Popularity), &[])], WHITE));
        let by_use = table.table(&generated, &uses, 256);
        let at = |color| by_use.iter().position(|c| *c == color).unwrap();
        assert!(at(BLUE) < at(RED) && at(RED) < at(WHITE), "the most used colour first: {by_use:?}");

        assert!(table.apply(id, vec![event(ColorTableEdit::Sort(TableOrder::Hue), &[])], WHITE));
        let by_hue = table.table(&generated, &uses, 256);
        assert!(at_of(&by_hue, WHITE) < at_of(&by_hue, RED) && at_of(&by_hue, RED) < at_of(&by_hue, BLUE), "grey, then by hue: {by_hue:?}");

        assert!(table.apply(id, vec![event(ColorTableEdit::Restore, &[])], WHITE));
        assert!(!table.reshapes());
        assert_eq!(table.table(&generated, &uses, 256), generated);
    }

    fn at_of(table: &[[u8; 3]], color: [u8; 3]) -> usize {
        table.iter().position(|c| *c == color).unwrap()
    }

    /// A locked colour stays in the table when the generated palette changes and through Restore; Unlock All frees it.
    #[test]
    fn locked_colours_outlast_a_new_palette() {
        let id = egui::Id::unique("save-for-web");
        let mut table = WebTable::default();
        assert!(table.apply(id, vec![event(ColorTableEdit::Lock, &[RED])], BLACK));
        assert_eq!(table.marks().locked, vec![RED]);
        table.apply(id, vec![event(ColorTableEdit::Restore, &[])], BLACK);
        assert!(table.table(&[GREEN, BLUE], &[1, 1], 256).contains(&RED), "a palette without the locked colour gets it back");
        assert!(table.apply(id, vec![event(ColorTableEdit::Unlock, &[RED])], BLACK));
        assert!(!table.table(&[GREEN, BLUE], &[1, 1], 256).contains(&RED));
        assert!(table.apply(id, vec![event(ColorTableEdit::Lock, &[RED, GREEN])], BLACK));
        assert!(table.apply(id, vec![event(ColorTableEdit::UnlockAll, &[])], BLACK));
        assert!(table.marks().locked.is_empty());
    }

    /// Map to Transparent makes every entry of the colour a transparent edit; Unmap and Unmap All take it back.
    #[test]
    fn transparent_colours_become_transparent_entries() {
        let id = egui::Id::unique("save-for-web");
        let mut table = WebTable::default();
        assert!(table.apply(id, vec![event(ColorTableEdit::Transparent, &[BLUE])], BLACK));
        assert_eq!(Value::Object(table.edits(&[RED, BLUE, BLUE])), json!({"1": "transparent", "2": "transparent"}));
        assert_eq!(table.marks().transparent, vec![BLUE]);
        assert!(table.apply(id, vec![event(ColorTableEdit::Unmap, &[BLUE])], BLACK));
        assert!(table.edits(&[RED, BLUE]).is_empty());
        assert!(table.apply(id, vec![event(ColorTableEdit::Transparent, &[RED, BLUE])], BLACK));
        assert!(table.apply(id, vec![event(ColorTableEdit::UnmapAll, &[])], BLACK));
        assert!(table.edits(&[RED, BLUE]).is_empty());
    }

    /// A loaded table replaces the generated palette of its own dialog only.
    #[test]
    fn a_loaded_table_replaces_the_generated_one() {
        let id = egui::Id::unique("save-for-web");
        let mut table = WebTable::default();
        assert!(!table.apply(id, Vec::new(), BLACK));
        table.load(egui::Id::unique("another"), vec![WHITE], None);
        assert!(!table.reshapes(), "a file for another dialog changes nothing");
        table.load(id, vec![WHITE, BLACK], Some(BLACK));
        assert_eq!(table.table(&[RED, GREEN], &[1, 1], 256), vec![WHITE, BLACK]);
        assert_eq!(table.marks().transparent, vec![BLACK], "the file's transparent colour is mapped to transparent");
    }

    fn ramp() -> Vec<[u8; 3]> {
        (0..=255u8).map(|v| [v, 0, 0]).collect()
    }

    /// New Color and locked colours keep their place when the generated palette already fills the table (#26518).
    #[test]
    fn added_and_locked_colours_survive_a_full_palette() {
        let id = egui::Id::unique("save-for-web");
        let full = &ramp()[..255];
        let mut table = WebTable::default();
        assert!(table.apply(id, vec![event(ColorTableEdit::New, &[])], WHITE));
        let shown = table.table(full, &[], 255);
        assert_eq!((shown.len(), shown.contains(&WHITE)), (255, true), "New Color joins a full table");
        assert!(table.apply(id, vec![event(ColorTableEdit::Lock, &[[7, 0, 0]])], WHITE));
        let shown = table.table(full, &[], 255);
        assert!(shown.contains(&WHITE) && shown.contains(&[7, 0, 0]) && shown.len() == 255, "{}", shown.len());
        let shown = table.table(&[RED, GREEN], &[], 255);
        assert!(shown.contains(&WHITE) && shown.contains(&[7, 0, 0]), "locked colours outlast a new palette");
        assert_eq!(table.table(full, &[], 2), vec![[7, 0, 0], WHITE], "the locked and added colours come first at the limit");
    }

    /// A transparent mapping reshapes and leaves room for the transparent index, in the preview and the export alike,
    /// and the mapped colour is not the one cut away (#26518).
    #[test]
    fn a_transparent_mapping_keeps_room_for_its_index() {
        let id = egui::Id::unique("save-for-web");
        let palette = ramp();
        let mut table = WebTable::default();
        assert!(table.apply(id, vec![event(ColorTableEdit::Transparent, &[[255, 0, 0]])], BLACK));
        assert!(table.reshapes());
        assert_eq!(table.room(false), 255);
        let shown = table.table(&palette, &[], table.room(false));
        assert_eq!(shown.len(), 255);
        assert!(shown.contains(&[255, 0, 0]), "the mapped colour stays");
        assert_eq!(Value::Object(table.edits(&shown)), json!({"254": "transparent"}));
    }

    /// The last colour cannot be deleted away: the table keeps one.
    #[test]
    fn deleting_every_colour_keeps_one() {
        let id = egui::Id::unique("save-for-web");
        let mut table = WebTable::default();
        assert!(table.apply(id, vec![event(ColorTableEdit::Delete, &[RED, GREEN, BLUE])], BLACK));
        assert_eq!(table.table(&[RED, GREEN, BLUE], &[], 256), vec![BLUE], "the colour deleted last stays");
        assert!(table.table(&[], &[], 256).is_empty(), "a format without a palette has no table");
    }

    /// Save Color Table writes the shifts and the transparent index; Load Color Table reads them back.
    #[test]
    fn the_saved_table_holds_the_shifts_and_the_transparent_entry() {
        let id = egui::Id::unique("save-for-web");
        let mut table = WebTable::default();
        table.apply(id, vec![event(ColorTableEdit::Shift(GREEN), &[RED]), event(ColorTableEdit::Transparent, &[BLUE])], BLACK);
        let (colors, transparent) = table.saved(&[RED, BLUE, WHITE]);
        assert_eq!((colors, transparent), (vec![GREEN, BLUE, WHITE], vec![1]));
        let (bytes, at) = (photocraft_engine::swatch_cmds::act_bytes(&[GREEN, BLUE], Some(1)).unwrap(), 1);
        let (loaded, index) = photocraft_engine::swatch_cmds::act_table(&bytes).unwrap();
        assert_eq!(index, Some(at));
        let loaded: Vec<[u8; 3]> = loaded.iter().map(String::as_str).filter_map(parse_hex).collect();
        table.load(id, loaded.clone(), index.and_then(|at| loaded.get(at as usize).copied()));
        assert_eq!(table.marks().transparent, vec![BLUE]);
    }

    /// A transparent mapping is part of the preview's encode: the colour count is the file's, and the pixel is clear.
    #[test]
    fn a_transparent_mapping_shows_the_files_colour_count() {
        let ctx = egui::Context::default();
        let key = egui::Id::unique("test-web-preview-transparent");
        let px = vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]];
        let mut p = json!({"format": "gif", "colorTable": ["#ff0000", "#0000ff"], "dither": "none"});
        let plain = web_preview::optimized(&ctx, key, "fixture", &p, |_| serde_json::Map::new(), |_| Ok((px.clone(), 2, 1))).unwrap();
        let mut table = WebTable::default();
        table.apply(egui::Id::unique("save-for-web"), vec![event(ColorTableEdit::Transparent, &[BLUE])], BLACK);
        p["colorTableEdits"] = json!({"1": "transparent"});
        let mapped = web_preview::optimized(&ctx, key, "fixture", &p, |palette| table.edits(palette), |_| Ok((px.clone(), 2, 1))).unwrap();
        assert_eq!(plain.colors, Some(2));
        assert_eq!(mapped.colors, Some(3), "the file holds the transparent entry too");
        assert_eq!((mapped.rgba[3], mapped.rgba[7]), (255, 0), "the mapped colour's pixel is clear");
    }

    /// Without Transparency, a colour mapped to transparent still exports a full 256-colour palette (the table leaves
    /// room for the transparent index), and the engine takes the parameters (#26518).
    #[test]
    fn a_transparent_mapping_exports_from_a_full_palette_without_transparency() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 2, "height": 2})).unwrap();
        let id = egui::Id::unique("save-for-web");
        let mut table = WebTable::default();
        table.apply(id, vec![event(ColorTableEdit::Transparent, &[[3, 0, 0]])], BLACK);
        let p = json!({"format": "gif", "transparency": false, "dither": "none", "colors": 256, "colorTable": table_json(&ramp())});
        let prepared = checked_params(&app, &p, &table).unwrap();
        assert_eq!(prepared["colorTable"].as_array().map(Vec::len), Some(255));
        assert_eq!(prepared["colorTableEdits"], json!({"3": "transparent"}));
        let settings = WebSettings::from_params(&prepared, WEB_COMMAND).unwrap();
        let px = [[1.0, 0.0, 0.0, 1.0]; 4];
        assert!(web_cmds::optimize(&px, 2, photocraft_geom::Rect::new(0, 0, 2, 2), &settings, None, None, None, 72.0, true).is_ok());
    }
}
