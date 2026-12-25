//! DPX Options: the bits per sample File › Save As and Save a Copy ask for before writing a DPX
//! frame (#1049). Photoshop has no DPX writer, so this offers the depths film tools write: 8, 10
//! (the usual film-scan depth), 12 and 16 (see `photocraft_io::DpxBits`). 10 and 12 bits keep
//! fewer bits than a 16-bit document holds, which the save reports as a warning.
//!
//! The save is parked (`format_prompts::ParkedSave`) while the hosted dialog is up and written
//! once answered, recorded as `file.saveAs` or `file.saveACopy`; `file.save` when File › Save
//! confirmed the document's own frame (#3531), which plays back on the file the action is played
//! on. Cancel drops the save. Scripts skip the prompt by passing `dpxBits`.

use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_io::DpxBits;
use serde_json::Value;

use crate::format_prompts::{self, ParkedFormat, ParkedSave};
use crate::{ExportSettings, PhotocraftApp};

/// The key of the dialog.
const KEY: &str = "dpx-options";
/// The field holding the bits per sample chosen, as Targa Options names its own.
const BITS: &str = "bits";

/// The depths offered, in the order shown.
const ALL: [DpxBits; 4] = [DpxBits::Bits8, DpxBits::Bits10, DpxBits::Bits12, DpxBits::Bits16];

/// `true` when `path` names a DPX frame.
pub fn wants_prompt(path: &str) -> bool {
    photocraft_engine::file_cmds::extension(path).and_then(|e| photocraft_formats::from_extension(&e)) == Some(photocraft_formats::Format::Dpx)
}

/// The DPX bits a command or control call asks for (`"dpxBits": 8 | 10 | 12 | 16`), which skip
/// the prompt.
pub fn bits_param(params: &serde_json::Value, cmd: &str) -> Result<Option<DpxBits>, String> {
    photocraft_engine::file_cmds::dpx_bits_param(params, cmd).map_err(|e| e.to_string())
}

/// What a save writes without a choice: 8 bits for an 8-bit document, else 16.
pub fn default_bits(depth: photocraft_color::SampleType) -> DpxBits {
    if depth == photocraft_color::SampleType::U8 { DpxBits::Bits8 } else { DpxBits::Bits16 }
}

/// Parks the save behind the prompt. A prompt already waiting is never replaced.
pub fn park(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<(), String> {
    park_dialog(app, path, copy, record).map(drop)
}

/// [`park`], returning the id of the dialog it opened: it starts at the document's own depth.
pub fn park_dialog(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<DialogId, String> {
    let doc = app.active_doc_id()?;
    let bits = app.session.active().map_or(DpxBits::Bits16, |st| default_bits(st.doc.depth));
    let dialog = DpxOptionsDialog::new(app.ctx(), bits);
    format_prompts::park(app, ParkedSave { doc, path, copy, record, format: ParkedFormat::Dpx }, dialog)
}

fn label(bits: DpxBits) -> &'static str {
    match bits {
        DpxBits::Bits8 => tl!("8 Bits/Channel"),
        DpxBits::Bits10 => tl!("10 Bits/Channel"),
        DpxBits::Bits12 => tl!("12 Bits/Channel"),
        DpxBits::Bits16 => tl!("16 Bits/Channel"),
    }
}

/// The DPX Options dialog: one row of depths. Its own type, so its answer comes to the parked save
/// and not to the command forms' runner.
pub struct DpxOptionsDialog(HostedParamDialog);

impl DpxOptionsDialog {
    /// The dialog, starting at `start`.
    fn new(ctx: &egui::Context, start: DpxBits) -> Self {
        let start = start.bits().to_string();
        let depths = ALL.into_iter().map(|b| (b.bits().to_string(), Label::from(label(b)))).collect();
        let rows = vec![Param::new(BITS, tl!("Bit depth"), ParamKind::radio(depths, Some(start.clone())))];
        DpxOptionsDialog(HostedParamDialog::new(ctx, KEY, DialogFields::from_pairs([(BITS, start)]), move |fields| {
            ParamDialog::new(KEY, tl!("DPX Options"), rows.clone()).values(Bind::bound(fields))
        }))
    }
}

impl StackDialog for DpxOptionsDialog {
    type Result = ParamResult;

    fn id(&self) -> DialogId {
        StackDialog::id(&self.0)
    }

    fn show(&mut self, ui: &mut egui::Ui, stack: &DialogStack) -> Option<DialogResult<ParamResult>> {
        StackDialog::show(&mut self.0, ui, stack)
    }

    fn key(&self) -> Option<&str> {
        StackDialog::key(&self.0)
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<ParamResult> {
        StackDialog::confirm(&mut self.0, ctx)
    }

    fn json_fields(&self) -> Option<Value> {
        StackDialog::json_fields(&self.0)
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        StackDialog::set_json_field(&mut self.0, ctx, field, value)
    }

    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        StackDialog::set_json_fields(&mut self.0, ctx, fields)
    }

    fn cancelled(&mut self, ctx: &egui::Context) {
        StackDialog::cancelled(&mut self.0, ctx);
    }
}

/// OK: writes the parked save at the dialog's bits per sample, and journals it.
pub(crate) fn finish(app: &mut PhotocraftApp, ctx: &egui::Context, save: ParkedSave, result: &ParamResult) {
    let bits = result.fields.text(BITS).and_then(|b| b.parse().ok()).and_then(DpxBits::from_bits);
    let settings = ExportSettings { dpx_bits: bits, ..save.settings(app) };
    let mut step = save.step();
    if let Some(bits) = bits {
        step["dpxBits"] = bits.bits().into();
    }
    let ParkedSave { doc, path, copy, record, .. } = save;
    app.write_answered_save(ctx, doc, path, &settings, copy, (record, step));
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::SampleType;

    #[test]
    fn dpx_names() {
        assert!(wants_prompt("a.dpx"));
        assert!(wants_prompt("dir/sub/a.DPX"));
        assert!(!wants_prompt("a.dpx.psd"));
        assert!(!wants_prompt(".dpx"));
        assert!(!wants_prompt("a.cin"));
    }

    #[test]
    fn bits_params_and_defaults() {
        use serde_json::json;
        assert_eq!(bits_param(&json!({}), "file.saveAs"), Ok(None));
        assert_eq!(bits_param(&json!({"dpxBits": null}), "file.saveAs"), Ok(None));
        for b in ALL {
            assert_eq!(bits_param(&json!({"dpxBits": b.bits()}), "file.saveAs"), Ok(Some(b)));
        }
        for bad in [json!(24), json!("10"), json!(10.5), json!(-8), json!(true)] {
            assert!(bits_param(&json!({"dpxBits": bad}), "file.saveAs").is_err(), "{bad}");
        }
        assert_eq!(default_bits(SampleType::U8), DpxBits::Bits8);
        assert_eq!(default_bits(SampleType::U16), DpxBits::Bits16);
        assert_eq!(default_bits(SampleType::F32), DpxBits::Bits16);
    }

    /// The answer reaches the DPX writer: the header's bits per sample (byte 803) is the one chosen.
    #[test]
    fn the_answer_is_the_depth_written() {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", serde_json::json!({"width": 4, "height": 2})).unwrap();
        let doc = &session.active().unwrap().doc;
        for (bits, want) in [(None, 8), (Some(DpxBits::Bits10), 10), (Some(DpxBits::Bits12), 12), (Some(DpxBits::Bits16), 16)] {
            let opts = ExportSettings { dpx_bits: bits, ..ExportSettings::default() }.io_options();
            let bytes = photocraft_io::export(doc, "a.dpx", &opts).unwrap().bytes;
            assert_eq!((&bytes[..4], bytes[803]), (&b"SDPX"[..], want), "{bits:?}");
        }
    }
}
