//! Right-click menus on a Smart Filter row, the Smart Filters header and the filter mask thumbnail.
//! The right-click makes the smart object the active layer and picks the row, as a right-click on a
//! layer row selects it; each mutating row is then one engine command on that layer, enabled as the
//! engine admits it there. The panel lists the last filter first, so with two filters the lower
//! row is panel row 1 and the first filter applied.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent, MenuTarget};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use photocraft_doc::{LayerContent, LayerId, SmartObject};
use photocraft_engine::Session;
use serde_json::json;

use super::apply_layers_events;
use crate::PhotocraftApp;
use craft::ui::contract::Entry;

use crate::panels::layers_tree::{self, PhotoLayers, row_menu};

const BLUR: &str = "filter.blur.gaussianBlur";
const OFFSET: &str = "filter.other.offset";
/// Two filters: the panel shows the last one on row 0, so the lower row is this one.
const LOWER: usize = 1;
const UPPER: usize = 0;

/// A smart object with a black square, Gaussian Blur then Offset, under an active empty layer.
fn stack() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 24})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    app.run("filter.other.offset", json!({"horizontal": 6})).unwrap();
    let smart = active_id(&app);
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    (app, smart)
}

/// The same square, one blur applied while a selection is active, so the filter mask exists.
fn masked() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 24})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let smart = active_id(&app);
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    (app, smart)
}

/// One blur and no selection, so there is no filter mask, and the smart object stays active.
fn bare() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 48, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 24})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let smart = active_id(&app);
    (app, smart)
}

fn active_id(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn smart(app: &PhotocraftApp, id: LayerId) -> SmartObject {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        other => panic!("expected a smart object, got {}", other.kind_name()),
    }
}

fn commands(sm: &SmartObject) -> Vec<String> {
    sm.smart_filters.iter().map(|f| f.command.clone()).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn pixels(app: &PhotocraftApp) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&app.session.active().unwrap().doc).px.clone()
}

fn picked(app: &PhotocraftApp) -> Option<(u64, Option<usize>)> {
    let doc = app.session.active().unwrap().doc.id;
    app.smart_filter_picks.get(&doc).copied()
}

fn filter_target(id: LayerId, row: Option<usize>) -> MenuTarget<LayerId> {
    MenuTarget::new(Some(LayerRowKey::Filters(id, row)))
}

fn mask_target(id: LayerId) -> MenuTarget<LayerId> {
    let mut t = MenuTarget::new(Some(LayerRowKey::Filters(id, None)));
    t.part = Some(LayerPart::FilterMask);
    t
}

/// The menu the panel builds at `target` this pass.
fn entries(app: &PhotocraftApp, target: &MenuTarget<LayerId>) -> Vec<Entry<String>> {
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    row_menu(app, &tree, target)
}

/// What a right-click on `target` does in the panel's pass: the panel selects a layer that isn't
/// selected (picking the Smart Filter row), builds the menu, applies the pass's events, and the
/// pass's end takes where the menu opened ([`crate::smart_ui::after_pass`]).
fn right_click(app: &mut PhotocraftApp, target: &MenuTarget<LayerId>) {
    let key = target.row.clone().expect("a row");
    let id = *key.layer();
    let ctx = app.ctx().clone();
    let _ = entries(app, target);
    if !app.session.active().unwrap().selected_layers().contains(&id) {
        apply_layers_events(app, &ctx, vec![LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![id]), None).on_row(&key))]);
    }
    crate::smart_ui::after_pass(app, &ctx, true);
}

/// A later panel pass with no right-click: the panel still builds the menu for its last target,
/// open or closed, as it does on every pass.
fn later_pass(app: &mut PhotocraftApp, target: &MenuTarget<LayerId>) {
    let ctx = app.ctx().clone();
    let _ = entries(app, target);
    crate::smart_ui::after_pass(app, &ctx, false);
}

/// `(action, engine index, enabled, checked)`. `index` is `None` on the header.
type FilterRow = (String, Option<usize>, bool, bool);

/// A filter row menu's entries once it is open; `None` is a separator.
fn filter_menu(app: &mut PhotocraftApp, id: LayerId, row: Option<usize>) -> Vec<Option<FilterRow>> {
    right_click(app, &filter_target(id, row));
    entries(app, &filter_target(id, row))
        .iter()
        .map(|e| {
            e.value().map(|v| {
                let (layer, index, action) = layers_tree::parse_smart_filter_menu(v).expect("a smart filter entry");
                assert_eq!(layer, id);
                (action.to_string(), index, e.is_enabled(), e.is_checked())
            })
        })
        .collect()
}

fn mask_menu(app: &mut PhotocraftApp, id: LayerId, target: &MenuTarget<LayerId>) -> Vec<Option<(String, bool)>> {
    right_click(app, target);
    entries(app, target)
        .iter()
        .map(|e| {
            e.value().map(|v| {
                let (layer, action) = layers_tree::parse_filter_mask_menu(v).expect("a filter mask entry");
                assert_eq!(layer, id);
                (action.to_string(), e.is_enabled())
            })
        })
        .collect()
}

fn row(action: &str, index: Option<usize>, enabled: bool, checked: bool) -> Option<FilterRow> {
    Some((action.to_string(), index, enabled, checked))
}

/// Chooses `action` in the menu open at `target`.
fn choose(app: &mut PhotocraftApp, target: MenuTarget<LayerId>, action: &str) {
    let command = entries(app, &target)
        .into_iter()
        .filter_map(|e| e.value().cloned())
        .find(|v| {
            layers_tree::parse_smart_filter_menu(v)
                .map(|(_, _, a)| a == action)
                .or_else(|| layers_tree::parse_filter_mask_menu(v).map(|(_, a)| a == action))
                .unwrap_or(false)
        })
        .unwrap_or_else(|| panic!("missing {action}"));
    pick_id(app, target, command);
}

/// A right-click on `target`, then `action` in its menu.
fn pick(app: &mut PhotocraftApp, target: MenuTarget<LayerId>, action: &str) {
    right_click(app, &target);
    choose(app, target, action);
}

/// The pass that runs a pick: the panel builds the menu, applies the pick, and ends the pass with
/// no right-click, as the panel does.
fn pick_id(app: &mut PhotocraftApp, target: MenuTarget<LayerId>, command: String) {
    let ctx = app.ctx().clone();
    let _ = entries(app, &target);
    apply_layers_events(app, &ctx, vec![LayersEvent::menu(target, command)]);
    crate::smart_ui::after_pass(app, &ctx, false);
}

/// The row the panel highlights: the picked row while its smart object is active.
fn highlighted(app: &PhotocraftApp) -> Option<(u64, Option<usize>)> {
    let st = app.session.active().unwrap();
    crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer)
}

#[test]
fn a_filter_row_lists_blending_edit_visibility_and_delete() {
    let (mut app, smart_id) = stack();
    let sm = smart(&app, smart_id);
    assert_eq!(commands(&sm), [BLUR.to_string(), OFFSET.to_string()]);
    let enabled = true;
    assert_eq!(
        filter_menu(&mut app, smart_id, Some(LOWER)),
        [
            row("blending", Some(0), enabled, false),
            row("edit", Some(0), enabled, false),
            None,
            row("visible", Some(0), enabled, false),
            row("delete", Some(0), enabled, false),
        ]
    );
    assert!(sm.smart_filters[0].visible);
    assert_eq!(
        filter_menu(&mut app, smart_id, Some(UPPER)),
        [
            row("blending", Some(1), enabled, false),
            row("edit", Some(1), enabled, false),
            None,
            row("visible", Some(1), enabled, false),
            row("delete", Some(1), enabled, false),
        ]
    );
    assert_eq!(active_id(&app), smart_id, "the right-click made the smart object active");
    assert!(app.session.is_enabled("layer.smartFilter.delete"));
}

#[test]
fn delete_on_the_lower_row_removes_only_the_lower_filter() {
    let (mut app, smart_id) = stack();
    let before = commands(&smart(&app, smart_id));
    right_click(&mut app, &filter_target(smart_id, Some(LOWER)));
    assert_eq!(highlighted(&app), Some((smart_id.0, Some(0))));
    let steps_before = steps(&app);
    choose(&mut app, filter_target(smart_id, Some(LOWER)), "delete");
    let after = commands(&smart(&app, smart_id));
    assert_eq!(after.len(), before.len() - 1);
    assert_eq!(after, before[1..], "the lower row is the first filter, not the panel index");
    assert_eq!(steps(&app), steps_before + 1);
    assert_eq!(active_id(&app), smart_id);
    assert_eq!(picked(&app), None, "a deleted index is not left pointing at the next filter");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(commands(&smart(&app, smart_id)), before);
    assert_eq!(steps(&app), steps_before);
}

#[test]
fn delete_on_the_upper_row_removes_only_the_upper_filter() {
    let (mut app, smart_id) = stack();
    let before = commands(&smart(&app, smart_id));
    right_click(&mut app, &filter_target(smart_id, Some(UPPER)));
    let steps_before = steps(&app);
    choose(&mut app, filter_target(smart_id, Some(UPPER)), "delete");
    assert_eq!(commands(&smart(&app, smart_id)), before[..1]);
    assert_eq!(steps(&app), steps_before + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(commands(&smart(&app, smart_id)), before);
}

#[test]
fn disable_on_the_lower_row_hides_that_filter_and_changes_the_composite() {
    let (mut app, smart_id) = stack();
    let before = pixels(&app);
    right_click(&mut app, &filter_target(smart_id, Some(LOWER)));
    let steps_before = steps(&app);
    choose(&mut app, filter_target(smart_id, Some(LOWER)), "visible");
    let sm = smart(&app, smart_id);
    assert!(!sm.smart_filters[0].visible);
    assert!(sm.smart_filters[1].visible, "the upper filter stays visible");
    assert_ne!(pixels(&app), before);
    assert_eq!(steps(&app), steps_before + 1);
    assert_eq!(picked(&app), Some((smart_id.0, Some(0))));
    assert_eq!(
        filter_menu(&mut app, smart_id, Some(LOWER)),
        [
            row("blending", Some(0), true, false),
            row("edit", Some(0), true, false),
            None,
            row("visible", Some(0), true, false),
            row("delete", Some(0), true, false),
        ]
    );
    pick(&mut app, filter_target(smart_id, Some(LOWER)), "visible");
    assert!(smart(&app, smart_id).smart_filters.iter().all(|f| f.visible));
    assert_eq!(pixels(&app), before);
}

#[test]
fn the_header_clears_every_filter_in_one_step() {
    let (mut app, smart_id) = stack();
    assert!(smart(&app, smart_id).filter_mask.is_none());
    assert_eq!(
        filter_menu(&mut app, smart_id, None),
        [row("disable", None, true, false), None, row("deleteMask", None, false, false), None, row("clear", None, true, false)],
        "with no filter mask, Delete Filter Mask is shown greyed"
    );
    assert_eq!(highlighted(&app), Some((smart_id.0, None)), "the header is the picked row");
    let before = commands(&smart(&app, smart_id));
    let steps_before = steps(&app);
    choose(&mut app, filter_target(smart_id, None), "clear");
    assert!(commands(&smart(&app, smart_id)).is_empty());
    assert_eq!(steps(&app), steps_before + 1);
    assert_eq!(picked(&app), None);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(commands(&smart(&app, smart_id)), before);
}

#[test]
fn the_header_disable_turns_the_stack_off_without_hiding_each_filter() {
    let (mut app, smart_id) = stack();
    let before = pixels(&app);
    pick(&mut app, filter_target(smart_id, None), "disable");
    let sm = smart(&app, smart_id);
    assert!(!sm.filters_enabled);
    assert!(sm.smart_filters.iter().all(|f| f.visible));
    assert_ne!(pixels(&app), before);
    assert_eq!(picked(&app), Some((smart_id.0, None)));
    assert_eq!(filter_menu(&mut app, smart_id, None)[0], row("disable", None, true, false));
    pick(&mut app, filter_target(smart_id, None), "disable");
    assert!(smart(&app, smart_id).filters_enabled);
    assert_eq!(pixels(&app), before);
}

#[test]
fn the_filter_mask_menu_deletes_and_disables_the_clicked_mask() {
    let (mut app, smart_id) = masked();
    let thumb = mask_target(smart_id);
    assert!(smart(&app, smart_id).filter_mask.as_ref().is_some_and(|m| m.enabled));
    assert!(!app.session.is_enabled("layer.smartFilter.deleteFilterMask"), "another layer is active");
    assert_eq!(mask_menu(&mut app, smart_id, &thumb), [Some(("disable".into(), true)), None, Some(("delete".into(), true))]);
    assert_eq!(active_id(&app), smart_id, "the right-click on the thumbnail made the smart object active");
    let mut on_the_layer = MenuTarget::new(Some(LayerRowKey::Layer(smart_id)));
    on_the_layer.part = Some(LayerPart::FilterMask);
    assert_eq!(mask_menu(&mut app, smart_id, &on_the_layer), mask_menu(&mut app, smart_id, &thumb));

    let before = pixels(&app);
    let steps_before = steps(&app);
    pick(&mut app, thumb.clone(), "disable");
    assert!(!smart(&app, smart_id).filter_mask.as_ref().unwrap().enabled);
    assert_ne!(pixels(&app), before);
    assert_eq!(steps(&app), steps_before + 1);
    assert_eq!(picked(&app), None, "the mask is no filter row; the header is not picked");
    assert_eq!(mask_menu(&mut app, smart_id, &thumb)[0], Some(("disable".into(), true)));
    pick(&mut app, thumb.clone(), "disable");
    assert!(smart(&app, smart_id).filter_mask.as_ref().unwrap().enabled);
    assert_eq!(pixels(&app), before);

    let steps_before = steps(&app);
    pick(&mut app, thumb, "delete");
    assert!(smart(&app, smart_id).filter_mask.is_none());
    assert!(!commands(&smart(&app, smart_id)).is_empty(), "the filter stays");
    assert_eq!(steps(&app), steps_before + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert!(smart(&app, smart_id).filter_mask.is_some());
}

#[test]
fn a_filter_mask_with_nothing_to_delete_is_shown_disabled_and_a_pick_changes_nothing() {
    let (mut app, smart_id) = bare();
    assert_eq!(active_id(&app), smart_id);
    assert!(smart(&app, smart_id).filter_mask.is_none());
    let menu = mask_menu(&mut app, smart_id, &mask_target(smart_id));
    assert_eq!(menu, [Some(("disable".into(), false)), None, Some(("delete".into(), false))]);
    for (action, command) in [("disable", "layer.smartFilter.disableFilterMask"), ("delete", "layer.smartFilter.deleteFilterMask")] {
        let enabled = menu.iter().flatten().find(|(name, _)| name == action).unwrap().1;
        assert_eq!(enabled, app.session.is_enabled(command), "{command}");
    }
    let (steps_before, picks_before) = (steps(&app), picked(&app));
    pick(&mut app, mask_target(smart_id), "delete");
    pick_id(&mut app, mask_target(smart_id), layers_tree::filter_mask_menu_id(smart_id, "delete"));
    assert_eq!(steps(&app), steps_before);
    assert_eq!(picked(&app), picks_before);
    assert!(smart(&app, smart_id).filter_mask.is_none());
    assert_eq!(commands(&smart(&app, smart_id)).len(), 1);
}

#[test]
fn edit_and_blending_open_the_dialogs_a_double_click_opens_and_add_no_history_step() {
    let (mut app, smart_id) = stack();
    let recorded = smart(&app, smart_id).smart_filters[1].params.clone();
    right_click(&mut app, &filter_target(smart_id, Some(UPPER)));
    let steps_before = steps(&app);
    choose(&mut app, filter_target(smart_id, Some(UPPER)), "edit");
    crate::dialogs::testing::show(&mut app);
    let dialog = app.framework.dialogs.open_dialogs().pop().expect("Edit Smart Filter opens the filter dialog");
    let fields = dialog.fields.expect("the recorded parameters");
    assert_eq!(fields.get("horizontal"), recorded.get("horizontal"));
    assert_eq!(steps(&app), steps_before);
    assert_eq!(active_id(&app), smart_id);
    assert_eq!(picked(&app), Some((smart_id.0, Some(1))), "the top row is the last filter");
    crate::dialogs::testing::cancel(&mut app, dialog.id).unwrap();

    let steps_before = steps(&app);
    pick(&mut app, filter_target(smart_id, Some(LOWER)), "blending");
    let dialog = app.framework.dialogs.open_dialogs().pop().expect("Blending Options opens");
    assert!(crate::smart_filter_dialog::owns(dialog.key.as_deref().unwrap_or_default()));
    let target = crate::dialogs::params::captured(&app, crate::smart_filter_dialog::COMMAND);
    assert_eq!(target["layer"].as_u64(), Some(smart_id.0));
    assert_eq!(target["index"].as_u64(), Some(0), "the lower row is the first filter");
    assert_eq!(steps(&app), steps_before);
    assert_eq!(picked(&app), Some((smart_id.0, Some(0))));
    assert_eq!(active_id(&app), smart_id);
}

/// On the active smart object, a filter mask pick leaves no filter row picked, so the next Delete
/// key does not reach Clear Smart Filters through the Smart Filters header.
#[test]
fn a_filter_mask_pick_leaves_no_filter_row_for_delete() {
    let (mut app, smart_id) = masked();
    app.run("layer.select", json!({"layer": smart_id.0, "mode": "replace"})).unwrap();
    assert_eq!(active_id(&app), smart_id);
    let doc = app.session.active().unwrap().doc.id;
    let listed = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer)
    };
    for action in ["disable", "delete"] {
        crate::smart_ui::pick(&mut app.smart_filter_picks, doc, (smart_id.0, Some(0)));
        assert!(listed(&app).is_some());
        pick(&mut app, mask_target(smart_id), action);
        assert_eq!(listed(&app), None, "mask {action} leaves no filter row for Delete");
    }
    assert!(smart(&app, smart_id).filter_mask.is_none());
    assert_eq!(commands(&smart(&app, smart_id)), [BLUR.to_string()], "the filter stays");
}

/// A right-click on a filter row of a smart object that is not selected activates it through the
/// panel's own right-click select, and the clicked row is the highlighted one, not another row.
#[test]
fn a_right_click_on_another_layers_filter_row_activates_it_and_highlights_that_row() {
    let (mut app, smart_id) = stack();
    assert_ne!(active_id(&app), smart_id);
    assert_eq!(highlighted(&app), None);
    right_click(&mut app, &filter_target(smart_id, Some(LOWER)));
    assert_eq!(active_id(&app), smart_id);
    assert_eq!(app.session.active().unwrap().selected_layers(), [smart_id]);
    assert_eq!(highlighted(&app), Some((smart_id.0, Some(0))), "the lower row is the first filter");
    right_click(&mut app, &filter_target(smart_id, Some(UPPER)));
    assert_eq!(highlighted(&app), Some((smart_id.0, Some(1))), "another row of the active smart object moves the highlight");
}

/// The panel selects only a layer that isn't selected yet. A smart object that is selected but not
/// the active layer still becomes the active one when its filter row menu opens, so its rows are
/// read and run on it.
#[test]
fn a_right_click_on_a_selected_but_inactive_smart_object_activates_it() {
    let (mut app, smart_id) = stack();
    let top = active_id(&app);
    app.run("layer.select", json!({"layer": smart_id.0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": top.0, "mode": "add"})).unwrap();
    assert_eq!(active_id(&app), top);
    assert!(app.session.active().unwrap().selected_layers().contains(&smart_id));
    let menu = filter_menu(&mut app, smart_id, Some(LOWER));
    assert_eq!(active_id(&app), smart_id);
    assert_eq!(highlighted(&app), Some((smart_id.0, Some(0))));
    assert!(menu.iter().flatten().all(|(_, _, enabled, _)| *enabled), "{menu:?}");
}

/// Opening the menu costs only what the right-click select of a layer row costs; once the smart
/// object is active, opening again (or the menu's next passes) changes no revision and adds no step.
#[test]
fn opening_the_menu_adds_nothing_beyond_the_layer_rows_right_click_select() {
    let (mut by_layer_row, layer_row_smart) = stack();
    right_click(&mut by_layer_row, &MenuTarget::new(Some(LayerRowKey::Layer(layer_row_smart))));
    let (mut app, smart_id) = stack();
    right_click(&mut app, &filter_target(smart_id, Some(LOWER)));
    assert_eq!(steps(&app), steps(&by_layer_row));
    assert_eq!(active_id(&by_layer_row), layer_row_smart);
    assert_eq!(active_id(&app), smart_id);

    let (steps_before, revision) = (steps(&app), app.session.active_tracked().unwrap().revision());
    let before = commands(&smart(&app, smart_id));
    for target in [filter_target(smart_id, Some(LOWER)), filter_target(smart_id, Some(UPPER)), filter_target(smart_id, None), mask_target(smart_id)] {
        right_click(&mut app, &target);
        right_click(&mut app, &target);
    }
    assert_eq!(steps(&app), steps_before);
    assert_eq!(app.session.active_tracked().unwrap().revision(), revision);
    assert_eq!(commands(&smart(&app, smart_id)), before);
}

/// A row is enabled exactly when the engine admits its command on the smart object: running the
/// command there succeeds for an enabled row, in each state the commands read (a filter mask, a
/// targeted colour channel), and every row is greyed while a job runs on the document.
#[test]
fn row_enablement_matches_what_the_engine_admits_on_the_clicked_layer() {
    let (mut app, smart_id) = masked();
    let runs = |app: &mut PhotocraftApp, command: &str, params: serde_json::Value| {
        let ok = app.run(command, params).is_ok();
        if ok {
            app.run("edit.undo", json!({})).unwrap();
        }
        ok
    };
    for stage in ["a filter and a filter mask", "a colour channel targeted"] {
        if stage == "a colour channel targeted" {
            app.run("channel.target.slot3", json!({})).unwrap();
        }
        let rows = filter_menu(&mut app, smart_id, Some(0));
        let enabled = |action: &str| rows.iter().flatten().find(|r| r.0 == action).unwrap().2;
        assert_eq!(enabled("delete"), runs(&mut app, "layer.smartFilter.delete", json!({"layer": smart_id.0, "index": 0})), "{stage}");
        assert_eq!(enabled("visible"), runs(&mut app, "layer.smartFilter.setVisible", json!({"layer": smart_id.0, "index": 0, "visible": false})), "{stage}");
        let mask = mask_menu(&mut app, smart_id, &mask_target(smart_id));
        assert_eq!(mask[2], Some(("delete".into(), runs(&mut app, "layer.smartFilter.deleteFilterMask", json!({"layer": smart_id.0})))), "{stage}");
        assert!(enabled("delete"), "{stage}");
    }
    app.run("channel.target.composite", json!({})).unwrap();

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let gate = Arc::new(AtomicBool::new(false));
    let held = gate.clone();
    let started = app
        .session
        .start_job(
            "test.gated",
            json!({}),
            "Gated Job",
            true,
            move |ctx| {
                while !held.load(Ordering::Relaxed) {
                    ctx.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(())
            },
            |_, ()| Ok(serde_json::Value::Null),
        )
        .unwrap();
    assert!(matches!(started, photocraft_engine::jobs::Started::Job(_)));
    for row in [Some(0), None] {
        let menu = filter_menu(&mut app, smart_id, row);
        assert!(!menu.is_empty());
        assert!(menu.iter().flatten().all(|(_, _, enabled, _)| !enabled), "{row:?}: {menu:?}");
    }
    assert!(mask_menu(&mut app, smart_id, &mask_target(smart_id)).iter().flatten().all(|(_, enabled)| !enabled));
    let (steps_before, before) = (steps(&app), commands(&smart(&app, smart_id)));
    for action in ["edit", "blending", "visible", "delete"] {
        pick_id(&mut app, filter_target(smart_id, Some(0)), layers_tree::smart_filter_menu_id(smart_id, Some(0), action));
    }
    for action in ["deleteMask", "clear"] {
        pick_id(&mut app, filter_target(smart_id, None), layers_tree::smart_filter_menu_id(smart_id, None, action));
    }
    crate::dialogs::testing::show(&mut app);
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "a greyed Edit opens no dialog");
    assert!(smart(&app, smart_id).filter_mask.is_some(), "a greyed Delete Filter Mask keeps the mask");
    assert_eq!(steps(&app), steps_before);
    assert_eq!(commands(&smart(&app, smart_id)), before);
    gate.store(true, Ordering::Relaxed);
    app.session.cancel_all_jobs();
    app.session.join_cancelled_jobs();
    assert!(filter_menu(&mut app, smart_id, Some(0)).iter().flatten().all(|(_, _, enabled, _)| *enabled));
}

/// A row left from a menu on a smart object that is no longer active, or naming no entry or no
/// filter, runs nothing and picks nothing.
#[test]
fn a_stale_row_runs_no_command() {
    let (mut app, smart_id) = stack();
    let (steps_before, picks_before, before) = (steps(&app), picked(&app), commands(&smart(&app, smart_id)));
    assert_ne!(active_id(&app), smart_id);
    for action in ["edit", "blending", "visible", "delete"] {
        pick_id(&mut app, filter_target(smart_id, Some(LOWER)), layers_tree::smart_filter_menu_id(smart_id, Some(0), action));
    }
    pick_id(&mut app, filter_target(smart_id, None), layers_tree::smart_filter_menu_id(smart_id, None, "clear"));
    pick_id(&mut app, mask_target(smart_id), layers_tree::filter_mask_menu_id(smart_id, "delete"));
    pick_id(&mut app, filter_target(smart_id, Some(LOWER)), "layersPanel:smartFilter:not-an-entry".into());
    pick_id(&mut app, filter_target(smart_id, Some(LOWER)), layers_tree::smart_filter_menu_id(smart_id, Some(9), "delete"));
    crate::dialogs::testing::show(&mut app);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert_eq!(steps(&app), steps_before);
    assert_eq!(picked(&app), picks_before);
    assert_eq!(commands(&smart(&app, smart_id)), before);
}

#[test]
fn a_deleted_row_stays_forgotten_on_the_passes_after_the_pick() {
    let (mut app, smart_id) = stack();
    let target = filter_target(smart_id, Some(LOWER));
    pick(&mut app, target.clone(), "delete");
    assert_eq!(picked(&app), None);
    later_pass(&mut app, &target);
    later_pass(&mut app, &target);
    assert_eq!(picked(&app), None, "the closed menu does not pick the filter that slid into the deleted row");
    assert_eq!(highlighted(&app), None);
}

#[test]
fn a_closed_menu_does_not_reselect_its_smart_object() {
    let (mut app, smart_id) = stack();
    let top = active_id(&app);
    let target = filter_target(smart_id, Some(UPPER));
    right_click(&mut app, &target);
    assert_eq!(active_id(&app), smart_id);
    // The menu closes and the user selects another layer; the panel keeps the menu's last target.
    let ctx = app.ctx().clone();
    apply_layers_events(&mut app, &ctx, vec![LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![top]), None))]);
    assert_eq!(active_id(&app), top);
    later_pass(&mut app, &target);
    later_pass(&mut app, &target);
    assert_eq!(active_id(&app), top, "only the opening right-click activates the smart object");
}

/// The header's Delete Filter Mask removes the mask and keeps every filter, in one step, and the
/// header stays the picked row.
#[test]
fn the_header_deletes_the_filter_mask_and_keeps_the_filters() {
    let (mut app, smart_id) = masked();
    let menu = filter_menu(&mut app, smart_id, None);
    assert_eq!(menu.iter().flatten().find(|r| r.0 == "deleteMask").map(|r| r.2), Some(true), "{menu:?}");
    let (steps_before, before) = (steps(&app), commands(&smart(&app, smart_id)));
    choose(&mut app, filter_target(smart_id, None), "deleteMask");
    assert!(smart(&app, smart_id).filter_mask.is_none());
    assert_eq!(commands(&smart(&app, smart_id)), before, "the filters stay");
    assert_eq!(steps(&app), steps_before + 1);
    assert_eq!(picked(&app), Some((smart_id.0, None)));
    app.run("edit.undo", json!({})).unwrap();
    assert!(smart(&app, smart_id).filter_mask.is_some());
}

/// A filter with no editor of its own (Find Edges) greys Edit Smart Filter… and a pick opens
/// nothing, while its blending entry stays enabled and opens Blending Options.
#[test]
fn a_filter_with_no_editor_greys_edit_and_keeps_blending() {
    let (mut app, smart_id) = bare();
    app.run("filter.stylize.findEdges", json!({})).unwrap();
    assert_eq!(commands(&smart(&app, smart_id)).last().map(String::as_str), Some("filter.stylize.findEdges"));
    let menu = filter_menu(&mut app, smart_id, Some(0));
    let enabled = |action: &str| menu.iter().flatten().find(|r| r.0 == action).unwrap().2;
    assert!(!enabled("edit"), "{menu:?}");
    assert!(enabled("blending"), "{menu:?}");
    assert!(filter_menu(&mut app, smart_id, Some(1)).iter().flatten().all(|r| r.2), "the blur below keeps its editor");
    pick_id(&mut app, filter_target(smart_id, Some(0)), layers_tree::smart_filter_menu_id(smart_id, Some(1), "edit"));
    crate::dialogs::testing::show(&mut app);
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "a greyed Edit opens no dialog");
    choose(&mut app, filter_target(smart_id, Some(0)), "blending");
    assert!(!app.framework.dialogs.open_dialogs().is_empty(), "Blending Options opens");
}
