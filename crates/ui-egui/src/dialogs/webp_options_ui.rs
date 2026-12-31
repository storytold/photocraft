//! WebP Options: the compression mode (Lossy or Lossless), lossy quality (0–100) and live
//! in-document preview that File › Save, Save As and Save a Copy offer before writing a `.webp`
//! file. Re-saving an opened WebP starts at the file's own encoding (`Document::file_encoding`).
//! Otherwise the dialog starts at the last answered choice (kept across restarts), falling back
//! to the Export preferences.
//!
//! While the dialog is open and Preview is checked, the document canvas displays the exact
//! round-tripped WebP output without modifying the open document, and the dialog reports the
//! resulting file size.
//!
//! The save is parked (`format_prompts::ParkedSave`) while the dialog is up and written once
//! answered. Cancel drops the save and restores the canvas immediately. Scripts skip the prompt
//! by passing `webpLossless` or `webpQuality` (or legacy `quality`).

use std::sync::Arc;

use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::env::{Env, Label};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::style::TypeRole;
use egui::Ui;
use photocraft_doc::Document;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::format_prompts::{self, ParkedFormat, ParkedSave};
use crate::{ExportSettings, PhotocraftApp};

mod preview;

/// Lowest lossy WebP quality (0–100).
pub const MIN_QUALITY: u8 = 0;
/// Highest lossy WebP quality (0–100).
pub const MAX_QUALITY: u8 = 100;
/// Default lossy WebP quality when neither the file nor preferences name one.
pub const DEFAULT_QUALITY: u8 = photocraft_io::DEFAULT_LOSSY_WEBP_QUALITY;

/// A WebP Options answer, from the prompt or from a command's `webpLossless` / `webpQuality`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebpChoice {
    /// `true` for lossless (VP8L), `false` for lossy (VP8).
    pub lossless: bool,
    /// Lossy quality 0–100; `None` keeps the file's own quality or the encoder default.
    pub quality: Option<u8>,
}

impl WebpChoice {
    /// `settings` writing this choice.
    pub fn apply(self, settings: ExportSettings) -> ExportSettings {
        ExportSettings {
            webp_lossless: self.lossless,
            webp_quality: if self.lossless { settings.webp_quality } else { self.quality.map(|q| q.min(MAX_QUALITY)).or(settings.webp_quality) },
            ..settings
        }
    }

    /// Adds `webpLossless` (and `webpQuality` when lossy) to a recorded save step so replay
    /// writes the same encoding without prompting.
    pub fn record(self, step: &mut Value) {
        step["webpLossless"] = self.lossless.into();
        if !self.lossless
            && let Some(q) = self.quality
        {
            step["webpQuality"] = q.min(MAX_QUALITY).into();
        }
    }
}

/// The WebP Options a command or control call gives (`"webpLossless": bool`,
/// `"webpQuality": 0..100`), which skip the prompt. Neither given: `None`.
pub fn choice_param(params: &Value, cmd: &str) -> Result<Option<WebpChoice>, String> {
    let lossless = photocraft_engine::file_cmds::webp_lossless_param(params, cmd).map_err(|e| e.to_string())?;
    let quality = photocraft_engine::file_cmds::webp_quality_param(params, cmd).map_err(|e| e.to_string())?;
    match (lossless, quality) {
        (None, None) => Ok(None),
        (Some(lossless), quality) => Ok(Some(WebpChoice { lossless, quality })),
        (None, Some(quality)) => Ok(Some(WebpChoice { lossless: false, quality: Some(quality) })),
    }
}

/// The WebP Options in a recorded save step, which replays without asking.
pub fn recorded_choice(params: &Value, cmd: &str) -> Result<Option<WebpChoice>, String> {
    choice_param(params, cmd)
}

/// The params of a recorded plain `file.save` for a WebP answer.
pub fn plain_save_step(choice: Option<WebpChoice>) -> Value {
    let mut step = Value::Object(Default::default());
    if let Some(c) = choice {
        c.record(&mut step);
    }
    step
}

/// Where the prompt starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub lossless: bool,
    pub quality: u8,
    pub preview: bool,
    /// The opened WebP file's own `(lossless, quality)` encoding, when the document came from a
    /// WebP. Confirmed unchanged, the previously remembered defaults stay intact (matching
    /// `jpeg_options_ui`).
    pub own: Option<(bool, Option<u8>)>,
}

impl Start {
    /// For the active document: an opened WebP starts at its own encoding (`file_encoding`),
    /// otherwise at the last answered WebP Options (kept across restarts), falling back to the
    /// Export preferences.
    pub fn for_active(app: &PhotocraftApp) -> Self {
        let last = remembered(app);
        let prefs = &app.session.prefs().export;
        let pref_quality = u8::try_from(prefs.webp_quality.min(u32::from(MAX_QUALITY))).unwrap_or(DEFAULT_QUALITY);
        let fallback_quality = last.quality.unwrap_or(pref_quality);
        let preview = last.preview.unwrap_or(true);
        if let Some(enc) = app.session.active().map(|st| &st.doc.file_encoding)
            && let Some(own_lossless) = enc.webp_lossless
        {
            let own_quality = enc.webp_quality.map(|q| q.min(MAX_QUALITY));
            let quality = own_quality.unwrap_or(fallback_quality);
            return Start { lossless: own_lossless, quality, preview, own: Some((own_lossless, own_quality)) };
        }
        Start { lossless: last.lossless.unwrap_or(prefs.webp_lossless), quality: fallback_quality, preview, own: None }
    }
}

/// Saved value key for WebP Options' last answer (kept across restarts).
pub(crate) const REMEMBER_KEY: SaveKey = SaveKey::new("photocraft.file.webpOptions");

/// Saved record of the last WebP Options answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Remembered {
    pub(crate) lossless: Option<bool>,
    pub(crate) quality: Option<u8>,
    pub(crate) preview: Option<bool>,
}

fn remembered(app: &PhotocraftApp) -> Remembered {
    let saved: Remembered = saved_value(app.ctx(), &REMEMBER_KEY);
    Remembered { lossless: saved.lossless, quality: saved.quality.filter(|&q| q <= MAX_QUALITY), preview: saved.preview }
}

/// Records an answered dialog for the next one. Leaving an opened WebP at its own encoding keeps
/// the earlier remembered compression and quality so re-saving opened WebPs doesn't overwrite the
/// user's default for new documents.
fn remember(app: &PhotocraftApp, ctx: &egui::Context, work: Work, own: Option<(bool, Option<u8>)>) {
    let unchanged_own =
        own.is_some_and(|(own_lossless, own_quality)| work.lossless == own_lossless && (own_lossless || own_quality == Some(work.quality.min(MAX_QUALITY))));
    let prev = remembered(app);
    let (lossless, quality) = if unchanged_own { (prev.lossless, prev.quality) } else { (Some(work.lossless), Some(work.quality.min(MAX_QUALITY))) };
    set_saved_value(ctx, &REMEMBER_KEY, Remembered { lossless, quality, preview: Some(work.preview) });
}

/// Compression mode radio value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Compression {
    Lossy,
    Lossless,
}

/// Editable state of the WebP Options dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Work {
    lossless: bool,
    quality: u8,
    preview: bool,
}

impl Work {
    fn compression(self) -> Compression {
        if self.lossless { Compression::Lossless } else { Compression::Lossy }
    }
}

/// Estimate display state in the dialog footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Estimate {
    Pending,
    Unavailable,
    Bytes(u64),
}

/// The WebP Options dialog.
pub struct WebpOptionsDialog {
    work: Work,
    estimate: Estimate,
}

impl WebpOptionsDialog {
    fn new(start: Start) -> Self {
        WebpOptionsDialog {
            work: Work { lossless: start.lossless, quality: start.quality.min(MAX_QUALITY), preview: start.preview },
            estimate: Estimate::Pending,
        }
    }

    fn current(&self) -> Work {
        self.work
    }

    fn set_estimate(&mut self, estimate: Estimate) {
        self.estimate = estimate;
    }
}

/// What WebP Options answers with on OK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    work: Work,
}

impl StackDialog for WebpOptionsDialog {
    type Result = Answer;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.webpOptions")
    }

    fn show(&mut self, ui: &mut Ui, _stack: &DialogStack) -> Option<DialogResult<Answer>> {
        let estimate = self.estimate;
        let shown = FormDialog::new(label(tl!("WebP Options")), Bind::bound(&mut self.work)).show(ui, |ui, _, work| {
            FieldGroup::new(label(tl!("Compression"))).show(ui, |ui, _| {
                Field::new(label(tl!("Compression"))).id_salt("compression").show(ui, |ui, _| {
                    let group = RadioGroup::new(label(tl!("Compression")), Bind::given(work.compression())).show(ui, |ui, _| {
                        Radio::new(Compression::Lossy).label(label(tl!("Lossy"))).show(ui);
                        Radio::new(Compression::Lossless).label(label(tl!("Lossless"))).show(ui);
                    });
                    if let Some(&picked) = group.output.value() {
                        work.lossless = picked == Compression::Lossless;
                    }
                });
                let slider = SliderField::new(
                    label(tl!("Quality")),
                    Bind::given(f64::from(work.quality)).reset(f64::from(DEFAULT_QUALITY)),
                    f64::from(MIN_QUALITY)..=f64::from(MAX_QUALITY),
                )
                .layout(SliderFieldLayout::Stacked)
                .step(1.0)
                .enabled(!work.lossless)
                .show(ui);
                if let Some(value) = slider.edit.value().copied().filter(|v| v.is_finite()) {
                    work.quality = value.round().clamp(f64::from(MIN_QUALITY), f64::from(MAX_QUALITY)) as u8;
                }
                Field::new(label(tl!("Preview"))).id_salt("preview").show(ui, |ui, _| {
                    let check = Checkbox::new(Bind::given(work.preview)).label(label(tl!("Preview in Document"))).show(ui);
                    if let Some(&on) = check.value() {
                        work.preview = on;
                    }
                });
                let size_text = match estimate {
                    Estimate::Pending => tl!("…").to_owned(),
                    Estimate::Unavailable => tl!("—").to_owned(),
                    Estimate::Bytes(bytes) => Env::of(ui).units().file_size(bytes),
                };
                Field::new(label(tl!("File Size"))).id_salt("fileSize").show(ui, |ui, _| {
                    Text::new(label(&size_text)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
            });
            true
        });
        match (shown.accepted, shown.closed) {
            (Some(work), _) => Some(DialogResult::Ok(Answer { work })),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Answer> {
        Some(Answer { work: self.work })
    }

    fn json_fields(&self) -> Option<Value> {
        let size_bytes = match self.estimate {
            Estimate::Bytes(bytes) => Some(bytes),
            Estimate::Pending | Estimate::Unavailable => None,
        };
        Some(json!({
            "compression": if self.work.lossless { "lossless" } else { "lossy" },
            "lossless": self.work.lossless,
            "quality": self.work.quality,
            "preview": self.work.preview,
            "sizeBytes": size_bytes,
        }))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        match field {
            "compression" => match value.as_str() {
                Some("lossy") => self.work.lossless = false,
                Some("lossless") => self.work.lossless = true,
                _ => return Err(format!("field `compression` must be \"lossy\" or \"lossless\", got {value}")),
            },
            "lossless" => {
                self.work.lossless = value.as_bool().ok_or_else(|| format!("field `lossless` must be true or false, got {value}"))?;
            }
            "quality" => {
                let q = value
                    .as_f64()
                    .filter(|q| q.is_finite() && (f64::from(MIN_QUALITY)..=f64::from(MAX_QUALITY)).contains(q))
                    .ok_or_else(|| format!("field `quality` must be a number from 0 to 100, got {value}"))?;
                self.work.quality = q.round() as u8;
            }
            "preview" => {
                self.work.preview = value.as_bool().ok_or_else(|| format!("field `preview` must be true or false, got {value}"))?;
            }
            _ => return Err(format!("the WebP Options dialog has no field `{field}`")),
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// What a parked WebP save keeps besides the dialog's answer: its opened-file encoding and its
/// size & preview cache.
#[derive(Default)]
pub struct Parked {
    own: Option<(bool, Option<u8>)>,
    cache: preview::Cache,
}

/// `true` when `path` names a WebP file (`.webp`).
pub fn is_webp_path(path: &str) -> bool {
    photocraft_engine::file_cmds::extension(path).and_then(|e| photocraft_formats::from_extension(&e)) == Some(photocraft_formats::Format::WebP)
}

/// Whether saving the active document to `path` asks for WebP Options.
pub fn wants_prompt(app: &PhotocraftApp, path: &str) -> bool {
    is_webp_path(path) && app.session.active().is_some()
}

/// Parks the save of the active document to `path` behind WebP Options, starting at
/// [`Start::for_active`]. A prompt already waiting is never replaced.
pub fn park(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<(), String> {
    park_dialog(app, path, copy, record).map(drop)
}

/// [`park`], returning the id of the dialog it opened.
pub fn park_dialog(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<DialogId, String> {
    let doc = app.active_doc_id()?;
    let start = Start::for_active(app);
    let dialog = WebpOptionsDialog::new(start);
    format_prompts::park(
        app,
        ParkedSave {
            doc,
            path,
            copy,
            record,
            picked: record != "file.save",
            format: ParkedFormat::Webp(Parked { own: start.own, cache: preview::Cache::default() }),
        },
        dialog,
    )
}

/// Updates the live size readout and in-document WebP preview while the dialog is open.
pub(crate) fn poll_preview(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !matches!(&app.parked_save, Some(ParkedSave { format: ParkedFormat::Webp(_), .. })) {
        return;
    }
    let Some(work) = app.framework.dialogs.get::<WebpOptionsDialog>().map(WebpOptionsDialog::current) else {
        return;
    };
    let source = preview::Source::of(app);
    let async_job = app.background_jobs;
    let Some(ParkedSave { format: ParkedFormat::Webp(parked), .. }) = &mut app.parked_save else { return };
    let estimate = match source.filter(preview::Source::estimable) {
        None => Estimate::Unavailable,
        Some(source) => {
            let key = source.key(work.lossless, work.quality);
            let repaint = ctx.clone();
            match parked.cache.update(key, work.preview, async_job, || source.job(work.lossless, work.quality, work.preview), move || repaint.request_repaint())
            {
                Some(computed) => match computed.size {
                    Some(bytes) => Estimate::Bytes(bytes),
                    None => Estimate::Unavailable,
                },
                None => Estimate::Pending,
            }
        }
    };
    if let Some(dialog) = app.framework.dialogs.get_mut::<WebpOptionsDialog>() {
        dialog.set_estimate(estimate);
    }
}

/// The round-tripped WebP preview document to display on the canvas for document `idx` while
/// WebP Options is open with Preview checked; `None` otherwise.
pub(crate) fn display_doc(app: &PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let ParkedSave { doc, format: ParkedFormat::Webp(parked), .. } = app.parked_save.as_ref()? else {
        return None;
    };
    if !app.framework.dialogs.get::<WebpOptionsDialog>().is_some_and(|d| d.current().preview) {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    if st.doc.id != *doc {
        return None;
    }
    parked.cache.shown_doc(st.doc.id, st.revision)
}

/// Takes WebP Options' answer for the parked save (a `dialogs::TAKERS` entry): polls the live
/// preview and size readout while open, writes the save on OK, or drops it on Cancel.
pub fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    poll_preview(app, ctx);
    let Some(result) = app.framework.dialogs.take::<WebpOptionsDialog>() else { return };
    let Some(save) = app.parked_save.take() else { return };
    if matches!(result, DialogResult::Ok(_))
        && let Some(refused) = format_prompts::refused_own_file(app, &save)
    {
        crate::dialogs::save_all::failed(app, save.doc, &refused);
        app.ui.status = crate::i18n::fmt(tl!("Save failed: {error}"), &[("error", &refused)]);
        app.ui.status_error = true;
        return;
    }
    match result {
        DialogResult::Ok(answer) if matches!(save.format, ParkedFormat::Webp(_)) => finish(app, ctx, save, answer),
        _ => format_prompts::canceled(app),
    }
    crate::dialogs::save_all::note_current_save(app);
}

/// OK: writes the parked save with the dialog's WebP compression and quality, and journals it.
fn finish(app: &mut PhotocraftApp, ctx: &egui::Context, save: ParkedSave, answer: Answer) {
    let own = match &save.format {
        ParkedFormat::Webp(parked) => parked.own,
        _ => None,
    };
    let work = answer.work;
    remember(app, ctx, work, own);
    let choice = WebpChoice { lossless: work.lossless, quality: (!work.lossless).then_some(work.quality.min(MAX_QUALITY)) };
    let step = if save.record == "file.save" {
        plain_save_step(Some(choice))
    } else {
        let mut step = save.step();
        choice.record(&mut step);
        step
    };
    let settings = choice.apply(save.settings(app));
    let copy = save.copy_now(app);
    let ParkedSave { doc, path, record, .. } = save;
    app.write_answered_save(ctx, doc, path, &settings, copy, (record, step));
}

fn label(text: &str) -> Label {
    Label::from(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn choice_params() {
        assert_eq!(choice_param(&json!({}), "file.saveAs"), Ok(None));
        assert_eq!(choice_param(&json!({"webpLossless": null, "webpQuality": null}), "file.saveAs"), Ok(None));
        assert_eq!(choice_param(&json!({"webpLossless": true}), "file.saveAs"), Ok(Some(WebpChoice { lossless: true, quality: None })));
        assert_eq!(choice_param(&json!({"webpLossless": false}), "file.saveAs"), Ok(Some(WebpChoice { lossless: false, quality: None })));
        assert_eq!(choice_param(&json!({"webpQuality": 0}), "file.saveAs"), Ok(Some(WebpChoice { lossless: false, quality: Some(0) })));
        assert_eq!(choice_param(&json!({"webpQuality": 75.6}), "file.saveAs"), Ok(Some(WebpChoice { lossless: false, quality: Some(76) })));
        assert_eq!(
            choice_param(&json!({"webpLossless": false, "webpQuality": 100}), "file.saveAs"),
            Ok(Some(WebpChoice { lossless: false, quality: Some(100) }))
        );
        for bad in [
            json!({"webpQuality": -1}),
            json!({"webpQuality": 101}),
            json!({"webpQuality": "75"}),
            json!({"webpQuality": true}),
            json!({"webpLossless": "true"}),
            json!({"webpLossless": 1}),
        ] {
            assert!(choice_param(&bad, "file.saveAs").is_err(), "{bad}");
        }
    }

    /// Lossless, lossy quality 0 and lossy quality 100 all reach the real WebP encoder via
    /// `ExportSettings::io_options` and produce valid RIFF/WEBP bitstreams.
    #[test]
    fn the_answer_reaches_the_encoder() {
        let mut doc = photocraft_doc::Document::with_background(
            "x",
            photocraft_doc::Size::new(32, 32),
            photocraft_doc::ColorMode::Rgb,
            photocraft_doc::SampleType::U8,
            photocraft_doc::Color::WHITE,
        );
        if let Some(surface) = doc.layers.first_mut().and_then(|l| l.surface_mut()) {
            for y in 0..32i32 {
                for x in 0..32i32 {
                    let r = ((x * 7 + y * 3) & 0xFF) as f32 / 255.0;
                    let g = ((x * 11 + y * 13) & 0xFF) as f32 / 255.0;
                    let b = ((x * 17 + y * 5) & 0xFF) as f32 / 255.0;
                    surface.write_pixel(x, y, &[r, g, b, 1.0]);
                }
            }
        }
        let write = |choice: WebpChoice| {
            let settings = choice.apply(ExportSettings::default());
            photocraft_io::export(&doc, "a.webp", &settings.io_options()).unwrap().bytes
        };
        let lossless = write(WebpChoice { lossless: true, quality: None });
        let lossy_low = write(WebpChoice { lossless: false, quality: Some(0) });
        let lossy_high = write(WebpChoice { lossless: false, quality: Some(100) });
        assert_eq!(&lossless[8..12], b"WEBP");
        assert!(lossless.windows(4).any(|w| w == b"VP8L"), "lossless uses VP8L");
        assert!(lossy_low.windows(4).any(|w| w == b"VP8 "), "quality 0 uses VP8");
        assert!(lossy_high.windows(4).any(|w| w == b"VP8 "), "quality 100 uses VP8");
        assert!(lossy_low.len() < lossy_high.len(), "quality 0 ({}) should be smaller than quality 100 ({})", lossy_low.len(), lossy_high.len());
    }
}
