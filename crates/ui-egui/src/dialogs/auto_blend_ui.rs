//! Edit › Auto-Blend Layers: the reference application's dialog (#14207). A Blend Method group with the radios
//! Panorama and Stack Images, each with a small picture under it, then the boxes Seamless Tones and Colors and
//! Content-Aware Fill Transparent Areas; OK and Cancel on the right. Switching the method greys nothing, a picture
//! takes no press, and Alt does not turn Cancel into Reset.
//!
//! The dialog is a command dialog under the command's own key, so the generic filter family runs OK (the action
//! recording and step dialogs included), Enter / Escape and `ui.dialog.*` work as for every other command dialog, and
//! the values are remembered under the same key as before: the dialog reopens with the last OK'd values and Cancel
//! stores nothing. Halo Control and Depth Map have no rows: OK leaves them out, so the command's defaults apply, and
//! scripts can still pass `haloControl` and `depthMap`.

use craft::ui::choice::{Radio, RadioGroup};
use craft::ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{ButtonPlace, DialogId};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value};
use craft::ui::sections::GroupBox;
use egui::{Pos2, Rect, Stroke, pos2, vec2};
use serde_json::Value;

use crate::PhotocraftApp;
use crate::theme::Tokens;

pub const COMMAND: &str = "edit.autoBlendLayers";
/// The command's method, `panorama` or `stack`: the Blend Method group's value. An agent's `ui.dialog.set` may write it.
pub const METHOD: &str = "method";
/// The hidden radio row that keeps the method the framework remembers (a custom row's value is not remembered; keys
/// under `__` are not command params).
pub const LAST: &str = "__method";
/// The Seamless Tones and Colors box: the command's `seamlessTones`.
pub const SEAMLESS: &str = "seamlessTones";
/// The Fill Transparent Areas box: the command's `contentAwareFill`.
pub const FILL: &str = "contentAwareFill";
/// The two methods in the reference application's order: id and label.
pub const METHODS: [(&str, &str); 2] = [("panorama", "Panorama"), ("stack", "Stack Images")];
/// The picture under each radio, in points.
const PICTURE: egui::Vec2 = vec2(104.0, 48.0);

/// `id` when it names one of the methods.
fn known(id: &str) -> Option<&'static str> {
    METHODS.iter().map(|(m, _)| *m).find(|m| *m == id)
}

/// The method the dialog's values hold: the group's own value (text, or the JSON string `ui.dialog.set` writes), else
/// the remembered one, else Panorama.
pub fn method(fields: &DialogFields) -> &'static str {
    let own = match fields.get(METHOD) {
        Some(FieldValue::Text(id)) => known(id),
        Some(FieldValue::Json(Value::String(id))) => known(id),
        _ => None,
    };
    own.or_else(|| fields.text(LAST).and_then(known)).unwrap_or("panorama")
}

/// The method the dialog remembers from its last OK, when it has one: under `__method`, else under `method`, where
/// the generic dialog before #14207 saved it.
fn remembered(app: &PhotocraftApp) -> Option<&'static str> {
    let saved = saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(super::params::memory_scope(COMMAND)))?;
    saved.text(LAST).and_then(known).or_else(|| saved.text(METHOD).and_then(known))
}

/// An agent's `ui.dialog.set` of the method: one of the two ids, written to both keys so an OK before the next frame
/// remembers it too.
fn set_method(fields: &mut DialogFields, _key: &str, value: Value) -> Result<(), String> {
    let id = value.as_str().and_then(known).ok_or_else(|| format!("method must be one of panorama, stack, not {value}"))?;
    settle(fields, id);
    Ok(())
}

/// Keeps both keys holding the method `id` as text.
fn settle(fields: &mut DialogFields, id: &str) {
    for key in [METHOD, LAST] {
        if fields.get(key) != Some(&FieldValue::Text(id.to_owned())) {
            fields.set(key, FieldValue::Text(id.to_owned()));
        }
    }
}

/// The dialog's rows: the hidden remembered method, the Blend Method group and the two boxes.
pub(crate) fn rows() -> Vec<Param> {
    let options = METHODS.iter().map(|(id, label)| ((*id).to_owned(), Label::from(crate::i18n::t(label).to_string()))).collect();
    vec![
        // The remembered method: never shown, never sent.
        Param::new(LAST, tl!("Blend Method"), ParamKind::radio(options, Some("panorama".into()))).visible_when("__hidden", true),
        Param::custom(METHOD, tl!("Blend Method"), |ui, fields, _| method_group(ui, fields)).full_width().on_set(set_method),
        Param::new(SEAMLESS, tl!("Seamless Tones and Colors"), ParamKind::bool(true)),
        Param::new(FILL, tl!("Content-Aware Fill Transparent Areas"), ParamKind::bool(false)),
    ]
}

/// Opens the dialog on the command's remembered values. The group's value starts at the remembered method, so an OK
/// before the group ever drew still sends it.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = remembered(app).unwrap_or("panorama");
    let fields = DialogFields::from_pairs([
        (METHOD, FieldValue::Text(id.into())),
        (LAST, FieldValue::Text(id.into())),
        (SEAMLESS, FieldValue::Bool(true)),
        (FILL, FieldValue::Bool(false)),
    ]);
    let title = Label::from(tl!("Auto-Blend Layers"));
    let rows = rows();
    super::params::open_param(app, COMMAND, fields, Value::Null, move |fields: &mut DialogFields| {
        ParamDialog::command(COMMAND, title.clone(), rows.clone())
            .values(Bind::bound(fields))
            .alt_resets(false)
            .alert_title(tl!("PhotoCraft"))
            .shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    })
}

/// The Blend Method group: the two radios side by side, each with its picture under it. A press on a picture selects
/// nothing.
fn method_group(ui: &mut egui::Ui, fields: &mut DialogFields) -> egui::Response {
    let current = method(fields);
    settle(fields, current);
    let mut picked = None;
    let group = GroupBox::new(tl!("Blend Method"), None).fill(false).show(ui, |ui, _| {
        let radios = RadioGroup::new(tl!("Blend Method").to_owned(), Bind::given(current.to_owned())).show(ui, |ui, _| {
            Row::new().gap(Gap::Section).show(ui, |ui, _| {
                for (id, label) in METHODS {
                    Stack::new().show(ui, |ui, _| {
                        Radio::new(id.to_owned()).label(crate::i18n::t(label).to_string()).show(ui);
                        picture(ui, id);
                    });
                }
            });
        });
        picked = radios.output.value().and_then(|id| known(id));
    });
    if let Some(id) = picked {
        settle(fields, id);
    }
    group.output.response.clone()
}

/// A landscape frame: a filled rectangle with a hill line, as a photo's thumbnail.
fn frame(painter: &egui::Painter, r: Rect, t: &Tokens) {
    let ink = Stroke::new(1.0, t.icon);
    painter.rect(r, 0.0, t.accent_soft, ink, egui::StrokeKind::Inside);
    let hill = [pos2(r.left() + 2.0, r.bottom() - 4.0), pos2(r.center().x - 2.0, r.top() + r.height() * 0.45), pos2(r.right() - 2.0, r.bottom() - 5.0)];
    painter.line(hill.to_vec(), Stroke::new(1.0, t.text_faint));
}

/// A double-headed arrow from `a` to `b`.
fn double_arrow(painter: &egui::Painter, a: Pos2, b: Pos2, ink: Stroke) {
    painter.arrow(a, b - a, ink);
    painter.arrow(b, a - b, ink);
}

/// The small drawing under a method's radio (look only; it takes no press). Panorama: three overlapping frames side
/// by side with a double-headed arrow under each seam. Stack Images: three stacked frames, an arrow, then one frame
/// with a dot.
fn picture(ui: &mut egui::Ui, id: &str) {
    let (rect, _) = ui.allocate_exact_size(PICTURE, egui::Sense::hover());
    let t = Tokens::get(ui.ctx());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, t.radius_sm, t.field);
    let ink = Stroke::new(1.0, t.icon);
    let size = vec2(30.0, 20.0);
    match id {
        "panorama" => {
            let top = rect.top() + 8.0;
            let lefts = [rect.left() + 14.0, rect.left() + 37.0, rect.left() + 60.0];
            for (k, left) in lefts.iter().enumerate() {
                frame(&painter, Rect::from_min_size(pos2(*left, top + if k == 1 { 2.0 } else { 0.0 }), size), &t);
            }
            // The seams: where each frame overlaps the next.
            let y = rect.bottom() - 9.0;
            for left in &lefts[1..] {
                double_arrow(&painter, pos2(*left - 5.0, y), pos2(*left + 12.0, y), ink);
            }
        }
        _ => {
            let base = pos2(rect.left() + 6.0, rect.top() + 18.0);
            for k in (0..3).rev() {
                let offset = vec2(4.0 * k as f32, -4.0 * k as f32);
                frame(&painter, Rect::from_min_size(base + offset, size), &t);
            }
            let y = base.y + size.y / 2.0;
            painter.arrow(pos2(rect.left() + 49.0, y), vec2(14.0, 0.0), ink);
            let out = Rect::from_min_size(pos2(rect.right() - 6.0 - size.x, base.y), size);
            frame(&painter, out, &t);
            painter.circle_filled(out.center(), 2.5, t.accent);
        }
    }
}

#[cfg(test)]
#[path = "auto_blend_ui_tests.rs"]
mod tests;
