//! The filter dialogs' rows that need the app: what the schema parser cannot build from a spec string.
//!
//! [`custom_rows`] turns the parsed rows of one command into the rows the dialog shows: Indexed Color's matte and
//! colour count, Lens Blur's shape menu and depth sources, the installed profiles, Color Lookup's LUT picker, Match Color's
//! source document and layer, Replace Color's droppers and Result, Radial Blur's centre and the Blur Gallery's
//! blur row.
//!
//! These rows keep values under keys no command parameter has (`matteColor`, `sampleTool`, `resultPicked`,
//! `lutSize`, `lutError`, `lutCube`, `lutPicked`) and Lens Blur's `channel:N` sources and Match Color's textual
//! `source`; the family's `command_params` (dialogs-w24) maps them back and leaves the private ones out.

use std::path::PathBuf;

use craft::behavior::{CursorBadge, EditEvent, IconId, Mixed};
use craft::cms::ColorSpace;
use craft::cms::lutfile::write_cube;
use craft::color_ui::ui::{LutChoice, LutPicker, LutPickerOutput};
use craft::imaging::ui::color_range::{ColorSamples, SampleSign, SampleTool};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::{Checkbox, Swatch};
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::requests::EyedropperRequest;
use photocraft_engine::installed_profiles::InstalledProfile;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DE_INTERLACE: &str = "filter.video.deInterlace";
const POLAR_COORDINATES: &str = "filter.distort.polarCoordinates";
const INDEXED_COLOR: &str = "image.mode.indexedColor";
pub(crate) const COLOR_TABLE: &str = "image.mode.colorTable";
pub(crate) const LENS_BLUR: &str = "filter.blur.lensBlur";
pub(crate) const SHAPE_BLUR: &str = "filter.blur.shapeBlur";
const MATCH_COLOR: &str = "image.adjustments.matchColor";
const COLOR_LOOKUP: &str = "image.adjustments.colorLookup";
pub(crate) const REPLACE_COLOR: &str = "image.adjustments.replaceColor";
pub(crate) const RADIAL_BLUR: &str = "filter.blur.radialBlur";
const MEZZOTINT: &str = "filter.pixelate.mezzotint";
const HDR_TONING: &str = "image.adjustments.hdrToning";
pub(crate) const HSB_HSL: &str = "filter.other.hsbHsl";
const DIFFUSE: &str = "filter.stylize.diffuse";
const EXTRUDE: &str = "filter.stylize.extrude";
const TRACE_CONTOUR: &str = "filter.stylize.traceContour";
/// The note HDR Toning shows in place of options for Highlight Compression and Equalize Histogram (#14725).
const HDR_NO_OPTIONS: &str = "__hdrNoOptions";

/// Where Indexed Color's custom matte colour is kept; `matte` is `custom` while it applies.
pub(crate) const MATTE_COLOR: &str = "matteColor";
/// The Replace Color dropper armed: `sample`, `add`, `subtract`, or empty when none is.
pub(crate) const SAMPLE_TOOL: &str = "sampleTool";
/// The colour the Result swatch's Color Picker answers into; it is there only from the answer to the next pass.
const RESULT_PICKED: &str = "resultPicked";
/// The size and name of the LUT Load 3D LUT… embedded, and why one could not be read.
const LUT_SIZE: &str = "lutSize";
const LUT_ERROR: &str = "lutError";
/// Whether the chosen LUT is a `.cube` table: Data Order and Table Order show only then (#14423).
const LUT_CUBE: &str = "lutCube";
/// A LUT Load 3D LUT… read. The picker hands over the parsed table, not the file's format, so the row can't tell a
/// `.cube` from a `.3dl` or `.look`: such a LUT takes no Data Order or Table Order, as before #14423.
const LUT_PICKED: &str = "lutPicked";

/// Builds the rows `command`'s dialog shows from the rows `params` the spec parser made.
pub(crate) fn custom_rows(app: &mut PhotocraftApp, command: &str, params: &mut Vec<Param>) {
    match command {
        POLAR_COORDINATES => polar_coordinates(params),
        INDEXED_COLOR => indexed_color(app, params),
        COLOR_TABLE => color_table(params),
        LENS_BLUR => lens_blur(app, params),
        MATCH_COLOR => match_color(app, params),
        photocraft_engine::lens_cmds::LENS => lens_correction(params),
        COLOR_LOOKUP => color_lookup(app, params),
        REPLACE_COLOR => replace_color(app, params),
        RADIAL_BLUR => radial_blur(params),
        HDR_TONING => hdr_toning(params),
        HSB_HSL => hsb_hsl(params),
        DIFFUSE => diffuse(params),
        EXTRUDE => extrude(params),
        DE_INTERLACE => de_interlace(params),
        TRACE_CONTOUR => trace_contour(params),
        "filter.stylize.tiles" => tiles(params),
        "filter.distort.twirl" => twirl(params),
        super::COLOR_HALFTONE => color_halftone(params),
        _ if crate::blur_pins::handles(command) => {
            if let Some((kind, bounds, start)) = crate::blur_pins::initial(app, command) {
                let canvas = crate::blur_pins::canvas_bounds(app).unwrap_or(bounds);
                params.push(crate::blur_pins::blur_row(kind, bounds, canvas, crate::blur_pins::smart_layer_active(app), start));
            }
        }
        MEZZOTINT => mezzotint(params),
        "filter.noise.addNoise" => add_noise(params),
        _ => {}
    }
    // Which space a Blur Gallery filter's pins are in (Path Blur's included) is the dialog's own business, not a row
    // the user sets.
    if photocraft_engine::smart_cmds::is_blur_gallery(command) {
        params.retain(|p| p.key != photocraft_engine::smart_cmds::PIN_SPACE);
    }
}

fn tiles(params: &mut [Param]) {
    for p in params {
        match p.key.as_str() {
            "count" => p.label = Label::from(tl!("Number Of Tiles")),
            "maxOffset" => {
                p.label = Label::from(tl!("Maximum Offset"));
                p.unit = Some(super::UnitKind::Percent);
            }
            "fill" => {
                let default = match &p.kind {
                    ParamKind::Choice { default, .. } => default.clone(),
                    _ => Some("background".to_owned()),
                };
                *p = Param::new(
                    "fill",
                    Label::from(tl!("Fill Empty Area With")),
                    ParamKind::radio(
                        vec![
                            ("background".into(), Label::from(tl!("Background Color"))),
                            ("foreground".into(), Label::from(tl!("Foreground Color"))),
                            ("inverse".into(), Label::from(tl!("Inverse Image"))),
                            ("unaltered".into(), Label::from(tl!("Unaltered Image"))),
                        ],
                        default,
                    ),
                );
            }
            _ => {}
        }
    }
}

/// Lens Correction's texts as the reference shows them (#30729), and Edge's choices in its order, opening on
/// Transparency. The dialog has no Vignette group, so its two fields say they belong to the vignette and are not taken
/// for the Vignette check box. Profile and Focal Length were not measured and keep their texts; the keys stay.
fn lens_correction(params: &mut [Param]) {
    for p in params.iter_mut() {
        p.label = Label::from(match p.key.as_str() {
            "correctDistortion" => tl!("Geometric Distortion"),
            "correctCA" => tl!("Chromatic Aberration"),
            "correctVignette" => tl!("Vignette"),
            "autoScale" => tl!("Auto Scale Image"),
            "edge" => tl!("Edge"),
            "distortion" => tl!("Remove Distortion"),
            "redCyan" => tl!("Fix Red/Cyan Fringe"),
            "greenMagenta" => tl!("Fix Green/Magenta Fringe"),
            "blueYellow" => tl!("Fix Blue/Yellow Fringe"),
            "vignetteAmount" => tl!("Vignette Amount"),
            "vignetteMidpoint" => tl!("Vignette Midpoint"),
            "vertical" => tl!("Vertical Perspective"),
            "horizontal" => tl!("Horizontal Perspective"),
            "angle" => tl!("Angle"),
            "scale" => {
                p.unit = Some(super::UnitKind::Percent);
                tl!("Scale")
            }
            _ => continue,
        });
    }
    let edges = menu([
        ("edgeExtension", Label::from(tl!("Edge Extension"))),
        ("transparency", Label::from(tl!("Transparency"))),
        ("black", Label::from(tl!("Black Color"))),
        ("white", Label::from(tl!("White Color"))),
    ]);
    relist(params, "edge", edges, &[]);
    if let Some(edge) = row(params, "edge")
        && let ParamKind::Choice { default, .. } = &mut edge.kind
    {
        *default = Some("transparency".into());
    }
}

/// Color Halftone's texts as the reference shows them (#27321): "Max. Radius" in pixels, then a "Screen Angles (Degrees)"
/// heading over "Channel 1" to "Channel 4". The parameter keys stay, so scripts, actions and remembered values read as before.
fn color_halftone(params: &mut Vec<Param>) {
    for p in params.iter_mut() {
        p.label = Label::from(match p.key.as_str() {
            "maxRadius" => tl!("Max. Radius"),
            "channel1" => tl!("Channel 1"),
            "channel2" => tl!("Channel 2"),
            "channel3" => tl!("Channel 3"),
            "channel4" => tl!("Channel 4"),
            _ => continue,
        });
    }
    if let Some(first) = params.iter().position(|p| p.key == "channel1") {
        params.insert(first, Param::section(Label::from(tl!("Screen Angles (Degrees)"))));
    }
}

/// The row `key` of `params`, mutably.
fn row<'a>(params: &'a mut [Param], key: &str) -> Option<&'a mut Param> {
    params.iter_mut().find(|p| p.key == key)
}

/// Replaces the kind of the row `key`, passing the old one.
fn retype(params: &mut [Param], key: &str, kind: impl FnOnce(&ParamKind) -> ParamKind) {
    if let Some(p) = row(params, key) {
        p.kind = kind(&p.kind);
    }
}

// --- Trace Contour ---------------------------------------------------------------------------------------------

/// Edge is a group of radio buttons, Lower above Upper, taking the default from the choice row it replaces (#32267).
fn trace_contour(params: &mut [Param]) {
    let Some(p) = row(params, "edge") else { return };
    let default = match &p.kind {
        ParamKind::Choice { default, .. } => default.clone(),
        _ => None,
    };
    let options = vec![("lower".to_owned(), Label::from(tl!("Lower"))), ("upper".to_owned(), Label::from(tl!("Upper")))];
    *p = Param::new("edge", Label::from(tl!("Edge")), ParamKind::radio(options, default));
}

/// Both groups show RGB first, but the initial output order is HSB (#30241).
fn hsb_hsl(params: &mut [Param]) {
    for (key, label, default) in [("inputMode", tl!("Input mode"), "rgb"), ("rowOrder", tl!("Row order"), "hsb")] {
        if let Some(p) = row(params, key) {
            let options =
                vec![("rgb".to_owned(), Label::from(tl!("RGB"))), ("hsb".to_owned(), Label::from(tl!("HSB"))), ("hsl".to_owned(), Label::from(tl!("HSL")))];
            *p = Param::new(key, Label::from(label), ParamKind::radio(options, Some(default.to_owned())));
        }
    }
}

// --- Diffuse ---------------------------------------------------------------------------------------------------

/// Mode is a group of radio buttons, so all four are visible and one click apart (#29472).
fn diffuse(params: &mut [Param]) {
    let Some(p) = row(params, "mode") else { return };
    let options = vec![
        ("normal".to_owned(), Label::from(tl!("Normal"))),
        ("darkenOnly".to_owned(), Label::from(tl!("Darken Only"))),
        ("lightenOnly".to_owned(), Label::from(tl!("Lighten Only"))),
        ("anisotropic".to_owned(), Label::from(tl!("Anisotropic"))),
    ];
    *p = Param::new("mode", Label::from(tl!("Mode")), ParamKind::radio(options, Some("normal".to_owned())));
}

// --- Extrude ---------------------------------------------------------------------------------------------------

fn extrude(params: &mut [Param]) {
    // Radio buttons, those for the heights in Depth's row, where only assistive technology names the group (#29813).
    let radio = |options: [(&str, &str); 2]| {
        let default = Some(options[0].0.to_owned());
        ParamKind::radio(options.map(|(id, label)| (id.to_owned(), Label::from(label.to_owned()))).to_vec(), default)
    };
    retype(params, "type", |_| radio([("blocks", tl!("Blocks")), ("pyramids", tl!("Pyramids"))]));
    retype(params, "depthMode", |_| radio([("random", tl!("Random")), ("levelBased", tl!("Level-based"))]));
    if let Some(p) = row(params, "type") {
        *p = p.clone().options_after_caption();
    }
    if let Some(p) = row(params, "depthMode") {
        *p = p.clone().options_in_row().beside_previous();
    }
}

// --- Add Noise -------------------------------------------------------------------------------------------------

/// Add Noise's Distribution as a titled radio group, Uniform then Gaussian, where the reference shows it (#27292). The
/// values stay `uniform` and `gaussian`, and Uniform opens when nothing is remembered.
fn add_noise(params: &mut [Param]) {
    let options = vec![("uniform".to_owned(), Label::from(tl!("Uniform"))), ("gaussian".to_owned(), Label::from(tl!("Gaussian")))];
    if let Some(p) = row(params, "distribution") {
        *p = Param::new("distribution", Label::from(tl!("Distribution")), ParamKind::radio(options, Some("uniform".to_owned())));
    }
}

// --- Indexed Color ---------------------------------------------------------------------------------------------

/// `(id, label)` menu options from their listed pairs.
fn menu<const N: usize>(entries: [(&str, Label); N]) -> Vec<(String, Label)> {
    entries.into_iter().map(|(id, label)| (id.to_owned(), label)).collect()
}

/// Lists the menu row `key` as `options`, with a separator above each index of `separators`. The row's default stays.
fn relist(params: &mut [Param], key: &str, options: Vec<(String, Label)>, separators: &[usize]) {
    let Some(p) = row(params, key) else { return };
    let default = match &p.kind {
        ParamKind::Choice { default, .. } => default.clone(),
        _ => None,
    };
    p.kind = ParamKind::choice(options, default);
    *p = separators.iter().copied().fold(p.clone(), Param::separated_at);
}

/// The matte menu's entries: the named mattes, then `custom` for the colour row after it.
fn matte_options() -> Vec<(String, Label)> {
    menu([
        ("none", Label::from(tl!("None"))),
        ("foreground", Label::from(tl!("Foreground Color"))),
        ("background", Label::from(tl!("Background Color"))),
        ("white", Label::from(tl!("White"))),
        ("black", Label::from(tl!("Black"))),
        ("gray", Label::from(tl!("50% Gray"))),
        ("netscapeGray", Label::from(tl!("Netscape Gray"))),
        ("custom", Label::from(tl!("Custom…"))),
    ])
}

fn indexed_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    retype(params, "colors", |old| {
        let default = match old {
            ParamKind::Range { default, .. } => default.round().clamp(2.0, 256.0) as i64,
            _ => 256,
        };
        ParamKind::int(Some(2), Some(256), default)
    });
    let palette = menu([
        ("exact", Label::from(tl!("Exact"))),
        ("systemMac", Label::from(tl!("System (Mac OS)"))),
        ("systemWindows", Label::from(tl!("System (Windows)"))),
        ("web", Label::from(tl!("Web"))),
        ("uniform", Label::from(tl!("Uniform"))),
        ("perceptual", Label::from(tl!("Local (Perceptual)"))),
        ("selective", Label::from(tl!("Local (Selective)"))),
        ("adaptive", Label::from(tl!("Local (Adaptive)"))),
    ]);
    relist(params, "palette", palette, &[5]);
    let forced = menu([
        ("none", Label::from(tl!("None"))),
        ("blackWhite", Label::from(tl!("Black and White"))),
        ("primaries", Label::from(tl!("Primaries"))),
        ("web", Label::from(tl!("Web"))),
    ]);
    relist(params, "forced", forced, &[1]);
    let dither = menu([
        ("none", Label::from(tl!("None"))),
        ("diffusion", Label::from(tl!("Diffusion"))),
        ("pattern", Label::from(tl!("Pattern"))),
        ("noise", Label::from(tl!("Noise"))),
    ]);
    relist(params, "dither", dither, &[1]);
    let Some(at) = params.iter().position(|p| p.key == "matte") else { return };
    relist(params, "matte", matte_options(), &[1, 7]);
    // The picker opens on the document-encoded foreground, as the named matte it replaces would.
    let seed = indexed_matte_seed(&indexed_matte_defaults(app), "foreground").unwrap_or([1.0; 3]);
    let matte_color = Param::new(MATTE_COLOR, Label::from(tl!("Matte Color")), ParamKind::color(Some(seed))).visible_when("matte", "custom");
    params.insert(at + 1, matte_color);
    indexed_enabled_controls(app, params);
}

/// The palettes whose table is computed from the image: Forced adds its colours to them (#29034).
const INDEXED_COMPUTED: [&str; 4] = ["exact", "perceptual", "selective", "adaptive"];
/// The palettes Dither applies to: Exact holds every colour of the image already.
const INDEXED_DITHERED: [&str; 7] = ["systemMac", "systemWindows", "web", "uniform", "perceptual", "selective", "adaptive"];
/// The palettes whose count is typed in the Colors field; the others show their count as text.
const INDEXED_TYPED_COUNT: [&str; 4] = ["uniform", "perceptual", "selective", "adaptive"];
/// The rows that show Amount greyed and empty while it has no effect: one for a dither other than Diffusion, one for
/// Exact, whose Dither is greyed. They have no value (`filter_dialog::fields` marks them blank) and send nothing.
pub(crate) const INDEXED_AMOUNT_OFF: [&str; 2] = ["__indexedAmountOff", "__indexedAmountOffExact"];

/// Set when the image has no transparency, so the greyed Matte sends None (#29034); it has no row and is not remembered.
pub(crate) const INDEXED_MATTE_OFF: &str = "__indexedMatteOff";
/// The images the dialog counts when it opens, as many pixels as a preview has: past that it keeps the Colors field for
/// Exact and Matte live, as before, rather than hold up the opening with a flatten and a colour count.
const INDEXED_COUNT_BUDGET: u64 = crate::proxy::PREVIEW_PIXELS;
/// The choices of Forced.
const INDEXED_FORCED: [(&str, photocraft_algo::quantize::Forced); 4] = [
    ("none", photocraft_algo::quantize::Forced::None),
    ("blackWhite", photocraft_algo::quantize::Forced::BlackWhite),
    ("primaries", photocraft_algo::quantize::Forced::Primaries),
    ("web", photocraft_algo::quantize::Forced::Web),
];

/// What the Indexed Color dialog's rows read from the open image: the colours Exact finds (`None` past 256, or where
/// they are not counted) and which pixels make the clear entry. Without a matte every pixel below half alpha is
/// clear; a matte fills every pixel that is not wholly clear (`mode_cmds::indexed_color`).
struct IndexedImage {
    /// Empty where no pixel is from half alpha up.
    colors: Option<std::collections::BTreeSet<[u8; 3]>>,
    clear: bool,
    clear_matted: bool,
    transparent: bool,
    /// Some pixel is partly transparent: a matte blends it into a colour the histogram above does not hold.
    partial: bool,
}

impl IndexedImage {
    /// The entries Exact needs with the `forced` colours, which the conversion refuses past 256; `None` where the image
    /// alone has more. Without Transparency clear pixels read as white; with it the clear entry adds one.
    fn exact(&self, transparency: bool, matted: bool, forced: photocraft_algo::quantize::Forced) -> Option<usize> {
        use photocraft_algo::quantize::{Forced, PaletteKind, build_palette};
        let mut colors = self.colors.clone()?;
        if forced != Forced::None {
            // The palette of no pixel at all is the forced colours.
            colors.extend(build_palette(&[], PaletteKind::Exact, 256, forced).ok()?);
        }
        if !transparency && self.clear {
            colors.insert([255; 3]);
        }
        let clear = transparency && if matted { self.clear_matted } else { self.clear };
        // A palette without a colour holds a stand-in black.
        Some(colors.len().max(1) + usize::from(clear))
    }
}

/// The active document as the conversion reads it. The colours of a Grayscale one are not counted: the conversion can turn
/// its grays into other RGB values. Past [`INDEXED_COUNT_BUDGET`] the image is not flattened: it is known to be opaque only
/// through a visible Background whose own pixels are all opaque (its locks do not say so), and `None` otherwise. An
/// Indexed document's Background can hold clear pixels.
fn indexed_image(app: &PhotocraftApp) -> Option<IndexedImage> {
    use photocraft_algo::quantize::{Forced, PaletteKind, build_palette};
    let doc = app.session.active()?.doc.as_ref();
    if u64::from(doc.size.width) * u64::from(doc.size.height) > INDEXED_COUNT_BUDGET {
        // The locks alone do not make the layer opaque, so its pixels are read (stopping at the first clear one).
        let opaque = doc.mode != photocraft_color::ColorMode::Indexed
            && doc
                .background()
                .is_some_and(|layer| layer.visible && layer.surface().is_some_and(|s| !s.format().alpha || photocraft_io::opaque_surface(s, doc.bounds())));
        return opaque.then_some(IndexedImage { colors: None, clear: false, clear_matted: false, transparent: false, partial: false });
    }
    let px = photocraft_compose::flatten(doc).into_px();
    // The count reads the pixels from half alpha up, as the conversion's does.
    let solid = px.iter().any(|p| p[3] >= 0.5);
    let palette = match (doc.mode, solid) {
        (photocraft_color::ColorMode::Grayscale, _) => None,
        (_, true) => build_palette(&px, PaletteKind::Exact, 256, Forced::None).ok(),
        (_, false) => Some(Vec::new()),
    };
    Some(IndexedImage {
        colors: palette.map(|palette| palette.into_iter().collect()),
        clear: px.iter().any(|p| p[3] < 0.5),
        clear_matted: px.iter().any(|p| p[3] <= 0.0),
        transparent: px.iter().any(|p| p[3] < 1.0),
        partial: px.iter().any(|p| p[3] > 0.0 && p[3] < 1.0),
    })
}

/// Greys the Indexed Color rows that have no effect for the chosen palette, dither or image, and shows Colors as text
/// where the palette fixes the count (#29034). Greyed rows keep their own values; `command_params` sends neutral ones.
fn indexed_enabled_controls(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let image = indexed_image(app);
    let take = |params: &mut Vec<Param>, key: &str, f: &dyn Fn(Param) -> Param| {
        if let Some(at) = params.iter().position(|p| p.key == key) {
            let row = params.remove(at);
            params.insert(at, f(row));
        }
    };
    take(params, "forced", &|p| p.enabled_when_in("palette", INDEXED_COMPUTED));
    take(params, "transparency", &|p| p.enabled_when_in("palette", ["exact", "web", "uniform", "perceptual", "selective", "adaptive"]));
    take(params, "dither", &|p| p.enabled_when_in("palette", INDEXED_DITHERED).disabled_value("none"));
    if image.as_ref().is_some_and(|image| !image.transparent) {
        take(params, "matte", &|p| p.disabled().disabled_value("none"));
        take(params, MATTE_COLOR, &|p| p.shown(false));
    }
    if let Some(at) = params.iter().position(|p| p.key == "amount") {
        let row = params.remove(at);
        let off = |key: &str| Param::new(key, row.label.clone(), row.kind.clone()).disabled().not_remembered();
        let other = off(INDEXED_AMOUNT_OFF[0]).visible_when_in("dither", ["none", "pattern", "noise"]).visible_when_in("palette", INDEXED_DITHERED);
        let exact = off(INDEXED_AMOUNT_OFF[1]).visible_when("palette", "exact");
        params.splice(at..at, [row.visible_when("dither", "diffusion").visible_when_in("palette", INDEXED_DITHERED), other, exact]);
    }
    let Some(at) = params.iter().position(|p| p.key == "colors") else { return };
    let label = params[at].label.clone();
    let field = params[at].clone();
    let text = |key: &str, count: usize| Param::read_only_text(key, label.clone(), Label::from(count.to_string()));
    let mattes = ["foreground", "background", "white", "black", "gray", "netscapeGray", "custom"];
    let mut shown = vec![text("__indexedColorsSystem", 256).visible_when_in("palette", ["systemMac", "systemWindows"])];
    let mut typed: Vec<&str> = INDEXED_TYPED_COUNT.to_vec();
    // Each palette's count without Transparency, with it and no matte, and with it and a matte.
    let states = [("", false, false), ("Clear", true, false), ("Matted", true, true)];
    match image.as_ref() {
        Some(image) => {
            // Past 256 colours in any state (the clear entry can take the count past it), Exact keeps the field. Where only
            // the forced colours take it past, the text shows how many entries that needs, and OK says so too.
            let fits = |transparency, matted| image.exact(transparency, matted, photocraft_algo::quantize::Forced::None).is_some_and(|n| n <= 256);
            let counted = states.iter().all(|&(_, transparency, matted)| fits(transparency, matted));
            if !counted {
                typed.push("exact");
            }
            for (suffix, transparency, matted) in states {
                let shown_when = |row: Param| {
                    let row = row.visible_when_in("transparency", [transparency]);
                    match (transparency, matted) {
                        (false, _) => row,
                        (true, false) => row.visible_when("matte", "none"),
                        (true, true) => row.visible_when_in("matte", mattes),
                    }
                };
                let clear = if !transparency {
                    false
                } else if matted {
                    image.clear_matted
                } else {
                    image.clear
                };
                shown.push(shown_when(text(&format!("__indexedColorsWeb{suffix}"), 216 + usize::from(clear)).visible_when("palette", "web")));
                // A matte blends the partly transparent pixels into colours of its own, and without Transparency every
                // transparent pixel: Exact's count of the image without it does not hold there.
                let measured = !(transparency && matted && image.partial);
                for (name, forced) in INDEXED_FORCED.into_iter().filter(|_| counted && measured) {
                    let Some(count) = image.exact(transparency, matted, forced) else { continue };
                    let row = text(&format!("__indexedColorsExact{suffix}{name}"), count);
                    let row = shown_when(row.visible_when("palette", "exact").visible_when("forced", name));
                    shown.push(if !transparency && image.transparent { row.visible_when("matte", "none") } else { row });
                }
            }
            // Where the count is not known, Exact keeps the field, as before.
            if counted && image.transparent {
                let unknown = field.clone().visible_when("palette", "exact").visible_when_in("matte", mattes);
                shown.insert(0, if image.partial { unknown } else { unknown.visible_when_in("transparency", [false]) });
            }
        }
        // An image that was not read can have a clear entry or not.
        None => typed.extend(["web", "exact"]),
    }
    let row = params.remove(at);
    params.insert(at, row.visible_when_in("palette", typed));
    params.splice(at + 1..at + 1, shown);
}

/// Color Table's menu: Custom, then the built-in tables. It leaves out `web`, which the command takes as well (#14363).
fn color_table(params: &mut [Param]) {
    let table = menu([
        ("custom", Label::from(tl!("Custom"))),
        ("blackBody", Label::from(tl!("Black Body"))),
        ("grayscale", Label::from(tl!("Grayscale"))),
        ("spectrum", Label::from(tl!("Spectrum"))),
        ("systemMac", Label::from(tl!("System (Mac OS)"))),
        ("systemWindows", Label::from(tl!("System (Windows)"))),
    ]);
    relist(params, "table", table, &[1]);
}

/// Adds Web to Color Table's menu for a step `recorded` with it.
pub(crate) fn offer_web_table(command: &str, params: &mut [Param], recorded: Option<&Value>) {
    if command == COLOR_TABLE
        && recorded.and_then(|step| step.get("table")).and_then(Value::as_str) == Some("web")
        && let Some(ParamKind::Choice { options, .. }) = row(params, "table").map(|table| &mut table.kind)
    {
        options.push(("web".to_owned(), Label::from(tl!("Web"))));
    }
}

/// The tool colours as the active document encodes them; `None` where the document cannot hold the colour.
pub(crate) struct MatteColors {
    foreground: Option<[f32; 3]>,
    background: Option<[f32; 3]>,
}

/// The foreground and background in the active document's encoding.
pub(crate) fn indexed_matte_defaults(app: &PhotocraftApp) -> MatteColors {
    let Some(doc) = app.session.active().map(|state| state.doc.as_ref()) else { return MatteColors { foreground: None, background: None } };
    let convert = |color| photocraft_engine::mode_cmds::indexed_matte_from_working_rgb(&app.session, doc, color).ok();
    MatteColors { foreground: convert(app.session.tools.foreground), background: convert(app.session.tools.background) }
}

/// The colour a matte choice or `#rrggbb` stands for, in the document's encoding.
pub(crate) fn indexed_matte_seed(colors: &MatteColors, value: &str) -> Option<[f32; 3]> {
    match value {
        "foreground" => colors.foreground,
        "background" => colors.background,
        "black" => Some([0.0; 3]),
        "gray" => Some([128.0 / 255.0; 3]),
        "netscapeGray" => Some([192.0 / 255.0; 3]),
        "none" | "white" => Some([1.0; 3]),
        _ => Srgba::from_hex(value).map(Srgba::to_rgb_array),
    }
}

// --- Shape Blur ------------------------------------------------------------------------------------------------

/// The parameters that hold a shape of the library instead of a built-in one.
pub(crate) const LIBRARY_SHAPE_KEYS: [&str; 4] = ["shapeId", "shapeName", "shapePath", "shapeOriginType"];
/// The Shape menu's entry for the library shape that the edited smart filter or recorded step holds.
pub(crate) const LIBRARY_SHAPE: &str = "__libraryShape";

/// Whether the Shape Blur parameters `recorded` name a library shape, by its id, its name or its path.
pub(crate) fn holds_library_shape(recorded: &serde_json::Map<String, Value>) -> bool {
    ["shapeId", "shapeName", "shapePath"].iter().any(|key| recorded.get(*key).is_some_and(|value| !value.is_null()))
}

/// Adds the library shape in `recorded` to the Shape menu under its name; whether there is one.
pub(crate) fn offer_library_shape(params: &mut [Param], recorded: &serde_json::Map<String, Value>) -> bool {
    if !holds_library_shape(recorded) {
        return false;
    }
    let name = recorded.get("shapeName").and_then(Value::as_str).filter(|name| !name.is_empty()).unwrap_or(tl!("Custom Shape"));
    if let Some(ParamKind::Choice { options, .. }) = row(params, "shape").map(|shape| &mut shape.kind) {
        options.push((LIBRARY_SHAPE.to_owned(), Label::from(name.to_owned())));
    }
    true
}

/// Shape Blur's recorded library shape goes along only while the Shape menu stays on it.
pub(crate) fn library_shape_params(command: &str, params: &mut serde_json::Map<String, Value>) {
    if super::filter_of(command) != SHAPE_BLUR {
        return;
    }
    if params.get("shape").and_then(Value::as_str) == Some(LIBRARY_SHAPE) {
        params.remove("shape");
    } else {
        LIBRARY_SHAPE_KEYS.iter().for_each(|key| drop(params.remove(*key)));
    }
}

// --- Lens Blur -------------------------------------------------------------------------------------------------

/// The active document's channel names, in index order.
fn channel_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().map(|d| d.doc.channels.iter().map(|c| c.name.clone()).collect()).unwrap_or_default()
}

/// Lens Blur's Source menu entry for the alpha channel at `index`. By index, not name: two
/// channels may share a name, and each must be choosable.
pub(crate) fn channel_choice(index: usize) -> String {
    format!("channel:{index}")
}

/// The channel index a Source menu entry names.
pub(crate) fn channel_of_choice(id: &str) -> Option<usize> {
    id.strip_prefix("channel:")?.parse().ok()
}

/// The alpha channel `v` names (an index, or a name: the first channel so named), as the
/// engine reads `depthChannel`.
pub(crate) fn channel_index(v: &Value, names: &[String]) -> Option<usize> {
    match v {
        Value::Number(n) => n.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < names.len()),
        Value::String(name) => names.iter().position(|n| n == name),
        _ => None,
    }
}

/// Lens Blur's Depth Map Source lists the document's alpha channels after None, Transparency
/// and Layer Mask, as in Photoshop (#7400).
fn lens_blur(app: &PhotocraftApp, params: &mut [Param]) {
    // The Iris Shape menu as the reference lists it: by side count, each name with its count; Hexagon stays the default.
    relist(params, "shape", lens_blur_shapes(), &[]);
    if let Some(shape) = row(params, "shape")
        && let ParamKind::Choice { default, .. } = &mut shape.kind
    {
        *default = Some("hexagon".into());
    }
    let names = channel_names(app);
    if let Some(depth_map) = row(params, "depthMap") {
        if let ParamKind::Choice { options, default, .. } = &mut depth_map.kind {
            options.retain(|(id, _)| id != "channel");
            options.extend(names.iter().enumerate().map(|(i, name)| (channel_choice(i), Label::from(name.clone()))));
            // A source that names a channel of one document is never carried to another, so the menu opens as None.
            *default = Some("none".into());
        }
        *depth_map = depth_map.clone().not_remembered();
    }
    if let Some(depth_map) = row(params, "depthMap")
        && let ParamKind::Choice { options, .. } = &depth_map.kind
    {
        let sources: Vec<_> = options.iter().filter(|(id, _)| id != "none").map(|(id, _)| id.clone()).collect();
        for key in ["focalDistance", "invert"] {
            if let Some(field) = row(params, key) {
                *field = field.clone().enabled_when_in("depthMap", sources.iter().cloned());
            }
        }
    }
}

/// Lens Blur's Shape menu entries, from Triangle (3) to Octagon (8).
fn lens_blur_shapes() -> Vec<(String, Label)> {
    menu([
        ("triangle", Label::from(tl!("Triangle (3)"))),
        ("square", Label::from(tl!("Square (4)"))),
        ("pentagon", Label::from(tl!("Pentagon (5)"))),
        ("hexagon", Label::from(tl!("Hexagon (6)"))),
        ("heptagon", Label::from(tl!("Heptagon (7)"))),
        ("octagon", Label::from(tl!("Octagon (8)"))),
    ])
}

/// Opens Lens Blur's values on the menu's own ids: a `channel` source with its `depthChannel` (an index or a
/// name) becomes `channel:N`; one without a channel this document has (references aren't remembered) is None.
pub(crate) fn lens_blur_channels(app: &PhotocraftApp, fields: &mut DialogFields) {
    let names = channel_names(app);
    let depth = fields.remove("depthChannel").and_then(|v| serde_json::to_value(v).ok());
    let source = fields.text("depthMap").map(str::to_owned);
    let known = source.as_deref().and_then(channel_of_choice).filter(|i| *i < names.len());
    let chosen = match source.as_deref() {
        Some("channel") => depth.as_ref().and_then(|v| channel_index(v, &names)),
        _ => known,
    };
    if let Some(i) = chosen {
        fields.set("depthMap", channel_choice(i));
    } else if source.as_deref().is_some_and(|s| s == "channel" || channel_of_choice(s).is_some()) {
        fields.set("depthMap", "none");
    }
}

// --- Installed profiles ----------------------------------------------------------------------------------------

/// Schema dialogs whose `profile` menu lists the installed profiles after the built-ins.
const PROFILE_DIALOGS: &[&str] = &["edit.assignProfile", "edit.convertToProfile", "view.proofSetup"];

/// Which installed profiles a menu of `cmd` lists after its built-ins, if it lists any: every
/// destination profile for the `profile` menus of [`PROFILE_DIALOGS`], and for Color Settings'
/// working spaces those of that space, as Photoshop lists them (#6323). An RGB working space or
/// the monitor profile is a display or colour-space profile, not a scanner's or a printer's.
fn installed_filter(cmd: &str, key: &str) -> Option<fn(&InstalledProfile) -> bool> {
    use craft::cms::ProfileClass;
    match (cmd, key) {
        (c, "profile") if PROFILE_DIALOGS.contains(&c) => Some(|_| true),
        ("edit.colorSettings", "workingRgb" | "monitorProfile") => {
            Some(|i| i.color_space == ColorSpace::Rgb && matches!(i.class, ProfileClass::Display | ProfileClass::ColorSpace))
        }
        ("edit.colorSettings", "workingCmyk") => Some(|i| i.color_space == ColorSpace::Cmyk),
        ("edit.colorSettings", "workingGray") => Some(|i| i.color_space == ColorSpace::Gray),
        _ => None,
    }
}

/// The `installed` profiles a menu of `cmd` lists (see [`installed_filter`]), by path and description.
pub(crate) fn installed_choices(cmd: &str, key: &str, installed: &[InstalledProfile]) -> Vec<(String, String)> {
    let Some(fits) = installed_filter(cmd, key) else { return Vec::new() };
    installed.iter().filter(|i| i.is_destination() && fits(i)).map(|i| (i.path.clone(), i.description.clone())).collect()
}

/// A choice id that names an installed file rather than a built-in profile id.
fn is_installed_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.ends_with(".icc") || lower.ends_with(".icm") || id.contains('/') || id.contains('\\')
}

/// `p` with a separator line between its built-in profiles and the installed ones after them (#9851), so a long menu
/// shows where the installed group starts. A menu without installed profiles, or one of `cmd` that lists none
/// ([`installed_filter`]), stays as it is.
pub(super) fn separate_installed(cmd: &str, p: Param) -> Param {
    let ParamKind::Choice { options, .. } = &p.kind else { return p };
    if installed_filter(cmd, &p.key).is_none() {
        return p;
    }
    let built_in = options.iter().take_while(|(id, _)| !is_installed_id(id)).count();
    if built_in == 0 || built_in == options.len() {
        return p;
    }
    p.separated_at(built_in)
}

/// Rebuilds the installed-profile entries of `params` (listed at open). Safe to call again: the
/// previous paths are dropped first, so a profile imported while the dialog is open appears on the next frame.
pub(super) fn refresh_installed(command: &str, params: &mut [Param]) {
    if !params.iter().any(|p| installed_filter(command, &p.key).is_some()) {
        return;
    }
    let installed = photocraft_engine::installed_profiles::installed();
    for p in params.iter_mut() {
        let choices = installed_choices(command, &p.key, &installed);
        if let ParamKind::Choice { options, .. } = &mut p.kind {
            options.retain(|(id, _)| !is_installed_id(id));
            options.extend(choices.into_iter().map(|(path, description)| (path, Label::from(description))));
            *p = separate_installed(command, p.clone());
        }
    }
}

// --- Color Lookup ----------------------------------------------------------------------------------------------

/// The picker's choice for the values the row holds: a LUT loaded from a file, a folder file, or a built-in look.
fn lut_choice(fields: &DialogFields) -> LutChoice {
    if let Some(name) = fields.text("fileName").filter(|_| fields.text("data").is_some_and(|d| !d.is_empty())) {
        let size = fields.int(LUT_SIZE).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        return LutChoice::loaded(name.strip_suffix(".cube").unwrap_or(name), size);
    }
    if let Some(file) = fields.text("file").filter(|f| !f.is_empty()) {
        return LutChoice::Folder(PathBuf::from(file));
    }
    let look = fields.text("lut").unwrap_or("none");
    photocraft_engine::adjust_cmds::LOOKS.iter().find(|(known, _)| *known == look).map_or(LutChoice::None, |(known, _)| LutChoice::Builtin(known))
}

/// Whether the chosen LUT is a `.cube` file, which Data Order and Table Order apply to: a LUT folder file or given
/// text that the command reads as Cube. An explicit LUT Format decides that, as it does for the command; under Auto
/// the file name does, and given text with no file name is read as `lut.cube`, as the command reads it. Built-in
/// looks are no files and have no orders, and a LUT Load 3D LUT… read has no known format ([`LUT_PICKED`]).
pub(crate) fn lut_is_cube(fields: &DialogFields) -> bool {
    let named_cube = |name: &str, bytes: &[u8]| match fields.text("lutFormat") {
        Some("cube") => true,
        Some("3dl" | "look") => false,
        _ => {
            matches!(craft::cms::lutfile::Format::detect(name, bytes), craft::cms::lutfile::Format::Cube)
                && std::path::Path::new(name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("cube"))
        }
    };
    // Given text, which the command reads before a built-in look, under its file name or, with none, as `lut.cube`;
    // under Auto the command still tells a `.look` by its text.
    let given = || {
        let data = fields.text("data").filter(|data| !data.is_empty())?;
        let name = fields.text("fileName").filter(|name| !name.is_empty()).unwrap_or("lut.cube");
        Some(named_cube(name, data.as_bytes()))
    };
    match lut_choice(fields) {
        LutChoice::Folder(path) => named_cube(&path.to_string_lossy(), b""),
        _ => fields.bool(LUT_PICKED) != Some(true) && given().unwrap_or(false),
    }
}

/// Keeps [`LUT_CUBE`] in step with the chosen LUT; written only when it changes.
fn sync_lut_cube(fields: &mut DialogFields) {
    let cube = lut_is_cube(fields);
    if fields.bool(LUT_CUBE) != Some(cube) {
        fields.set(LUT_CUBE, cube);
    }
}

/// Data Order and Table Order (#14423): a pair of radio buttons each, shown only while a `.cube` is the LUT, as
/// the reference application does. Not remembered, so every opening starts at its defaults (RGB, BGR).
fn order_row(key: &str, label: Label, default: &str) -> Param {
    let options = vec![("rgb".to_owned(), Label::from(tl!("RGB"))), ("bgr".to_owned(), Label::from(tl!("BGR")))];
    Param::new(key, label, ParamKind::radio(options, Some(default.to_owned()))).visible_when(LUT_CUBE, true).not_remembered()
}

/// Writes a picked choice as the command's `lut` / `file` parameters; the loaded LUT already held is no pick.
///
/// A new pick also drops a recorded step's Data Encoding and Lut Format: they describe that step's data, and the
/// dialog does not show them (#14420).
fn set_lut_choice(fields: &mut DialogFields, choice: &LutChoice) {
    let clear = |fields: &mut DialogFields, keys: &[&str]| keys.iter().for_each(|key| drop(fields.remove(key)));
    fields.remove(LUT_ERROR);
    match choice {
        LutChoice::None => {
            fields.set("lut", "none");
            clear(fields, &["file", "data", "fileName", LUT_SIZE, LUT_PICKED, "dataEncoding", "lutFormat"]);
        }
        LutChoice::Builtin(id) => {
            fields.set("lut", *id);
            clear(fields, &["file", "data", "fileName", LUT_SIZE, LUT_PICKED, "dataEncoding", "lutFormat"]);
        }
        LutChoice::Folder(path) => {
            fields.set("lut", "none");
            fields.set("file", path.to_string_lossy().into_owned());
            clear(fields, &["data", "fileName", LUT_SIZE, LUT_PICKED, "dataEncoding", "lutFormat"]);
        }
        _ => {}
    }
}

/// Holds the LUT Load 3D LUT… read as the row's loaded LUT: its table as `.cube` text, which the command embeds,
/// marked [`LUT_PICKED`] because the file's own format is not known.
pub(crate) fn take_loaded_lut(fields: &mut DialogFields, lut: &craft::cms::lutfile::LutFile) {
    set_lut_choice(fields, &LutChoice::None);
    fields.set("data", write_cube(lut));
    fields.set("fileName", format!("{}.cube", lut.title));
    fields.set(LUT_SIZE, i64::try_from(lut.size).unwrap_or(0));
    fields.set(LUT_PICKED, true);
}

/// The values the command takes for the companion keys that were choice rows before they were hidden (#14420).
const LUT_COMPANION_CHOICES: [(&str, &[&str]); 3] =
    [("interpolation", &["trilinear", "tetrahedral"]), ("dataEncoding", &["text", "base64"]), ("lutFormat", &["auto", "cube", "3dl", "look"])];

/// The LUT row's set-time rule: the write the shared form makes for a companion (the value kept as given, `null`
/// clearing it), except that Interpolation, Data Encoding and Lut Format refuse a value outside the choices the
/// command takes, as the choice rows did before they were hidden, so the refusal comes when a script sets it.
fn set_lut_field(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    if let Some((_, choices)) = LUT_COMPANION_CHOICES.iter().find(|(known, _)| *known == key)
        && !value.is_null()
        && !value.as_str().is_some_and(|text| choices.contains(&text))
    {
        return Err(format!("`{key}` can't take {value}"));
    }
    if value.is_null() {
        fields.remove(key);
    } else {
        fields.set(key, FieldValue::Json(value));
    }
    Ok(())
}

/// Color Lookup's 3D LUT menu lists the LUT folder's files after the built-in looks (#9754), as the adjustment
/// layer's Properties do: one picker row over the command's `lut`, `file` and, for a LUT loaded from a file,
/// `data` and `fileName`.
///
/// The picker is a `Param::custom` row and the spec's `lut` choice row is dropped, so none of those keys is ever
/// remembered: an OK with a built-in look or a LUT file leaves the next opening at "no LUT", as the reference
/// application does (#14422). Dither is remembered; hidden Interpolation always opens at its schema default so stale
/// remembered choices cannot silently change a fresh ordinary dialog. Explicit script and recorded-step values still
/// reach the command.
///
/// The dialog shows the 3D LUT File row, Dither and Preview, as the reference application's does (#14420):
/// Interpolation, Data, Data Encoding, File Name and Lut Format are rows that are never shown, so their values, a
/// recorded step's and a script's included, still reach the command. Interpolation is not remembered between ordinary
/// dialog openings. A script's value for Interpolation, Data Encoding or Lut Format
/// must be one of the choices the command takes, as it was when those rows were shown.
fn color_lookup(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let at = params.iter().position(|p| p.key == "lut").unwrap_or(params.len());
    params.retain(|p| !matches!(p.key.as_str(), "lut" | "file"));
    for p in params.iter_mut().filter(|p| matches!(p.key.as_str(), "interpolation" | "data" | "dataEncoding" | "fileName" | "lutFormat")) {
        p.shown = false;
        if p.key == "interpolation" {
            *p = p.clone().not_remembered();
        }
    }
    let folder = Some(app.session.prefs().file_handling.lut_folder.clone()).filter(|f| !f.is_empty()).map(PathBuf::from);
    // PLAN: `craft::cms` needs the umbrella's `cms` feature in crates/ui-egui/Cargo.toml (as `panels/adjust_ui.rs`).
    // The folder is read from the preferences here: `__lutFolder` cannot be a `DialogFields` key.
    let row = Param::custom("lut", Label::from(tl!("3D LUT File")), move |ui, fields, _| {
        let mut picker = LutPicker::new(Bind::given(lut_choice(fields))).load_prompt();
        if let Some(folder) = &folder {
            picker = picker.folder(folder.clone());
        }
        let out: LutPickerOutput = picker.show(ui);
        for event in &out.edit.events {
            if let EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } = event {
                set_lut_choice(fields, after);
            }
        }
        match out.loaded {
            Some(Ok(lut)) => take_loaded_lut(fields, &lut),
            Some(Err(error)) => fields.set(LUT_ERROR, error.0),
            None => {}
        }
        sync_lut_cube(fields);
        if let Some(error) = fields.text(LUT_ERROR) {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        out.edit.response
    })
    .companions(["file", "data", "fileName", "interpolation", "dataEncoding", "lutFormat"])
    .on_set(set_lut_field);
    params.insert(at.min(params.len()), row);
    for (key, label, default) in [("dataOrder", Label::from(tl!("Data Order")), "rgb"), ("tableOrder", Label::from(tl!("Table Order")), "bgr")] {
        if let Some(p) = params.iter_mut().find(|p| p.key == key) {
            *p = order_row(key, label, default);
        }
    }
}

// --- De-Interlace ----------------------------------------------------------------------------------------------

/// Both choices as radio groups, so all four show at once (#28002).
fn de_interlace(params: &mut [Param]) {
    let option = |id: &str, label: &'static str| (id.to_owned(), Label::from(label));
    if let Some(p) = row(params, "eliminate") {
        let options = vec![option("oddFields", tl!("Odd Lines")), option("evenFields", tl!("Even Lines"))];
        *p = Param::new("eliminate", Label::from(tl!("Eliminate")), ParamKind::radio(options, Some("oddFields".to_owned())));
    }
    if let Some(p) = row(params, "createBy") {
        let options = vec![option("duplication", tl!("Duplication")), option("interpolation", tl!("Interpolation"))];
        *p = Param::new("createBy", Label::from(tl!("Create New Fields By")), ParamKind::radio(options, Some("interpolation".to_owned())));
    }
}

/// Polar Coordinates' two conversions as stacked radio buttons with no caption, as the reference shows them (#31640).
/// The `mode` values stay, so actions, smart filters and `ui.dialog.set` read as before.
fn polar_coordinates(params: &mut [Param]) {
    let option = |id: &str, label: &'static str| (id.to_owned(), Label::from(label));
    if let Some(p) = row(params, "mode") {
        let options = vec![option("rectangularToPolar", tl!("Rectangular to Polar")), option("polarToRectangular", tl!("Polar to Rectangular"))];
        *p = Param::new("mode", Label::from(tl!("Mode")), ParamKind::radio(options, Some("rectangularToPolar".to_owned()))).stacked_options();
    }
}

// --- Match Color -----------------------------------------------------------------------------------------------

/// Match Color's source document and the source layer of it, from the documents open now. The layer row reads
/// the document `source` names, so it follows the menu, and its choices follow the open documents ([`source_layers`]).
fn match_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let documents = app.session.documents();
    if !params.iter().any(|p| p.key == "source") {
        let mut options = vec![("-1".to_owned(), Label::from(tl!("None")))];
        options.extend(documents.iter().enumerate().map(|(i, st)| (i.to_string(), Label::from(st.doc.name.clone()))));
        params.push(Param::new("source", Label::from(tl!("Source")), ParamKind::choice(options, Some("-1".into()))));
    }
    // A layer belongs to the document that was chosen: another source returns the layer to Merged.
    if let Some(source) = row(params, "source") {
        *source = source.clone().resets(["sourceLayer"]);
    }
    for (key, label) in [
        ("useSelectionInSource", tl!("Use Selection in Source to Calculate Colors")),
        ("useSelectionInTarget", tl!("Use Selection in Target to Calculate Adjustment")),
    ] {
        if let Some(param) = row(params, key) {
            *param = match_color_selection_checkbox(key, Label::from(label));
        }
    }
    let label = Label::from(tl!("Source Layer"));
    let name = label.clone();
    params.retain(|p| p.key != "sourceLayer");
    let count = documents.len();
    params.push(
        Param::custom("sourceLayer", label, move |ui, fields, _| {
            let listed = source_layers(fields);
            let shown = layer_ref(fields).filter(|id| listed.as_ref().is_some_and(|l| l.iter().any(|(known, _)| known == id))).unwrap_or(-1);
            let mut entries = vec![Entry::new(-1i64, Label::from(tl!("Merged")))];
            entries.extend(listed.iter().flatten().map(|(id, layer)| Entry::new(*id, Label::from(layer.clone()))));
            let out = Select::new(name.clone(), Bind::given(shown), &entries).enabled(listed.is_some()).show(ui);
            match out.value().copied() {
                Some(-1) => drop(fields.remove("sourceLayer")),
                Some(id) => fields.set("sourceLayer", id),
                None => {}
            }
            out.response().clone()
        })
        .enabled_when_in("source", (0..count).map(|i| i.to_string())),
    );
    ignore_selection_row(app, params);
}

/// Match Color's "Ignore Selection when Applying Adjustment" (#25767) leads the form, as the reference's Destination
/// Image group does. Without a selection on the target it is greyed and unchecked, and follows the target's selection
/// while the dialog is open (the live `__matchColorTargetSelected` field). Opened without one it also opens with its
/// default instead of a remembered value.
fn ignore_selection_row(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let Some(at) = params.iter().position(|p| p.key == "ignoreSelection") else { return };
    let mut row = params.remove(at);
    row.label = Label::from(tl!("Ignore Selection when Applying Adjustment"));
    // The reconcile writes the field as JSON and the open path as a bool, and a condition matches the exact variant.
    let selected = [FieldValue::Bool(true), FieldValue::Json(json!(true))];
    row = row.enabled_when_in(super::MATCH_COLOR_TARGET_SELECTED, selected).disabled_value(false);
    if app.session.active().is_none_or(|d| d.doc.selection.is_none()) {
        row = row.not_remembered();
    }
    params.insert(0, row);
}

/// The ids and names of the layers of the document `source` names now, from the lists `refresh_match_color_sources`
/// keeps in the fields. `None` without a source and for one that closed.
pub(super) fn source_layers(fields: &DialogFields) -> Option<Vec<(i64, String)>> {
    let Some(FieldValue::Json(documents)) = fields.get("__sourceLayers") else { return None };
    let layers = documents.get(fields.text("source")?.parse::<usize>().ok()?)?.as_array()?;
    Some(layers.iter().filter_map(|layer| Some((layer.get("id")?.as_i64()?, layer.get("name")?.as_str()?.to_owned()))).collect())
}

/// Enables Match Color's Source Layer row for the documents open now, not those open when the dialog opened.
pub(super) fn refresh_source_layer(params: &mut [Param], fields: &DialogFields) {
    if let (Some(FieldValue::Json(Value::Array(documents))), Some(layer)) = (fields.get("__sourceLayers"), row(params, "sourceLayer")) {
        // A closed source has no list.
        let open = documents.iter().enumerate().filter(|(_, layers)| layers.is_array()).map(|(i, _)| FieldValue::Text(i.to_string())).collect();
        layer.enabled_when = vec![("source".to_owned(), open)];
    }
}

fn match_color_selection_checkbox(key: &'static str, label: Label) -> Param {
    Param::custom(key, label.clone(), move |ui, fields, _| {
        let (enabled, checked) = super::match_color_selection_checkbox(fields, key);
        let shown = Checkbox::new(Bind::given(checked)).label(label.clone()).id_salt(key).enabled(enabled).show(ui);
        if let Some(value) = shown.value().copied() {
            super::set_match_color_selection_checkbox(fields, key, value);
        }
        shown.response().clone()
    })
    .full_width()
    .opens_with(false)
    .on_set(|fields, key, value| {
        let checked = value.as_bool().ok_or("Use Selection requires a boolean")?;
        super::set_match_color_selection_checkbox(fields, key, checked);
        Ok(())
    })
}

/// The source layer a form holds: the row's own choice, or the id a caller set through the row's key.
fn layer_ref(fields: &DialogFields) -> Option<i64> {
    fields.int("sourceLayer")
}

// --- Replace Color ---------------------------------------------------------------------------------------------

/// Replace Color (#4143): the "From" colour starts as the foreground and is sampled from the image with the
/// canvas droppers; the Result swatch shows the colour after the shift.
///
/// The rows stand as in the reference application (#26058): the droppers, Localized Color Clusters under them and
/// the Color swatch to their right; Fuzziness; Hue, Saturation and Lightness with the Result swatch to
/// their right. The buttons and Preview stand in a column beside the rows (`filter_dialog::layout_of`).
fn replace_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let fg = app.session.tools.foreground;
    retype(params, "color", |_| ParamKind::color(Some([fg[0], fg[1], fg[2]])));
    // Each run starts from the current foreground with no replacement applied.
    for key in ["color", "hue", "saturation", "lightness"] {
        if let Some(p) = row(params, key) {
            *p = p.clone().not_remembered();
        }
    }
    // Fuzziness, Hue, Saturation and Lightness take whole numbers: the slider and its steps move by one, and a typed
    // fraction rounds half up and, like a value past the range, says so with the integer alert. The three shifts write
    // a positive value with its plus sign (#26055).
    for key in REPLACE_COLOR_WHOLE {
        if let Some(p) = row(params, key) {
            let whole = p.clone().decimals(0).whole_only_inline_range();
            *p = if key == "fuzziness" { whole } else { whole.explicit_plus() };
        }
    }
    // The reference application has no Range control: Localized Color Clusters changes how colours match, not where
    // (#26049). The command still accepts `range` from old recordings and ignores it.
    params.retain(|p| p.key != "range");
    // The Color swatch moves after Localized Color Clusters and stands beside it.
    if let Some(at) = params.iter().position(|p| p.key == "color") {
        let color = params.remove(at).beside_previous();
        let after = params.iter().position(|p| p.key == "localized").map_or(at, |i| i + 1);
        params.insert(after.min(params.len()), color);
    }
    let first = params.iter().position(|p| p.key == "localized").unwrap_or(0);
    params.insert(first, droppers_row());
    // The Selection / Image thumbnail (#6281) between the selection settings and the replacement.
    if let Some(hue) = params.iter().position(|p| p.key == "hue") {
        params.insert(hue, crate::dialogs::replace_color_preview::row().full_width());
    }
    // Hue, Saturation and Lightness, and the Result swatch beside all three: two untitled sections side by side.
    if let Some(hue) = params.iter().position(|p| p.key == "hue") {
        params.insert(hue, Param::section_end(SHIFT_SECTION));
    }
    params.push(Param::section_end(RESULT_SECTION).beside());
    params.push(result_row());
}

/// Replace Color's rows that hold whole numbers.
const REPLACE_COLOR_WHOLE: [&str; 4] = ["fuzziness", "hue", "saturation", "lightness"];

/// Stores Replace Color's schema defaults in `values` as its whole-number rows do: they come as plain numbers, so Reset
/// would otherwise give back 0.0 where the dialog opened on 0.
pub(super) fn store_replace_color_defaults_whole(values: &mut DialogFields) {
    for key in REPLACE_COLOR_WHOLE {
        if let Some(number) = values.number(key) {
            values.set(key, FieldValue::Int(number as i64));
        }
    }
}

/// The untitled sections of Replace Color's bottom block: the Hue, Saturation and Lightness rows, and the Result swatch.
const SHIFT_SECTION: &str = "section:replaceColorShift";
const RESULT_SECTION: &str = "section:replaceColorResult";

/// The three droppers (#6280), as Photoshop's: Eyedropper, Add to Sample and Subtract from Sample. Clicking
/// the armed one puts it away. The dialog opens with the first armed (#6279), and Reset arms it again.
fn droppers_row() -> Param {
    Param::custom(SAMPLE_TOOL, Label::from(tl!("Eyedroppers")), |ui, fields, cx| {
        let armed = fields.text(SAMPLE_TOOL).unwrap_or_default().to_owned();
        // The body can run more than once in a pass and each run starts clean, so the request is filed on every run
        // while a dropper is armed: the host's arming is idempotent.
        if !armed.is_empty() {
            cx.arm_eyedropper(EyedropperRequest::new("color"));
        }
        let tools = [
            ("sample", Label::from(tl!("Pick Color From Image")), IconSpec::svg(IconId::new("eyedropper"))),
            ("add", Label::from(tl!("Add to Sample")), IconSpec::mark(CursorBadge::Add)),
            ("subtract", Label::from(tl!("Subtract from Sample")), IconSpec::mark(CursorBadge::Subtract)),
        ];
        let response = Row::new()
            .show(ui, |ui, _| {
                for (id, label, icon) in &tools {
                    let toggle = ToggleButton::new(label.clone(), Bind::given(armed == *id)).icon(icon.clone()).icon_only().id_salt(*id).show(ui);
                    match toggle.value().copied() {
                        Some(true) => {
                            fields.set(SAMPLE_TOOL, *id);
                        }
                        Some(false) => fields.set(SAMPLE_TOOL, ""),
                        None => {}
                    }
                }
            })
            .output;
        cx.sampling(!fields.text(SAMPLE_TOOL).unwrap_or_default().is_empty());
        response
    })
    .opens_with("sample")
}

/// The sampled colour after the Hue, Saturation and Lightness shift.
fn result_color(fields: &DialogFields) -> [f32; 3] {
    use photocraft_algo::tone;
    let from = fields.color("color").unwrap_or([0.0; 3]);
    let number = |key: &str| fields.number(key).unwrap_or(0.0) as f32;
    tone::replace_color_result(from, number("hue"), number("saturation"), number("lightness")).map(|v| v.clamp(0.0, 1.0))
}

/// Picking a Result in the Color Picker sets Hue, Saturation and Lightness so the sampled colour becomes it (#6278).
/// The picker's answer is the only write of `resultPicked`, and the pass that reads it removes it.
fn apply_picked_result(fields: &mut DialogFields) {
    use photocraft_algo::tone;
    let Some(to) = fields.color(RESULT_PICKED) else { return };
    let from = fields.color("color").unwrap_or([0.0; 3]);
    let (hue, saturation, lightness) = tone::replace_color_shift(from, to);
    for (key, v) in [("hue", hue), ("saturation", saturation), ("lightness", lightness)] {
        fields.set(key, f64::from(v.round()));
    }
    fields.remove(RESULT_PICKED);
}

/// Replace Color's Result swatch (#6278): the sampled colour after the Hue, Saturation and Lightness shift.
fn result_row() -> Param {
    Param::custom("result", Label::from(tl!("Result")), |ui, fields, cx| {
        apply_picked_result(fields);
        let rgb = result_color(fields);
        let color = Srgba::from_rgb_array(rgb);
        // The swatch alone, as in the reference application: no hexadecimal text beside it (#26058).
        let swatch = Swatch::new(Label::from(tl!("Result")), Mixed::Same(color)).picker(RESULT_PICKED).id_salt("result").show(ui);
        // The row writes nothing itself: the picker opens on the shown Result and answers into `resultPicked`.
        if swatch.pick_color.is_some() {
            cx.pick_color(RESULT_PICKED, color);
        }
        swatch.response
    })
}

/// The sample tool the dialog has armed; `None` when none is.
fn armed_tool(fields: &DialogFields) -> Option<SampleTool> {
    match fields.text(SAMPLE_TOOL)? {
        "sample" => Some(SampleTool::Sample),
        "add" => Some(SampleTool::Add),
        "subtract" => Some(SampleTool::Subtract),
        _ => None,
    }
}

/// The points a sampling key holds, as the command reads them.
fn points_at(fields: &DialogFields, key: &str) -> Vec<[f64; 2]> {
    fields.get(key).and_then(|v| serde_json::to_value(v).ok()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// The samples the dialog holds: `points`, `subtractPoints` and their click `order`.
fn samples_of(fields: &DialogFields) -> ColorSamples {
    let order: Vec<SampleSign> =
        fields.get("order").and_then(|v| serde_json::to_value(v).ok()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let mut samples = ColorSamples::default();
    samples.add = points_at(fields, "points");
    samples.subtract = points_at(fields, "subtractPoints");
    samples.order = order;
    samples
}

/// Sample the merged image at document point `at` into Replace Color's "From" colour.
/// Returns true when the press was consumed, even off-image or over transparency, where nothing
/// changes and the dropper stays armed (like the Curves picker). `false` when `id` is no Replace Color with a dropper armed.
/// With the Add to Sample dropper (or Shift) the press adds a sample, with Subtract from
/// Sample (or Alt) it subtracts one, as in Photoshop and Select › Color Range (#6280); the one rule is
/// [`ColorSamples::pick`].
pub(crate) fn replace_color_sample(app: &mut PhotocraftApp, id: DialogId, at: [f64; 2], mods: Mods) -> bool {
    let Some((tool, mut samples)) = app
        .framework
        .dialogs
        .get_by_id::<HostedParamDialog>(id)
        .filter(|d| d.key() == Some(REPLACE_COLOR))
        .and_then(|d| Some((armed_tool(d.fields())?, samples_of(d.fields()))))
    else {
        return false;
    };
    let Some(rgb) = crate::canvas::composite_color(app, at[0], at[1]) else { return true };
    let Some(size) = app.session.active().map(|st| [st.doc.size.width, st.doc.size.height]) else { return true };
    let effective = tool.with_mods(mods);
    // Where it was picked: added and subtracted samples go to `points` / `subtractPoints` in click order. Localized
    // Color Clusters matches by colour only, wherever the colour is (#26049).
    samples.pick(at, size, tool, mods);
    // Plain Eyedropper and the first Add to Sample show the clicked colour; further Add to Sample clicks
    // show the centre of the Lab bounding box spanning all added samples (#26056). Subtract keeps the
    // existing swatch.
    let swatch = match effective {
        SampleTool::Sample => Some(rgb),
        SampleTool::Add if samples.add.len() <= 1 => Some(rgb),
        SampleTool::Add => {
            let labs: Vec<[f32; 3]> =
                samples.add.iter().filter_map(|p| crate::canvas::composite_color(app, p[0], p[1])).map(photocraft_color::convert::srgb_to_lab).collect();
            let centre = photocraft_algo::selection::LabRange::spanning(&labs)
                .map(|r| if r.lo == r.hi { rgb } else { photocraft_color::convert::lab_to_srgb([0, 1, 2].map(|k| 0.5 * (r.lo[k] + r.hi[k]))) });
            Some(centre.unwrap_or(rgb))
        }
        _ => None,
    };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return true };
    // PLAN: the sheet names `set_json_field`; these keys have no row, which `set_json_field` refuses, so the typed `set_field` (dl.K70) writes them.
    dialog.set_field("points", FieldValue::Json(json!(samples.add)));
    dialog.set_field("subtractPoints", FieldValue::Json(json!(samples.subtract)));
    dialog.set_field("order", FieldValue::Json(json!(samples.order)));
    if let Some(swatch) = swatch {
        dialog.answer_eyedropper("color", Srgba::from_rgb_array(swatch));
    }
    // The plain eyedropper also changes the foreground, independently of OK or Cancel.
    // The first Add sets the dialog swatch too, but never changes the foreground.
    if effective == SampleTool::Sample
        && let Err(err) = app.run("tools.setColors", json!({"foreground": rgb}))
    {
        crate::notices::error(app, err);
    }
    true
}

// --- HDR Toning ------------------------------------------------------------------------------------------------

/// HDR Toning's Method menu, in the reference application's order with Local Adaptation the default, and the rows
/// each method shows (#14725): Local Adaptation all of them, Exposure and Gamma only those two, the other two a note.
fn hdr_toning(params: &mut Vec<Param>) {
    const LOCAL: &str = "localAdaptation";
    const EXPOSURE_GAMMA: &str = "exposureGamma";
    let options = vec![
        (EXPOSURE_GAMMA.to_owned(), Label::from(tl!("Exposure and Gamma"))),
        ("highlightCompression".to_owned(), Label::from(tl!("Highlight Compression"))),
        ("equalizeHistogram".to_owned(), Label::from(tl!("Equalize Histogram"))),
        (LOCAL.to_owned(), Label::from(tl!("Local Adaptation"))),
    ];
    let method = Param::new("method", Label::from(tl!("Method")), ParamKind::choice(options, Some(LOCAL.into())));
    params.retain(|p| p.key != "method");
    for p in params.iter_mut() {
        *p = match p.key.as_str() {
            "exposure" | "gamma" => p.clone().visible_when_in("method", [LOCAL, EXPOSURE_GAMMA]),
            _ => p.clone().visible_when("method", LOCAL),
        };
    }
    params.insert(0, method);
    let note = Param::custom(HDR_NO_OPTIONS, Label::Empty, |ui, _, _| ui.label(tl!("There are no options for this HDR Toning method")))
        .visible_when_in("method", ["highlightCompression", "equalizeHistogram"])
        .not_remembered();
    params.insert(1, note);
}

// --- Radial Blur -----------------------------------------------------------------------------------------------

/// Radial Blur's Method and Quality are two titled groups of radio buttons, "Blur Method" over "Quality", so all five
/// choices show and each is one click away (#30134). The `method` and `quality` values stay, and each group opens on
/// the default of the choice row it replaces, so actions, smart filters and `ui.dialog.set` read as before.
///
/// The centre is one point row, shown for both methods (Spin and Zoom). `centerX` and `centerY` stay the command's
/// keys; the family splits the point back into them.
fn radial_blur(params: &mut Vec<Param>) {
    let option = |id: &str, label: &'static str| (id.to_owned(), Label::from(label));
    let methods = vec![option("spin", tl!("Spin")), option("zoom", tl!("Zoom"))];
    let qualities = vec![option("draft", tl!("Draft")), option("good", tl!("Good")), option("best", tl!("Best"))];
    for (key, title, options) in [("method", tl!("Blur Method"), methods), ("quality", tl!("Quality"), qualities)] {
        let Some(p) = row(params, key) else { continue };
        let default = match &p.kind {
            ParamKind::Choice { default, .. } => default.clone(),
            _ => None,
        };
        *p = Param::new(key, Label::from(title), ParamKind::radio(options, default));
    }
    let at = params.iter().position(|p| p.key == "centerX").unwrap_or(params.len());
    params.retain(|p| !matches!(p.key.as_str(), "centerX" | "centerY"));
    // Point rows store percentages. The command uses fractions, with the same midpoint.
    let centre = Param::new("center", Label::from(tl!("Center")), ParamKind::point([50.0, 50.0]));
    params.insert(at.min(params.len()), centre);
}

// --- Mezzotint -------------------------------------------------------------------------------------------------

/// Where Mezzotint's Type list starts a new group: the lines (Short Lines) and the strokes (Short Strokes). The
/// dots come first and need no separator above them.
const MEZZOTINT_GROUP_STARTS: [&str; 2] = ["shortLines", "shortStrokes"];

/// The Type list with a separator after Coarse Dots and after Long Lines. The command's parameter text has no
/// groups, so they are set here; the options, their order and their values stay the command's own (#30877).
fn mezzotint(params: &mut [Param]) {
    let Some(p) = row(params, "type") else { return };
    let ParamKind::Choice { options, .. } = &p.kind else { return };
    let starts: Vec<usize> = options.iter().enumerate().filter(|(_, (id, _))| MEZZOTINT_GROUP_STARTS.contains(&id.as_str())).map(|(i, _)| i).collect();
    // Type has initial focus. Enter on the closed list still applies the dialog (#30874).
    *p = p.clone().choice_submits_on_enter(true);
    for index in starts {
        *p = p.clone().separated_at(index);
    }
}

#[path = "distort_grid.rs"]
mod distort_grid;

/// Twirl's cross of grid lines (#32297), drawn and described using the dialog's current Angle.
fn twirl(params: &mut Vec<Param>) {
    params.push(distort_grid::row("__twirlGrid", Label::from(tl!("Twirl preview")), 2, |env, fields| {
        let angle = fields.number("angle").unwrap_or(50.0) as f32;
        let angle = if angle.is_finite() { angle } else { 0.0 };
        let template = if angle > 0.0 {
            tl!("Cross twisted {angle}° clockwise")
        } else if angle < 0.0 {
            tl!("Cross twisted {angle}° counterclockwise")
        } else {
            tl!("Straight cross at {angle}°")
        };
        let magnitude = f64::from(angle.abs());
        let units = env.units();
        // A stored fractional angle can be too small to express at this precision.
        let degrees = if magnitude > 0.0 && magnitude < 0.005 {
            crate::i18n::fmt(tl!("less than {angle}"), &[("angle", &units.number_ungrouped(0.01, 2..=2))])
        } else {
            units.number_ungrouped(magnitude, 0..=2)
        };
        let description = crate::i18n::fmt(template, &[("angle", &degrees)]);
        (description, move |u, v| photocraft_algo::twirl_point(u, v, angle))
    }));
}

#[cfg(test)]
#[path = "../../radial_blur_radio_groups_tests.rs"]
mod radial_blur_radio_groups_tests;

#[cfg(test)]
#[path = "replace_color_swatch_tests.rs"]
mod replace_color_swatch_tests;
