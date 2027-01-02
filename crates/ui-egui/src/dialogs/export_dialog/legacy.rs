//! Compact Export As, built from PhotoCraft's form and preview components.
//!
//! Functional requirements: <https://github.com/storytold/photocraft/issues/13800>.
//! The opt-in controls implement those requirements with existing PhotoCraft operations. Their grouping and
//! presentation are original; no external interface, artwork, encoding measurements or assets are used.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft::behavior::PixelSize;
use craft::ui::buttons::{Button, Link};
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Gap, Props as _, SaveKey, Show as _, ShowContainer as _, Sizing, WrapWidth, clicked};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldOk, StackDialog, dialog_id, serde_fields, set_serde_field};
use craft::ui::display::Text;
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::form_dialogs::{
    EXPORT_MAX_SCALE, ExportFormatDefaults, ExportMetadata, ExportOptions, ExportPreview, ExportProfile, ExportSize as DialogSize, ExportWords, FormDialog,
    PreviewPane, PreviewRequest, PreviewState, PreviewView, PreviewZoom, Resample, SizeEstimate, SizingWords,
};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Env;
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use craft::ui::runtime::requests::{PathFilter, PathRequest};
use craft::ui::text::NumberField;
use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    ExportOpen, FORMATS, MAX_PX, RESAMPLE_CHOICES, answer_preview, area_json, dialog_formats, export_to, jpg_step_of_preference, layer_file_stem,
    settings_from, start_preview, working_profile_hash,
};
use crate::PhotocraftApp;

const KEY: &str = "file.exportAs";
const SAVED: SaveKey = SaveKey::new("photocraft.file.export.legacy");
const GUIDE: &str = "https://getartcraft.com/docs/photocraft/guides/export-an-image";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Values {
    pub options: ExportOptions,
    /// None follows Image Size; Reset removes the independent canvas size.
    pub canvas: Option<[u32; 2]>,
    pub smaller_file: bool,
    /// The document's mode or depth has no Indexed Color conversion (16-bit Grayscale, for one).
    #[serde(skip)]
    pub no_palette_mode: bool,
}

// Keep the existing saved options shape; only an absolute canvas needs its source dimensions.
#[derive(Clone, Serialize, Deserialize)]
struct RememberedValues {
    #[serde(flatten)]
    values: Values,
    #[serde(default)]
    canvas_source: Option<PixelSize>,
}

impl Values {
    fn palette_available(&self) -> bool {
        self.mode_allows_palette() && self.options.format == "png" && !self.options.embed_profile && self.options.metadata == ExportMetadata::None
    }

    /// Convert to sRGB makes the exported copy RGB, which always converts.
    fn mode_allows_palette(&self) -> bool {
        !self.no_palette_mode || self.options.profile == ExportProfile::Srgb
    }

    /// Whether the exported file is larger than its format allows (ICO).
    fn over_format_limit(&self, source: PixelSize) -> bool {
        let size = self.canvas_size(source);
        dialog_formats().iter().find(|f| f.id == self.options.format).and_then(|f| f.max_side).is_some_and(|max| size.width > max || size.height > max)
    }

    fn indexed_png(&self) -> bool {
        self.smaller_file && self.palette_available()
    }

    pub(super) fn augment(&self, fields: &mut Map<String, Value>) {
        if let Some([width, height]) = self.canvas {
            fields.insert("canvasWidth".into(), json!(width));
            fields.insert("canvasHeight".into(), json!(height));
        }
        if self.indexed_png() {
            fields.insert("smallerFile".into(), json!(true));
        }
    }

    fn canvas_size(&self, source: PixelSize) -> PixelSize {
        self.canvas.map_or_else(|| self.options.output_size(source), |[w, h]| PixelSize::new(w, h))
    }
}

pub(super) struct Answer {
    values: Values,
    path: PathBuf,
    picked_for: Option<photocraft_doc::DocId>,
}

pub(super) struct HostedLegacyExportAs {
    id: DialogId,
    file_name: String,
    source: PixelSize,
    values: Values,
    opening: Values,
    defaults: ExportFormatDefaults,
    open: bool,
    view: PreviewView,
    preview: Option<ExportPreview>,
    revision: u64,
    wanted: bool,
    pick: Option<PathRequest>,
    path: Option<PathBuf>,
    path_answered: bool,
    picked_for: Option<photocraft_doc::DocId>,
    saving: bool,
    instance: Arc<()>,
    pick_identity: Option<Arc<()>>,
    /// A pick a format change dropped while its picker was still open: its answer says why.
    outdated_pick: Option<Arc<()>>,
}

impl HostedLegacyExportAs {
    fn new(ctx: &egui::Context, file_name: String, source: PixelSize, options: ExportOptions, defaults: ExportFormatDefaults) -> Self {
        let RememberedValues { mut values, canvas_source } = saved_value::<Option<RememberedValues>>(ctx, &SAVED)
            .unwrap_or(RememberedValues { values: Values { options, ..Values::default() }, canvas_source: None });
        values.options = values.options.fitted(&dialog_formats(), &RESAMPLE_CHOICES, source);
        values.options.scale_all.clear();
        // An old crop with no known matching source can silently cut off the new image.
        if canvas_source != Some(source) || values.canvas.is_some_and(|s| s.into_iter().any(|v| v == 0 || f64::from(v) > MAX_PX)) {
            values.canvas = None;
        }
        Self {
            id: dialog_id(KEY),
            file_name,
            source,
            opening: values.clone(),
            values,
            defaults,
            open: true,
            view: PreviewView::fitting(),
            preview: None,
            revision: 0,
            wanted: true,
            pick: None,
            path: None,
            path_answered: false,
            picked_for: None,
            saving: false,
            instance: Arc::new(()),
            pick_identity: None,
            outdated_pick: None,
        }
    }

    pub(super) fn augment(&self, fields: &mut Map<String, Value>) {
        self.values.augment(fields);
    }

    fn wanted_preview(&mut self) -> Option<PreviewRequest<ExportOptions>> {
        std::mem::take(&mut self.wanted).then(|| PreviewRequest::new(self.revision, self.values.options.clone()))
    }

    pub(super) fn set_preview(&mut self, preview: ExportPreview) {
        if preview.revision == self.revision {
            self.preview = Some(preview);
        }
    }

    fn request_save(&mut self) {
        if self.saving {
            return;
        }
        let formats = dialog_formats();
        let format = formats.iter().find(|f| f.id == self.values.options.format);
        let extension = format.map_or("png", |f| f.extension);
        let filters = format.map(|f| PathFilter::new(f.name, &[f.extension]));
        // Keep the common app filename sanitization, including portable device names. Bound
        // the suggestion as the normal SDK dialog does; the user can choose another name.
        let bounded: String = self.file_name.chars().take(80).collect();
        let stem = if bounded.chars().all(|c| c.is_whitespace() || c == '.') { tl!("Untitled").to_string() } else { layer_file_stem(&bounded) };
        self.pick = Some(PathRequest::save("path", format!("{stem}.{extension}"), filters));
        self.pick_identity = Some(Arc::new(()));
        self.saving = true;
    }

    fn answer_path(&mut self, instance: &Arc<()>, request: &Arc<()>, format: &str, path: PathBuf) -> Result<bool, String> {
        let format_changed = || tl!("The export format changed. Choose Export again to select a destination.").to_string();
        if self.outdated_pick.take_if(|outdated| Arc::ptr_eq(outdated, request)).is_some() {
            return Err(format_changed());
        }
        if !Arc::ptr_eq(&self.instance, instance) || !self.pick_identity.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, request)) {
            return Ok(false);
        }
        if self.values.options.format != format {
            self.cancel_requests();
            return Err(format_changed());
        }
        if let Err(error) = validate_path(format, &path) {
            self.cancel_requests();
            return Err(error);
        }
        self.path = Some(path);
        self.path_answered = true;
        self.saving = false;
        self.pick_identity = None;
        Ok(true)
    }

    /// Both automation confirmation and a completed picker must use the current encoder.
    /// A retained destination must never silently select a different encoder by its extension.
    fn take_answer(&mut self) -> Option<Answer> {
        let path = self.path.take()?;
        let picked_for = self.picked_for.take();
        self.cancel_requests();
        validate_path(&self.values.options.format, &path).ok()?;
        // Save the chosen setting; augment() applies the encoder's eligibility rule.
        Some(Answer { values: self.values.clone(), path, picked_for })
    }

    /// Drops the destination chosen for the format before. A picker still open for it is
    /// remembered, so that its answer tells the user why nothing was exported.
    fn drop_requests_of_old_format(&mut self) {
        if let Some(pick) = self.pick_identity.take() {
            self.outdated_pick = Some(pick);
        }
        self.cancel_requests();
    }

    fn cancel_requests(&mut self) {
        self.saving = false;
        self.pick_identity = None;
        self.pick = None;
        self.path = None;
        self.path_answered = false;
        self.picked_for = None;
    }
}

impl StackDialog for HostedLegacyExportAs {
    type Result = Answer;
    fn id(&self) -> DialogId {
        self.id
    }
    fn key(&self) -> Option<&str> {
        Some(KEY)
    }
    fn held_state(&self) -> Option<HeldOk> {
        self.saving.then_some(HeldOk::Waiting)
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<Answer> {
        if let Some(answer) = self.take_answer() {
            return Some(answer);
        }
        self.request_save();
        None
    }

    fn json_fields(&self) -> Option<Value> {
        let Value::Object(mut fields) = serde_fields(&self.values.options)? else { return None };
        let canvas = self.values.canvas_size(self.source);
        fields.insert("canvasWidth".into(), json!(canvas.width));
        fields.insert("canvasHeight".into(), json!(canvas.height));
        fields.insert("smallerFile".into(), json!(self.values.indexed_png()));
        fields.insert("path".into(), self.path.as_ref().map_or(Value::Null, |p| json!(p.to_string_lossy())));
        Some(Value::Object(fields))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let rejected = || FieldRefusal::Rejects(&value).message(field);
        let format = dialog_formats().into_iter().find(|f| f.id == self.values.options.format);
        let inactive = match field {
            "bits" | "scale_all" => true, // The compact dialog offers one file and automatic bit depth.
            "lossless" => format.as_ref().is_none_or(|f| !f.lossless),
            "quality" => format.as_ref().is_none_or(|f| !f.quality || (f.lossless && self.values.options.lossless)),
            "transparency" => format.as_ref().is_none_or(|f| !f.transparency),
            _ => false,
        };
        if inactive {
            return Err(FieldRefusal::Inactive.message(field));
        }
        match field {
            "path" => {
                let path = PathBuf::from(value.as_str().filter(|p| !p.is_empty()).ok_or_else(rejected)?);
                validate_path(&self.values.options.format, &path)?;
                self.path = Some(path);
                self.picked_for = None;
                return Ok(());
            }
            "canvasWidth" | "canvasHeight" => {
                let v = value.as_f64().filter(|v| v.is_finite() && v.fract() == 0.0 && (1.0..=MAX_PX).contains(v)).ok_or_else(rejected)? as u32;
                let mut size = self.values.canvas_size(self.source);
                if field == "canvasWidth" {
                    size.width = v;
                } else {
                    size.height = v;
                }
                self.values.canvas = Some([size.width, size.height]);
            }
            "smallerFile" => {
                if !self.values.palette_available() {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                self.values.smaller_file = value.as_bool().ok_or_else(rejected)?;
            }
            "format" => {
                let format = value.as_str().filter(|s| FORMATS.iter().any(|(key, _)| key == s)).ok_or_else(rejected)?;
                if self.values.options.format != format {
                    self.values.options.format = format.to_owned();
                    self.drop_requests_of_old_format();
                    if format == "jpg" {
                        self.values.options.quality = self.defaults.jpeg_quality;
                    }
                    if format == "webp" {
                        self.values.options.quality = self.defaults.webp_quality;
                        self.values.options.lossless = self.defaults.webp_lossless;
                    }
                }
            }
            _ => {
                set_serde_field(&mut self.values.options, field, value)?;
                self.values.options = self.values.options.clone().fitted(&dialog_formats(), &RESAMPLE_CHOICES, self.source);
            }
        }
        self.revision = self.revision.saturating_add(1);
        self.wanted = true;
        Ok(())
    }

    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<Answer>> {
        let measuring = craft::ui::runtime::measure::active(ui.ctx());
        if !measuring && self.path_answered {
            if let Some(answer) = self.take_answer() {
                return Some(DialogResult::Ok(answer));
            }
            self.request_save();
        }
        let before = self.values.clone();
        let source = self.source;
        let defaults = self.defaults;
        let preview = self.preview.clone();
        let view = &mut self.view;
        let shown = FormDialog::new(tl!("Export As").to_string(), Bind::bound(&mut self.values))
            .opened(Bind::bound(&mut self.open))
            .opening(self.opening.clone())
            .ok_label(tl!("Export").to_string())
            .ok_enabled(!self.saving)
            .accept_stays_open(true)
            .enter_confirms(false)
            .show(ui, |ui, _, values| {
                // A compact PhotoCraft form: two control rows above one preview, not an external window replica.
                Stack::new().show(ui, |ui, _| {
                    Row::new().gap(Gap::Section).wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
                        output_controls(ui, values, defaults);
                        image_controls(ui, values, source);
                        canvas_controls(ui, values, source);
                    });
                    Row::new().gap(Gap::Section).wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
                        metadata_controls(ui, values);
                        color_controls(ui, values);
                    });
                    preview_controls(ui, preview.as_ref(), view);
                    Link::new(tl!("Learn more about export options.").to_string()).url(GUIDE).show(ui);
                });
                true
            });
        if !measuring && before != self.values {
            if before.options.format != self.values.options.format {
                self.drop_requests_of_old_format();
            }
            self.revision = self.revision.saturating_add(1);
            self.wanted = true;
        }
        if !measuring && shown.picked == Some(0) {
            self.request_save();
        }
        shown.closed.map(|_| DialogResult::Cancel)
    }
}

fn validate_path(format: &str, path: &Path) -> Result<(), String> {
    let actual = path.extension().and_then(|ext| ext.to_str()).and_then(photocraft_formats::from_extension);
    let expected = photocraft_formats::from_extension(format);
    if expected.is_some() && actual == expected { Ok(()) } else { Err(tl!("The file extension must match the selected export format.").to_string()) }
}

fn number(ui: &mut egui::Ui, label: String, value: f64, range: std::ops::RangeInclusive<f64>) -> Option<f64> {
    let mut edited = Some(value);
    Field::new(label.clone()).show(ui, |ui, _| {
        NumberField::new(label.clone(), Bind::bound(&mut edited)).range(range.clone()).step(1.0).show(ui);
    });
    edited.filter(|v| v.is_finite()).map(f64::round).filter(|v| *v != value)
}

/// The greatest Scale whose output keeps both sides within the pixel limit.
pub(super) fn max_scale(source: PixelSize) -> f64 {
    let long = f64::from(source.width.max(source.height).max(1));
    ((MAX_PX / long * 100_000.0).floor() / 1000.0).clamp(1.0, EXPORT_MAX_SCALE)
}

/// The range of an edited side, as the normal Export As dialog has it: 1 to 7500 percent of its
/// source side `own` within the pixel limit and, constrained, no more than keeps the side linked to
/// it (`other`) within its own.
pub(super) fn side_range(own: u32, other: u32, lock: bool) -> std::ops::RangeInclusive<f64> {
    let max_side = |side: u32| (f64::from(side.max(1)) * EXPORT_MAX_SCALE / 100.0).floor().clamp(1.0, MAX_PX);
    let min = (f64::from(own.max(1)) / 100.0).round().max(1.0);
    let mut max = max_side(own);
    if lock {
        let linked = max_side(other) as u64 * u64::from(own.max(1)) / u64::from(other.max(1));
        max = max.min(linked as f64);
    }
    min..=max.max(min)
}

fn format_limit_note(ui: &mut egui::Ui) {
    let words = Env::of(ui).words::<ExportWords>();
    Text::new(words.ico_limit.clone()).show(ui);
}

fn scale_number(ui: &mut egui::Ui, value: f64, max: f64) -> Option<f64> {
    let label = tl!("Scale").to_string();
    let mut edited = Some(value);
    Field::new(label.clone()).show(ui, |ui, _| {
        NumberField::new(label.clone(), Bind::bound(&mut edited)).unit_kind(craft::ui::runtime::env::UnitKind::Percent).range(1.0..=max).step(1.0).show(ui);
    });
    edited.filter(|v| v.is_finite() && *v != value)
}

fn output_controls(ui: &mut egui::Ui, values: &mut Values, defaults: ExportFormatDefaults) {
    FieldGroup::new(tl!("File").to_string()).sizing(Sizing::Content).show(ui, |ui, _| {
        let entries: Vec<_> = FORMATS.iter().map(|(id, name)| Entry::new((*id).to_string(), *name)).collect();
        let before = values.options.format.clone();
        Field::new(tl!("Format").to_string()).show(ui, |ui, _| {
            Select::new(tl!("Format").to_string(), Bind::bound(&mut values.options.format), &entries).show(ui);
        });
        if before != values.options.format {
            if values.options.format == "jpg" {
                values.options.quality = defaults.jpeg_quality;
            }
            if values.options.format == "webp" {
                values.options.quality = defaults.webp_quality;
                values.options.lossless = defaults.webp_lossless;
            }
        }
        let formats = dialog_formats();
        if let Some(format) = formats.iter().find(|f| f.id == values.options.format) {
            if format.lossless {
                Checkbox::new(Bind::bound(&mut values.options.lossless)).label(tl!("Lossless").to_string()).show(ui);
            }
            if format.quality && (!format.lossless || !values.options.lossless) {
                let range = format.quality_steps();
                if let Some(v) = number(ui, tl!("Quality").to_string(), f64::from(values.options.quality), f64::from(*range.start())..=f64::from(*range.end()))
                {
                    values.options.quality = v as u8;
                }
            }
            if format.transparency {
                Checkbox::new(Bind::bound(&mut values.options.transparency)).label(tl!("Transparency").to_string()).show(ui);
            }
        }
        if values.options.format == "png" {
            let available = values.palette_available();
            let mut smaller = values.indexed_png();
            Checkbox::new(Bind::bound(&mut smaller))
                .label(tl!("Smaller File").to_string())
                .tooltip(tl!("Use an indexed PNG with up to 256 colors.").to_string())
                .enabled(available)
                .show(ui);
            if available {
                values.smaller_file = smaller;
            } else if !values.mode_allows_palette() {
                Text::new(tl!("Smaller File is not available for this color mode and bit depth. Turn on Convert to sRGB to use it.").to_string()).show(ui);
            } else {
                Text::new(tl!("Smaller File requires Metadata: None and Embed Color Profile off.").to_string()).show(ui);
            }
        }
    });
}

/// The height that keeps the source's proportions at `width`.
fn linked_height(source: PixelSize, width: f64) -> u32 {
    (f64::from(source.height) * width / f64::from(source.width.max(1))).round().clamp(1.0, MAX_PX) as u32
}

fn image_controls(ui: &mut egui::Ui, values: &mut Values, source: PixelSize) {
    FieldGroup::new(tl!("Image Size").to_string()).sizing(Sizing::Content).show(ui, |ui, _| {
        let lock = values.options.lock_aspect;
        let size = values.options.output_size(source);
        if let Some(w) = number(ui, tl!("Width").to_string(), f64::from(size.width), side_range(source.width, source.height, lock)) {
            let h = if lock { linked_height(source, w) } else { size.height };
            values.options.size = DialogSize::pixels(w as u32, h);
        }
        let size = values.options.output_size(source);
        if let Some(h) = number(ui, tl!("Height").to_string(), f64::from(size.height), side_range(source.height, source.width, lock)) {
            let w = if lock { (f64::from(source.width) * h / f64::from(source.height.max(1))).round().clamp(1.0, MAX_PX) as u32 } else { size.width };
            values.options.size = DialogSize::pixels(w, h as u32);
        }
        Checkbox::new(Bind::bound(&mut values.options.lock_aspect)).label(tl!("Constrain proportions").to_string()).show(ui);
        if values.options.lock_aspect
            && !lock
            && let DialogSize::Pixels { width, .. } = values.options.size
        {
            // Constrained again: the height follows the width, within the range Width now has.
            let range = side_range(source.width, source.height, true);
            let width = f64::from(width).clamp(*range.start(), *range.end());
            values.options.size = DialogSize::pixels(width as u32, linked_height(source, width));
        }
        // Keep the requested percentage; rounding the output dimensions must not rewrite it.
        let percent = match values.options.size {
            DialogSize::Scale(percent) => percent,
            _ => f64::from(values.options.output_size(source).width) / f64::from(source.width.max(1)) * 100.0,
        };
        if let Some(scale) = scale_number(ui, percent, max_scale(source)) {
            values.options.size = DialogSize::Scale(scale);
        }
        let words = Env::of(ui).words::<SizingWords>();
        let entries: Vec<_> = std::iter::once(Resample::Automatic)
            .chain(RESAMPLE_CHOICES.into_iter().filter(|method| *method != Resample::Automatic))
            .map(|method| {
                Entry::new(
                    method,
                    if method == Resample::Automatic { craft::ui::runtime::env::Label::from(tl!("Bicubic Auto").to_string()) } else { method.label(&words) },
                )
            })
            .collect();
        Field::new(tl!("Resample").to_string()).show(ui, |ui, _| {
            Select::new(tl!("Resample").to_string(), Bind::bound(&mut values.options.resample), &entries).show(ui);
        });
        if values.canvas.is_none() && values.over_format_limit(source) {
            format_limit_note(ui);
        }
    });
}

fn canvas_controls(ui: &mut egui::Ui, values: &mut Values, source: PixelSize) {
    FieldGroup::new(tl!("Canvas Size").to_string()).sizing(Sizing::Content).show(ui, |ui, _| {
        let size = values.canvas_size(source);
        if let Some(w) = number(ui, tl!("Canvas Width").to_string(), f64::from(size.width), 1.0..=MAX_PX) {
            values.canvas = Some([w as u32, size.height]);
        }
        let size = values.canvas_size(source);
        if let Some(h) = number(ui, tl!("Canvas Height").to_string(), f64::from(size.height), 1.0..=MAX_PX) {
            values.canvas = Some([size.width, h as u32]);
        }
        if clicked(&Button::new(tl!("Reset").to_string()).show(ui)) {
            values.canvas = None;
        }
        if values.canvas.is_some() && values.over_format_limit(source) {
            format_limit_note(ui);
        }
    });
}

fn metadata_controls(ui: &mut egui::Ui, values: &mut Values) {
    FieldGroup::new(tl!("Metadata").to_string()).sizing(Sizing::Content).show(ui, |ui, _| {
        RadioGroup::new(tl!("Metadata").to_string(), Bind::bound(&mut values.options.metadata)).show(ui, |ui, _| {
            Radio::new(ExportMetadata::None).label(tl!("None").to_string()).show(ui);
            Radio::new(ExportMetadata::Copyright).label(tl!("Copyright and Contact Info").to_string()).show(ui);
        });
    });
}

fn color_controls(ui: &mut egui::Ui, values: &mut Values) {
    FieldGroup::new(tl!("Color Space").to_string()).sizing(Sizing::Content).show(ui, |ui, _| {
        let mut srgb = values.options.profile == ExportProfile::Srgb;
        Checkbox::new(Bind::bound(&mut srgb)).label(tl!("Convert to sRGB").to_string()).show(ui);
        values.options.profile = if srgb { ExportProfile::Srgb } else { ExportProfile::Document };
        Checkbox::new(Bind::bound(&mut values.options.embed_profile)).label(tl!("Embed Color Profile").to_string()).show(ui);
    });
}

fn preview_controls(ui: &mut egui::Ui, preview: Option<&ExportPreview>, view: &mut PreviewView) {
    let state = preview.map_or(PreviewState::Pending(None), |p| p.state.clone());
    let shown = PreviewPane::state(tl!("Export preview").to_string(), state, view).show(ui);
    *view = shown.view.unwrap_or(shown.shown);
    Row::new().show(ui, |ui, _| {
        if clicked(&Button::new(tl!("Fit to screen").to_string()).show(ui)) {
            *view = PreviewView::fitting();
        }
        if let Some(next) = PreviewZoom::new(view).show(ui).view {
            *view = next;
        }
        // The normal Export As dialog's words and the locale's file-size units.
        let env = Env::of(ui);
        let caption = match preview.and_then(|p| p.estimate) {
            Some(SizeEstimate::Exact(bytes)) => env.units().file_size(bytes),
            Some(SizeEstimate::Proxy(bytes)) => env.words::<ExportWords>().estimate.fill(&[("size", env.units().file_size(bytes).as_str())]),
            // Answered without a size: the preview failed, or the size cannot be told.
            None if preview.is_some() => env.words::<ExportWords>().no_estimate.as_str().to_owned(),
            _ => tl!("Calculating file size…").to_string(),
        };
        Text::new(caption).show(ui);
    });
}

pub(super) fn open(app: &mut PhotocraftApp, stem: String, source: PixelSize, area: Option<Rect>) -> Result<DialogId, String> {
    let prefs = app.session.prefs().export.clone();
    let mut defaults = ExportFormatDefaults::default();
    defaults.jpeg_quality = jpg_step_of_preference(u8::try_from(prefs.jpeg_quality.clamp(1, 100)).unwrap_or(85));
    defaults.webp_quality = u8::try_from(prefs.webp_quality.clamp(1, 100)).unwrap_or(85);
    defaults.webp_lossless = prefs.webp_lossless;
    let mut options = ExportOptions::default();
    options.quality = defaults.jpeg_quality;
    options.lossless = defaults.webp_lossless;
    let mut dialog = HostedLegacyExportAs::new(app.ctx(), stem, source, options, defaults);
    // RGB above 8 bit, Grayscale 32 bit, CMYK and Lab are greyed for Indexed Color (#30414), but the export copy is
    // converted to 8-bit RGB first.
    let converts_first = app.session.active().is_some_and(|s| {
        (s.doc.mode == photocraft_doc::ColorMode::Rgb && s.doc.depth != photocraft_doc::SampleType::U8)
            || (s.doc.mode == photocraft_doc::ColorMode::Grayscale && s.doc.depth == photocraft_doc::SampleType::F32)
            || matches!(s.doc.mode, photocraft_doc::ColorMode::Cmyk | photocraft_doc::ColorMode::Lab)
    });
    dialog.values.no_palette_mode = !converts_first && !app.session.is_enabled("image.mode.indexedColor");
    dialog.opening.no_palette_mode = dialog.values.no_palette_mode;
    let id = app.framework.dialogs.open(dialog);
    app.export_open = Some(ExportOpen {
        legacy: true,
        #[cfg(test)]
        dialog: id,
        layers: Vec::new(),
        area,
        source,
        texture: None,
        picking: false,
        work: None,
        last: None,
    });
    Ok(id)
}

pub(super) fn drive(app: &mut PhotocraftApp, ctx: &egui::Context, open: &mut ExportOpen) -> bool {
    match app.framework.dialogs.take::<HostedLegacyExportAs>() {
        Some(DialogResult::Ok(answer)) => {
            let mut fields = settings_from(&answer.values.options, open.source);
            answer.values.augment(&mut fields);
            if let Some(area) = open.area {
                fields.insert("__area".into(), area_json(area));
            }
            match export_to(app, &fields, &answer.path.to_string_lossy()) {
                Ok(_) => {
                    if let Some(doc) = answer.picked_for {
                        let still_open = app.session.documents().iter().any(|state| state.doc.id == doc).then_some(doc);
                        app.remember_picked_export_path(still_open, &answer.path);
                    }
                    set_saved_value(ctx, &SAVED, Some(RememberedValues { values: answer.values, canvas_source: Some(open.source) }));
                }
                Err(error) => {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
            }
            return false;
        }
        // Keep an outstanding picker continuation until its service answers. The exact opening
        // and request guards drain a late answer as Cancelled without touching a newer dialog.
        Some(_) => return false,
        None => {}
    }
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedLegacyExportAs>() else { return false };
    let wanted = dialog.wanted_preview();
    let pick = dialog.pick.take();
    let instance = dialog.instance.clone();
    let pick_identity = dialog.pick_identity.clone();
    let format = dialog.values.options.format.clone();
    if let Some(request) = pick {
        let Some(pick_identity) = pick_identity else { return true };
        let suggested = request.file_name.unwrap_or_default();
        let origin = app.session.active().map(|state| state.doc.id);
        let answer = move |app: &mut PhotocraftApp, path: String| -> Result<Value, String> {
            let Some(dialog) = app.framework.dialogs.get_mut::<HostedLegacyExportAs>() else { return Err(crate::file_dialog::CANCELLED.into()) };
            let answered = dialog.answer_path(&instance, &pick_identity, &format, PathBuf::from(path));
            if matches!(answered, Ok(true)) {
                dialog.picked_for = origin;
            }
            // A stale answer must not change a newer opening's picker state.
            if !matches!(answered, Ok(false))
                && let Some(open) = app.export_open.as_mut()
            {
                open.picking = false;
            }
            match answered {
                Ok(true) => Ok(json!({})),
                Ok(false) => Err(crate::file_dialog::CANCELLED.into()),
                Err(error) => Err(error),
            }
        };
        match app.pick_deferred_legacy_export(&suggested, answer) {
            Ok(_) => open.picking = true,
            Err(error) => {
                if let Some(dialog) = app.framework.dialogs.get_mut::<HostedLegacyExportAs>() {
                    dialog.cancel_requests();
                }
                if error != crate::file_dialog::CANCELLED {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
            }
        }
    } else if open.picking && !app.file_dialog_open() {
        open.picking = false;
        if let Some(dialog) = app.framework.dialogs.get_mut::<HostedLegacyExportAs>() {
            dialog.cancel_requests();
        }
    }
    let wanted = wanted.or_else(|| {
        let (revision, options, hash, scratch, _) = open.last.as_ref()?;
        (working_profile_hash(app) != *hash || crate::scratch_reads::generation() != *scratch).then(|| PreviewRequest::new(*revision, options.clone()))
    });
    if let Some(request) = wanted {
        // The compact dialog lists no artboards, so no board is ticked.
        open.last = Some((request.revision, request.options.clone(), working_profile_hash(app), crate::scratch_reads::generation(), Vec::new()));
        open.work = start_preview(app, open, request);
    }
    answer_preview(app, ctx, open);
    true
}

#[cfg(test)]
mod picker_tests {
    use super::*;

    fn dialog() -> HostedLegacyExportAs {
        HostedLegacyExportAs::new(
            &egui::Context::default(),
            "fixture".into(),
            PixelSize::new(32, 20),
            ExportOptions::default(),
            ExportFormatDefaults::default(),
        )
    }

    #[test]
    fn final_confirmation_rechecks_the_current_format_without_losing_valid_direct_paths() {
        let ctx = egui::Context::default();
        let mut a = dialog();
        a.path = Some("stale.png".into());
        a.values.options.format = "jpg".into();
        assert!(a.confirm(&ctx).is_none(), "a stale extension cannot become an export answer");
        assert!(a.path.is_none() && a.saving && a.pick.is_some(), "confirmation asks for a fresh destination");
        a.cancel_requests();
        a.path = Some("valid.JPEG".into());
        let answer = a.confirm(&ctx).expect("a matching direct destination remains confirmable");
        assert_eq!(answer.values.options.format, "jpg");
        assert_eq!(answer.path, Path::new("valid.JPEG"));
        assert!(!a.path_answered && !a.saving && a.pick.is_none());
    }

    #[test]
    fn picked_extensions_follow_the_canonical_encoder_aliases() {
        for (format, paths) in [("jpg", &["image.jpg", "image.JPEG"][..]), ("tif", &["image.TIFF", "image.tif"][..]), ("png", &["image.PNG"][..])] {
            for path in paths {
                assert!(validate_path(format, Path::new(path)).is_ok(), "{format}: {path}");
            }
        }
        for path in ["image.jpg", "image", "image.png.jpg"] {
            assert!(validate_path("png", Path::new(path)).is_err(), "{path}");
        }
    }

    #[test]
    fn a_late_answer_cannot_complete_a_different_opening_or_a_new_request() {
        let mut a = dialog();
        a.request_save();
        let old_instance = a.instance.clone();
        let old_pick = a.pick_identity.clone().unwrap();
        let format = a.values.options.format.clone();
        let mut b = dialog();
        b.request_save();
        let new_pick = b.pick_identity.clone().unwrap();
        assert!(!b.answer_path(&old_instance, &old_pick, &format, "old.png".into()).unwrap());
        assert!(b.saving && b.path.is_none() && !b.path_answered);
        assert!(Arc::ptr_eq(b.pick_identity.as_ref().unwrap(), &new_pick));
        a.cancel_requests();
        a.request_save();
        assert!(!a.answer_path(&old_instance, &old_pick, &format, "old.png".into()).unwrap());
        assert!(a.saving && a.path.is_none() && !a.path_answered);
    }

    #[test]
    fn mismatched_extension_and_changed_format_refuse_without_a_ready_export() {
        let mut a = dialog();
        a.values.options.format = "png".into();
        for changed in [false, true] {
            a.values.options.format = "png".into();
            a.request_save();
            let instance = a.instance.clone();
            let pick = a.pick_identity.clone().unwrap();
            if changed {
                a.values.options.format = "jpg".into();
            }
            let path = if changed { "old.png" } else { "wrong.jpg" };
            assert!(a.answer_path(&instance, &pick, "png", path.into()).is_err());
            assert!(!a.saving && a.path.is_none() && !a.path_answered && a.pick_identity.is_none());
        }
        a.values.options.format = "jpg".into();
        a.request_save();
        assert!(a.answer_path(&a.instance.clone(), &a.pick_identity.clone().unwrap(), "jpg", "ok.JPEG".into()).unwrap());
        assert_eq!(a.path.as_deref(), Some(Path::new("ok.JPEG")));
        assert!(a.path_answered);
    }
}
