use craft::behavior::{ColumnWidth, IconId};
use craft::color_ui::ui::{InfoColor, InfoDocumentSizes, InfoMeasure, InfoPanel, InfoReadings, InfoWords, SamplerReadout};
use craft::theme::variant::Tone;
use craft::ui::buttons::{IconButton, PopupMark};
use craft::ui::contract::{Entry, Gap, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::display::{Divider, Elide, Icon, Shade, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout::{CellAlign, GridFit};
use craft::ui::layout_components::{Grid, Row, Stack};
use craft::ui::menu::Menu;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::runtime::env::{Env, Label, UnitWords, Units, Word, WordRows, WordsOverride, with_env};
use egui::Ui;
use photocraft_color::ColorMode;
use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::prefs::{Unit, UnitsAndRulers};
use photocraft_engine::sampler_cmds::{ChannelReadout, ProofReadout, ProofSpace, Readouts};

use super::{PhotocraftApp, Value, json};
use crate::canvas::document_display::CanvasHost;
use crate::info_panel_options::Readout;

#[cfg(test)]
#[path = "info_cmyk_values_tests.rs"]
mod info_cmyk_values_tests;

mod samplers;
#[cfg(test)]
pub(crate) use samplers::sampler_rows;

#[cfg(test)]
#[path = "info_quick_mask_cmyk_tests.rs"]
mod info_quick_mask_cmyk_tests;

#[cfg(test)]
#[path = "info_document_sizes_tests.rs"]
mod info_document_sizes_tests;

#[cfg(test)]
#[path = "info_move_marquee_tests.rs"]
mod info_move_marquee_tests;

#[cfg(test)]
#[path = "info_units_menu_tests.rs"]
mod info_units_menu_tests;

/// A missing Info readout value, as craft's Info panel draws it.
const DASH: &str = "–";

/// The Info panel's two equal halves.
const HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// Where the canvas keeps the viewport and the number of the frame it last measured the pointer's place in
/// ([`note_hover_frame`]).
fn hover_frame_id() -> egui::Id {
    egui::Id::unique("info-hover-frame")
}

/// The viewport of the canvas that measured the pointer, and the number of the root viewport's frame it measured in. The
/// root's count is the one clock the viewports share: every other window is run from inside the root's pass.
type HoverFrame = (egui::ViewportId, u64);

/// The canvas of the active document's own view measured the pointer's place in this pass.
pub(crate) fn note_hover_frame(ctx: &egui::Context) {
    let stamp: HoverFrame = (ctx.viewport_id(), ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT));
    ctx.data_mut(|data| data.insert_temp(hover_frame_id(), stamp));
}

/// The viewport that shows the canvas, whose input a canvas drag is made of: a floating Info panel can be an OS window
/// of its own (the dock opens native windows on every desktop build), where the pointer, buttons and keys belong to the
/// window with the canvas. The panel's own viewport while no canvas has measured the pointer.
fn canvas_viewport(ctx: &egui::Context) -> egui::ViewportId {
    ctx.data(|data| data.get_temp::<HoverFrame>(hover_frame_id())).map_or_else(|| ctx.viewport_id(), |(viewport, _)| viewport)
}

/// The modifiers held in the viewport that shows the canvas ([`canvas_viewport`]).
fn canvas_mods(ctx: &egui::Context) -> craft::keymap::Mods {
    use craft::ui::runtime::pointer;

    match canvas_viewport(ctx) {
        viewport if viewport == ctx.viewport_id() => pointer::mods(ctx),
        viewport => pointer::mods_in(ctx, viewport),
    }
}

/// Whether the canvas has measured the pointer's place already in this frame of the app, so [`hover_pixel`] is not the
/// place of an earlier frame.
///
/// The stamp holds the root viewport's frame number, which every window shares, so it answers for a panel in any window
/// and a canvas in any window: a docked panel draws before the canvas (the dock's tree holds it), a floating one after it
/// (the dock's windows follow the tree), and the canvas of a floating document window is drawn after the dock, so a panel
/// in the app window or in an OS window of its own of that layout draws before it.
fn canvas_measured_first(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<HoverFrame>(hover_frame_id())).is_some_and(|(_, frame)| frame == ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT))
}

/// The active document's pixel under the pointer, if the pointer is over the image.
pub(crate) fn hover_pixel(app: &PhotocraftApp) -> Option<(i32, i32)> {
    let size = app.session.active()?.doc.size;
    app.hover_doc.map(|p| (p[0].floor() as i32, p[1].floor() as i32)).filter(|(x, y)| *x >= 0 && *y >= 0 && *x < size.width as i32 && *y < size.height as i32)
}

/// The colour the Info panel reads at document pixel `(x, y)`, straight RGBA 0..1: averaged over
/// the Eyedropper's Sample Size over the box it reads at the view zoom, as in Photoshop (#1649,
/// #11751), and cached per document activation, pixel, revision, size and zoom.
pub(crate) fn pointer_sample(app: &mut PhotocraftApp, (x, y): (i32, i32)) -> Option<[f32; 4]> {
    let st = app.session.active()?;
    let sample_size = app.ui.tool_options.eyedropper.size.pixels();
    let zoom = app.current_zoom();
    let key = (st.doc.id, app.session.active_generation(), x, y, st.revision, sample_size, zoom.to_bits());
    if let Some((cached, v)) = app.info_sample
        && cached == key
    {
        return Some(v);
    }
    let params = json!({"x": f64::from(x) + 0.5, "y": f64::from(y) + 0.5, "size": sample_size, "zoom": f64::from(zoom)});
    let v: Vec<f32> = serde_json::from_value(app.session.execute("document.sampleColor", params).ok()?).ok()?;
    let v = [*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?];
    app.info_sample = Some((key, v));
    Some(v)
}

fn pointer_cmyk_sample(app: &mut PhotocraftApp, (x, y): (i32, i32)) -> Option<[f32; 4]> {
    let st = app.session.active()?;
    let size = app.ui.tool_options.eyedropper.size;
    let key = (st.doc.id, app.session.active_generation(), x, y, st.revision, size.pixels(), app.current_zoom().to_bits());
    if let Some((stored, value)) = app.info_cmyk_sample
        && stored == key
    {
        return value;
    }
    let value = crate::canvas::sampling::native_color(app, [f64::from(x) + 0.5, f64::from(y) + 0.5], size, craft::color_ui::ui::SampleSource::All)
        .map(|(_, inks)| inks);
    app.info_cmyk_sample = Some((key, value));
    value
}

/// Extra-channel readings under the pointer, keyed by document ID, activation, pixel and revision.
pub(crate) type PointerChannels = ((photocraft_doc::DocId, u64, i32, i32, u64), std::sync::Arc<Vec<ChannelReadout>>);

/// Every alpha and spot channel's reading at document pixel `(x, y)` (one pixel, as Photoshop
/// reads a channel), cached per document activation, pixel and revision.
pub(crate) fn pointer_channels(app: &mut PhotocraftApp, (x, y): (i32, i32)) -> std::sync::Arc<Vec<ChannelReadout>> {
    let Some(key) = app.session.active().map(|s| (s.doc.id, app.session.active_generation(), x, y, s.revision)) else { return std::sync::Arc::default() };
    if let Some((k, v)) = &app.info_channels
        && *k == key
    {
        return v.clone();
    }
    let v = std::sync::Arc::new(app.session.active().map(|s| photocraft_engine::sampler_cmds::channel_readouts(&s.doc, x, y)).unwrap_or_default());
    app.info_channels = Some((key, v.clone()));
    v
}

/// The sample's values for one readout: the colour readouts, the Proof Color readout and the
/// extra channels (Multichannel Actual Color); each `None` without a sample.
#[derive(Clone, Copy, Default)]
struct Sample<'a> {
    v: Option<&'a Readouts>,
    proof: Option<&'a ProofReadout>,
    read: Option<&'a [ChannelReadout]>,
}

/// What a document gives every readout, sample or not: its `mode` decides what Actual Color
/// shows, `channels` are its extra channels (name, is spot) so a Multichannel document keeps its
/// rows when the pointer is off the canvas, and `proof` is the space Proof Color reads in.
struct DocInfo<'a> {
    mode: ColorMode,
    channels: &'a [(String, bool)],
    proof: Option<ProofSpace>,
}

/// The rows of readout `r` as (key, value) pairs for `doc`, a dash without a sample.
fn readout_rows(doc: &DocInfo, r: Readout, sample: Sample) -> Vec<(String, String)> {
    let (mode, channels) = (doc.mode, doc.channels);
    let Sample { v, proof, read } = sample;
    let dash = || DASH.to_string();
    let n = |f: fn(&Readouts) -> i32| v.map_or_else(dash, |r| f(r).to_string());
    let pct = |f: fn(&Readouts) -> i32| v.map_or_else(dash, |r| format!("{}%", f(r)));
    let deg = |f: fn(&Readouts) -> i32| v.map_or_else(dash, |r| format!("{}°", f(r)));
    let rows = |pairs: Vec<(&str, String)>| pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Vec<_>>();
    let rgb = || rows(vec![("R:", n(|r| r.rgb[0])), ("G:", n(|r| r.rgb[1])), ("B:", n(|r| r.rgb[2]))]);
    let cmyk = || rows(vec![("C:", pct(|r| r.cmyk[0])), ("M:", pct(|r| r.cmyk[1])), ("Y:", pct(|r| r.cmyk[2])), ("K:", pct(|r| r.cmyk[3]))]);
    let lab = || rows(vec![("L:", n(|r| r.lab[0])), ("a:", n(|r| r.lab[1])), ("b:", n(|r| r.lab[2]))]);
    let gray = || rows(vec![("K:", pct(|r| r.gray))]);
    // Proof Color: the proof profile's channels, with the proofed values when there is a sample.
    let proofed = |keys: &[&str], unit: &str| {
        keys.iter()
            .enumerate()
            .map(|(i, k)| (k.to_string(), proof.and_then(|p| p.values.get(i)).map_or_else(dash, |n| format!("{n}{unit}"))))
            .collect::<Vec<_>>()
    };
    // Each extra channel of the kind, in Channels-panel order, with its reading when there is one.
    let extra = |spot: bool| {
        channels
            .iter()
            .enumerate()
            .filter(|(_, (_, s))| *s == spot)
            .map(|(i, (name, _))| (format!("{name}:"), read.and_then(|r| r.get(i)).map_or_else(dash, |c| format!("{}%", c.percent))))
            .collect::<Vec<_>>()
    };
    match r {
        Readout::ActualColor => match mode {
            ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone => gray(),
            ColorMode::Cmyk => cmyk(),
            ColorMode::Lab => lab(),
            ColorMode::Multichannel => [extra(true), extra(false)].concat(),
            ColorMode::Rgb | ColorMode::Indexed => rgb(),
        },
        Readout::ProofColor => match doc.proof {
            Some(ProofSpace::Cmyk) => proofed(&["C:", "M:", "Y:", "K:"], "%"),
            Some(ProofSpace::Rgb) => proofed(&["R:", "G:", "B:"], ""),
            Some(ProofSpace::Gray) => proofed(&["K:"], "%"),
            Some(ProofSpace::Lab) => proofed(&["L:", "a:", "b:"], ""),
            None => Vec::new(),
        },
        Readout::Grayscale => gray(),
        Readout::Rgb => rgb(),
        Readout::Web => {
            let hex = |i: usize| v.map_or_else(dash, |r| r.web.get(2 * i..2 * i + 2).unwrap_or(DASH).to_string());
            rows(vec![("R:", hex(0)), ("G:", hex(1)), ("B:", hex(2))])
        }
        Readout::Hsb => rows(vec![("H:", deg(|r| r.hsb[0])), ("S:", pct(|r| r.hsb[1])), ("B:", pct(|r| r.hsb[2]))]),
        Readout::Hsl => rows(vec![("H:", deg(|r| r.hsl[0])), ("S:", pct(|r| r.hsl[1])), ("L:", pct(|r| r.hsl[2]))]),
        Readout::Cmyk => cmyk(),
        Readout::Lab => lab(),
        // Photoshop's row keys: Σ for Total Ink, Op for Opacity.
        Readout::TotalInk => rows(vec![("Σ:", pct(|r| r.total_ink))]),
        Readout::Opacity => rows(vec![("Op:", pct(|r| r.opacity))]),
    }
}

/// A Multichannel document's Actual Color lists its channels by name, so it uses full-width rows,
/// leaving the value clear of a long name.
fn wide_readout(mode: ColorMode, r: Readout) -> bool {
    r == Readout::ActualColor && mode == ColorMode::Multichannel
}

/// The colour cells of the readouts the panel menu picks (`info_panel_options`): each readout is a block of rows,
/// the first on the left and the second on the right, as in Photoshop; a Multichannel channel list takes the
/// full width below them.
struct ReadoutCells {
    halves: [Vec<InfoCell>; 2],
    wide: Vec<InfoCell>,
}

/// Whether craft's Info panel shows the colour cells: its RGB and CMYK are Actual Color and CMYK Color of an RGB document.
fn default_readouts(app: &PhotocraftApp) -> bool {
    app.ui.info_panel == crate::info_panel_options::InfoPanelState::default()
        && app.session.active().is_some_and(|st| matches!(st.doc.mode, ColorMode::Rgb | ColorMode::Indexed))
}

/// The cells of [`ReadoutCells`] for the sample under the pointer at `sampled`, dashes without one.
fn readout_cells(app: &mut PhotocraftApp, sampled: Option<(i32, i32)>) -> ReadoutCells {
    let shown = app.ui.info_panel.shown();
    let Some(st) = app.session.active() else { return ReadoutCells { halves: Default::default(), wide: Vec::new() } };
    let mode = st.doc.mode;
    let channels: Vec<(String, bool)> = st.doc.channels.iter().map(|c| (c.name.clone(), c.spot.is_some())).collect();
    let proof_space = if shown.contains(&Readout::ProofColor) { photocraft_engine::sampler_cmds::proof_space(app.session.color(), &st.doc) } else { None };
    let rgba = sampled.and_then(|p| pointer_sample(app, p));
    // The readouts of the sample, through the same conversions as the Color Sampler points
    // (`sampler_cmds::readouts`), including CMYK for the document's RGB profile.
    let values = rgba.and_then(|c| app.session.active().map(|s| photocraft_engine::sampler_cmds::readouts(&s.doc, c)));
    // Proof Color through the document's Proof Setup, only while a readout shows it.
    let proof = rgba
        .filter(|_| proof_space.is_some())
        .and_then(|c| app.session.active().and_then(|s| photocraft_engine::sampler_cmds::proof_readout(app.session.color(), &s.doc, [c[0], c[1], c[2]])));
    // The extra channels only feed a Multichannel document's Actual Color.
    let read = sampled.filter(|_| mode == ColorMode::Multichannel && shown.contains(&Readout::ActualColor)).map(|p| pointer_channels(app, p));
    let doc = DocInfo { mode, channels: &channels, proof: proof_space };
    let sample = Sample { v: values.as_ref(), proof: proof.as_ref(), read: read.as_deref().map(Vec::as_slice) };
    let cells = |rows: Vec<(String, String)>| -> Vec<InfoCell> { rows.into_iter().map(|(k, v)| (Label::from(k), Some(Label::from(v)))).collect() };
    let (narrow, wide): (Vec<_>, Vec<_>) =
        shown.iter().map(|r| (wide_readout(mode, *r), readout_rows(&doc, *r, sample))).filter(|(_, rows)| !rows.is_empty()).partition(|(wide, _)| !*wide);
    let mut halves: [Vec<InfoCell>; 2] = Default::default();
    for (i, (_, rows)) in narrow.into_iter().enumerate() {
        halves[i % 2].extend(cells(rows));
    }
    ReadoutCells { halves, wide: wide.into_iter().flat_map(|(_, rows)| cells(rows)).collect() }
}

/// Positions and sizes in the Info panel use fixed decimals and mark percentages.
fn unit_readout(units: &UnitsAndRulers, px: f64, dpi: f64, extent: f64) -> Label {
    let unit = units.rulers;
    let decimals = if unit == Unit::Millimeters { 1 } else { unit.decimals() };
    let value = unit.from_px(px, dpi, extent, units.point_size.per_inch());
    // Keep the existing half-away-from-zero rounding, including a half tenth of a percent.
    let scale = 10f64.powi(decimals as i32);
    let rounded = (value * scale).round() / scale;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    let suffix = if unit == Unit::Percent { "%" } else { "" };
    Label::from(format!("{rounded:.decimals$}{suffix}"))
}

/// The Info panel's ruler cells (#11991), shown while the Ruler tool is active and a ruler is
/// drawn: the angle and length(s), and the point and size the X/Y and W/H cells show instead of
/// the pointer's and the selection's.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RulerRows {
    /// The angle and length (a plain ruler) or the angle and both arms' lengths (a protractor), as value strings;
    /// the panel words their names.
    pub(crate) measure: InfoMeasure,
    /// The start point (a plain ruler) or the second arm's end (a protractor), in document pixels.
    pub(crate) point: [f64; 2],
    /// End minus start, signed and y down, for a plain ruler. A protractor's is not measured, so
    /// W/H keep showing what they show today.
    pub(crate) size: Option<[f64; 2]>,
}

/// Keep the existing one-decimal angle formatting, but avoid displaying negative zero.
fn ruler_angle_readout(angle: f64) -> String {
    let formatted = format!("{angle:.1}");
    format!("{}°", if formatted == "-0.0" { "0.0" } else { formatted.as_str() })
}

/// [`RulerRows`] for the active document, or `None` with another tool or no ruler. Lengths are in
/// the ruler unit with 2 decimals and the angle has 1 decimal and "°"; the options bar's Use
/// Measurement Scale never changes them, as measured.
pub(crate) fn ruler_rows(app: &PhotocraftApp) -> Option<RulerRows> {
    if app.ui.tool != crate::state::Tool::Ruler {
        return None;
    }
    let doc = &app.session.active()?.doc;
    let r = crate::analysis::canvas::live_ruler(app)?;
    // A unit scale: the Info panel reads pixels converted to the ruler unit, never the scale.
    let info = photocraft_engine::analysis_cmds::ruler_info(&r, &Default::default());
    let g = |k: &str| info[k].as_f64();
    let units = &app.session.prefs().units_and_rulers;
    let dpi = f64::from(doc.resolution_dpi);
    let length = |px: f64| {
        let v = units.rulers.from_px(px, dpi, f64::from(doc.size.width), units.point_size.per_inch());
        format!("{v:.2}")
    };
    let angle = ruler_angle_readout(g("angle")?);
    match r.protractor {
        None => Some(RulerRows { measure: InfoMeasure::line(angle, length(g("l1")?)), point: r.start, size: Some([g("w")?, g("h")?]) }),
        Some(q) => Some(RulerRows { measure: InfoMeasure::protractor(angle, length(g("l1")?), length(g("l2")?)), point: q, size: None }),
    }
}

/// The 8-bit value of a channel read 0..1.
fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Resolve a custom ICC file only when its working-space setting changes, or when its server stops or starts answering
/// (the built-in converter stands in for it meanwhile), not every pointer frame.
fn working_cmyk_converter(app: &PhotocraftApp) -> craft::cms::convert::CmykConverter {
    let color = app.session.color();
    let spec = &color.settings.working_cmyk;
    let key = egui::Id::unique("Info working CMYK converter");
    // Read before the converter is built, so one built from the stand-in is not kept once the file answers.
    let revision = color.working_space_revision();
    if let Some((stored, at, converter)) = app.ctx().data(|data| data.get_temp::<(String, u64, craft::cms::convert::CmykConverter)>(key))
        && stored == *spec
        && at == revision
    {
        return converter;
    }
    let converter = photocraft_engine::sampler_cmds::working_cmyk(&app.session);
    app.ctx().data_mut(|data| data.insert_temp(key, (spec.clone(), revision, converter.clone())));
    converter
}

/// The Quick Mask channel under the pointer as an 8-bit K value, or `None` out of Quick Mask or off the image.
pub(crate) fn quick_mask_k(app: &PhotocraftApp, (x, y): (i32, i32)) -> Option<u8> {
    let mask = app.session.active()?.doc.quick_mask.as_ref()?;
    Some(byte(mask.surface.sample_channel(x, y, 0)))
}

/// The CMYK cell in Quick Mask on an RGB 32-bit document (#28223): C, M and Y 0 % and K = 100 x (1 - mask) %, rounded.
/// `None` for the cases that were not measured (8- and 16-bit, other colour modes, a mask value below 0 or above 1),
/// which keep the composite under the pointer.
fn quick_mask_cmyk(app: &PhotocraftApp, (x, y): (i32, i32)) -> Option<[u8; 4]> {
    let doc = &app.session.active()?.doc;
    if doc.mode != photocraft_doc::ColorMode::Rgb || doc.depth != photocraft_color::SampleType::F32 {
        return None;
    }
    let mask = f64::from(doc.quick_mask.as_ref()?.surface.sample_channel(x, y, 0));
    (0.0..=1.0).contains(&mask).then(|| [0, 0, 0, ((1.0 - mask) * 100.0).round() as u8])
}

/// The Color Table index of the pixel at `(x, y)` in an Indexed Color document (#17538): the
/// transparent entry for a clear pixel, else the index recorded with the pixels while it holds, so
/// entries of one colour stay apart, else the nearest opaque entry to the pixel's colour. `None`
/// without a Color Table. Indexed documents have one layer: the recorded one, or the first with pixels.
pub(crate) fn pointer_index(app: &PhotocraftApp, (x, y): (i32, i32)) -> Option<u8> {
    let doc = &app.session.active()?.doc;
    let table = doc.color_table.as_ref()?;
    let known = doc.color_indices.as_ref();
    let has_pixels = |l: &&photocraft_doc::Layer| l.surface().is_some();
    let layer = known.and_then(|k| doc.layers.iter().filter(has_pixels).find(|l| l.id == k.layer)).or_else(|| doc.layers.iter().find(has_pixels))?;
    let surf = layer.surface()?;
    // A clear pixel is on the transparent entry, whatever index was recorded for it.
    let c = surf.rgba(x, y);
    if c[3] <= 0.0 {
        return table.transparent;
    }
    let at = photocraft_geom::Rect::from_xywh(x, y, 1, 1);
    if let Some(&i) = known.and_then(|k| k.known(layer.id, surf, at)).as_deref().and_then(<[u8]>::first) {
        return Some(i);
    }
    u8::try_from(table.nearest_paint([c[0], c[1], c[2]])).ok()
}

/// The Info panel's first colour readout under the pointer: RGB out of Quick Mask, one K row in Quick Mask (#17797).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FirstColorReadout {
    /// 8-bit sRGB.
    Rgb([u8; 3]),
    /// The Quick Mask channel (0 = black / masked, 255 = white / selected).
    K(u8),
}

/// The first colour readout [`readings`] carries for the active document.
pub(crate) fn first_color_readout(app: &PhotocraftApp, color: Option<InfoColor>) -> Option<FirstColorReadout> {
    let color = color?;
    if app.session.active().is_some_and(|st| st.doc.quick_mask.is_some()) {
        Some(FirstColorReadout::K(color.rgb[0]))
    } else {
        Some(FirstColorReadout::Rgb(color.rgb))
    }
}

/// CMYK percent for the pointer sample `c`, through the same path as out of Quick Mask. With `working_cmyk` (an RGB
/// document) the selected working CMYK converts it, as in the Color Picker.
fn pointer_cmyk(
    app: &mut PhotocraftApp,
    pointer: Option<(i32, i32)>,
    c: [f32; 4],
    cmyk_space: Option<&std::sync::Arc<photocraft_color::convert::CmykSpace>>,
    working_cmyk: bool,
) -> [u8; 4] {
    let native = pointer.and_then(|point| pointer_cmyk_sample(app, point));
    let cmyk = native.map(|inks| inks.map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as i32)).unwrap_or_else(|| {
        if !working_cmyk {
            photocraft_color::convert::with_cmyk_space(cmyk_space, || photocraft_engine::sampler_cmds::device_cmyk(c[0], c[1], c[2]))
        } else {
            let working = working_cmyk_converter(app);
            photocraft_engine::sampler_cmds::device_cmyk_in(&working, [c[0], c[1], c[2]])
        }
    });
    cmyk.map(|v| v.clamp(0, 100) as u8)
}

/// The pixel the Info panel reads: the pointer's, or the start of a live gradient drag, and none for a classic one.
fn pointer_pixel(app: &PhotocraftApp, gradient: Option<&GradientReadout>) -> Option<(i32, i32)> {
    match gradient {
        Some(GradientReadout::Classic { .. }) => None,
        Some(GradientReadout::Live { start }) => Some(*start),
        None => hover_pixel(app),
    }
}

enum GradientReadout {
    Classic { from: [f64; 2], to: [f64; 2] },
    Live { start: (i32, i32) },
}

fn gradient_readout(app: &PhotocraftApp, unit: Unit) -> Option<GradientReadout> {
    use photocraft_doc::ColorMode;

    let drag = &app.canvas_tools.gradient;
    let doc = &app.session.active()?.doc;
    if app.ui.tool != crate::state::Tool::Gradient
        || !drag.started
        || drag.redraw.is_some()
        || unit != Unit::Pixels
        || app.current_zoom() != 1.0
        || matches!(doc.mode, ColorMode::Bitmap | ColorMode::Duotone | ColorMode::Multichannel)
        || crate::canvas::paint_target(app).as_str() != Some("pixels")
    {
        return None;
    }

    let from = drag.from?.map(f64::from);
    if crate::gradient_ui::live_mode(app) {
        let start = (from[0].floor() as i32, from[1].floor() as i32);
        return doc.bounds().contains(start.0, start.1).then_some(GradientReadout::Live { start });
    }

    Some(GradientReadout::Classic { from, to: drag.to.map(f64::from) })
}

fn classic_gradient_measure(app: &PhotocraftApp, from: [f64; 2], to: [f64; 2]) -> InfoMeasure {
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    // Document Y points down. A horizontal drag to the left is shown as positive 180 degrees.
    let angle = (0.0 - dy).atan2(dx).to_degrees();
    let env = Env::of_root(app.ctx());
    let format = env.format();
    let number = |value, digits| format.number_ungrouped(value, digits);
    InfoMeasure::move_drag([number(dx, 0), number(dy, 0)], format!("{}°", number(angle, 1)), number(dx.hypot(dy), 2))
}

/// The turn of a Perspective Crop quad's top edge, with one decimal and never a negative zero or half turn (#27203).
fn perspective_angle(app: &PhotocraftApp, degrees: f64) -> InfoMeasure {
    let tenths = (degrees * 10.0).round();
    let shown = if tenths == 0.0 {
        0.0
    } else if tenths == -1800.0 {
        180.0
    } else {
        tenths / 10.0
    };
    InfoMeasure::angle(format!("{}°", Env::of_root(app.ctx()).format().number_ungrouped(shown, 1)))
}

/// Whether the selected Eyedropper holds a press that samples. Its temporary use with Alt was not measured.
pub(crate) fn eyedropper_samples(app: &PhotocraftApp) -> bool {
    app.ui.tool == crate::state::Tool::Eyedropper && app.canvas_tools.eyedropper.sampling_on(app.ctx()).is_some()
}

/// What the Info panel shows now: the colour under the pointer (RGB and CMYK, or one K row in Quick Mask), its
/// position, the selection's or pending crop frame's size (with the Ruler tool, a drawn ruler's point and size), the
/// document size and `samplers`, extra colour cells (the panel passes none: Color Samplers have their own cells below,
/// #11735). A guide being dragged (#5728) shows its position on its own axis
/// only, even when the pointer is outside the canvas. Without a document the readings are empty, which the panel
/// shows as its no-document notice.
pub(crate) fn readings<'a>(app: &mut PhotocraftApp, samplers: &'a [(SamplerReadout, [Label; 2])]) -> InfoReadings<'a> {
    let Some(st) = app.session.active() else { return InfoReadings::new() };
    let in_quick_mask = st.doc.quick_mask.is_some();
    let (size, origin, dpi, idx) = (st.doc.size, st.doc.ruler_origin, f64::from(st.doc.resolution_dpi), app.session.active_index());
    let cmyk_space = photocraft_compose::cmyk_space(&st.doc);
    let working_cmyk = st.doc.mode == photocraft_doc::ColorMode::Rgb;
    let selection = st.doc.selection.as_ref().map(photocraft_compose::bounds::content_bounds).map(|r| [r.width() as f64, r.height() as f64]);
    // Positions and sizes in the ruler unit (Preferences › Units & Rulers).
    let units = app.session.prefs().units_and_rulers.clone();
    let extent = [f64::from(size.width), f64::from(size.height)];
    // With the Crop tool, W and H are the pending frame's, as in Photoshop (#3145).
    // With a drawn ruler and the Ruler tool, X/Y are its point and W/H its size (#11991).
    // While the Move tool drags a layer selection box they are the box's (#28548). A pixel selection's size stays:
    // what shows with both is not measured.
    let ruler = ruler_rows(app);
    // With a Perspective Crop quad, W and H are the size its commit gives and A its top edge's angle (#27203).
    let perspective = crate::perspective_crop_ui::info_values(app);
    let wh = match &perspective {
        Some(values) => values.size,
        None => ruler.as_ref().and_then(|r| r.size).or(crate::crop_ui::info_size(app)).or(selection).or(crate::move_box::size(app)),
    };
    let guide = idx.and_then(|idx| craft::ui::canvas_controls::reading::running(app.ctx(), CanvasHost::primary(app, idx).canvas_id()));
    let gradient = gradient_readout(app, units.rulers);
    let pointer = pointer_pixel(app, gradient.as_ref());
    // While the Eyedropper samples, the colour cells are empty and X and Y still follow the pointer (#27175).
    let sampled = pointer.filter(|_| !eyedropper_samples(app));
    let rgba = sampled.and_then(|p| pointer_sample(app, p));
    // Indexed Color: an Idx row under R / G / B, blank off the canvas like them (#17538).
    let indexed = app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed && st.doc.color_table.is_some());
    let index = indexed.then(|| sampled.and_then(|p| pointer_index(app, p)));
    let color = if in_quick_mask {
        // First readout: the Quick Mask channel as K. Second readout (CMYK): K = 100 x (1 - mask) in an RGB 32-bit
        // document (#28223); the other cases stay the composite under the pointer (*not measured*).
        match sampled.and_then(|p| quick_mask_k(app, p)) {
            Some(k) => {
                let cmyk = match (sampled.and_then(|p| quick_mask_cmyk(app, p)), rgba) {
                    (Some(inks), _) => inks,
                    (None, Some(c)) => pointer_cmyk(app, pointer, c, cmyk_space.as_ref(), working_cmyk),
                    (None, None) => [0, 0, 0, 0],
                };
                Some(InfoColor::from_parts([k, k, k], cmyk))
            }
            None => None,
        }
    } else {
        rgba.map(|c| {
            // Colour-managed CMYK in percent like Photoshop's readout, through the same conversion as the Color
            // Picker (#8101) and the Color Sampler readout (`sampler_cmds::device_cmyk`).
            InfoColor::from_parts([byte(c[0]), byte(c[1]), byte(c[2])], pointer_cmyk(app, pointer, c, cmyk_space.as_ref(), working_cmyk))
        })
    };
    // Measured from the rulers' zero point (#2955).
    let at = |axis: usize, px: f64| unit_readout(&units, px - origin[axis], dpi, extent[axis]);
    let position = match (&ruler, guide) {
        (Some(r), _) => Some([at(0, r.point[0]), at(1, r.point[1])]),
        (None, Some(g)) if g.along == craft::behavior::Axis::Y => Some([at(0, g.position), Label::Empty]),
        (None, Some(g)) => Some([Label::Empty, at(1, g.position)]),
        (None, None) => match &gradient {
            Some(GradientReadout::Classic { to, .. }) => Some([at(0, to[0].floor()), at(1, to[1].floor())]),
            _ => pointer.map(|p| [at(0, f64::from(p.0)), at(1, f64::from(p.1))]),
        },
    };
    let measure = match gradient {
        Some(GradientReadout::Classic { from, to }) => Some(classic_gradient_measure(app, from, to)),
        _ => perspective.map(|values| perspective_angle(app, values.angle)).or(ruler.map(|r| r.measure)),
    };
    let extent_labels = wh.map(|[w, h]| [unit_readout(&units, w, dpi, extent[0]), unit_readout(&units, h, dpi, extent[1])]);
    InfoReadings::new()
        .color(color)
        .position(position)
        .extent(extent_labels)
        .measure(measure)
        .document(Some([size.width, size.height]))
        .samplers(samplers)
        .index(index)
}

/// Whether the foreground or background Color Picker is open and samples the image (#19717). The system colour dialog
/// that stands in for it (an external picker, #19868) never samples, so it does not count; the app's own picker shown
/// when the system dialog cannot open does.
pub(crate) fn tool_color_picker_open(app: &PhotocraftApp) -> bool {
    use crate::color_picker_ui::PickTarget;
    crate::color_picker_ui::find(app, |target| matches!(target, PickTarget::Foreground | PickTarget::Background))
        .is_some_and(|(id, _)| app.framework.dialogs.get_by_id::<craft::color_ui::ui::ColorPickerDialog>(id).is_some_and(|picker| !picker.is_external()))
}

/// The Info panel's hint line: while the foreground or background Color Picker is open, a click on the image picks
/// its new colour (#19717), and so does Edit › Fill (#14654). The longer text the 32-bit picker first shows is not measured, so it is left out.
pub(crate) fn hint(app: &PhotocraftApp) -> Option<Label> {
    // Edit › Fill open: the Eyedropper it shows picks the Foreground colour with a click (#14654).
    let fill_pick = crate::dialogs::canvas_input::armed(app) == Some(crate::dialogs::canvas_input::DialogPick::FillForeground);
    (tool_color_picker_open(app) || fill_pick).then(|| Label::from(tl!("Click image to choose new color")))
}

/// One size of the Document Sizes line: zero reads "0 bytes", as the status bar writes it, and any other size is compact.
fn document_size_text(units: &Units, bytes: u64) -> String {
    if bytes == 0 { units.file_size(bytes) } else { super::chrome_ui::fmt_bytes(bytes) }
}

/// Photoshop's Info panel: colour under the pointer (RGB and CMYK, or one K row in Quick Mask), position, selection size,
/// and the hint line.
pub(super) fn info_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let in_quick_mask = app.session.active().is_some_and(|st| st.doc.quick_mask.is_some());
    let samplers = samplers::sampler_rows(app);
    // The panel draws its samplers itself: the shared panel has one fixed readout for all of them.
    let readings = readings(app, &[]);
    // The shared panel's colour cells are RGB and CMYK; another choice of readouts (or a document mode) is drawn here.
    let cells = (!in_quick_mask && readings.document.is_some() && !default_readouts(app)).then(|| {
        let unit = app.session.prefs().units_and_rulers.rulers;
        let sampled = pointer_pixel(app, gradient_readout(app, unit).as_ref()).filter(|_| !eyedropper_samples(app));
        readout_cells(app, sampled)
    });
    let has_document = readings.document.is_some();
    let format = Env::of(ui).units();
    let sizes = super::chrome_ui::status_values(app).document_sizes.map(|(flat, layered)| [flat, layered].map(|bytes| document_size_text(&format, bytes)));
    let units = [Unit::Pixels, Unit::Inches, Unit::Centimeters, Unit::Millimeters, Unit::Points, Unit::Picas, Unit::Percent];
    let current = app.session.prefs().units_and_rulers.rulers;
    // Use the reference application's English spellings only in the Info panel.
    // Preserve translated unit names supplied by the surrounding environment.
    let names = Env::of(ui).words::<UnitWords>();
    let english_names = names.centimetres_name.as_str() == "Centimetres" && names.millimetres_name.as_str() == "Millimetres";
    let words = english_names.then(|| {
        WordRows::new()
            .row(Word::keyed("units.centimetresName", "Centimetres"), "Centimeters")
            .row(Word::keyed("units.millimetresName", "Millimetres"), "Millimeters")
    });
    let show = |ui: &mut Ui| {
        if in_quick_mask {
            show_quick_mask_info(ui, &readings, first_color_readout(app, readings.color), sizes.as_ref(), &units, current)
        } else if let Some(cells) = &cells {
            show_readout_info(ui, &readings, cells, sizes.as_ref(), &units, current)
        } else {
            let sizes = sizes.map(|[flat, layered]| InfoDocumentSizes::new(flat, layered));
            let readings = readings.document_sizes(sizes);
            let (_, picked) =
                InfoPanel::new(tl!("Info"), &readings).show_with_ruler_units(ui, &units.map(crate::prefs::unit_kind), crate::prefs::unit_kind(current));
            picked.and_then(|kind| units.into_iter().find(|&unit| crate::prefs::unit_kind(unit) == kind))
        }
    };
    let picked = match words {
        Some(words) => with_env(ui, |set| set.words = Some(WordsOverride::Overlay(words)), show),
        None => show(ui),
    };
    apply_ruler_unit(app, picked, current);
    samplers::show(app, ui, &samplers);
    if let Some(hint) = hint(app) {
        Text::new(hint).shade(Shade::Faint).elide(Elide::End).show(ui);
    }
    tool_hint(app, ui, has_document);
}

/// The temporary Move tool's hint while Ctrl is held over the Eyedropper (#17729).
fn temporary_move_hint(mods: craft::keymap::Mods) -> [Option<&'static str>; 2] {
    let mac = cfg!(target_os = "macos");
    match (mods.alt, mods.shift) {
        (true, false) => [Some(tl!("Drag to move the layer or a copy of the selection.")), Some(tl!("Shift constrains it to 45 degree steps."))],
        (false, true) => [Some(tl!("Drag to move the layer or selection in 45 degree steps.")), None],
        _ if mac => [Some(tl!("Drag to move the layer or selection.")), Some(tl!("Shift and Option change the move options."))],
        _ => [Some(tl!("Drag to move the layer or selection.")), Some(tl!("Shift and Alt change the move options."))],
    }
}

/// The hint of the Brush tool's Alt eyedropper (#17730): shorter than the Eyedropper's own.
fn temporary_eyedropper_hint() -> &'static str {
    tl!("Click to choose a new foreground color")
}

#[cfg(test)]
#[path = "../info_eyedropper_tool_hint_tests.rs"]
mod info_eyedropper_tool_hint_tests;

#[cfg(test)]
#[path = "../info_temporary_move_hint_tests.rs"]
mod info_temporary_move_hint_tests;

#[cfg(test)]
#[path = "../info_temporary_eyedropper_hint_tests.rs"]
mod info_temporary_eyedropper_hint_tests;

/// A name and its value, or `None` for a dash — same cell shape as craft's Info panel.
type InfoCell = (Label, Option<Label>);

fn apply_ruler_unit(app: &mut PhotocraftApp, picked: Option<Unit>, current: Unit) {
    if let Some(unit) = picked
        && unit != current
        && let Err(error) = app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": unit.name()}))
    {
        app.ui.status = error;
    }
}

fn info_number(value: Option<impl ToString>) -> Option<Label> {
    value.map(|value| Label::from(value.to_string()))
}

fn info_percent(value: Option<u8>) -> Option<Label> {
    value.map(|value| Label::from(format!("{value}%")))
}

fn info_half(ui: &mut Ui, cells: &[InfoCell]) {
    let _ = FieldGroup::new(Label::from("")).gap(Gap::Tight).show(ui, |ui, _| {
        for (name, value) in cells {
            let value = value.clone().unwrap_or_else(|| Label::from(DASH));
            let _ = Field::new(name.clone()).value(value.as_str()).show(ui, |ui, _| {
                Text::new(value.clone()).show(ui);
            });
        }
    });
}

fn info_block(ui: &mut Ui, [left, right]: &[Vec<InfoCell>; 2]) {
    let _ = Grid::new(&HALVES).fit(GridFit::Fixed).cells(CellAlign::Top).show(ui, |ui, _| {
        info_half(ui, left);
        info_half(ui, right);
    });
}

/// The coordinate block with the same ruler-unit picker used by the standard Info panel.
fn info_block_with_ruler_units(ui: &mut Ui, [left, right]: &[Vec<InfoCell>; 2], label: &Label, units: &[Unit], current: Unit) -> Option<Unit> {
    let kinds: Vec<_> = units.iter().copied().map(crate::prefs::unit_kind).collect();
    let current_kind = crate::prefs::unit_kind(current);
    let numbers = Env::of(ui).units();
    let opener = Grid::new(&HALVES)
        .fit(GridFit::Fixed)
        .cells(CellAlign::Top)
        .show(ui, |ui, _| {
            let position = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                let opener = IconButton::new(IconId::new("sampler"))
                    .label(label.clone())
                    .popup(PopupKind::Menu)
                    .popup_mark(PopupMark::Menu)
                    .choice(numbers.name(current_kind))
                    .show(ui);
                info_half(ui, left);
                opener.response
            });
            let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Icon::new(IconId::new("marquee_rect").into()).show(ui);
                info_half(ui, right);
            });
            position.inner
        })
        .inner
        .flatten()?;
    let entries: Vec<_> = kinds.iter().map(|&kind| Entry::new(kind, numbers.name(kind).as_str().replace('&', "&&")).checked(kind == current_kind)).collect();
    Menu::new(label.clone())
        .values()
        .opened_by(&opener, Trigger::Press)
        .pick(ui, &entries)
        .picked
        .and_then(|kind| units.iter().copied().find(|&unit| crate::prefs::unit_kind(unit) == kind))
}

/// Info panel while Quick Mask is on: the first colour half is one K row (the mask under the pointer); the second
/// half and the rest of the panel match today's layout.
fn show_quick_mask_info(
    ui: &mut Ui,
    readings: &InfoReadings<'_>,
    first_readout: Option<FirstColorReadout>,
    sizes: Option<&[String; 2]>,
    units: &[Unit],
    current: Unit,
) -> Option<Unit> {
    let words = Env::of(ui).words::<InfoWords>();
    if readings.document.is_none() {
        let _ = Notice::new(Tone::Neutral, words.no_document.clone()).layout(NoticeLayout::Centred).show(ui);
        return None;
    }
    let name = |label: &Label| label.clone();
    let color = readings.color;
    // One K row from [`first_color_readout`] (Quick Mask channel under the pointer).
    let k = match first_readout {
        Some(FirstColorReadout::K(k)) => Some(k),
        _ => None,
    };
    let first = vec![(name(&words.k), info_number(k))];
    let cmyk =
        [&words.c, &words.m, &words.y, &words.k].iter().enumerate().map(|(at, label)| (name(label), info_percent(color.map(|color| color.cmyk[at])))).collect();
    show_info_blocks(ui, readings, [first, cmyk], &[], sizes, units, current)
}

/// Info panel with the readouts the panel menu picks ([`ReadoutCells`]) in place of the shared panel's RGB and CMYK.
fn show_readout_info(
    ui: &mut Ui,
    readings: &InfoReadings<'_>,
    cells: &ReadoutCells,
    sizes: Option<&[String; 2]>,
    units: &[Unit],
    current: Unit,
) -> Option<Unit> {
    show_info_blocks(ui, readings, cells.halves.clone(), &cells.wide, sizes, units, current)
}

/// The blocks both custom panels share: `color` (two halves) and the full-width `wide` rows, the measure, the position
/// and size with the ruler units, and the document sizes.
fn show_info_blocks(
    ui: &mut Ui,
    readings: &InfoReadings<'_>,
    color: [Vec<InfoCell>; 2],
    wide: &[InfoCell],
    sizes: Option<&[String; 2]>,
    units: &[Unit],
    current: Unit,
) -> Option<Unit> {
    let words = Env::of(ui).words::<InfoWords>();
    let name = |label: &Label| label.clone();
    let mut picked = None;
    let _ = Stack::new().label(Label::from(tl!("Info").to_owned())).show(ui, |ui, _| {
        let mut blocks = vec![color.clone()];
        match &readings.measure {
            Some(InfoMeasure::Line { angle, length, .. }) => {
                blocks.push([vec![(name(&words.angle), Some(angle.clone()))], vec![(name(&words.length), Some(length.clone()))]]);
            }
            Some(InfoMeasure::Protractor { angle, first, second, .. }) => {
                blocks.push([
                    vec![(name(&words.angle), Some(angle.clone()))],
                    vec![(name(&words.length1), Some(first.clone())), (name(&words.length2), Some(second.clone()))],
                ]);
            }
            Some(InfoMeasure::Angle { angle, .. }) => {
                blocks.push([vec![(name(&words.angle), Some(angle.clone()))], Vec::new()]);
            }
            // InfoMeasure is non-exhaustive; keep today's behaviour for unknown variants.
            _ => {}
        }
        let (position, extent) = (readings.position.as_ref(), readings.extent.as_ref());
        let axes = [(name(&words.x), name(&words.w)), (name(&words.pos_y), name(&words.h))];
        let (mut at, mut size) = (Vec::new(), Vec::new());
        for (axis, (position_name, extent_name)) in axes.into_iter().enumerate() {
            at.push((position_name, position.map(|at| at[axis].clone())));
            size.push((extent_name, extent.map(|size| size[axis].clone())));
        }
        blocks.push([at, size]);
        let position_block = blocks.len() - 1;
        for (at, block) in blocks.iter().enumerate() {
            if at > 0 {
                Divider::horizontal().show(ui);
            }
            if at == position_block {
                picked = info_block_with_ruler_units(ui, block, &words.ruler_units, units, current);
            } else {
                info_block(ui, block);
            }
            // A channel list takes the full width below the colour halves.
            if at == 0 && !wide.is_empty() {
                info_half(ui, wide);
            }
        }
        if let Some([flat, layered]) = sizes {
            let line = words.document_sizes.fill(&[("flattened", flat.as_str()), ("layered", layered.as_str())]);
            Divider::horizontal().show(ui);
            Text::new(Label::from(line)).show(ui);
        }
    });
    picked
}

/// Whether a Zoom tool click zooms in: the option, or the tool held by its key.
fn zooms_in(app: &PhotocraftApp) -> bool {
    app.ui.tool_options.zoom_in || crate::spring_tools::holds(app, crate::state::Tool::Zoom)
}

/// What the Zoom and Hand tools' Info hints read from the app rather than the pointer and keys: the options bar's zoom
/// direction, which it changes without a command, whether a canvas drag is on, whose end shows the hint for the
/// keys held then, and whether the canvas has turned the selected Hand off, which a dialog's page, an eyedropper or the
/// HUD Color Picker does without a command, whether a button is pressed in this frame or down, and the keys the Hand's
/// hint reads: the Hand's panel then runs in the press frame, which is where it reads the keys the drag keeps its line
/// of, and in the frame of the release, which ends the kept line. The buttons and the keys are those of the viewport
/// that shows the canvas, which a panel in an OS window of its own does not get in its own input. The Info panel's
/// version holds it, so the panel does not replay a stale hint.
pub(crate) fn zoom_hint_inputs(app: &PhotocraftApp) -> Option<ZoomHintInputs> {
    use crate::state::Tool;

    matches!(app.ui.tool, Tool::Zoom | Tool::Hand).then(|| {
        let hand = app.ui.tool == Tool::Hand;
        let ctx = app.ctx();
        let canvas = canvas_viewport(ctx);
        let mods = canvas_mods(ctx);
        (
            zooms_in(app),
            crate::canvas::tools::in_gesture(app),
            hand && hand_is_off(app),
            hand.then(|| ctx.input_for(canvas, |input| (input.pointer.any_pressed(), input.pointer.any_down()))),
            hand.then_some((mods.alt, mods.cmd || mods.ctrl)),
        )
    })
}

/// [`zoom_hint_inputs`]: the zoom direction, a drag, the Hand turned off, the Hand's press and held button, and its Alt
/// and Ctrl.
pub(crate) type ZoomHintInputs = (bool, bool, bool, Option<(bool, bool)>, Option<(bool, bool)>);

/// Whether the canvas has turned off what the selected Hand does: a dialog's pick takes the drag, a transform box holds
/// the canvas (one still committing in the background included), or the HUD Color Picker is up.
fn hand_is_off(app: &PhotocraftApp) -> bool {
    app.ui.transform.is_some() || crate::color_hud::is_open(&app.ui) || crate::dialogs::canvas_input::armed(app).is_some()
}

/// A held Hand or a Move press supersedes the Rotate View hint.
pub(crate) fn rotate_view_hint_blocked_by_canvas_tool(app: &PhotocraftApp) -> bool {
    app.ui.tool == crate::state::Tool::RotateView && (crate::hold_keys::reposition_held(app) || app.canvas_tools.mover.has_active_press())
}

/// Whether a Zoom tool click in direction `inward` changes the active view's zoom: not at the greatest zoom inward
/// or at the document's least zoom outward (#17964).
fn zoom_can_step(app: &PhotocraftApp, inward: bool) -> bool {
    use craft::behavior::{canvas::ZoomScheme, kurbo::Size};

    let Some(document) = app.session.active() else { return true };
    let size = Size::new(f64::from(document.doc.size.width), f64::from(document.doc.size.height));
    let zoom = app.current_zoom();
    let next = ZoomScheme::PHOTOSHOP.step(f64::from(zoom), if inward { 1 } else { -1 }, size);
    // The view keeps its zoom as f32, so compare there: a zoom at a limit reads a hair off the scheme's f64 limit,
    // and any other step lands on another f32.
    next as f32 != zoom
}

/// The Info line for the Hand tool: a drag scrolls the image.
fn hand_line() -> &'static str {
    if cfg!(target_os = "macos") {
        tl!("Drag to scroll the image in any direction.  Option and Command give more options")
    } else {
        tl!("Drag to scroll the image in any direction.  Alt and Ctrl give more options")
    }
}

/// The Info line for a click that zooms in with no Alt held.
fn zoom_in_line() -> &'static str {
    if cfg!(target_os = "macos") {
        tl!("Click to zoom in, or drag a marquee to zoom to that area.  Option and Command give more options.")
    } else {
        tl!("Click to zoom in, or drag a marquee to zoom to that area.  Alt and Ctrl give more options.")
    }
}

/// The hint `tool` keeps while a mouse button is down: the one of its press frame, which reads the keys the press
/// brings. Another button pressed meanwhile does not start over. The outer `None` means there is none to keep. The
/// buttons are those of the viewport that shows the canvas.
fn pressed_hint(ui: &egui::Ui, key: egui::Id, tool: crate::state::Tool) -> Option<Option<&'static str>> {
    use egui::PointerButton::{Extra1, Extra2, Middle, Primary, Secondary};

    // A button down since an earlier frame: `any_pressed` is also true for a second button's press.
    let held = ui.ctx().input_for(canvas_viewport(ui.ctx()), |input| {
        [Primary, Secondary, Middle, Extra1, Extra2].into_iter().any(|button| input.pointer.button_down(button) && !input.pointer.button_pressed(button))
    });
    if !held {
        return None;
    }
    ui.ctx().data(|data| data.get_temp::<PressedHint>(key)).filter(|(of, _)| *of == tool).map(|(_, hint)| hint)
}

/// The tool that showed a hint, and the hint.
type PressedHint = (crate::state::Tool, Option<&'static str>);

/// The Hand tool's Info hint over the image (#28541): Alt lends the Zoom tool zooming out and Ctrl zooming in, with
/// Alt first when both are held, as the canvas does. While the mouse button is down the hint stays what it was at the
/// press. The Ctrl and Alt lines stay empty when the zoom is at its limit in their direction; the plain Hand line shows
/// at any zoom. Off the image, and while the canvas has turned the Hand off (a dialog's pick, a transform that is still
/// committing, the HUD Color Picker), the hint is not measured and stays empty.
fn hand_hint(app: &PhotocraftApp, ui: &egui::Ui, key: egui::Id) -> Option<&'static str> {
    let tool = crate::state::Tool::Hand;
    let sizing = ui.is_sizing_pass();
    let candidate_key = key.with("hand-press-candidate");
    let frame = ui.ctx().cumulative_frame_nr();
    // The line of the press frame, before the pointer's place was checked (see below), for the frame after it only.
    let candidate = ui
        .ctx()
        .data(|data| data.get_temp::<PressCandidate>(candidate_key))
        .filter(|(of, _, pressed_in)| *of == tool && *pressed_in + 1 >= frame)
        .map(|(_, line, _)| line);
    if !sizing {
        ui.ctx().data_mut(|data| data.remove::<PressCandidate>(candidate_key));
    }
    // The HUD Color Picker takes its press from the Hand. The panel can first run after the press, when the line kept is
    // still the hover's, so this comes before the kept line.
    if crate::color_hud::is_open(&app.ui) {
        if !sizing {
            ui.ctx().data_mut(|data| data.insert_temp::<PressedHint>(key, (tool, None)));
        }
        return None;
    }
    if let Some(kept) = pressed_hint(ui, key, tool) {
        // The canvas sets the pointer's place after a docked panel has drawn, so a pointer that reached the image in
        // the frame of the press left the press frame's line measured off the image (or the reverse). The frame after
        // it reads the place of the press: the line of the press frame's keys is kept or dropped by that. Only a panel
        // that drew before the canvas leaves a candidate (see `canvas_measured_first`); one drawn after it has read the
        // place of the press already.
        let Some(line) = candidate else { return kept };
        let hint = hover_pixel(app).map(|_| line);
        if !sizing {
            ui.ctx().data_mut(|data| data.insert_temp::<PressedHint>(key, (tool, hint)));
        }
        return hint;
    }
    let mods = canvas_mods(ui.ctx());
    let line = (!hand_is_off(app)).then(|| {
        if mods.alt {
            zoom_can_step(app, false).then(|| tl!("Zoom out"))
        } else if mods.cmd || mods.ctrl {
            zoom_can_step(app, true).then(zoom_in_line)
        } else {
            Some(hand_line())
        }
    });
    let line = line.flatten();
    let hint = hover_pixel(app).and(line);
    if !sizing {
        let ctx = ui.ctx();
        // A floating panel draws after the canvas and has read the place of the press already.
        let candidate_line = line.filter(|_| ctx.input_for(canvas_viewport(ctx), |input| input.pointer.any_pressed()) && !canvas_measured_first(ctx));
        ctx.data_mut(|data| {
            data.insert_temp::<PressedHint>(key, (tool, hint));
            if let Some(line) = candidate_line {
                data.insert_temp::<PressCandidate>(candidate_key, (tool, line, frame));
            }
        });
    }
    hint
}

/// The line a press frame's keys give the Hand tool, whatever the pointer's place was then, and the frame of the press.
type PressCandidate = (crate::state::Tool, &'static str, u64);

/// The Zoom tool's Info hint (#17963): the zoom in or out a click makes over the image, flipped by Alt, or the
/// general line off the image and when the click cannot zoom further (#17964). Space alone is the temporary Hand tool
/// and shows its hint (#17965); Ctrl is the temporary Move tool, whose hint is its own item. While the mouse button is
/// down the hint stays what it was at the press.
fn zoom_hint(app: &PhotocraftApp, ui: &egui::Ui, key: egui::Id) -> Option<&'static str> {
    use craft::ui::runtime::{keys, pointer};

    let ctx = ui.ctx();
    if let Some(hint) = pressed_hint(ui, key, crate::state::Tool::Zoom) {
        return hint;
    }

    let mods = pointer::mods(ctx);
    let command = mods.cmd || mods.ctrl;
    let space = keys::held(ctx).contains(&craft::keymap::Key::Space);
    let mode_in = zooms_in(app);
    let general = tl!("Click or drag over the image to enlarge it. The options bar sets the zoom direction.");
    let hint = if command && (!space || mods.alt) {
        None
    } else if app.hover_doc.is_none() {
        Some(general)
    } else if space && !command && !mods.alt {
        Some(hand_line())
    } else {
        // Alt flips the mode; Ctrl+Space zooms in and Alt+Space out, whatever the mode.
        let inward = if mods.alt { !(mode_in || space) } else { mode_in || space };
        Some(match (zoom_can_step(app, inward), inward, mods.alt) {
            (false, _, _) => general,
            (true, true, true) => tl!("Zoom in"),
            (true, false, true) => tl!("Zoom out"),
            (true, true, false) => zoom_in_line(),
            (true, false, false) if cfg!(target_os = "macos") => tl!("Click to zoom out. Option and Command give more options."),
            (true, false, false) => tl!("Click to zoom out. Alt and Ctrl give more options."),
        })
    };
    if !ui.is_sizing_pass() {
        ctx.data_mut(|data| data.insert_temp::<PressedHint>(key, (crate::state::Tool::Zoom, hint)));
    }
    hint
}

/// The Info panel hint for the Type tool (#17908): the spacebar while it is idle, and how an open
/// text edit ends while a type layer is being edited. The other type tools (vertical, mask) are not
/// measured and keep today's behaviour of no hint line.
fn type_hint(app: &PhotocraftApp) -> [Option<&'static str>; 2] {
    let spacebar = tl!("The spacebar switches to the navigation tools.");
    if let Some(edit) = app.ui.text_edit.as_ref() {
        // Escape ends the open edit as a commit only when Preferences > Type > "Use Escape to
        // Commit" is on (a Type Mask commits on Escape whatever it says, #12070). The editor reads
        // that preference in type_tool::controls, so the hint promises no more than the editor does.
        let esc_accepts = edit.mask || app.session.prefs().type_.use_esc_to_commit;
        let commit = if esc_accepts {
            if cfg!(target_os = "macos") {
                tl!("Click outside the text, or press Escape, to accept it; Command and period discard the edit.")
            } else {
                tl!("Click outside the text, or press Escape, to accept it; Ctrl and period discard the edit.")
            }
        } else if cfg!(target_os = "macos") {
            tl!("Click outside the text to accept it; Escape, or Command and period, discard the edit.")
        } else {
            tl!("Click outside the text to accept it; Escape, or Ctrl and period, discard the edit.")
        };
        [Some(commit), Some(spacebar)]
    } else {
        [Some(spacebar), None]
    }
}

/// The Info panel hint while a transform box is open (#25382): the running drag, then how the box is applied and
/// cancelled and what the spacebar does. A corner's scale drag leaves the spacebar out, as measured.
fn transform_hint(state: crate::state::TransformHint) -> [Option<&'static str>; 2] {
    use crate::state::TransformHint;

    let mac = cfg!(target_os = "macos");
    let line = match state {
        TransformHint::Idle if mac => tl!("Return applies the transform; Escape cancels it."),
        TransformHint::Idle => tl!("Enter applies the transform; Escape cancels it."),
        TransformHint::Move if mac => tl!("Drag to move the box. Return applies the transform; Escape cancels it."),
        TransformHint::Move => tl!("Drag to move the box. Enter applies the transform; Escape cancels it."),
        TransformHint::Skew if mac => tl!("Drag to skew the box. Return applies the transform; Escape cancels it."),
        TransformHint::Skew => tl!("Drag to skew the box. Enter applies the transform; Escape cancels it."),
        TransformHint::ScaleCorner if mac => tl!("Drag to scale the box from its corner. Return applies the transform; Escape cancels it."),
        TransformHint::ScaleCorner => tl!("Drag to scale the box from its corner. Enter applies the transform; Escape cancels it."),
        TransformHint::Rotate if mac => tl!("Drag to rotate the box. Return applies the transform; Escape cancels it."),
        TransformHint::Rotate => tl!("Drag to rotate the box. Enter applies the transform; Escape cancels it."),
    };
    let spacebar = (state != TransformHint::ScaleCorner).then(|| tl!("The spacebar switches to the navigation tools."));
    [Some(line), spacebar]
}

/// The hint of an open transform box: `None` without a box, `Some(None)` for a box that has no hint of its own. An
/// applied transform that still commits in the background counts as no box: it is off the canvas and Enter does nothing.
pub(crate) fn open_transform_hint(app: &PhotocraftApp) -> Option<Option<crate::state::TransformHint>> {
    app.ui.transform.as_ref().filter(|_| crate::transform_tool::committing(app).is_none()).map(crate::state::FreeTransform::hint_state)
}

/// The Info panel's hint with the Perspective Crop tool (#27203): how a quad is drawn, or what a drag from the
/// pointer's place does to it, how the crop ends and what the spacebar does.
fn perspective_crop_hint(app: &PhotocraftApp) -> [Option<&'static str>; 2] {
    use crate::perspective_crop_ui::InfoHint;
    use craft::draw::ui::crop::PerspectiveCropZone;

    let mac = cfg!(target_os = "macos");
    let line = match crate::perspective_crop_ui::info_hint(app) {
        None => return [None, None],
        Some(InfoHint::Define) => {
            let options = if mac { tl!("Shift, Option and Command add options.") } else { tl!("Shift, Alt and Ctrl add options.") };
            return [Some(tl!("Drag a box, or click its four corners, to set the area to crop.")), Some(options)];
        }
        Some(InfoHint::Quad(PerspectiveCropZone::Inside)) if mac => tl!("Drag to move the crop area. Return applies the crop; Escape cancels it."),
        Some(InfoHint::Quad(PerspectiveCropZone::Inside)) => tl!("Drag to move the crop area. Enter applies the crop; Escape cancels it."),
        Some(InfoHint::Quad(PerspectiveCropZone::Handle)) if mac => tl!("Drag to skew the crop area. Return applies the crop; Escape cancels it."),
        Some(InfoHint::Quad(PerspectiveCropZone::Handle)) => tl!("Drag to skew the crop area. Enter applies the crop; Escape cancels it."),
        Some(InfoHint::Quad(PerspectiveCropZone::Outside)) if mac => tl!("Drag to rotate the crop area. Return applies the crop; Escape cancels it."),
        Some(InfoHint::Quad(PerspectiveCropZone::Outside)) => tl!("Drag to rotate the crop area. Enter applies the crop; Escape cancels it."),
        // The zone is non-exhaustive: one this panel does not know shows no line.
        Some(InfoHint::Quad(_)) => return [None, None],
    };
    [Some(line), Some(tl!("The spacebar switches to the navigation tools."))]
}

fn tool_hint(app: &PhotocraftApp, ui: &mut egui::Ui, has_document: bool) {
    use craft::ui::contract::{Politeness, Show as _, announce};
    use craft::ui::display::{Divider, Text};
    use craft::ui::runtime::pointer;

    let zoom_hint_key = ui.scope_id().with("info-zoom-hint");
    let mods = pointer::mods(ui.ctx());
    let transform = open_transform_hint(app);
    let [first, second] = match app.ui.tool {
        _ if !has_document => [None, None],
        _ if let Some(Some(state)) = transform => transform_hint(state),
        crate::state::Tool::Move if transform.is_none() && mods.is_none() => temporary_move_hint(mods),
        crate::state::Tool::Brush if pointer::mods(ui.ctx()).is_none() => {
            let hint = if cfg!(target_os = "macos") {
                tl!("Drag to paint with the foreground color. Shift, Option and Command change the brush options.")
            } else {
                tl!("Drag to paint with the foreground color. Shift, Alt and Ctrl change the brush options.")
            };
            [Some(hint), None]
        }
        crate::state::Tool::MixerBrush if mods.is_none() => {
            let hint = if cfg!(target_os = "macos") {
                tl!("Drag to paint with the loaded colors. Shift, Option and Command change the brush options.")
            } else {
                tl!("Drag to paint with the loaded colors. Shift, Alt and Ctrl change the brush options.")
            };
            [Some(hint), None]
        }
        crate::state::Tool::SelectionBrush => {
            let options = if cfg!(target_os = "macos") {
                tl!("Shift, Option and Command change the selection options.")
            } else {
                tl!("Shift, Alt and Ctrl change the selection options.")
            };
            [Some(tl!("Click and drag to mark an area with the Selection Brush.")), Some(options)]
        }
        crate::state::Tool::Gradient => crate::gradient_ui::tool::info_hint(pointer::mods(ui.ctx())),
        crate::state::Tool::RotateView if hover_pixel(app).is_some() => {
            let hint = if mods.alt || mods.ctrl || mods.cmd || rotate_view_hint_blocked_by_canvas_tool(app) {
                None
            } else if cfg!(target_os = "macos") {
                Some(tl!("Drag to turn the view in the direction you move.  Hold Option or Command for more options."))
            } else {
                Some(tl!("Drag to turn the view in the direction you move.  Hold Alt or Ctrl for more options."))
            };
            [hint, None]
        }
        crate::state::Tool::Brush if !mods.shift && crate::canvas::cursor_policy::alt_samples(crate::state::Tool::Brush, mods) && !mods.cmd => {
            [Some(temporary_eyedropper_hint()), None]
        }
        crate::state::Tool::Eyedropper => {
            let on_sampler = app.hover_doc.and_then(|at| crate::analysis::sampler_at(app, at)).is_some();
            let state = &app.canvas_tools.eyedropper;
            // A plain Ctrl press on a colour sampler carries it (#11749); any other Ctrl press is the Move stand-in's.
            let carries = state.carrying_sampler() || (mods == craft::keymap::Mods::CMD && on_sampler);
            if carries {
                [Some(crate::eyedropper_ui::sampler_carry_hint()), None]
            } else if mods.cmd && crate::canvas::tools::takes_command_stand_in(crate::state::Tool::Eyedropper) {
                temporary_move_hint(mods)
            } else {
                [Some(crate::eyedropper_ui::info_hint(mods, on_sampler, state.dragging_sampler())), None]
            }
        }
        crate::state::Tool::PolygonLasso => [Some(polygon_lasso_hint()), None],
        crate::state::Tool::MagicWand => [Some(magic_wand_hint()), None],
        crate::state::Tool::MagneticLasso => {
            let outline_open = app.canvas_tools.selection.magnetic.outline().is_some();
            crate::magnetic_lasso_ui::info_hint(pointer::mods(ui.ctx()), outline_open)
        }
        crate::state::Tool::Zoom => [zoom_hint(app, ui, zoom_hint_key), None],
        crate::state::Tool::Hand => [hand_hint(app, ui, zoom_hint_key), None],
        crate::state::Tool::Type => type_hint(app),
        crate::state::Tool::PerspectiveCrop => perspective_crop_hint(app),
        _ => [None, None],
    };

    if !ui.is_sizing_pass() {
        let key = ui.scope_id().with("info-tool-hint");
        let previous = ui.ctx().data_mut(|data| {
            if !has_document || !matches!(app.ui.tool, crate::state::Tool::Zoom | crate::state::Tool::Hand) {
                data.remove::<PressedHint>(zoom_hint_key);
                data.remove::<PressCandidate>(zoom_hint_key.with("hand-press-candidate"));
            } else if app.ui.tool == crate::state::Tool::Hand && matches!(transform, Some(Some(_))) {
                // A press under the transform box is not the Hand's: it keeps no line if the box closes before the release.
                data.insert_temp::<PressedHint>(zoom_hint_key, (crate::state::Tool::Hand, None));
            }
            let previous = data.get_temp::<Option<&'static str>>(key).flatten();
            data.insert_temp(key, first);
            previous
        });
        if let Some(first) = first.filter(|hint| Some(*hint) != previous) {
            let message = second.map_or_else(|| first.to_owned(), |line| format!("{first} {line}"));
            announce(ui.ctx(), message, Politeness::Polite);
        }
    }

    if let Some(first) = first {
        Divider::horizontal().show(ui);
        Text::new(first).show(ui);
        if let Some(second) = second {
            Text::new(second).show(ui);
        }
    }
}

/// The Magic Wand's one-line hint: what a click and a drag do, and that the modifier keys add options.
fn magic_wand_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        tl!("Click to select neighboring pixels of a similar color, or drag a selection outline to move it; Shift, Option and Command add options.")
    } else {
        tl!("Click to select neighboring pixels of a similar color, or drag a selection outline to move it; Shift, Alt and Ctrl add options.")
    }
}

/// The Polygonal Lasso's one-line hint: a click places a point, and the modifier keys add options.
fn polygon_lasso_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        tl!("Click to place the selection's points; Shift, Option and Command add options.")
    } else {
        tl!("Click to place the selection's points; Shift, Alt and Ctrl add options.")
    }
}

#[cfg(test)]
#[path = "../info_rotate_view_hint_tests.rs"]
mod info_rotate_view_hint_tests;

#[cfg(test)]
#[path = "../info_tool_hint_tests.rs"]
mod info_tool_hint_tests;

#[cfg(test)]
#[path = "info_move_tool_hint_tests.rs"]
mod info_move_tool_hint_tests;

#[cfg(test)]
#[path = "info_perspective_crop_tests.rs"]
mod info_perspective_crop_tests;

#[cfg(test)]
#[path = "info_free_transform_hint_tests.rs"]
mod info_free_transform_hint_tests;

#[cfg(test)]
#[path = "info_cas_hint_tests.rs"]
mod info_cas_hint_tests;

#[cfg(test)]
#[path = "../info_brush_tool_hint_tests.rs"]
mod info_brush_tool_hint_tests;

#[cfg(test)]
#[path = "../info_mixer_brush_tool_hint_tests.rs"]
mod info_mixer_brush_tool_hint_tests;

#[cfg(test)]
#[path = "../info_selection_brush_hint_tests.rs"]
mod info_selection_brush_hint_tests;

#[cfg(test)]
#[path = "../info_panel_magnetic_lasso_hint_tests.rs"]
mod info_panel_magnetic_lasso_hint_tests;

#[cfg(test)]
#[path = "../info_zoom_tool_hint_tests.rs"]
mod info_zoom_tool_hint_tests;

#[cfg(test)]
#[path = "../info_zoom_hint_limits_tests.rs"]
mod info_zoom_hint_limits_tests;

#[cfg(test)]
#[path = "../info_temporary_hand_hint_tests.rs"]
mod info_temporary_hand_hint_tests;

#[cfg(test)]
#[path = "../info_hand_tool_hint_tests.rs"]
mod info_hand_tool_hint_tests;

#[cfg(test)]
#[path = "info_magic_wand_hint_tests.rs"]
mod info_magic_wand_hint_tests;

#[cfg(test)]
#[path = "info_type_hint_tests.rs"]
mod info_type_hint_tests;

/// What a document's Color Sampler readouts were composited for: document ID, activation, revision, Proof Setup
/// (profile, intent, black point compensation), Sample Size, working spaces, whether the working space file
/// answered, and the points while a drag carries one.
type SamplerKey = (photocraft_doc::DocId, u64, u64, (u64, craft::cms::Intent, bool), u32, String, u64, Option<Vec<u64>>);

/// The Info panel's Color Sampler readouts and the [`SamplerKey`] they were composited for.
pub(crate) type SamplerReadouts = (SamplerKey, std::sync::Arc<Vec<Value>>);

/// The Color Sampler readouts of the active document, composited once per revision (#4528):
/// adding, moving or deleting a sampler and every pixel edit bump the revision, so between them
/// the Info panel reuses them instead of compositing each point through the stack every frame.
/// Activation also matters: reopened documents can reuse an ID and reach the same revision. A new
/// View › Proof Setup changes the Proof Color readout without a new revision. They average over
/// the Sample Size shared with the Eyedropper (#11732), which is part of the key, so changing it
/// re-reads every sampler at once.
pub(crate) fn sampler_readouts(app: &mut PhotocraftApp) -> std::sync::Arc<Vec<Value>> {
    let size = app.ui.tool_options.eyedropper.size.pixels();
    let Some(st) = app.session.active() else { return std::sync::Arc::default() };
    // Working-space edits leave document revision unchanged, but must refresh the CMYK cells.
    // The working RGB and Gray describe an untagged document, which its Lab readout goes through.
    let settings = &app.session.color().settings;
    let working = [&settings.working_cmyk, &settings.working_rgb, &settings.working_gray].map(String::as_str).join("\n");
    // A drag that carries a point shows its colour before the release places it (#14734).
    let points = crate::analysis::canvas::live_samplers(app);
    let carried = (points != st.color_samplers).then(|| points.iter().flatten().map(|v| v.to_bits()).collect::<Vec<_>>());
    // Read before the readouts resolve the profile: when its file answers late, the key changes and they are redone.
    let proof = photocraft_engine::sampler_cmds::proof_key(app.session.color(), &st.doc);
    let key = (st.doc.id, app.session.active_generation(), st.revision, proof, size, working, app.session.color().working_space_revision(), carried);
    if let Some((k, v)) = &app.info_samplers
        && *k == key
    {
        return v.clone();
    }
    let list = photocraft_engine::sampler_cmds::point_readouts(&app.session, &points, size).ok();
    let v = std::sync::Arc::new(list.as_ref().and_then(|v| v["samplers"].as_array()).cloned().unwrap_or_default());
    app.info_samplers = Some((key, v.clone()));
    v
}

#[cfg(test)]
#[path = "../gradient_info_drag_readout_tests.rs"]
mod gradient_info_drag_readout_tests;

#[cfg(test)]
mod readout_tests;

#[cfg(test)]
mod cache_tests;

#[cfg(test)]
mod opacity_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Composited once per revision: repeated frames share the readouts; adding a sampler or an
    /// edit recomputes them (#4528).
    #[test]
    fn sampler_readouts_are_reused_until_the_document_changes() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
        app.run("view.colorSamplers.add", json!({"x": 4, "y": 4})).unwrap();
        let a = sampler_readouts(&mut app);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0]["rgb"], json!([255, 255, 255]));
        assert!(std::sync::Arc::ptr_eq(&a, &sampler_readouts(&mut app)), "the next frame reuses them");
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        let b = sampler_readouts(&mut app);
        assert!(!std::sync::Arc::ptr_eq(&a, &b));
        assert_eq!(b[0]["rgb"], json!([255, 0, 0]), "an edit shows");
        app.run("view.colorSamplers.add", json!({"x": 8, "y": 8})).unwrap();
        assert_eq!(sampler_readouts(&mut app).len(), 2, "so does a new sampler");
    }

    /// Hovering the canvas or dragging the Eyedropper updates `hover_doc` and the Info panel's
    /// colour and position readouts; leaving the canvas clears them (#16654).
    #[test]
    fn canvas_hover_and_eyedropper_drag_update_info_readings() {
        use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

        use crate::canvas::document_display::CanvasHost;
        use crate::state::{Tool, View};

        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
        app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.session
            .edit("blue half", |doc, active| {
                let id = active.unwrap();
                let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
                surf.fill_rect(photocraft_geom::Rect::new(50, 0, 100, 100), &[0.0, 0.0, 1.0, 1.0]);
                Ok(())
            })
            .unwrap();
        // The image layer's task bar (#16482) would cover part of this small canvas.
        app.ui.panels.context_task_bar = false;
        let mut view = View { zoom: 1.0, center: [50.0, 50.0], doc_size: [100, 100], ..Default::default() };
        view.clear_pending();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
        let step = |app: &mut PhotocraftApp, events: Vec<Event>| {
            let input = RawInput { screen_rect: Some(rect), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                crate::canvas::canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
            });
            out.textures_delta.clear();
        };

        // Hover over the red half: Info reports red and (20, 30).
        step(&mut app, vec![Event::PointerMoved(pos2(20.5, 30.5))]);
        let r = readings(&mut app, &[]);
        assert_eq!(r.color.map(|c| c.rgb), Some([255, 0, 0]), "hovered red pixel");
        let pos = r.position.expect("hovered position");
        assert!(pos[0].as_str().starts_with("20") && pos[1].as_str().starts_with("30"), "got {pos:?}");

        // Dragging the Eyedropper into the blue half moves the position and leaves the colour cells empty (#27175).
        app.ui.tool = Tool::Eyedropper;
        step(&mut app, vec![Event::PointerButton { pos: pos2(20.5, 30.5), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        step(&mut app, vec![Event::PointerMoved(pos2(75.5, 40.5))]);
        let r = readings(&mut app, &[]);
        assert_eq!(r.color, None, "no colour while the button is held");
        let pos = r.position.expect("dragged position");
        assert!(pos[0].as_str().starts_with("75") && pos[1].as_str().starts_with("40"), "got {pos:?}");

        // Releasing brings the colour back, and leaving the canvas clears the readings.
        step(&mut app, vec![Event::PointerButton { pos: pos2(75.5, 40.5), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        step(&mut app, Vec::new());
        assert_eq!(readings(&mut app, &[]).color.map(|c| c.rgb), Some([0, 0, 255]), "released on a blue pixel");
        step(&mut app, vec![Event::PointerGone]);
        let r = readings(&mut app, &[]);
        assert_eq!(r.color, None, "cleared after leaving canvas");
        assert_eq!(r.position, None, "position cleared after leaving canvas");
    }
}

#[cfg(test)]
#[path = "info_ruler_tests.rs"]
mod info_ruler_tests;

#[cfg(test)]
#[path = "info_unit_format_tests.rs"]
mod info_unit_format_tests;

#[cfg(test)]
#[path = "info_color_samplers_toggle_tests.rs"]
mod info_color_samplers_toggle_tests;

#[cfg(test)]
#[path = "info_color_picker_hint_tests.rs"]
mod info_color_picker_hint_tests;

#[cfg(test)]
#[path = "info_quick_mask_tests.rs"]
mod info_quick_mask_tests;

#[cfg(test)]
#[path = "../info_indexed_idx_tests.rs"]
mod info_indexed_idx_tests;

#[cfg(test)]
#[path = "../info_eyedropper_drag_readout_tests.rs"]
mod info_eyedropper_drag_readout_tests;
