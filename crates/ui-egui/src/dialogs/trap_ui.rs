//! Image › Trap… edits a width, with no preview. The unit changes the limits, not the number;
//! only OK converts it to the pixel width the engine and recorded actions use.
//!
//! Trap works on the flattened image. While several layers show, "Flatten layers?" comes first
//! (#26677): Cancel changes nothing, OK opens the dialog, and only the dialog's OK flattens.

use craft::behavior::{IconId, NumberCodec};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft::ui::dialog::{
    ButtonPlace, DialogId, DialogResult, DialogStack, HeldAnswer, HeldOk, PromptAnswer, PromptChoice, StackDialog, StandardPrompt, dialog_id,
};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::text::NumberField;
use photocraft_doc::{DocId, LayerContent, LayerId};
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "image.trap";

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Unit {
    #[default]
    Px,
    Pt,
    Mm,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Width {
    value: f64,
    unit: Unit,
}

impl Unit {
    fn limits(self) -> (f64, f64, usize) {
        match self {
            Self::Px => (1.0, 10.0, 0),
            Self::Pt => (0.01, 9.99, 2),
            Self::Mm => (0.01, 3.53, 2),
        }
    }

    fn width(self, value: f64) -> Width {
        let (min, max, _) = self.limits();
        let scale = if self == Self::Px { 1.0 } else { 100.0 };
        // Compare in the original units: 1.005 * 100 is just below 100.5 in binary.
        let value = value.clamp(min, max);
        let lower = (value * scale).floor();
        let rounded = if value >= (lower + 0.5) / scale { lower + 1.0 } else { lower };
        Width { value: rounded / scale, unit: self }
    }
}

impl Width {
    fn pixels(self, ppi: f64) -> f64 {
        match self.unit {
            Unit::Px => self.value,
            Unit::Pt => self.value * ppi / 72.0,
            Unit::Mm => self.value * ppi / 25.4,
        }
    }

    fn row(&mut self, ui: &mut egui::Ui) -> bool {
        let (min, max, decimals) = self.unit.limits();
        let mut submitted = false;
        Row::new().show(ui, |ui, _| {
            let label = tl!("Width");
            Field::new(label).side(SideLabel::new().access_key('W', None)).sizing(Sizing::Content).show(ui, |ui, _| {
                let reader = Env::of(ui).units().reader(None);
                let decimal = reader.decimal_separator();
                // Keep a wrong decimal mark in the draft so 2.5 in a comma locale goes to
                // the minimum, not 25. Letters are never a width (retain the previous value).
                let unit = self.unit;
                let codec = NumberCodec::new(reader.clone(), decimals).empty_as(min).parse_with(move |text| {
                    if text.chars().any(char::is_alphabetic) {
                        return None;
                    }
                    if text.chars().any(|c| matches!(c, '.' | ',') && c != decimal) {
                        return Some(min);
                    }
                    reader.read(text, None).ok().map(|value| unit.width(value).value)
                });
                let field = NumberField::new(label, Bind::given(Some(self.value)))
                    .range(min..=max)
                    .step(min)
                    .codec(codec)
                    .commit_decimals(decimals)
                    .dialog_step_keys()
                    .step_from_typed()
                    .select_on_focus();
                let mnemonic = !ui.is_sizing_pass()
                    && craft::ui::runtime::overlay::drawing_top_modal(ui.ctx())
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::W));
                let field = if mnemonic { field.request_focus(FocusRequest::Take) } else { field }.show(ui);
                if let Some(value) = field.value().copied().flatten() {
                    *self = self.unit.width(value);
                }
                submitted = field.edit.submitted;
            });
            let units = [Entry::new(Unit::Px, tl!("Pixels")), Entry::new(Unit::Pt, tl!("Points")), Entry::new(Unit::Mm, tl!("Millimeters"))];
            if let Some(unit) = Select::new(tl!("Width unit"), Bind::given(self.unit), &units).show(ui).value() {
                *self = unit.width(self.value);
            }
        });
        submitted
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Target {
    document: DocId,
    layer: Option<LayerId>,
    revision: u64,
    /// The person agreed to "Flatten layers?", so OK sends `flatten`.
    flatten: bool,
}

fn target(app: &PhotocraftApp) -> Result<Target, String> {
    if let Some(why) = app.session.disabled_reason(COMMAND) {
        return Err(why);
    }
    let st = app.session.active().ok_or(tl!("No document is open."))?;
    let flatten = photocraft_engine::trap_cmds::asks_to_flatten(&app.session);
    // A Trap that flattens first replaces the layers, and a Multichannel Trap works on the ink
    // channels: the active layer and its locks don't matter.
    if photocraft_engine::trap_cmds::flattens(&app.session) || st.doc.mode == photocraft_color::ColorMode::Multichannel {
        return Ok(Target { document: st.doc.id, layer: st.active_layer, revision: st.revision, flatten });
    }
    let layer = st.active_layer.ok_or(tl!("No active layer"))?;
    photocraft_engine::commands::check_pixels_unlocked(&st.doc, layer).map_err(|error| error.to_string())?;
    if !matches!(st.doc.layer(layer).map(|l| &l.content), Some(LayerContent::Raster(_))) {
        return Err(tl!("Trap needs a pixel layer").into());
    }
    Ok(Target { document: st.doc.id, layer: Some(layer), revision: st.revision, flatten })
}

/// The open "Flatten layers?" question: the target it was asked about.
pub(crate) struct FlattenLayers(Target);

/// Whether the menu's Trap (`id` with no params) asks "Flatten layers?" first.
pub(crate) fn asks(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    id == COMMAND && params.as_object().is_none_or(|object| object.is_empty()) && target(app).is_ok_and(|target| target.flatten)
}

/// Whether the engine cancels this call of Trap for want of `flatten: true`: it changes nothing, so a
/// held Type box must not be applied before it.
pub(crate) fn cancels(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    id == COMMAND && photocraft_engine::trap_cmds::cancels(&app.session, params)
}

/// Asks "Flatten layers?" about `target`; the id of the same question when it is open already.
/// Another open question is not Trap's to answer: that is refused.
fn ask_to_flatten(app: &mut PhotocraftApp, target: Target) -> Result<DialogId, String> {
    let prompt = StandardPrompt::custom(tl!("Flatten layers?").to_owned())
        .title(tl!("Trap").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(FlattenLayers(target));
    alerts::open_prompt(app, prompt).or_else(|open| match alerts::prompt_tag::<FlattenLayers>(app) {
        Some(FlattenLayers(asked)) if *asked == target => Ok(open),
        _ => Err(tl!("Another question is open. Answer it, then choose Trap again.").to_owned()),
    })
}

/// The `PROMPTS` entry: OK opens the Trap dialog for the document the question was about, Cancel
/// changes nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(FlattenLayers(asked)) = answer.take_tag::<FlattenLayers>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let opened = match target(app) {
        // The question came before a held Type box was applied, so that Cancel leaves the box
        // alone; OK applies it as any other command does, and Trap opens on the document after it.
        Ok(now) if now == asked => {
            crate::type_box_preview::end_drag(app);
            target(app).map(|now| {
                open_width(app, now);
            })
        }
        Ok(_) => Err(tl!("The Trap target changed. Reopen Trap to continue.").to_owned()),
        Err(error) => Err(error),
    };
    if let Err(error) = opened {
        alerts::report_error(app, error);
    }
    true
}

struct TrapDialog {
    id: DialogId,
    target: Target,
    width: Width,
    open: bool,
    held: HeldAnswer<Width>,
    programmatic: bool,
}

impl StackDialog for TrapDialog {
    type Result = Width;

    fn id(&self) -> DialogId {
        self.id
    }

    fn key(&self) -> Option<&str> {
        Some(COMMAND)
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Self::Result>> {
        let shown = FormDialog::new(tl!("Trap"), Bind::bound(&mut self.width))
            .opened(Bind::bound(&mut self.open))
            .automation_key(COMMAND)
            .button_place(ButtonPlace::Side)
            .alt_resets(false)
            .held(&mut self.held)
            .show(ui, |ui, cx, width| {
                if width.row(ui) {
                    cx.accept();
                }
                true
            });
        shown.accepted.map(DialogResult::Ok).or(shown.closed.map(|_| DialogResult::Cancel))
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
        if self.held.is_accepted() {
            return self.held.finish();
        }
        if !self.held.is_waiting() {
            self.programmatic = true;
            self.held.file(self.width);
        }
        None
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({"width": self.width.value, "unit": self.width.unit}))
    }

    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        self.width = match field {
            "width" => self.width.unit.width(value.as_f64().ok_or("expected a number")?),
            "unit" => serde_json::from_value::<Unit>(value).map_err(|_| "expected px, pt or mm")?.width(self.width.value),
            _ => return Err(format!("unknown Trap field {field}")),
        };
        self.held.clear_refusal();
        Ok(())
    }
}

// Undo in another document can remove a preceding type edit. Count only Trap
// runs so that removal cannot look like a new script with the same pixel width.
fn trap_count(app: &PhotocraftApp) -> usize {
    app.session.journal.iter().filter(|(id, _)| id == COMMAND).count()
}

fn last_width(app: &PhotocraftApp) -> Width {
    let Some((_, params)) = app.session.journal.iter().rev().find(|(id, _)| id == COMMAND) else {
        return Unit::Px.width(1.0);
    };
    if let Some((saved, width)) = app.ctx().data(|d| d.get_temp::<(usize, Width)>(dialog_id(COMMAND)))
        && saved == trap_count(app)
    {
        return width;
    }
    Unit::Px.width(params["width"].as_f64().unwrap_or(1.0))
}

pub(crate) fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let target = target(app)?;
    if target.flatten {
        return ask_to_flatten(app, target);
    }
    Ok(open_width(app, target))
}

fn open_width(app: &mut PhotocraftApp, target: Target) -> DialogId {
    // A delayed control OK for a previous opening must not answer its replacement.
    let id = app.ctx().data_mut(|data| {
        let opening = data.get_temp_mut_or_default::<u64>(egui::Id::unique("pc-trap-opens"));
        *opening = opening.wrapping_add(1);
        dialog_id((COMMAND, *opening))
    });
    let dialog = TrapDialog { id, target, width: last_width(app), open: true, held: HeldAnswer::new(), programmatic: false };
    app.framework.dialogs.open(dialog)
}

fn apply(app: &mut PhotocraftApp, opened: Target, width: Width, programmatic: bool) -> Result<(), String> {
    if target(app)? != opened {
        return Err(tl!("The Trap target changed. Reopen Trap to continue.").into());
    }
    let dpi = app.session.active().map_or(72.0, |st| f64::from(st.doc.resolution_dpi));
    let pixels = width.pixels(if dpi.is_finite() && dpi > 0.0 { dpi } else { 72.0 });
    if pixels.round() == 0.0 {
        return Err(tl!("This width rounds to zero pixels at the document resolution. Increase the Trap width.").into());
    }
    let params = if opened.flatten { json!({"width": pixels, "flatten": true}) } else { json!({"width": pixels}) };
    // The normal command path already checks synthetic input. Control OK is separate.
    if programmatic
        && !app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
    {
        authorize(COMMAND, &params).map_err(|e| e.to_string())?;
    }
    let index = app.session.journal.len();
    app.run(COMMAND, params)?;
    if app.session.journal.get(index).is_some_and(|(id, _)| id == COMMAND) {
        let count = trap_count(app);
        app.ctx().data_mut(|d| d.insert_temp(dialog_id(COMMAND), (count, width)));
    }
    Ok(())
}

pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // Only a pending OK runs the command. The eventual close must not run it again.
    while app.framework.dialogs.take::<TrapDialog>().is_some() {}
    let Some(dialog) = app.framework.dialogs.get_mut::<TrapDialog>() else { return };
    let id = dialog.id;
    let opened = dialog.target;
    let Some(width) = dialog.held.take() else {
        // A pending confirmation must receive its refusal before we discard a closed target.
        if !app.session.documents().iter().any(|state| state.doc.id == opened.document) {
            app.framework.dialogs.cancel_by_id(ctx, id);
        }
        return;
    };
    let programmatic = std::mem::take(&mut dialog.programmatic);
    let answer = apply(app, opened, width, programmatic);
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<TrapDialog>(id) {
        dialog.held.answer(answer.map_err(Into::into));
    }
}

#[cfg(test)]
mod flatten_prompt_tests;
#[cfg(test)]
mod tests;
