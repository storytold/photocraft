use craft::behavior::dock::PanelPlace;
use egui::accesskit::Toggled;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::control;
use crate::panel_docking::{is_front, is_shown};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap_or_else(|error| panic!("{id}: {error}"));
}

fn assert_grouped(app: &PhotocraftApp) {
    let layout = app.ui.docking.layout();
    let notes = layout.place(&"notes".to_owned()).expect("Notes is in the workspace");
    assert!(matches!(notes, PanelPlace::Dock { .. }), "Notes is docked: {notes:?}");
    assert!(layout.group(&notes).is_some_and(|group| group.panels.iter().any(|panel| panel == "layerComps")), "Notes shares the Layer Comps group");
}

#[test]
fn window_notes_opens_in_the_layer_comps_group_in_every_builtin_workspace() {
    for workspace in ["essentials", "photography", "painting", "pixelArt", "graphicAndWeb", "motion"] {
        let mut app = app();
        invoke(&mut app, "window.workspace.select", json!({ "name": workspace }));
        let comps_was_open = is_shown(&app, "layerComps");
        assert!(!is_shown(&app, "notes"), "{workspace}: Notes starts closed");
        invoke(&mut app, "window.panel.notes", json!({ "show": true }));
        assert!(is_front(&app, "notes"), "{workspace}: opening Notes shows its panel");
        assert_eq!(is_shown(&app, "layerComps"), comps_was_open, "{workspace}: opening Notes leaves Layer Comps visibility alone");

        // In workspaces that start with this whole group closed, Layer Comps still joins Notes when opened second.
        invoke(&mut app, "window.panel.layerComps", json!({ "show": true }));
        assert_grouped(&app);
        invoke(&mut app, "window.panel.notes", json!({ "show": true }));
        invoke(&mut app, "window.panel.closeGroup", json!({ "panel": "notes" }));
        assert!(!is_shown(&app, "notes") && !is_shown(&app, "layerComps"), "{workspace}: Close Tab Group closes both panels");
    }
}

#[test]
fn reopening_layer_comps_in_a_builtin_workspace_keeps_notes_closed() {
    let mut app = app();
    invoke(&mut app, "window.workspace.select", json!({ "name": "painting" }));
    assert!(!is_shown(&app, "layerComps"));
    invoke(&mut app, "window.panel.layerComps", json!({ "show": true }));
    assert!(!is_shown(&app, "notes"), "opening Layer Comps leaves Notes closed");
    invoke(&mut app, "window.panel.notes", json!({ "show": true }));
    assert_grouped(&app);
}

#[test]
fn the_notes_window_menu_tracks_its_flyout() {
    let mut app = app();
    let checked =
        |app: &PhotocraftApp| crate::menus::menu_rows(app).iter().find(|row| row.command.id == "window.panel.notes").and_then(|row| row.kind.checked());
    invoke(&mut app, "window.panel.notes", json!({}));
    assert_eq!(checked(&app), Some(true));
    invoke(&mut app, "window.panel.notes", json!({}));
    assert!(is_shown(&app, "notes"), "dismissing the flyout keeps Notes in the dock");
    assert_eq!(checked(&app), Some(false));
}

#[test]
fn the_notes_toggle_in_the_options_bar_tracks_its_flyout() {
    let mut app = app();
    invoke(&mut app, "window.panel.notes", json!({}));
    assert!(crate::tools::analysis::bars::notes_toggle_pressed(&app), "the open flyout reads pressed");
    invoke(&mut app, "window.panel.notes", json!({}));
    assert!(is_shown(&app, "notes"), "dismissing the flyout keeps Notes in the dock");
    assert!(!crate::tools::analysis::bars::notes_toggle_pressed(&app), "a hidden Notes panel reads unpressed");
}

#[test]
fn a_dock_flyout_change_invalidates_the_memoized_notes_toggle() {
    let mut app = app();
    app.run("file.new", json!({ "width": 400, "height": 300 })).unwrap();
    app.ui.tool = Tool::Note;
    invoke(&mut app, "window.panel.notes", json!({}));
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(4);
    let pressed = |h: &Harness<'_, Box<PhotocraftApp>>| h.get_by_label("Show or hide the Notes panel").accesskit_node().toggled();
    assert_eq!(pressed(&h), Some(Toggled::True));

    let open = crate::panels::region_versions::options_bar(h.state());
    // The dock's FlyoutChanged event assigns this field without dispatching a window command.
    h.state_mut().ui.flyout = None;
    assert!(is_shown(h.state(), "notes"), "the collapsed panel remains in the workspace");
    let closed = crate::panels::region_versions::options_bar(h.state());
    assert_ne!(closed, open, "the memoized toggle must redraw when the dock dismisses the flyout");
    h.run_steps(4);
    assert_eq!(pressed(&h), Some(Toggled::False));

    h.state_mut().ui.flyout = Some("notes".to_owned());
    assert_ne!(crate::panels::region_versions::options_bar(h.state()), closed);
    h.run_steps(4);
    assert_eq!(pressed(&h), Some(Toggled::True));
}

#[test]
fn hiding_notes_closes_only_its_own_flyout() {
    let mut app = app();
    invoke(&mut app, "window.panel.notes", json!({ "show": true }));
    invoke(&mut app, "window.panel.layerComps", json!({ "show": true }));
    assert_grouped(&app);
    invoke(&mut app, "window.panel.iconic", json!({ "panel": "notes", "iconic": true }));
    invoke(&mut app, "window.panel.layerComps", json!({ "show": true }));
    assert!(is_front(&app, "layerComps"), "Layer Comps opens its flyout");
    assert!(!is_front(&app, "notes"));

    invoke(&mut app, "window.panel.notes", json!({ "show": false }));
    assert!(is_front(&app, "layerComps"), "hiding Notes leaves the open Layer Comps flyout visible");
    assert_grouped(&app);

    invoke(&mut app, "window.panel.notes", json!({ "show": true }));
    assert!(is_front(&app, "notes"), "showing Notes switches to its flyout");
    assert!(!is_front(&app, "layerComps"));
    invoke(&mut app, "window.panel.notes", json!({ "show": false }));
    assert!(!is_front(&app, "notes"), "hiding Notes closes its active flyout");
    assert!(!is_front(&app, "layerComps"));
    assert_grouped(&app);
}

#[test]
fn making_a_note_opens_the_docked_panel_and_requests_the_caret() {
    let mut app = app();
    app.run("file.new", json!({ "width": 200, "height": 120 })).unwrap();
    app.ui.tool = Tool::Note;
    let answer = control(&mut app, "ui.pointer", json!({ "events": [{ "kind": "down", "x": 80, "y": 60 }, { "kind": "up", "x": 80, "y": 60 }] }));
    assert_eq!(answer["ok"], true);
    assert!(is_front(&app, "notes"));
    assert_eq!(app.ui.analysis.note_selected, Some(0));
    assert!(app.ui.analysis.focus_note_text, "the docked panel is asked to focus the new note");
    invoke(&mut app, "window.panel.layerComps", json!({ "show": true }));
    assert_grouped(&app);
}

#[test]
fn canvas_clicks_open_the_notes_flyout_and_focus_each_new_note() {
    let mut app = app();
    app.run("file.new", json!({ "width": 400, "height": 300 })).unwrap();
    app.ui.tool = Tool::Note;
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(4);

    let center = crate::canvas::testing::view(h.state()).expect("the canvas shows a view").rect.center();
    for (index, (offset, text)) in [(-40.0, "First note"), (40.0, "Second note")].into_iter().enumerate() {
        if index == 1 {
            h.state_mut().session.prefs.edit(|prefs| prefs.workspace.auto_collapse_icon_panels = true);
        }
        let pos = center + vec2(offset, 0.0);
        // With Auto-Collapse Iconic Panels the primary press beside the open flyout only closes it (the flyout absorbs
        // the press that closes it), so the second note takes a second click.
        let clicks = if index == 1 { 2 } else { 1 };
        for click in 0..clicks {
            h.event(Event::PointerMoved(pos));
            h.run_steps(1);
            for pressed in [true, false] {
                h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
                h.run_steps(1);
            }
            h.run_steps(4);
            if click + 1 < clicks {
                let notes = h.state().session.active().expect("the image is open").doc.notes.len();
                assert_eq!(notes, index, "the press that closes the flyout makes no note");
            }
        }

        assert_eq!(h.state().ui.analysis.note_selected, Some(index));
        assert_eq!(h.state().ui.flyout.as_deref(), Some("notes"), "the Notes editor opens from the collapsed column");
        h.event(Event::Text(text.to_owned()));
        h.run_steps(4);
        let notes = &h.state().session.active().expect("the image is open").doc.notes;
        assert_eq!(notes[index].text, text, "typing edits the newly created note");
    }
}

#[test]
fn a_saved_floating_notes_panel_keeps_its_placement() {
    let mut original = app();
    invoke(&mut original, "window.panel.notes", json!({ "show": true }));
    invoke(&mut original, "window.panel.float", json!({ "panel": "notes", "x": 50, "y": 80, "width": 300, "height": 340 }));
    invoke(&mut original, "window.panel.close", json!({ "panel": "notes" }));

    let saved = crate::dock::snapshot(&original);
    let mut restored = app();
    crate::dock::apply(&mut restored, &saved);
    assert!(!is_shown(&restored, "notes"));
    invoke(&mut restored, "window.panel.notes", json!({ "show": true }));
    assert!(matches!(restored.ui.docking.layout().place(&"notes".to_owned()), Some(PanelPlace::Floating { .. })));
}
