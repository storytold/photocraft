//! The Move tool's Align and Distribute controls (Photoshop shows them whenever the Move tool is
//! active; they enable once enough layers are selected). The framework's `AlignBar` lays out the
//! buttons and the panel of icons More opens; each fired `AlignAction` runs the matching `layer.align.*` /
//! `layer.distribute.*` command through the app's command sources ([`run_fired`]), the aligns with
//! Align To ([`align_params`], #10337). Align To follows the bar, then the gear with the Move tool's
//! three hover and group toggles (#11381).

use craft::behavior::IconId;
use craft::ui::bars::{AlignAction, AlignBar};
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Bind, Entry, MemoProps, MemoView, Props as _, Show as _, ShowContainer as _, TooltipSpec, Trigger};
use craft::ui::menu::Menu;
use craft::ui::pickers::Select;
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::sections::Section;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Every align and distribute action, once.
fn all() -> impl Iterator<Item = AlignAction> {
    AlignAction::ALIGN.into_iter().chain(AlignAction::DISTRIBUTE)
}

/// The engine command an action runs.
pub(crate) fn command_id(action: AlignAction) -> Option<&'static str> {
    match action {
        AlignAction::AlignLeftEdges => Some("layer.align.leftEdges"),
        AlignAction::AlignHorizontalCenters => Some("layer.align.horizontalCenters"),
        AlignAction::AlignRightEdges => Some("layer.align.rightEdges"),
        AlignAction::AlignTopEdges => Some("layer.align.topEdges"),
        AlignAction::AlignVerticalCenters => Some("layer.align.verticalCenters"),
        AlignAction::AlignBottomEdges => Some("layer.align.bottomEdges"),
        AlignAction::DistributeTopEdges => Some("layer.distribute.topEdges"),
        AlignAction::DistributeVerticalCenters => Some("layer.distribute.verticalCenters"),
        AlignAction::DistributeBottomEdges => Some("layer.distribute.bottomEdges"),
        AlignAction::DistributeLeftEdges => Some("layer.distribute.leftEdges"),
        AlignAction::DistributeHorizontalCenters => Some("layer.distribute.horizontalCenters"),
        AlignAction::DistributeRightEdges => Some("layer.distribute.rightEdges"),
        AlignAction::DistributeHorizontally => Some("layer.distribute.horizontally"),
        AlignAction::DistributeVertically => Some("layer.distribute.vertically"),
        // `AlignAction` is `#[non_exhaustive]`; `all()` yields only the actions listed above, and a later one has no engine command here.
        _ => None,
    }
}

/// The parameters a command is run with: the aligns get Align To ([`align_params`]), the distributes none.
fn params_of(app: &PhotocraftApp, id: &str) -> Value {
    if id.starts_with("layer.align.") { align_params(app) } else { json!({}) }
}

/// The enabled state of every action: the session's, as the Layer menu reads it, for the parameters the action would
/// run with, so Align To Canvas enables the aligns for one selected layer, as the engine accepts that run.
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    all()
        .map(|action| {
            (
                CommandRef::new(action.id()),
                CommandState::new().enabled(command_id(action).is_some_and(|id| app.session.is_enabled_with(id, &params_of(app, id)))),
            )
        })
        .collect()
}

/// [`command_states`], derived from what the rules read and the Align To the aligns run with.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let to_canvas = align_params(app) != json!({});
    crate::app::framework::derived_states(app, name, &(crate::menus::facts::RuleFacts::of(app), to_canvas), || command_states(app))
}

/// Runs a fired `AlignAction`. False when `command` is not one of them. The context is the
/// command-source shape's; these commands need none.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(action) = AlignAction::from_ref(command) else { return false };
    let Some(id) = command_id(action) else { return false };
    if let Err(e) = app.run(id, params_of(app, id)) {
        app.ui.status = e;
    }
    true
}

/// Whether the active document has artboards. The reference application greys Align To out
/// there, showing Selection, and viewing such a document turns the setting back to Selection.
fn align_to_off(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.has_artboards())
}

/// Align To as the reference application keeps it: Selection whenever the active document has
/// artboards (#10337).
pub(crate) fn sync_align_to(app: &mut PhotocraftApp) {
    // Written only when it changes, so an idle frame leaves the tool options' revision alone.
    if app.ui.tool_options.move_align_to_canvas && align_to_off(app) {
        app.ui.tool_options.move_align_to_canvas = false;
    }
}

/// The parameters of a `layer.align.*` run from the Move tool or Properties: Align To Canvas
/// sends `to: canvas`; Selection leaves the engine's own choice (the selection's bounds, else the
/// layers', a lone layer's canvas or artboard) (#10337).
pub(crate) fn align_params(app: &PhotocraftApp) -> Value {
    if app.ui.tool_options.move_align_to_canvas && !align_to_off(app) { json!({"to": "canvas"}) } else { json!({}) }
}

/// Align To: Selection or Canvas, as a drop-down, greyed out at Selection in a document with
/// artboards. The caller shows its label (the Move bar beside it, Properties as a field).
pub(crate) fn align_to(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    sync_align_to(app);
    let on = !align_to_off(app);
    let entries = [Entry::new(false, tl!("Selection").to_string()), Entry::new(true, tl!("Canvas").to_string())];
    let picked = Select::new(tl!("Align To"), Bind::given(app.ui.tool_options.move_align_to_canvas), &entries).enabled(on).show(ui).events.committed().copied();
    if let Some(canvas) = picked.filter(|&c| c != app.ui.tool_options.move_align_to_canvas) {
        app.ui.tool_options.move_align_to_canvas = canvas;
    }
}

/// An action's icon and the name its button and tooltip carry, as the bar words it.
fn button_words(action: AlignAction) -> (&'static str, &'static str) {
    match action {
        AlignAction::AlignLeftEdges => ("align_edge_left", "Align left edges"),
        AlignAction::AlignHorizontalCenters => ("align_edge_hcenter", "Align horizontal centers"),
        AlignAction::AlignRightEdges => ("align_edge_right", "Align right edges"),
        AlignAction::AlignTopEdges => ("align_edge_top", "Align top edges"),
        AlignAction::AlignVerticalCenters => ("align_edge_vcenter", "Align vertical centers"),
        AlignAction::AlignBottomEdges => ("align_edge_bottom", "Align bottom edges"),
        AlignAction::DistributeTopEdges => ("distribute_top", "Distribute top edges"),
        AlignAction::DistributeVerticalCenters => ("distribute_vcenter", "Distribute vertical centers"),
        AlignAction::DistributeBottomEdges => ("distribute_bottom", "Distribute bottom edges"),
        AlignAction::DistributeLeftEdges => ("distribute_left", "Distribute left edges"),
        AlignAction::DistributeHorizontalCenters => ("distribute_hcenter", "Distribute horizontal centers"),
        AlignAction::DistributeRightEdges => ("distribute_right", "Distribute right edges"),
        AlignAction::DistributeHorizontally => ("distribute_horizontal", "Distribute horizontally"),
        AlignAction::DistributeVertically => ("distribute_vertical", "Distribute vertically"),
        // `AlignAction` is `#[non_exhaustive]`; `all()` yields only the actions above.
        _ => ("", ""),
    }
}

/// The Properties panel's Align and Distribute controls (#31334): the six align buttons in a row of their own, then a
/// foldable Distribute part with the six edge and centre distributes and a Spacing group (vertical, then horizontal).
/// The buttons are enabled as their commands are ([`source_states`]) and run through the same command source as the
/// Move tool's bar ([`run_fired`]). Folding Distribute leaves the section open; its state is the section's own, kept
/// while the whole section is folded and whichever layer or document the panel shows.
pub(crate) fn rows(app: &PhotocraftApp, ui: &mut egui::Ui) {
    let states = source_states(app, "align");
    let button = |ui: &mut egui::Ui, action: AlignAction| {
        let (icon, label) = button_words(action);
        let command = CommandRef::new(action.id());
        let enabled = states.iter().any(|(c, state)| *c == command && state.is_enabled());
        IconButton::command(IconId::new(icon), command).enabled(enabled).label(tl!(label)).tooltip(TooltipSpec::new(tl!(label).to_string())).show(ui);
    };
    ui.horizontal_wrapped(|ui| AlignAction::ALIGN.into_iter().for_each(|action| button(ui, action)));
    // Its state is kept under one key for every Properties target, as the section around it is: the inspector scopes
    // widget ids by the target (document, active layer, mask), which would open Distribute again on each change.
    let key = egui::Id::unique("properties.align_and_distribute.distribute.open");
    let mut open = ui.ctx().data(|data| data.get_temp(key)).unwrap_or(true);
    Section::new(tl!("Distribute")).level(1).id_salt("distribute").open(Bind::bound(&mut open)).show(ui, |ui, _| {
        ui.horizontal_wrapped(|ui| AlignAction::DISTRIBUTE[..6].iter().for_each(|action| button(ui, *action)));
        Section::fixed(tl!("Spacing")).level(2).id_salt("spacing").show(ui, |ui, _| {
            ui.horizontal_wrapped(|ui| {
                [AlignAction::DistributeVertically, AlignAction::DistributeHorizontally].into_iter().for_each(|action| button(ui, action))
            });
        });
    });
    ui.ctx().data_mut(|data| data.insert_temp(key, open));
}

/// The bar, Align To, then the gear.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    bar(app, ui);
    ui.label(tl!("Align To"));
    align_to(app, ui);
    gear(app, ui);
}

/// The align bar's props: the enabled state of each of its actions, the language and the settings revision, which
/// are all it shows (the open More panel is an overlay, and input on the bar runs it).
#[derive(MemoProps)]
struct BarKey {
    enabled: Vec<bool>,
    language: &'static str,
    settings: u64,
}

/// The framework's align bar, as a memoized view keyed by what it shows ([`BarKey`]): a command that changes none of
/// its actions' states (a layer's opacity) replays it while the options bar or the Properties panel around it runs.
pub(crate) fn bar(app: &PhotocraftApp, ui: &mut egui::Ui) {
    let enabled = source_states(app, "align").iter().map(|(_, state)| state.is_enabled()).collect();
    let key = BarKey { enabled, language: crate::i18n::current().code(), settings: app.session.prefs.settings_rev() };
    let _ = MemoView::new("photocraft.alignBar", key, |_: &mut BarKey, ui: &mut egui::Ui| {
        AlignBar::new().show(ui);
    })
    .show(ui);
}

/// A row of the gear menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum GearOption {
    HoverBounds,
    ExpandGroup,
    LayersHoverBounds,
}

/// The gear after the bar: a menu of the Move tool's three check items, all on by default and
/// saved with the tool options.
fn gear(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let label = tl!("Options").to_string();
    let button = IconButton::new(IconId::new("settings")).label(label.clone()).popup(PopupKind::Menu).show(ui);
    let o = &app.ui.tool_options;
    let entries = [
        Entry::new(GearOption::HoverBounds, tl!("Show layer bounds on hover").to_string()).checked(o.move_show_hover_bounds),
        Entry::new(GearOption::ExpandGroup, tl!("Expand layer group on click").to_string()).checked(o.move_expand_group_on_click),
        Entry::new(GearOption::LayersHoverBounds, tl!("Show hover bounds from Layers").to_string()).checked(o.move_show_layers_hover_bounds),
    ];
    let o = match Menu::new(label).opened_by(&button, Trigger::Press).pick(ui, &entries).picked {
        Some(picked) => picked,
        None => return,
    };
    let options = &mut app.ui.tool_options;
    match o {
        GearOption::HoverBounds => options.move_show_hover_bounds = !options.move_show_hover_bounds,
        GearOption::ExpandGroup => options.move_expand_group_on_click = !options.move_expand_group_on_click,
        GearOption::LayersHoverBounds => options.move_show_layers_hover_bounds = !options.move_show_layers_hover_bounds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_align_action_runs_a_live_command() {
        let specs = photocraft_engine::command_specs();
        let mut count = 0;
        for action in all() {
            let id = command_id(action).expect("an engine command");
            assert!(specs.iter().any(|c| c.id == id), "{id} is not a command");
            count += 1;
        }
        assert_eq!(count, 14);
    }

    /// Two 20-pixel squares at x 40 and 90 on a 200 × 120 canvas, both layers selected.
    fn two_squares() -> (Box<PhotocraftApp>, Vec<u64>) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
        let mut ids = Vec::new();
        for x in [40, 90] {
            ids.push(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
            app.run("select.rect", json!({"x": x, "y": 30, "width": 20, "height": 20})).unwrap();
            app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
        }
        app.run("layer.select", json!({"layer": ids[0], "mode": "add"})).unwrap();
        (app, ids)
    }

    fn lefts(app: &PhotocraftApp, ids: &[u64]) -> Vec<i32> {
        let st = app.session.active().unwrap();
        ids.iter().map(|&id| st.doc.layer(photocraft_doc::LayerId(id)).and_then(|l| l.surface()).unwrap().content_bounds().x0).collect()
    }

    fn align_left(app: &mut PhotocraftApp) {
        assert!(run_fired(app, &egui::Context::default(), &CommandRef::new(AlignAction::AlignLeftEdges.id())));
    }

    /// #10337: with Align To Canvas the bar's aligns (and Properties', the same commands) align
    /// the selected layers to the canvas; Selection, the default, aligns them to each other.
    #[test]
    fn align_to_canvas_sends_the_aligns_to_the_canvas() {
        for canvas in [false, true] {
            let (mut app, ids) = two_squares();
            app.ui.tool_options.move_align_to_canvas = canvas;
            align_left(&mut app);
            assert_eq!(lefts(&app, &ids), if canvas { [0, 0] } else { [40, 40] }, "Align To Canvas: {canvas}");
        }
    }

    /// The distributes take no Align To, with Canvas set; the aligns do.
    #[test]
    fn the_distributes_are_sent_no_align_to() {
        let (mut app, _) = two_squares();
        app.ui.tool_options.move_align_to_canvas = true;
        for action in all() {
            let id = command_id(action).expect("an engine command");
            let expected = if id.starts_with("layer.align.") { json!({"to": "canvas"}) } else { json!({}) };
            assert_eq!(params_of(&app, id), expected, "{id}");
        }
    }

    /// #10337: with Align To Canvas one selected layer enables the aligns, as the engine accepts that run, and aligns to
    /// the canvas; with Selection the same layer greys them.
    #[test]
    fn align_to_canvas_enables_the_aligns_for_one_layer() {
        let (mut app, ids) = two_squares();
        app.run("layer.select", json!({"layer": ids[1]})).unwrap();
        let enabled = |app: &PhotocraftApp| {
            command_states(app).iter().find(|(c, _)| *c == CommandRef::new(AlignAction::AlignLeftEdges.id())).map(|(_, s)| s.is_enabled()).unwrap()
        };
        assert!(!enabled(&app), "Selection: one layer without a selection has nothing to align to");
        app.ui.tool_options.move_align_to_canvas = true;
        assert!(enabled(&app), "Canvas: one layer aligns to the canvas");
        // A position-locked layer greys them again, as the command would refuse it.
        app.run("layer.lockLayers", json!({"position": true})).unwrap();
        assert!(!enabled(&app), "Canvas: a position-locked layer has the aligns greyed");
        app.run("layer.lockLayers", json!({"position": false})).unwrap();
        assert!(enabled(&app), "Canvas: unlocked again");
        align_left(&mut app);
        assert_eq!(lefts(&app, &ids[1..]), [0]);
    }

    /// #10337, as measured in the reference application: in a document with artboards Align To is
    /// Selection, so the aligns align the selected layers to each other, and a Canvas setting turns
    /// back to Selection.
    #[test]
    fn align_to_is_selection_in_a_document_with_artboards() {
        let (mut app, ids) = two_squares();
        app.run("layer.new.artboardFromLayers", json!({})).unwrap();
        app.run("layer.select", json!({"layer": ids[0]})).unwrap();
        app.run("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
        let first = lefts(&app, &ids)[0];
        assert!(first > 0, "the layers sit away from the canvas edge: {first}");
        app.ui.tool_options.move_align_to_canvas = true;
        assert_eq!(align_params(&app), json!({}), "Canvas is not sent with artboards");
        sync_align_to(&mut app);
        assert!(!app.ui.tool_options.move_align_to_canvas, "Align To turns back to Selection");
        align_left(&mut app);
        assert_eq!(lefts(&app, &ids), [first, first], "aligned to each other, not to the canvas");
    }
}
