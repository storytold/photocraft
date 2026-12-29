//! The Gradient Fill dialog (#26906): Layer › New Fill Layer › Gradient… and the Layers panel button's Gradient… entry
//! open it in front of creating the layer. The dialog ([`GradientFillDialog`]) holds the values; this module keeps what
//! the app adds to it: the document and the layer it inserts above, the live canvas preview, the new layer as the
//! Layers panel lists it while the dialog is open, and the Gradient Editor a click on the preview opens. OK runs one
//! engine command (`layer.newFillLayer.gradient`), so it is one History step; Cancel changes nothing. Nothing is
//! remembered: every opening starts from the defaults.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::behavior::IconId;
use craft::color_ui::gradient::{ColorStop, GradientStops, OpacityStop};
use craft::draw::ui::gradient::{GradientFillWords, GradientGroup, GradientPalette, GradientRef, GradientStyle, GradientSwatch};
use craft::theme::Srgba;
use craft::ui::buttons::IconButton;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::patterns::presets::PresetState;
use craft::ui::pickers::Select;
use craft::ui::popover::Popover;
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::runtime::keys;
use craft::ui::text::NumberField;
use craft::ui::value_drag::AngleDial;
use photocraft_doc::{DocId, Document, LayerId};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::gradient_ui::stops;
use crate::layer_style::gradient_field::{EditedGradient, GradientEditorDialog};

/// The command OK runs.
pub(crate) const COMMAND: &str = "layer.newFillLayer.gradient";
/// The dialog's key, as automation names it.
const KEY: &str = "gradientFill";
/// The Angle field's range in degrees.
const ANGLE: std::ops::RangeInclusive<f64> = -360.0..=360.0;
/// The Scale field's range in percent.
const SCALE: std::ops::RangeInclusive<f64> = 1.0..=1000.0;
/// The Method list: the command's name and the English label of each entry, in the list's order.
const METHODS: [(&str, &str); 5] = [("perceptual", "Perceptual"), ("linear", "Linear"), ("classic", "Classic"), ("smooth", "Smooth"), ("stripes", "Stripes")];
/// The method every opening starts with.
const DEFAULT_METHOD: &str = "smooth";

/// The values the dialog edits.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Options {
    /// The colour and opacity stops, with the colour midpoints.
    pub(crate) stops: GradientStops,
    pub(crate) style: GradientStyle,
    /// Degrees.
    pub(crate) angle: f64,
    /// Percent.
    pub(crate) scale: f64,
    pub(crate) reverse: bool,
    pub(crate) dither: bool,
    pub(crate) align: bool,
    /// The interpolation method, by the command's name.
    pub(crate) method: String,
    /// The Gradient Editor's Smoothness, in percent.
    pub(crate) smoothness: f64,
}

impl Options {
    /// What every opening shows: the foreground colour `fg` at both ends fading from opaque to transparent, Linear,
    /// 90°, 100 %, Align with layer on, Smooth.
    fn opening(fg: [f32; 4]) -> Self {
        let color = Srgba::rgb(fg[0], fg[1], fg[2]);
        Options {
            stops: GradientStops::with_opacity(
                vec![ColorStop::new(0.0, color), ColorStop::new(1.0, color)],
                vec![OpacityStop::new(0.0, 1.0), OpacityStop::new(1.0, 0.0)],
            ),
            style: GradientStyle::Linear,
            angle: 90.0,
            scale: 100.0,
            reverse: false,
            dither: false,
            align: true,
            method: DEFAULT_METHOD.to_owned(),
            smoothness: f64::from(photocraft_engine::layer_style::DEFAULT_SMOOTHNESS),
        }
    }
}

/// The Gradient Fill dialog: the gradient's preview with the arrow that opens the presets, Style, Angle, Scale,
/// Reverse, Dither, Align with layer and Method, with OK and Cancel. Enter is OK, Escape Cancel. The app previews live
/// from [`current`](Self::current).
pub(crate) struct GradientFillDialog {
    current: Options,
    /// The preset library as the arrow's picker shows it.
    groups: Vec<GradientGroup>,
    palette: PresetState<GradientRef>,
    picker_open: bool,
    /// The tool colours the preview's ramp is sampled with.
    colors: ([f32; 4], [f32; 4]),
    /// A click on the preview asked for the Gradient Editor; the app opens it ([`take`]).
    editor_requested: bool,
    /// Bound to the form's open state, so the host's dialog closes with it.
    open: bool,
}

impl GradientFillDialog {
    fn new(options: Options, groups: Vec<GradientGroup>, colors: ([f32; 4], [f32; 4])) -> Self {
        GradientFillDialog { current: options, groups, palette: PresetState::new(), picker_open: false, colors, editor_requested: false, open: true }
    }

    /// The values the fields show now.
    pub(crate) fn current(&self) -> &Options {
        &self.current
    }

    /// Whether the arrow's preset picker is open.
    #[cfg(test)]
    pub(crate) fn picker_open(&self) -> bool {
        self.picker_open
    }

    /// The stops in the command's grammar: `stops`, `transparency` (percent) and `midpoints`.
    fn stops_fields(&self) -> Value {
        stops::fill_params(&self.current.stops)
    }
}

/// One colour of a `stops` entry: `"#rrggbb"` or `[r, g, b]` / `[r, g, b, a]` in `0..=1`.
fn stop_color(value: &Value) -> Option<Srgba> {
    match value {
        Value::String(hex) => crate::color_picker_ui::parse_hex(hex).map(|[r, g, b]| Srgba::rgb(r, g, b)),
        Value::Array(parts) if (3..=4).contains(&parts.len()) => {
            let part = |i: usize| parts.get(i).and_then(Value::as_f64).filter(|v| (0.0..=1.0).contains(v)).map(|v| v as f32);
            Some(Srgba::new(part(0)?, part(1)?, part(2)?, if parts.len() == 4 { part(3)? } else { 1.0 }))
        }
        _ => None,
    }
}

/// A list of `[location, value]` pairs with every location in `0..=1`, in location order; `None` for anything else.
fn located<T>(value: &Value, read: impl Fn(&Value) -> Option<T>) -> Option<Vec<(f32, T)>> {
    let mut list = value
        .as_array()?
        .iter()
        .map(|entry| {
            let at = entry.get(0)?.as_f64().filter(|t| (0.0..=1.0).contains(t))? as f32;
            Some((at, read(entry.get(1)?)?))
        })
        .collect::<Option<Vec<_>>>()?;
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(list)
}

impl StackDialog for GradientFillDialog {
    type Result = Options;

    fn id(&self) -> DialogId {
        dialog_id(KEY)
    }

    fn key(&self) -> Option<&str> {
        Some(KEY)
    }

    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<Options>> {
        let words = Env::of(ui).words::<GradientFillWords>();
        let GradientFillDialog { current, groups, palette, picker_open, colors, editor_requested, open } = self;
        let form = FormDialog::new(Label::from(tl!("Gradient Fill").to_string()), Bind::bound(&mut *current)).opened(Bind::bound(open));
        let shown = form.show(ui, |ui, _, value| {
            let gradient = tl!("Gradient").to_string();
            Field::new(gradient.clone()).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    // Reverse flips the preview too, as it flips the fill.
                    let sample = stops::sampler(colors.0, colors.1);
                    let reverse = value.reverse;
                    let sampler = move |stops: &GradientStops, at: f32| sample(stops, if reverse { 1.0 - at } else { at });
                    let swatch = GradientSwatch::new(gradient.clone(), &value.stops).sampler(&sampler).show(ui);
                    if swatch.clicked {
                        *editor_requested = true;
                    }
                    let presets = tl!("Gradient presets").to_string();
                    let arrow = IconButton::new(IconId::new("chevron_down"))
                        .label(presets.clone())
                        .tooltip(presets.clone())
                        .popup(PopupKind::Listbox)
                        .expanded(*picker_open)
                        .show(ui);
                    if arrow.clicked() {
                        *picker_open = !*picker_open;
                    }
                    // A click applies the preset at once and the picker stays open; Enter, Escape or a press outside
                    // closes the picker only.
                    // Enter closes the picker, also with the focus on a preset, which takes the key to pick itself again.
                    let entered = *picker_open
                        && keys::pass_events(ui.ctx()).iter().any(|(_, event)| {
                            matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())
                        });
                    let _ = Popover::new(presets.clone(), Bind::bound(&mut *picker_open)).opened_by(&arrow.response).show(ui, |ui, _| {
                        // The palette fills the width it is given: room for a few presets a row and the group names.
                        ui.set_min_width(Env::of(ui).tokens.size.popup_min);
                        let picked = GradientPalette::new(presets.clone(), groups, Bind::bound(&mut *palette)).show(ui).picked;
                        if let Some(GradientRef::Item { group, item, .. }) = picked
                            && let Some(preset) = groups.get(group).and_then(|g| g.items.get(item))
                        {
                            value.stops = preset.stops.clone();
                        }
                    });
                    if entered {
                        *picker_open = false;
                    }
                });
            });
            Field::new(words.style.clone()).show(ui, |ui, _| {
                let styles: Vec<Entry<GradientStyle>> = GradientStyle::ALL.iter().map(|style| Entry::new(*style, style.label(&words))).collect();
                Select::new(words.style.clone(), Bind::bound(&mut value.style), &styles).show(ui);
            });
            Field::new(words.angle.clone()).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    AngleDial::new(Bind::bound(&mut value.angle)).label(words.angle.clone()).show(ui);
                    let mut angle = Some(value.angle);
                    let _ =
                        NumberField::new(words.angle.clone(), Bind::bound(&mut angle)).unit_kind(UnitKind::Degrees).range(ANGLE).commit_decimals(2).show(ui);
                    if let Some(angle) = angle.filter(|v| v.is_finite()) {
                        value.angle = angle.clamp(*ANGLE.start(), *ANGLE.end());
                    }
                });
            });
            Field::new(words.scale.clone()).show(ui, |ui, _| {
                let mut scale = Some(value.scale);
                let _ = NumberField::new(words.scale.clone(), Bind::bound(&mut scale)).range(SCALE).whole_only(true).unit("%").popup_slider(SCALE).show(ui);
                if let Some(scale) = scale.filter(|v| v.is_finite()) {
                    value.scale = scale.round().clamp(*SCALE.start(), *SCALE.end());
                }
            });
            Row::new().show(ui, |ui, _| {
                Checkbox::new(Bind::bound(&mut value.reverse)).label(words.reverse.clone()).show(ui);
                Checkbox::new(Bind::bound(&mut value.dither)).label(words.dither.clone()).show(ui);
            });
            Checkbox::new(Bind::bound(&mut value.align)).label(words.align.clone()).show(ui);
            let method = tl!("Method").to_string();
            Field::new(method.clone()).show(ui, |ui, _| {
                let methods: Vec<Entry<String>> = METHODS.iter().map(|(id, label)| Entry::new((*id).to_owned(), tl!(label).to_owned())).collect();
                Select::new(method.clone(), Bind::bound(&mut value.method), &methods).show(ui);
            });
            true
        });
        match (shown.accepted, shown.closed) {
            (Some(options), _) => Some(DialogResult::Ok(options)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    /// Answers the current values, as OK does.
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Options> {
        Some(self.current.clone())
    }

    /// `stops`, `transparency` and `midpoints` in the command's grammar, `style`, `angle`, `scale`, `reverse`,
    /// `dither`, `align`, `method` and `smoothness`.
    fn json_fields(&self) -> Option<Value> {
        let o = &self.current;
        let mut fields = self.stops_fields();
        for (key, value) in [
            ("style", json!(stops::style_name(o.style))),
            ("angle", json!(o.angle)),
            ("scale", json!(o.scale)),
            ("reverse", json!(o.reverse)),
            ("dither", json!(o.dither)),
            ("align", json!(o.align)),
            ("method", json!(o.method)),
            ("smoothness", json!(o.smoothness)),
        ] {
            fields[key] = value;
        }
        Some(fields)
    }

    /// Sets a field as its control does. `preset` takes the name of a gradient in the presets and applies it, as a
    /// click in the picker; `stops` takes `[[location, "#rrggbb" | [r, g, b] | [r, g, b, a]], …]` (two or more), `transparency`
    /// `[[location, percent], …]` (an empty list is opaque) and `midpoints` one share per segment between the colour
    /// stops. A number outside its field's range is refused.
    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        let o = &mut self.current;
        match field {
            "preset" => {
                let name = value.as_str().ok_or_else(rejects)?;
                let preset = self.groups.iter().flat_map(|g| &g.items).find(|item| item.name == name).ok_or_else(rejects)?;
                o.stops = preset.stops.clone();
            }
            "stops" => {
                let colors = located(&value, stop_color).filter(|list| list.len() >= 2).ok_or_else(rejects)?;
                o.stops.color = colors.into_iter().map(|(at, color)| ColorStop::new(at, color)).collect();
            }
            "transparency" => {
                let list = located(&value, |v| v.as_f64().filter(|p| (0.0..=100.0).contains(p))).filter(|list| list.len() != 1).ok_or_else(rejects)?;
                o.stops.opacity = list.into_iter().map(|(at, percent)| OpacityStop::new(at, (percent / 100.0) as f32)).collect();
            }
            "midpoints" => {
                let segments = o.stops.color.len().saturating_sub(1);
                let shares: Vec<f32> = value
                    .as_array()
                    .filter(|list| list.len() == segments)
                    .and_then(|list| list.iter().map(|m| m.as_f64().filter(|m| (0.05..=0.95).contains(m)).map(|m| m as f32)).collect())
                    .ok_or_else(rejects)?;
                for (stop, share) in o.stops.color.iter_mut().zip(shares) {
                    *stop = stop.with_midpoint(share);
                }
            }
            "style" => {
                let name = value.as_str().ok_or_else(rejects)?;
                o.style = GradientStyle::ALL.into_iter().find(|style| stops::style_name(*style) == name).ok_or_else(rejects)?;
            }
            "angle" => o.angle = value.as_f64().filter(|v| ANGLE.contains(v)).ok_or_else(rejects)?,
            "scale" => o.scale = value.as_f64().filter(|v| SCALE.contains(v)).ok_or_else(rejects)?.round(),
            "reverse" => o.reverse = value.as_bool().ok_or_else(rejects)?,
            "dither" => o.dither = value.as_bool().ok_or_else(rejects)?,
            "align" => o.align = value.as_bool().ok_or_else(rejects)?,
            "method" => {
                let name = value.as_str().filter(|name| METHODS.iter().any(|(id, _)| id == name)).ok_or_else(rejects)?;
                o.method = name.to_owned();
            }
            "smoothness" => o.smoothness = value.as_f64().filter(|v| (0.0..=100.0).contains(v)).ok_or_else(rejects)?,
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// The app's Gradient Fill state: the open counter and the session of the open dialog.
#[derive(Default)]
pub(crate) struct State {
    opens: u64,
    session: Option<Session>,
}

/// The open dialog's context. The dialog's id is fixed, so `serial` tells one opening from the next.
struct Session {
    serial: u64,
    document: DocId,
    /// The active layer when the dialog opened (`None` with none): the command inserts above it, so a later layer
    /// change must not silently move the insertion point.
    insert: Option<LayerId>,
    opened: Options,
    preview: Option<Preview>,
    /// The values whose preview failed, so they are not previewed again on every pass.
    failed: Option<PreviewKey>,
    /// The Gradient Editor open over the dialog, and what the dialog held when it opened (Cancel puts it back).
    editor: Option<(DialogId, EditedGradient)>,
}

/// What a preview is built from: the document, its revision, the dialog's opening, the params OK would send and the
/// tool colours the command reads.
type PreviewKey = (DocId, u64, u64, Value, [u32; 8]);

/// The document as OK would leave it. Nothing reaches the session or its history before OK.
struct Preview {
    key: PreviewKey,
    /// The document with the new layer, not converted for display.
    doc: Arc<Document>,
    /// The new layer.
    layer: LayerId,
    /// The document as the canvas shows it and its cache key, built when the canvas first asks.
    shown: Option<(Arc<Document>, u64)>,
}

/// The new layer as the Layers panel lists it while the dialog is open.
pub(crate) struct Listed<'a> {
    /// The document with the new layer.
    pub(crate) doc: &'a Arc<Document>,
    /// The new layer.
    pub(crate) layer: LayerId,
}

/// Layer › New Fill Layer › Gradient… and the Layers panel button's Gradient…: the dialog in front of creating the
/// layer. Every opening starts from the defaults, with the gradient of the current foreground colour.
pub(crate) fn open_new(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    if let Some(Err(why)) = photocraft_engine::commands::find(COMMAND).map(|c| (c.enabled)(&app.session)) {
        return Err(why);
    }
    let st = app.session.active().ok_or("no document open")?;
    let (document, insert) = (st.doc.id, st.active_layer);
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let options = Options::opening(fg);
    let groups = crate::shape_gradient_ui::ShapeGradients::groups_of(&app.session.presets().gradients, fg, bg);
    app.gradient_fill.opens += 1;
    let serial = app.gradient_fill.opens;
    let id = app.framework.dialogs.open(GradientFillDialog::new(options.clone(), groups, (fg, bg)));
    app.gradient_fill.session = Some(Session { serial, document, insert, opened: options, preview: None, failed: None, editor: None });
    refresh(app);
    Ok(id)
}

/// The command's params for `options`: only the values that differ from the ones the dialog opened with, so OK on an
/// untouched dialog makes the layer the command makes without parameters. A changed gradient goes with the method
/// and Smoothness the dialog shows, which the command would otherwise choose itself.
fn params(app: &PhotocraftApp, session: &Session, options: &Options) -> Value {
    let o = &session.opened;
    let mut p = serde_json::Map::new();
    let gradient = options.stops != o.stops;
    if gradient && let Value::Object(stops) = stops::fill_params(&options.stops) {
        p.extend(stops);
    }
    // The method and Smoothness go together: the command starts from Classic at 0 % when it is given only one.
    if gradient || options.method != o.method || options.smoothness != o.smoothness {
        p.insert("method".into(), json!(options.method));
        p.insert("smoothness".into(), json!(options.smoothness));
    }
    if options.style != o.style {
        p.insert("style".into(), json!(stops::style_name(options.style)));
    }
    if options.angle != o.angle {
        p.insert("angle".into(), json!(options.angle));
    }
    if options.scale != o.scale {
        p.insert("scale".into(), json!(options.scale));
    }
    if options.reverse != o.reverse {
        p.insert("reverse".into(), json!(options.reverse));
    }
    if options.dither != o.dither {
        p.insert("dither".into(), json!(options.dither));
    }
    if options.align != o.align {
        p.insert("align".into(), json!(options.align));
    }
    // A new fill layer is masked by the path selected in the Paths panel, as when the command runs from the menu.
    crate::vector_ui::with_active_path(app, COMMAND, Value::Object(p))
}

/// The dialog's target document is still the active one and its insertion layer the active layer.
fn context_ok(app: &PhotocraftApp, session: &Session) -> bool {
    app.session.active().is_some_and(|st| st.doc.id == session.document && st.active_layer == session.insert)
}

/// What the preview of the dialog's current values is built from; `None` with no dialog, or while the document or the
/// insertion layer moved.
fn preview_key(app: &PhotocraftApp) -> Option<PreviewKey> {
    let session = app.gradient_fill.session.as_ref()?;
    if !context_ok(app, session) {
        return None;
    }
    let options = app.framework.dialogs.get::<GradientFillDialog>()?.current();
    let st = app.session.active()?;
    let tools = &app.session.tools;
    let mut colors = [0; 8];
    for (bits, c) in colors.iter_mut().zip(tools.foreground.iter().chain(&tools.background)) {
        *bits = c.to_bits();
    }
    Some((st.doc.id, st.revision, session.serial, params(app, session, options), colors))
}

/// The kept preview, while it is of the dialog's current values.
fn current_preview(app: &PhotocraftApp) -> Option<&Preview> {
    let key = preview_key(app)?;
    app.gradient_fill.session.as_ref()?.preview.as_ref().filter(|p| p.key == key)
}

/// Builds the preview again when the dialog's values, the document or the insertion layer changed since it was built.
/// Runs after every host pass ([`take`]) and when the dialog opens, so the panels and the canvas read it as they draw.
fn refresh(app: &mut PhotocraftApp) {
    if current_preview(app).is_some() {
        return;
    }
    // With no dialog, or while the document or the insertion layer moved, nothing is previewed.
    let Some(key) = preview_key(app) else { return };
    if app.gradient_fill.session.as_ref().is_some_and(|s| s.failed.as_ref() == Some(&key)) {
        return;
    }
    // Values the command refuses preview nothing; OK reports them.
    let built = photocraft_engine::gradient_fill_cmds::preview_new_gradient_fill(&app.session, &key.3).ok();
    if let Some(session) = app.gradient_fill.session.as_mut() {
        match built {
            Some((doc, layer)) => {
                session.failed = None;
                session.preview = Some(Preview { key, doc: Arc::new(doc), layer, shown: None });
            }
            None => {
                session.failed = Some(key);
                session.preview = None;
            }
        }
    }
    // The canvas and the Layers panel may have drawn before the dialog in this frame: they follow in the next one.
    app.ctx().request_repaint();
}

/// The new layer as the Layers panel lists it while the dialog is open: `None` with no dialog and while the kept
/// preview is not of the dialog's current values (the panel then shows the document as it is).
pub(crate) fn listed(app: &PhotocraftApp) -> Option<Listed<'_>> {
    current_preview(app).map(|p| Listed { doc: &p.doc, layer: p.layer })
}

/// What the Layers panel shows of the listing, for its version (`region_versions::panel`): the listing is built,
/// replaced and dropped with no command and no input to the panel. `None` once Cancel or OK ends the dialog.
pub(crate) fn panel_key(app: &PhotocraftApp) -> Option<(u64, String, [u32; 8], u64)> {
    let p = current_preview(app)?;
    Some((p.key.2, p.key.3.to_string(), p.key.4, p.layer.0))
}

/// What the canvas shows of the preview, for its version (`region_versions::canvas`): the dialog's fields change with
/// no command and no input to the canvas.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<(u64, String, [u32; 8])> {
    // From the values, not the built preview: the canvas runs again for values it has not previewed yet.
    let key = preview_key(app)?;
    Some((key.2, key.3.to_string(), key.4))
}

/// The canvas preview while the dialog is open: the document as OK would leave it.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    if app.session.active_index() != Some(idx) {
        return None;
    }
    // A value that changed since the last host pass (a tool colour, the document) is previewed as the canvas asks.
    refresh(app);
    let key = preview_key(app)?;
    let preview = app.gradient_fill.session.as_mut()?.preview.as_mut().filter(|p| p.key == key)?;
    if preview.shown.is_none() {
        // The serial keeps a reopened dialog at the same revision from reusing an old preview's pixels in the canvas caches.
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (key.0.0, key.1, key.2, key.3.to_string(), key.4).hash(&mut hash);
        let cache = (1 << 48) | (hash.finish() & ((1 << 36) - 1));
        let shown = photocraft_engine::mode_cmds::display_document(&preview.doc).map_or_else(|| preview.doc.clone(), Arc::new);
        preview.shown = Some((shown, cache));
    }
    preview.shown.clone()
}

/// A click on the dialog's preview: the Gradient Editor opens over it, on the dialog's gradient.
fn open_editor(app: &mut PhotocraftApp) {
    let Some(dialog) = app.framework.dialogs.get_mut::<GradientFillDialog>() else { return };
    if !std::mem::take(&mut dialog.editor_requested) || app.gradient_fill.session.as_ref().is_none_or(|s| s.editor.is_some()) {
        return;
    }
    dialog.picker_open = false;
    let initial = EditedGradient { stops: dialog.current.stops.clone(), smoothness: dialog.current.smoothness };
    let id = app.framework.dialogs.open_child(GradientEditorDialog::new(initial.clone()), dialog_id(KEY));
    if let Some(session) = app.gradient_fill.session.as_mut() {
        session.editor = Some((id, initial));
    }
}

/// Once per pass: while the Gradient Editor is open the dialog shows its gradient (the preview follows); when it is
/// gone, OK keeps its gradient and Cancel puts back what the dialog held when the editor opened.
fn editor_answered(app: &mut PhotocraftApp) {
    let Some((id, initial)) = app.gradient_fill.session.as_ref().and_then(|s| s.editor.clone()) else { return };
    let edited = match app.framework.dialogs.get_by_id::<GradientEditorDialog>(id) {
        Some(open) => open.current().clone(),
        None => {
            if let Some(session) = app.gradient_fill.session.as_mut() {
                session.editor = None;
            }
            match app.framework.dialogs.take_by_id::<GradientEditorDialog>(id) {
                Some(DialogResult::Ok(edited)) => edited,
                _ => initial,
            }
        }
    };
    if let Some(dialog) = app.framework.dialogs.get_mut::<GradientFillDialog>()
        && (dialog.current.stops != edited.stops || dialog.current.smoothness != edited.smoothness)
    {
        dialog.current.stops = edited.stops;
        dialog.current.smoothness = edited.smoothness;
    }
}

/// The host's result of the Gradient Fill dialog: Cancel drops the session, OK commits it.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    editor_answered(app);
    open_editor(app);
    let Some(result) = app.framework.dialogs.take::<GradientFillDialog>() else {
        if !app.framework.dialogs.is_open::<GradientFillDialog>() {
            app.gradient_fill.session = None;
        }
        refresh(app);
        return;
    };
    let session = app.gradient_fill.session.take();
    // A Gradient Editor still open over the dialog ends with it.
    if let Some((editor, _)) = session.as_ref().and_then(|s| s.editor.as_ref()) {
        app.framework.dialogs.close_by_id(*editor);
        drop(app.framework.dialogs.take_by_id::<GradientEditorDialog>(*editor));
    }
    if let DialogResult::Ok(options) = result
        && let Some(session) = session
        && let Err(why) = commit(app, &session, &options)
    {
        app.ui.status = why;
        app.ui.status_error = true;
    }
}

/// OK: one engine command. A stale document or insertion layer never receives the layer.
fn commit(app: &mut PhotocraftApp, session: &Session, options: &Options) -> Result<(), String> {
    if !app.session.active().is_some_and(|st| st.doc.id == session.document) {
        return Err(tl!("The target document is no longer active").to_string());
    }
    if !context_ok(app, session) {
        return Err(tl!("The layer the new fill would go above changed; open Gradient Fill again").to_string());
    }
    let params = params(app, session, options);
    app.run(COMMAND, params).map(|_| ())
}

#[cfg(test)]
#[path = "gradient_fill_dialog_tests.rs"]
mod gradient_fill_dialog_tests;
