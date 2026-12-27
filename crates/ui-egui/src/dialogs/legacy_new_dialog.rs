//! The classic New dialog (#25926): what File › New opens while Preferences › General › Use Legacy "New Document"
//! Interface is on. One column of labelled rows with the buttons beside it, over the same settings, preset sizes and
//! words as the New Document dialog (`new_doc_ui`), which also creates the document from the answer.
//!
//! Save Preset… and Delete Preset… are shown disabled with the reason: presets are kept in the New Document window.

use craft::behavior::PixelSize;
use craft::theme::Srgba;
use craft::ui::choice::Swatch;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::{Alert, ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id, serde_fields, set_serde_field};
use craft::ui::display::Text;
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{
    BackgroundContents, BitDepth, ColorMode, ColorProfiles, DocumentOptions, DocumentPreset, FormCx, FormDialog, HostRequests, LinkedSize,
    NewDocumentPresetWords, NewDocumentWords, PIXEL_ASPECTS, PresetCategory, SQUARE_PIXELS,
};
use craft::ui::pickers::{Select, UnitSelect};
use craft::ui::runtime::env::{Env, Label, UnitKind, Units};
use craft::ui::runtime::requests::{ColorRequest, HostAnswer};
use craft::ui::sections::{DialogRole, FooterButton, HeaderStrength, Section};
use craft::ui::text::{RangeAlert, TextField, TextWords};
use photocraft_engine::prefs::Unit;
use serde_json::{Value, json};

use super::new_doc_ui;
use crate::PhotocraftApp;

/// The key of the colour request Other… makes.
const BACKGROUND_KEY: &str = "legacyNew.backgroundColor";
/// The longest document name, as in the New Document dialog.
const MAX_NAME: usize = 255;
/// The stem of the names new documents get.
const UNTITLED: &str = "Untitled-";
const SIZE_UNITS: [UnitKind; 6] = [UnitKind::Pixels, UnitKind::Inches, UnitKind::Centimetres, UnitKind::Millimetres, UnitKind::Points, UnitKind::Picas];
const RESOLUTION_UNITS: [UnitKind; 2] = [UnitKind::PixelsPerInch, UnitKind::PixelsPerCentimetre];
/// The lowest resolution the size model holds, in pixels per inch.
const MIN_RESOLUTION: f64 = 1.0;
/// The sides of the square icon sizes, in pixels, in the Iconography list's order.
const ICON_SIDES: [u32; 14] = [152, 120, 80, 58, 1024, 512, 256, 128, 48, 32, 16, 144, 114, 100];

/// Opens what File › New shows: the classic dialog while the preference asks for it, else the New Document dialog.
pub(crate) fn open_new(app: &mut PhotocraftApp) -> DialogId {
    if app.session.prefs().general.use_legacy_new_document_interface { open(app) } else { new_doc_ui::open(app) }
}

/// Opens the classic New dialog on the clipboard image's size, else on the last created settings, else on the default
/// size.
pub(crate) fn open(app: &mut PhotocraftApp) -> DialogId {
    let clipboard = app.new_document_clipboard();
    let last = craft::ui::runtime::memory::saved_value::<Option<DocumentOptions>>(app.ctx(), &new_doc_ui::LAST_CREATED).filter(DocumentOptions::fits);
    let units = app.session.prefs().units_and_rulers.clone();
    let usable = |ppi: f64, or: f64| if ppi.is_finite() && ppi > 0.0 { ppi } else { or };
    let background = app.session.tools.background;
    let setup = Setup {
        clipboard,
        inches: matches!(units.rulers, Unit::Inches | Unit::Points | Unit::Picas),
        print_ppi: usable(units.print_resolution_unit.to_ppi(units.print_resolution), 300.0),
        screen_ppi: usable(units.screen_resolution_unit.to_ppi(units.screen_resolution), 72.0),
        points_per_inch: Env::of_root(app.ctx()).units().points_per_inch(),
        background: [background[0], background[1], background[2]],
        profiles: new_doc_ui::profiles(app),
        pixel_aspects: new_doc_ui::custom_pixel_aspects(app),
        types: types(),
        untitled: next_name(app),
    };
    let mut form = Form::default();
    match last {
        Some(last) => form.restore(last, &setup),
        None => form.pick_type(DocumentType::Default, &setup),
    }
    if clipboard.is_some() {
        form.pick_type(DocumentType::Clipboard, &setup);
        // The last fill is not kept for a clipboard image.
        form.options.background = BackgroundContents::White;
    }
    form.options.name.clone_from(&setup.untitled);
    app.framework.dialogs.open(LegacyNew { form, setup, requests: HostRequests::new(), alert: None })
}

/// "Untitled-N", one above the highest number an open or opening document has.
fn next_name(app: &PhotocraftApp) -> String {
    let number = |name: &str| {
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        stem.strip_prefix(UNTITLED)?.parse::<u32>().ok()
    };
    let open = app.session.documents().iter().filter_map(|d| number(&d.doc.name));
    let opening = app.jobs.opens.iter().filter_map(|job| number(&job.name));
    format!("{UNTITLED}{}", open.chain(opening).max().unwrap_or(0).saturating_add(1))
}

/// The dialog's pump (a `TAKERS` row): the background colour goes through the app's picker, a number typed past its
/// range raises its alert, and OK creates the document.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    if let Some(dialog) = app.framework.dialogs.get_mut::<LegacyNew>() {
        let (id, color, alert) = (dialog.id(), dialog.requests.take_color(), dialog.alert.take());
        if let Some(request) = color {
            crate::color_picker_ui::open_for_request(app, id, request);
        }
        if let Some((key, color)) = crate::color_picker_ui::answer_for(app, id)
            && let Some(dialog) = app.framework.dialogs.get_mut::<LegacyNew>()
        {
            dialog.requests.answer_color(key, color);
        }
        if let Some((alert, env)) = alert {
            let _ = super::alerts::show(app, range_alert(&alert, &env));
        }
    }
    if let Some(DialogResult::Ok(options)) = app.framework.dialogs.take::<LegacyNew>() {
        new_doc_ui::create(app, &options);
    }
}

/// The alert of a number typed past its range. Whole pixels read without digit groups ("between 1 and 300000").
fn range_alert(alert: &RangeAlert, env: &Env) -> Alert<'static> {
    if !alert.whole {
        return Alert::range(tl!("New"), alert, env);
    }
    let end = |n: f64| env.units().number_ungrouped(n, 0..=0);
    let (low, high) = (end(*alert.range.start()), end(*alert.range.end()));
    Alert::new(tl!("New"), env.words::<TextWords>().range_integer.fill(&[("low", low.as_str()), ("high", high.as_str())]).to_string())
}

/// The Document Type list's choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DocumentType {
    Clipboard,
    #[default]
    Default,
    UsPaper,
    InternationalPaper,
    Photo,
    Web,
    Mobile,
    Film,
    Icons,
    Art,
    Artboard,
    Custom,
}

/// The Document Type list; `None` is a separator.
const TYPE_ROWS: [Option<DocumentType>; 16] = [
    Some(DocumentType::Clipboard),
    Some(DocumentType::Default),
    None,
    Some(DocumentType::UsPaper),
    Some(DocumentType::InternationalPaper),
    Some(DocumentType::Photo),
    None,
    Some(DocumentType::Web),
    Some(DocumentType::Mobile),
    Some(DocumentType::Film),
    Some(DocumentType::Icons),
    Some(DocumentType::Art),
    None,
    Some(DocumentType::Artboard),
    None,
    Some(DocumentType::Custom),
];

impl DocumentType {
    /// The id automation names the type by.
    fn key(self) -> &'static str {
        match self {
            Self::Clipboard => "clipboard",
            Self::Default => "default",
            Self::UsPaper => "usPaper",
            Self::InternationalPaper => "internationalPaper",
            Self::Photo => "photo",
            Self::Web => "web",
            Self::Mobile => "mobile",
            Self::Film => "film",
            Self::Icons => "iconography",
            Self::Art => "art",
            Self::Artboard => "artboard",
            Self::Custom => "custom",
        }
    }

    /// Whether the type's documents are artboards.
    fn is_artboard(self) -> bool {
        matches!(self, Self::Web | Self::Mobile | Self::Icons | Self::Artboard)
    }

    fn label(self, words: &NewDocumentWords) -> Label {
        match self {
            Self::Clipboard => words.clipboard.clone(),
            Self::Default => Label::from(words.default_size_named.fill(&[("app", "PhotoCraft")])),
            Self::UsPaper => Label::from(tl!("U.S. Paper")),
            Self::InternationalPaper => Label::from(tl!("International Paper")),
            Self::Photo => words.photo.clone(),
            Self::Web => words.web.clone(),
            Self::Mobile => Label::from(tl!("Mobile App Design")),
            Self::Film => words.film.clone(),
            Self::Icons => Label::from(tl!("Iconography")),
            Self::Art => words.art.clone(),
            Self::Artboard => Label::from(tl!("Artboard")),
            Self::Custom => words.custom.clone(),
        }
    }
}

/// One size of a type's Size list.
#[derive(Clone)]
enum SizePreset {
    /// A preset of the New Document dialog.
    Shared(DocumentPreset),
    /// A square icon of this many pixels.
    Icon(u32),
}

impl SizePreset {
    fn id(&self) -> String {
        match self {
            Self::Shared(preset) => preset.id.to_owned(),
            Self::Icon(side) => format!("icon-{side}"),
        }
    }

    fn label(&self, words: &NewDocumentPresetWords) -> Label {
        match self {
            Self::Shared(preset) => words.name_of(preset.id).cloned().unwrap_or_else(|| Label::from(preset.name)),
            Self::Icon(side) => Label::from(crate::i18n::fmt(tl!("{side} pixel icon"), &[("side", side.to_string().as_str())])),
        }
    }

    fn options(&self, setup: &Setup) -> DocumentOptions {
        match self {
            Self::Shared(preset) => preset.options(setup.print_ppi, setup.screen_ppi),
            Self::Icon(side) => pixels(PixelSize::new(*side, *side), setup.screen_ppi),
        }
    }
}

/// Settings of `size` pixels shown in pixels.
fn pixels(size: PixelSize, ppi: f64) -> DocumentOptions {
    DocumentPreset::new("", "", size.width, size.height, ppi).pixel_sized().options(ppi, ppi)
}

/// A type with a Size list: groups of sizes, a separator between two groups.
type TypeSizes = (DocumentType, Vec<Vec<SizePreset>>);

/// The Size lists, from the New Document dialog's presets.
fn types() -> Vec<TypeSizes> {
    let categories = PresetCategory::standard();
    let of = |id: &str| -> Vec<DocumentPreset> {
        categories.iter().filter(|c| c.id == id).flat_map(|c| c.presets.iter()).filter(|p| p.id != "default").cloned().collect()
    };
    // Splits a list before each preset `starts` holds for.
    let split = |presets: Vec<DocumentPreset>, starts: &[&str]| -> Vec<Vec<SizePreset>> {
        let mut groups: Vec<Vec<SizePreset>> = vec![Vec::new()];
        for preset in presets {
            if starts.contains(&preset.id) {
                groups.push(Vec::new());
            }
            if let Some(group) = groups.last_mut() {
                group.push(SizePreset::Shared(preset));
            }
        }
        groups.retain(|group| !group.is_empty());
        groups
    };
    let (us, international): (Vec<_>, Vec<_>) = of("print").into_iter().partition(|p| p.paper.is_none());
    let (web, mobile) = (split(of("web"), &[]), split(of("mobile"), &[]));
    let icons = vec![ICON_SIDES.map(SizePreset::Icon).to_vec()];
    let artboards = mobile.iter().chain(&web).chain(&icons).cloned().collect();
    vec![
        (DocumentType::UsPaper, split(us, &[])),
        (DocumentType::InternationalPaper, split(international, &["b5", "c4"])),
        (DocumentType::Photo, split(of("photo"), &["portrait-2x3"])),
        (DocumentType::Web, web),
        (DocumentType::Mobile, mobile),
        (DocumentType::Film, split(of("film"), &[])),
        (DocumentType::Icons, icons),
        (DocumentType::Art, split(of("art"), &[])),
        (DocumentType::Artboard, artboards),
    ]
}

/// What the dialog reads from the app when it opens.
struct Setup {
    clipboard: Option<PixelSize>,
    /// The default size is the inch one.
    inches: bool,
    print_ppi: f64,
    screen_ppi: f64,
    points_per_inch: f64,
    /// The app's background colour.
    background: [f32; 3],
    profiles: Vec<ColorProfiles>,
    /// The user's own pixel aspect ratios, `(id, name)`.
    pixel_aspects: Vec<(String, String)>,
    types: Vec<TypeSizes>,
    /// The name an emptied Name field stands for.
    untitled: String,
}

impl Setup {
    fn sizes(&self, kind: DocumentType) -> &[Vec<SizePreset>] {
        self.types.iter().find(|(listed, _)| *listed == kind).map_or(&[], |(_, groups)| groups)
    }

    /// Whether the Color Profile list of `mode` has `profile`.
    fn lists_profile(&self, mode: ColorMode, profile: &str) -> bool {
        profile == new_doc_ui::UNMANAGED || self.profiles.iter().any(|listed| listed.mode == mode && listed.others.iter().any(|other| other == profile))
    }

    /// Whether the Pixel Aspect Ratio list has `aspect`.
    fn lists_pixel_aspect(&self, aspect: &str) -> bool {
        PIXEL_ASPECTS.iter().any(|(id, _)| *id == aspect) || self.pixel_aspects.iter().any(|(id, _)| id == aspect)
    }

    /// The default size at the print resolution: 16 x 12 cm, or with an inch ruler the New Document dialog's default size,
    /// which there keeps its own resolution (#26008).
    fn default_size(&self) -> DocumentOptions {
        if self.inches {
            let default = PresetCategory::standard().into_iter().flat_map(|c| c.presets).find(|p| p.id == "default");
            return default.map_or_else(DocumentOptions::default, |mut preset| {
                preset.listed_resolution = false;
                preset.options(self.print_ppi, self.screen_ppi)
            });
        }
        let paper = [16.0 / 2.54, 12.0 / 2.54];
        let [width, height] = paper.map(|inches: f64| (inches * self.print_ppi).round().max(1.0) as u32);
        let mut options = pixels(PixelSize::new(width, height), self.print_ppi);
        options.unit = UnitKind::Centimetres;
        options.resolution_unit = UnitKind::PixelsPerCentimetre;
        options.paper = Some(paper);
        options
    }
}

/// The dialog's values. `options.unit` is the width's unit; the height has its own.
#[derive(Clone, Debug, PartialEq)]
struct Form {
    kind: DocumentType,
    /// The id of the size picked in the Size list; `None` once a value was changed.
    preset: Option<String>,
    options: DocumentOptions,
    size: LinkedSize,
    height_unit: UnitKind,
    /// The width and height in inches that edits of the resolution keep, `None` for a side in pixels. Read from the
    /// fields by the first such edit, and dropped once a size or its unit changes.
    lengths: Option<[Option<f64>; 2]>,
}

impl Default for Form {
    fn default() -> Self {
        let options = DocumentOptions::default();
        Self { kind: DocumentType::default(), preset: None, size: LinkedSize::new(options.size), height_unit: options.unit, lengths: None, options }
    }
}

impl Form {
    /// Shows the size, resolution and units of `options`.
    fn relink(&mut self, setup: &Setup) {
        let options = &self.options;
        let mut size =
            LinkedSize::new(options.size).opening_resolution(options.pixels_per_inch).points_per_inch(setup.points_per_inch).chain(false).paper(options.paper);
        size.set_unit(options.unit);
        size.set_resolution_unit(options.resolution_unit);
        self.size = size;
        self.options.pixels_per_inch = self.size.pixels_per_inch();
        self.lengths = None;
    }

    /// Opens on the settings of an earlier document. A profile no longer installed gives way to the working one, and a
    /// deleted pixel aspect ratio to square pixels, which is what their rows show for them. A renamed ratio is found by
    /// its factor ([`new_doc_ui::listed_pixel_aspect`]).
    fn restore(&mut self, options: DocumentOptions, setup: &Setup) {
        self.height_unit = options.unit;
        self.options = options;
        let mode = self.options.color_mode;
        self.options.profile = self.options.profile.take().filter(|profile| setup.lists_profile(mode, profile));
        self.options.pixel_aspect = new_doc_ui::listed_pixel_aspect(&setup.pixel_aspects, &self.options.pixel_aspect);
        self.changed();
        self.relink(setup);
    }

    /// Takes the page of `from`: its size, resolution and units.
    fn take_page(&mut self, from: DocumentOptions, setup: &Setup) {
        self.options.size = from.size;
        self.options.pixels_per_inch = from.pixels_per_inch;
        self.options.paper = from.paper;
        self.options.unit = from.unit;
        self.options.resolution_unit = from.resolution_unit;
        self.height_unit = from.unit;
        self.relink(setup);
    }

    /// Picks `kind` in Document Type: a type with a Size list applies its first size, Custom changes no value.
    /// The default type stands for a whole document (RGB, 8 bit, white), not only for a page, so it puts back every
    /// value but the name; the others keep the color settings.
    fn pick_type(&mut self, kind: DocumentType, setup: &Setup) {
        self.kind = kind;
        self.preset = None;
        self.options.artboard = kind.is_artboard();
        match kind {
            DocumentType::Custom => {}
            DocumentType::Clipboard => {
                if let Some(size) = setup.clipboard {
                    self.take_page(pixels(size, setup.screen_ppi), setup);
                }
            }
            DocumentType::Default => {
                let page = setup.default_size();
                let name = std::mem::replace(&mut self.options, page.clone()).name;
                self.options.name = name;
                self.take_page(page, setup);
            }
            _ => {
                if let Some(first) = setup.sizes(kind).first().and_then(|group| group.first()) {
                    self.pick_size(first, setup);
                }
            }
        }
        self.square_artboards();
    }

    fn pick_size(&mut self, size: &SizePreset, setup: &Setup) {
        self.preset = Some(size.id());
        self.take_page(size.options(setup), setup);
    }

    /// A changed value no longer matches the picked type and size: the type reads Custom, or Artboard for artboards,
    /// so that the list never hides that the document gets one.
    fn changed(&mut self) {
        self.preset = None;
        self.kind = if self.options.artboard { DocumentType::Artboard } else { DocumentType::Custom };
        self.square_artboards();
    }

    /// Artboard types hide Pixel Aspect Ratio, so no other ratio may stay behind it.
    fn square_artboards(&mut self) {
        if self.kind.is_artboard() {
            self.options.pixel_aspect = SQUARE_PIXELS.to_owned();
        }
    }

    /// The width and height model with the height's unit shown.
    fn height(&self) -> LinkedSize {
        let mut size = self.size.clone();
        size.set_unit(self.height_unit);
        size
    }

    fn set_width(&mut self, value: f64) {
        self.lengths = None;
        self.size.set_width(value);
    }

    fn set_height(&mut self, value: f64) {
        self.lengths = None;
        let mut size = self.height();
        size.set_height(value);
        size.set_unit(self.size.unit());
        self.size = size;
    }

    fn set_width_unit(&mut self, unit: UnitKind) {
        self.lengths = None;
        self.size.set_unit(unit);
    }

    fn set_height_unit(&mut self, unit: UnitKind) {
        self.lengths = None;
        self.height_unit = unit;
    }

    /// Sets the resolution. A side in a physical unit keeps its length and a side in pixels its pixels, each side by its
    /// own unit. The pixels come from the lengths the first edit found, not from the resolution before: typing 150 passes
    /// through 1 ppi, where a small side is held at one pixel, which is no longer its length.
    fn set_resolution(&mut self, value: f64, points_per_inch: f64) {
        let inches = |shown: f64, unit: UnitKind| unit.per_inch(points_per_inch).map(|per_inch| shown / per_inch);
        let height = self.height();
        let lengths = self.lengths.unwrap_or_else(|| [inches(self.size.width(), self.size.unit()), inches(height.height(), height.unit())]);
        self.lengths = Some(lengths);
        let [width, height] = lengths;

        let unit = self.size.unit();
        self.size.set_unit(UnitKind::Pixels);
        self.size.set_resolution(value);
        let ppi = self.size.pixels_per_inch();
        if let Some(inches) = width {
            self.size.set_width((inches * ppi).round());
        }
        if let Some(inches) = height {
            self.size.set_height((inches * ppi).round());
        }
        self.size.set_unit(unit);
        // The fields show the lengths, not the rounded pixels' ones. A side in pixels has the length it has now.
        let pixels = self.size.pixels();
        let paper = [width.unwrap_or(f64::from(pixels.width) / ppi), height.unwrap_or(f64::from(pixels.height) / ppi)];
        self.size = self.size.clone().paper(Some(paper));
    }

    /// Writes the size model back into the settings.
    fn take_size(&mut self) {
        self.options.size = self.size.pixels();
        self.options.pixels_per_inch = self.size.pixels_per_inch();
        self.options.unit = self.size.unit();
        self.options.resolution_unit = self.size.resolution_unit();
        self.options.paper = self.size.paper_size();
    }

    /// Makes the settings valid after an edit, and drops the picked type and size when the edit changed the document.
    fn settle(&mut self, before: &Form) {
        self.options = std::mem::take(&mut self.options).fitted();
        // A profile of the old mode's colour space does not suit the new one; Don't Color Manage suits every mode.
        if self.options.color_mode != before.options.color_mode && self.options.profile.as_deref() != Some(new_doc_ui::UNMANAGED) {
            self.options.profile = None;
        }
        let picked = self.kind != before.kind || self.preset != before.preset;
        let aspect = self.options.pixel_aspect != before.options.pixel_aspect;
        let artboard = self.options.artboard != before.options.artboard;
        if !picked && (aspect || artboard || !self.options.same_document(&before.options)) {
            self.changed();
        }
    }

    /// The uncompressed size of the flat image, as Image Size's readout counts it.
    fn bytes(&self) -> u64 {
        let channels = match self.options.color_mode {
            ColorMode::Rgb | ColorMode::Lab => 3,
            ColorMode::Cmyk => 4,
            _ => 1,
        };
        let bits = match self.options.depth {
            BitDepth::One => 1,
            BitDepth::Sixteen => 16,
            BitDepth::ThirtyTwo => 32,
            _ => 8,
        };
        (u64::from(self.options.size.width) * channels * bits).div_ceil(8) * u64::from(self.options.size.height)
    }

    /// The settings OK answers with.
    fn answer(&self, setup: &Setup) -> DocumentOptions {
        let mut options = self.options.clone().fitted();
        let name = options.name.trim();
        options.name = if name.is_empty() { setup.untitled.clone() } else { name.to_owned() };
        options
    }
}

/// The hosted classic New dialog.
pub(crate) struct LegacyNew {
    form: Form,
    setup: Setup,
    requests: HostRequests,
    /// The range alert of a number typed past its range, until the pump shows it.
    alert: Option<(RangeAlert, Env)>,
}

impl StackDialog for LegacyNew {
    type Result = DocumentOptions;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.legacyNew")
    }

    fn key(&self) -> Option<&str> {
        Some("legacy-new")
    }

    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<DocumentOptions>> {
        let env = Env::of(ui);
        let Self { form, setup, requests, alert } = self;
        let readout = std::cell::Cell::new(form.bytes());
        // A measuring run files nothing: the real run after it takes the answers.
        let answers = if craft::ui::runtime::measure::active(ui.ctx()) { Vec::new() } else { requests.take_answers() };
        let greyed = |label: &str| {
            FooterButton::new(label.to_owned(), DialogRole::Other)
                .stays_open(true)
                .enabled(false)
                .disabled_reason(tl!("Not available here. Save and delete presets in the New Document window.").to_owned())
        };
        let shown = FormDialog::new(tl!("New").to_owned(), Bind::bound(form))
            .button_place(ButtonPlace::Side)
            .opens_on_field(true)
            .answers(answers)
            .extra_buttons([greyed(tl!("Save Preset...")), greyed(tl!("Delete Preset..."))])
            .footer_extra(|ui| {
                Text::new(tl!("Image Size:").to_owned()).show(ui);
                Text::new(crate::chrome_ui::fmt_bytes(readout.get())).show(ui);
            })
            .show(ui, |ui, cx, form| {
                let before = form.clone();
                // One group around every row lines the controls up at one edge.
                let mut typed = None;
                FieldGroup::new(tl!("New").to_owned()).show(ui, |ui, _| typed = rows(ui, cx, form, setup));
                form.settle(&before);
                readout.set(form.bytes());
                // The Enter that left the field raises the alert and does not also confirm the dialog.
                let fine = typed.is_none();
                if let Some(typed) = typed {
                    *alert = Some((typed, env.clone()));
                }
                fine
            });
        requests.extend(shown.requests);
        match (shown.accepted, shown.closed) {
            (Some(form), _) => Some(DialogResult::Ok(form.answer(&self.setup))),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<DocumentOptions> {
        Some(self.form.answer(&self.setup))
    }

    fn cancelled(&mut self, _: &egui::Context) {
        self.requests.cancel();
    }

    /// The settings by the New Document dialog's keys, with `heightUnit`, `documentType` and `preset` (the picked size).
    fn json_fields(&self) -> Option<Value> {
        let mut fields = serde_fields(&self.form.options)?;
        if let Value::Object(map) = &mut fields {
            map.insert("heightUnit".to_owned(), serde_json::to_value(self.form.height_unit).ok()?);
            map.insert("documentType".to_owned(), json!(self.form.kind.key()));
            map.insert("preset".to_owned(), json!(self.form.preset));
        }
        Some(fields)
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let refused = || format!("the New dialog's `{field}` does not take {value}");
        match field {
            "documentType" => {
                let kind = TYPE_ROWS.into_iter().flatten().find(|kind| Some(kind.key()) == value.as_str()).ok_or_else(refused)?;
                if kind == DocumentType::Clipboard && self.setup.clipboard.is_none() {
                    return Err("the clipboard holds no image".to_owned());
                }
                self.form.pick_type(kind, &self.setup);
            }
            "preset" => {
                let sizes = self.setup.sizes(self.form.kind);
                let size = sizes.iter().flatten().find(|size| Some(size.id().as_str()) == value.as_str()).cloned().ok_or_else(refused)?;
                self.form.pick_size(&size, &self.setup);
            }
            "heightUnit" => {
                let unit: UnitKind = serde_json::from_value(value.clone()).map_err(|_| refused())?;
                if !SIZE_UNITS.contains(&unit) {
                    return Err(refused());
                }
                self.form.set_height_unit(unit);
            }
            "pixelAspect" if self.form.kind.is_artboard() && value.as_str() != Some(SQUARE_PIXELS) => {
                return Err("artboards have square pixels".to_owned());
            }
            // The rows could not show these, and the document would get another value.
            "pixelAspect" if value.as_str().is_some_and(|aspect| !self.setup.lists_pixel_aspect(aspect)) => return Err(refused()),
            "pixelsPerInch" if value.as_f64().is_some_and(|ppi| ppi < MIN_RESOLUTION) => return Err(refused()),
            // The Color Profile row could not show it, and `file.new` would refuse it.
            "profile" if value.as_str().is_some_and(|profile| !self.setup.lists_profile(self.form.options.color_mode, profile)) => {
                return Err(refused());
            }
            // The color mode takes neither, and `fitted` would put another value in its place.
            "depth" if serde_json::from_value(value.clone()).is_ok_and(|depth| !self.form.options.color_mode.depths().contains(&depth)) => {
                return Err(refused());
            }
            "background"
                if !self.form.options.color_mode.allows_transparent()
                    && serde_json::from_value(value.clone()).is_ok_and(|fill: BackgroundContents| fill == BackgroundContents::Transparent) =>
            {
                return Err(refused());
            }
            _ => {
                let before = self.form.clone();
                let mut options = self.form.options.clone();
                set_serde_field(&mut options, field, value.clone())?;
                if !options.fits() {
                    return Err(refused());
                }
                self.form.options = options;
                self.form.relink(&self.setup);
                // The size fields keep a paper only while a side rounds from it, so the next frame would drop this one.
                if field == "paper" && self.form.size.paper_size() != self.form.options.paper {
                    self.form = before;
                    return Err(refused());
                }
                self.form.settle(&before);
            }
        }
        ctx.request_repaint();
        Ok(())
    }

    /// Sets every field or none. The type, the size and the values change one another, so a refusal puts the whole form
    /// back instead of setting the earlier fields again. A depth, background or paper is checked against the color
    /// mode, size and resolution, so it goes in after the other fields.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        let before = self.form.clone();
        let mut ordered: Vec<&(String, Value)> = fields.iter().collect();
        ordered.sort_by_key(|(field, _)| matches!(field.as_str(), "depth" | "background" | "paper"));
        for (field, value) in ordered {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                self.form = before;
                return Err(refusal);
            }
        }
        Ok(())
    }
}

/// The rows of the dialog. Returns the range alert of a number typed past its range in this pass.
fn rows(ui: &mut egui::Ui, cx: &mut FormCx<'_, '_>, form: &mut Form, setup: &Setup) -> Option<RangeAlert> {
    let env = Env::of(ui);
    let words = env.words::<NewDocumentWords>();
    let units = env.units();
    for answer in cx.take_answers() {
        if let HostAnswer::Color { key, color } = answer
            && key == BACKGROUND_KEY
        {
            form.options.background = BackgroundContents::Custom(color.to_rgb_array());
        }
    }

    let name = Label::from(tl!("Name"));
    Field::new(name.clone()).id_salt("name").show(ui, |ui, _| {
        let shown = TextField::new(name.clone(), Bind::given(form.options.name.clone())).limit(MAX_NAME).select_on_focus().sizing(Sizing::FillWidth).show(ui);
        if let Some(typed) = shown.value().cloned() {
            form.options.name = typed;
        }
    });
    type_rows(ui, form, setup, &words);
    let alert = size_rows(ui, form, &words, &units);
    color_rows(ui, cx, form, setup, &words);
    let advanced = Label::from(tl!("Advanced"));
    Section::fixed(advanced.clone()).strength(HeaderStrength::Caption).id_salt("advanced").show(ui, |ui, _| {
        FieldGroup::new(advanced.clone()).joined(true).show(ui, |ui, _| advanced_rows(ui, form, setup, &words));
    });
    alert
}

/// Document Type and Size (Artboard Size for the types that create artboards).
fn type_rows(ui: &mut egui::Ui, form: &mut Form, setup: &Setup, words: &NewDocumentWords) {
    let entries: Vec<Entry<DocumentType>> = TYPE_ROWS
        .into_iter()
        .map(|row| match row {
            None => Entry::separator(),
            Some(DocumentType::Clipboard) if setup.clipboard.is_none() => {
                Entry::new(DocumentType::Clipboard, DocumentType::Clipboard.label(words)).disabled_reason(tl!("The clipboard holds no image").to_owned())
            }
            Some(kind) => Entry::new(kind, kind.label(words)),
        })
        .collect();
    let label = Label::from(tl!("Document Type"));
    Field::new(label.clone()).id_salt("type").show(ui, |ui, _| {
        let shown = Select::new(label.clone(), Bind::given(form.kind), &entries).sizing(Sizing::FillWidth).show(ui);
        if let Some(kind) = shown.value().copied() {
            form.pick_type(kind, setup);
        }
    });

    let preset_words = Env::of(ui).words::<NewDocumentPresetWords>();
    let groups = setup.sizes(form.kind);
    let mut entries: Vec<Entry<Option<String>>> = Vec::new();
    for group in groups {
        if !entries.is_empty() {
            entries.push(Entry::separator());
        }
        entries.extend(group.iter().map(|size| Entry::new(Some(size.id()), size.label(&preset_words))));
    }
    let label = Label::from(if form.kind.is_artboard() { tl!("Artboard Size") } else { tl!("Size") });
    Field::new(label.clone()).id_salt("size").enabled(!groups.is_empty()).show(ui, |ui, _| {
        let shown = Select::new(label.clone(), Bind::given(form.preset.clone()), &entries).enabled(!groups.is_empty()).sizing(Sizing::FillWidth).show(ui);
        if let Some(id) = shown.value().cloned().flatten()
            && let Some(size) = groups.iter().flatten().find(|size| size.id() == id)
        {
            form.pick_size(size, setup);
        }
    });
}

/// Width, Height and Resolution, a unit each.
fn size_rows(ui: &mut egui::Ui, form: &mut Form, words: &NewDocumentWords, units: &Units) -> Option<RangeAlert> {
    let entries = |kinds: &[UnitKind]| -> Vec<Entry<UnitKind>> { kinds.iter().map(|kind| Entry::new(*kind, units.name(*kind))).collect() };
    let (lengths, resolutions) = (entries(&SIZE_UNITS), entries(&RESOLUTION_UNITS));
    let mut alert = None;
    let mut row = |ui: &mut egui::Ui, salt: &str, label: &Label, unit_label: &Label, model: &LinkedSize, side: Side| {
        let (value, range, unit, list) = match side {
            Side::Width => (model.width(), model.width_range(), model.unit(), &lengths),
            Side::Height => (model.height(), model.height_range(), model.unit(), &lengths),
            Side::Resolution => (model.resolution(), model.resolution_range(), model.resolution_unit(), &resolutions),
        };
        Field::new(label.clone())
            .id_salt(salt)
            .show(ui, |ui, _| {
                let shown = UnitSelect::new(label.clone(), Bind::given(Some(value)), Bind::given(unit), list)
                    .range(range.clone())
                    .unit_label(unit_label.clone())
                    .cell_number(true)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                if let Some(mut typed) = shown.out_of_range.clone() {
                    if unit == UnitKind::Pixels {
                        typed.whole = true;
                        typed.unit = None;
                        typed.unit_kind = None;
                        typed.decimals = 0..=0;
                    }
                    alert = Some(typed);
                }
                (shown.edit.value().copied().flatten(), shown.unit.value().copied())
            })
            .inner
            .unwrap_or_default()
    };

    let (number, unit) = row(ui, "width", &words.width, &words.width_unit, &form.size, Side::Width);
    if let Some(number) = number {
        form.set_width(number);
    }
    if let Some(unit) = unit {
        form.set_width_unit(unit);
    }
    let (number, unit) = row(ui, "height", &words.height, &words.height_unit, &form.height(), Side::Height);
    if let Some(number) = number {
        form.set_height(number);
    }
    if let Some(unit) = unit {
        form.set_height_unit(unit);
    }
    let (number, unit) = row(ui, "resolution", &words.resolution, &words.resolution_unit, &form.size, Side::Resolution);
    if let Some(number) = number {
        form.set_resolution(number, units.points_per_inch());
    }
    if let Some(unit) = unit {
        form.size.set_resolution_unit(unit);
    }
    form.take_size();
    alert
}

/// The number a size row edits.
#[derive(Clone, Copy)]
enum Side {
    Width,
    Height,
    Resolution,
}

/// The Background Contents list's choices; Other… stands for any colour of the user's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Background {
    White,
    Black,
    /// The app's background colour.
    AppColor,
    Transparent,
    Other,
}

/// Color Mode with its depth, and Background Contents with its swatch.
fn color_rows(ui: &mut egui::Ui, cx: &mut FormCx<'_, '_>, form: &mut Form, setup: &Setup, words: &NewDocumentWords) {
    let options = &mut form.options;
    let modes = ColorMode::ALL.map(|mode| {
        let label = match mode {
            ColorMode::Bitmap => &words.bitmap,
            ColorMode::Grayscale => &words.grayscale,
            ColorMode::Cmyk => &words.cmyk_color,
            ColorMode::Lab => &words.lab_color,
            _ => &words.rgb_color,
        };
        Entry::new(mode, label.clone())
    });
    let depths: Vec<Entry<BitDepth>> = options
        .color_mode
        .depths()
        .iter()
        .map(|depth| {
            let label = match depth {
                BitDepth::One => &words.depth_1,
                BitDepth::Sixteen => &words.depth_16,
                BitDepth::ThirtyTwo => &words.depth_32,
                _ => &words.depth_8,
            };
            Entry::new(*depth, label.clone())
        })
        .collect();
    Field::new(words.color_mode.clone()).id_salt("mode").show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let shown = Select::new(words.color_mode.clone(), Bind::given(options.color_mode), &modes).sizing(Sizing::Content).show(ui);
            if let Some(mode) = shown.value().copied() {
                options.color_mode = mode;
            }
            let shown = Select::new(words.depth.clone(), Bind::given(options.depth), &depths).sizing(Sizing::FillWidth).show(ui);
            if let Some(depth) = shown.value().copied() {
                options.depth = depth;
            }
        });
    });

    let mut backgrounds = vec![
        Entry::new(Background::White, words.white.clone()),
        Entry::new(Background::Black, words.black.clone()),
        Entry::new(Background::AppColor, words.background_color.clone()),
        Entry::new(Background::Transparent, words.transparent.clone()),
        Entry::new(Background::Other, Label::from(tl!("Other..."))),
    ];
    if !options.color_mode.allows_transparent() {
        backgrounds.retain(|entry| entry.value() != Some(&Background::Transparent));
    }
    let (current, rgb) = match options.background {
        BackgroundContents::Black => (Background::Black, Some([0.0; 3])),
        BackgroundContents::BackgroundColor => (Background::AppColor, Some(setup.background)),
        BackgroundContents::Transparent => (Background::Transparent, None),
        BackgroundContents::Custom(color) => (Background::Other, Some(color)),
        _ => (Background::White, Some([1.0; 3])),
    };
    let mut ask = false;
    Field::new(words.background.clone()).id_salt("background").show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let shown = Select::new(words.background.clone(), Bind::given(current), &backgrounds).sizing(Sizing::Content).show(ui);
            match shown.value().copied() {
                Some(Background::White) => options.background = BackgroundContents::White,
                Some(Background::Black) => options.background = BackgroundContents::Black,
                Some(Background::AppColor) => options.background = BackgroundContents::BackgroundColor,
                Some(Background::Transparent) => options.background = BackgroundContents::Transparent,
                Some(Background::Other) => ask = true,
                None => {}
            }
            // A transparent background shows as a clear well over the checkerboard.
            let color = rgb.map_or(Srgba::new(0.0, 0.0, 0.0, 0.0), Srgba::from_rgb_array);
            ask |= Swatch::new(words.custom_swatch.clone(), color).id_salt("swatch").show(ui).clicked;
        });
    });
    if ask {
        let color = Srgba::from_rgb_array(rgb.unwrap_or([1.0; 3]));
        cx.requests().request_color(ColorRequest::new(BACKGROUND_KEY, color).title(words.custom_swatch.clone()));
    }
}

/// Color Profile, and Pixel Aspect Ratio for the types without artboards.
fn advanced_rows(ui: &mut egui::Ui, form: &mut Form, setup: &Setup, words: &NewDocumentWords) {
    let artboard = form.kind.is_artboard();
    let options = &mut form.options;
    let listed = setup.profiles.iter().find(|profiles| profiles.mode == options.color_mode);
    let working = listed.map_or_else(|| words.working.clone(), |p| Label::from(words.working_profile.fill(&[("name", p.working.as_str())])));
    let others = listed.map_or(&[][..], |profiles| &profiles.others);
    let mut profiles = vec![Entry::new(None, working), Entry::new(Some(new_doc_ui::UNMANAGED.to_owned()), words.dont_color_manage.clone())];
    profiles.extend(others.iter().map(|name| Entry::new(Some(name.clone()), name.clone())));
    Field::new(words.profile.clone()).id_salt("profile").show(ui, |ui, _| {
        let current = options.profile.clone().filter(|profile| setup.lists_profile(options.color_mode, profile));
        let shown = Select::new(words.profile.clone(), Bind::given(current), &profiles).sizing(Sizing::FillWidth).show(ui);
        if let Some(profile) = shown.value().cloned() {
            options.profile = profile;
        }
    });
    if artboard {
        return;
    }
    let mut aspects: Vec<Entry<String>> = PIXEL_ASPECTS.iter().map(|(id, _)| Entry::new((*id).to_owned(), aspect_label(words, id).clone())).collect();
    aspects.extend(setup.pixel_aspects.iter().map(|(id, name)| Entry::new(id.clone(), name.clone())));
    Field::new(words.pixel_aspect.clone()).id_salt("pixel-aspect").show(ui, |ui, _| {
        let known = aspects.iter().any(|entry| entry.value() == Some(&options.pixel_aspect));
        let current = if known { options.pixel_aspect.clone() } else { SQUARE_PIXELS.to_owned() };
        let shown = Select::new(words.pixel_aspect.clone(), Bind::given(current), &aspects).sizing(Sizing::FillWidth).show(ui);
        if let Some(id) = shown.value().cloned() {
            options.pixel_aspect = id;
        }
    });
}

/// The name of a built-in pixel aspect ratio.
fn aspect_label<'w>(words: &'w NewDocumentWords, id: &str) -> &'w Label {
    match id {
        "d1DvNtsc" => &words.d1_dv_ntsc,
        "d1DvPal" => &words.d1_dv_pal,
        "d1DvNtscWidescreen" => &words.d1_dv_ntsc_widescreen,
        "hdv1080" => &words.hdv_1080,
        "d1DvPalWidescreen" => &words.d1_dv_pal_widescreen,
        "anamorphic2To1" => &words.anamorphic_2_to_1,
        "dvcproHd1080" => &words.dvcpro_hd_1080,
        _ => &words.square_pixels,
    }
}
