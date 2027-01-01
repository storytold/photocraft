use super::tests::{cancel, draft, edit, first_of, layer_effects, ok};
use super::*;
use crate::app::framework::BuildApp;
use photocraft_engine::prefs::SavedPrefsExt;

const PATTERN: EffectKind = EffectKind::PatternOverlay;

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
}

fn custom_pattern(app: &mut PhotocraftApp) -> String {
    new_document(app);
    app.run("edit.fill", json!({"color": "#123456"})).unwrap();
    app.run("edit.definePattern", json!({"name": "Custom Overlay Tile"})).unwrap();
    app.session.patterns.items.iter().find(|pattern| pattern.name == "Custom Overlay Tile").unwrap().id.clone()
}

fn open_pattern_overlay(app: &mut PhotocraftApp) -> DialogId {
    open(app, Some(PATTERN.key())).unwrap()
}

fn params(app: &PhotocraftApp, id: DialogId) -> Value {
    let fx = first_of(app, id, PATTERN);
    style_params_json(&draft(app, id).style.effect(fx).unwrap().params)
}

fn set_overlay(app: &mut PhotocraftApp, dialog: DialogId, pattern: &str) {
    let fx = first_of(app, dialog, PATTERN);
    edit(app, dialog, |draft| {
        for (key, value) in [
            ("pattern", StyleValue::Text(pattern.to_owned())),
            ("blend", StyleValue::Text("Multiply".into())),
            ("opacity", StyleValue::Number(40.0)),
            ("scale", StyleValue::Number(50.0)),
            ("angle", StyleValue::Number(25.0)),
            ("link", StyleValue::Bool(false)),
            ("phaseX", StyleValue::Number(7.0)),
            ("phaseY", StyleValue::Number(4.0)),
        ] {
            draft.set_param(fx, key, value);
        }
    });
}

#[test]
fn reuses_last_committed_pattern_overlay_in_a_new_document() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let pattern = custom_pattern(&mut app);
    let first = open_pattern_overlay(&mut app);
    set_overlay(&mut app, first, &pattern);
    let expected = params(&app, first);
    ok(&mut app, first);
    let applied = layer_effects(&app.session);
    let [Effect::PatternOverlay { id, phase, .. }] = applied.as_slice() else { panic!("committed Pattern Overlay") };
    assert_eq!((id.as_str(), *phase), (pattern.as_str(), (7.0, 4.0)));

    new_document(&mut app);
    let second = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, second), expected);
    cancel(&mut app, second);
}

fn commit_custom_overlay(app: &mut PhotocraftApp) -> (String, Value) {
    let pattern = custom_pattern(app);
    let dialog = open_pattern_overlay(app);
    set_overlay(app, dialog, &pattern);
    let expected = params(app, dialog);
    ok(app, dialog);
    (pattern, expected)
}

/// The app in a window. Its frames bind the settings store, through which what a dialog saves reaches the preferences.
fn windowed(app: Box<PhotocraftApp>) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 700.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    h
}

#[test]
fn persists_pattern_overlay_params_across_app_restarts() {
    let mut h = windowed(PhotocraftApp::new(Session::new(), crate::Services::default()));
    let (pattern, expected) = commit_custom_overlay(h.state_mut());
    h.run_steps(2);

    let mut session = Session::new();
    session.load_prefs_json(&h.state().session.prefs_to_json()).unwrap();
    let saved_pattern = h.state().session.patterns.items.iter().find(|item| item.id == pattern).unwrap().clone();
    session.patterns.upsert(saved_pattern);
    drop(h);
    let mut h = windowed(PhotocraftApp::new(session, crate::Services::default()));
    let reopened = h.state_mut();
    new_document(reopened);

    let dialog = open_pattern_overlay(reopened);
    assert_eq!(params(reopened, dialog), expected);
    ok(reopened, dialog);
    let applied = layer_effects(&reopened.session);
    let [Effect::PatternOverlay { id, phase, .. }] = applied.as_slice() else { panic!("committed Pattern Overlay") };
    assert_eq!((id.as_str(), *phase), (pattern.as_str(), (7.0, 4.0)));
}

#[test]
fn cancel_and_script_commands_leave_the_last_confirmed_overlay_unchanged() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (pattern, expected) = commit_custom_overlay(&mut app);

    new_document(&mut app);
    let dialog = open_pattern_overlay(&mut app);
    let fx = first_of(&app, dialog, PATTERN);
    edit(&mut app, dialog, |draft| draft.set_param(fx, "opacity", StyleValue::Number(80.0)));
    cancel(&mut app, dialog);

    app.run("layer.layerStyle.patternOverlay", json!({"pattern": pattern, "opacity": 66})).unwrap();
    let unrelated = open(&mut app, Some(BLENDING)).unwrap();
    ok(&mut app, unrelated);

    new_document(&mut app);
    let next = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, next), expected);
}

#[test]
fn a_deleted_pattern_falls_back_to_the_first_library_pattern() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (pattern, mut expected) = commit_custom_overlay(&mut app);
    let first_library_pattern = app.session.patterns.items[0].id.clone();
    app.run("pattern.delete", json!({"pattern": pattern})).unwrap();
    // The document that used it still holds it.
    app.run("layer.new.layer", json!({})).unwrap();
    let dialog = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, dialog), expected);
    cancel(&mut app, dialog);
    new_document(&mut app);
    expected["pattern"] = json!(first_library_pattern);

    let dialog = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, dialog), expected);
    ok(&mut app, dialog);
    let applied = layer_effects(&app.session);
    let [Effect::PatternOverlay { id, .. }] = applied.as_slice() else { panic!("committed Pattern Overlay") };
    assert_eq!(id, &first_library_pattern);
}

#[test]
fn a_remembered_pattern_id_does_not_find_a_pattern_of_that_name() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (pattern, expected) = commit_custom_overlay(&mut app);
    let [first, other] = [0, 1].map(|index| app.session.patterns.items[index].id.clone());
    app.run("pattern.rename", json!({"pattern": other, "name": pattern})).unwrap();
    // The document holds the renamed pattern as well as the library.
    new_document(&mut app);
    app.run("layer.layerStyle.patternOverlay", json!({"pattern": other})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let dialog = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, dialog), expected);
    let (preview, _) = preview_document(&app).unwrap();
    let (_, _, layer) = app.layer_style_target.unwrap();
    let [Effect::PatternOverlay { id, .. }] = preview.layer(layer).unwrap().effects.items.as_slice() else { panic!("previewed Pattern Overlay") };
    assert_eq!(id, &pattern);
    ok(&mut app, dialog);
    let applied = layer_effects(&app.session);
    let [Effect::PatternOverlay { id, .. }] = applied.as_slice() else { panic!("committed Pattern Overlay") };
    assert_eq!(id, &pattern);

    new_document(&mut app);
    app.run("layer.layerStyle.patternOverlay", json!({"pattern": other})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let saved_pattern = app.session.patterns.items.iter().find(|item| item.id == pattern).unwrap().clone();
    app.run("pattern.delete", json!({"pattern": pattern})).unwrap();
    let dialog = open_pattern_overlay(&mut app);
    let mut fallback = expected.clone();
    fallback["pattern"] = json!(first);
    assert_eq!(params(&app, dialog), fallback);
    cancel(&mut app, dialog);

    // Losing the pattern while the dialog is open must use the same fallback as opening without it.
    app.session.patterns.upsert(saved_pattern);
    let dialog = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, dialog), expected);
    app.run("pattern.delete", json!({"pattern": pattern})).unwrap();
    ok(&mut app, dialog);
    let applied = layer_effects(&app.session);
    let [Effect::PatternOverlay { id, .. }] = applied.as_slice() else { panic!("committed Pattern Overlay") };
    assert_eq!(id, &first);
}

#[test]
fn choosing_the_remembered_pattern_again_keeps_its_id_against_a_pattern_of_that_name() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (pattern, expected) = commit_custom_overlay(&mut app);
    let [first, other] = [0, 1].map(|index| app.session.patterns.items[index].id.clone());
    app.run("pattern.rename", json!({"pattern": other, "name": pattern})).unwrap();
    // The document holds the renamed pattern as well as the library.
    new_document(&mut app);
    app.run("layer.layerStyle.patternOverlay", json!({"pattern": other})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let dialog = open_pattern_overlay(&mut app);
    let fx = first_of(&app, dialog, PATTERN);
    assert_eq!(params(&app, dialog), expected);

    for choice in [&first, &pattern] {
        edit_on_pass(&mut app, dialog, |draft| draft.set_param(fx, "pattern", StyleValue::Text(choice.clone())));
    }
    let (preview, _) = preview_document(&app).unwrap();
    let (_, _, layer) = app.layer_style_target.unwrap();
    let [Effect::PatternOverlay { id, .. }] = preview.layer(layer).unwrap().effects.items.as_slice() else { panic!("previewed Pattern Overlay") };
    assert_eq!(id, &pattern);
    ok(&mut app, dialog);
    let applied = layer_effects(&app.session);
    let [Effect::PatternOverlay { id, .. }] = applied.as_slice() else { panic!("committed Pattern Overlay") };
    assert_eq!(id, &pattern);
}

#[test]
fn choosing_the_shown_fallback_again_does_not_bring_back_the_missing_pattern() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (pattern, _) = commit_custom_overlay(&mut app);
    let [first, other] = [0, 1].map(|index| app.session.patterns.items[index].id.clone());
    let saved_pattern = app.session.patterns.items.iter().find(|item| item.id == pattern).unwrap().clone();
    app.run("pattern.delete", json!({"pattern": pattern})).unwrap();
    new_document(&mut app);
    let dialog = open_pattern_overlay(&mut app);
    let fx = first_of(&app, dialog, PATTERN);
    assert_eq!(params(&app, dialog)["pattern"], json!(first));

    // The pattern comes back (Import Patterns), then the user picks another pattern and the shown one again.
    app.session.patterns.upsert(saved_pattern);
    for choice in [&other, &first] {
        edit_on_pass(&mut app, dialog, |draft| draft.set_param(fx, "pattern", StyleValue::Text(choice.clone())));
    }
    ok(&mut app, dialog);
    let applied = layer_effects(&app.session);
    let [Effect::PatternOverlay { id, .. }] = applied.as_slice() else { panic!("committed Pattern Overlay") };
    assert_eq!(id, &first);
}

/// A file can hold a pattern without an id, which only its name finds.
#[test]
fn a_pattern_without_an_id_is_remembered_by_name() {
    const NAME: &str = "Custom Overlay Tile";
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let id = custom_pattern(&mut app);
    let index = app.session.patterns.items.iter().position(|pattern| pattern.id == id).unwrap();
    app.session.patterns.items[index].id.clear();
    let dialog = open_pattern_overlay(&mut app);
    set_overlay(&mut app, dialog, NAME);
    let mut expected = params(&app, dialog);
    ok(&mut app, dialog);

    new_document(&mut app);
    let dialog = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, dialog), expected);
    cancel(&mut app, dialog);

    // The name does not find another pattern by its id either.
    let pattern = &mut app.session.patterns.items[index];
    (pattern.id, pattern.name) = (NAME.into(), "Other".into());
    expected["pattern"] = json!(app.session.patterns.items[0].id);
    let dialog = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, dialog), expected);
}

#[test]
fn a_made_default_can_name_its_pattern() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let pattern = custom_pattern(&mut app);
    app.run("layer.layerStyle.makeDefault", json!({"kind": PATTERN.key(), "params": {"pattern": "Custom Overlay Tile"}})).unwrap();

    let dialog = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, dialog)["pattern"], json!(pattern));
}

#[test]
fn reset_uses_factory_or_made_defaults_without_replacing_the_last_ok() {
    use egui_kittest::{Harness, kittest::Queryable};

    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (_, expected) = commit_custom_overlay(&mut app);
    new_document(&mut app);
    let next = open_pattern_overlay(&mut app);

    let mut harness = Harness::builder().with_size(egui::vec2(1500.0, 1000.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    harness.run_steps(4);
    harness.get_by_label("Reset to Default").click();
    harness.run_steps(4);
    let reset = params(harness.state(), next);
    assert_eq!(reset["opacity"], json!(100.0));
    assert_eq!(reset["scale"], json!(100.0));
    assert_eq!(reset["link"], json!(true));
    assert_eq!(reset["phaseX"], json!(0.0));
    assert_eq!(reset["phaseY"], json!(0.0));

    let fx = first_of(harness.state(), next, PATTERN);
    edit(harness.state_mut(), next, |draft| {
        draft.set_param(fx, "opacity", StyleValue::Number(27.0));
        draft.set_param(fx, "scale", StyleValue::Number(60.0));
    });
    harness.get_by_label("Make Default").click();
    harness.run_steps(4);
    cancel(harness.state_mut(), next);

    let next = open_pattern_overlay(harness.state_mut());
    assert_eq!(params(harness.state(), next), expected);
    harness.run_steps(4);
    harness.get_by_label("Reset to Default").click();
    harness.run_steps(4);
    let reset = params(harness.state(), next);
    assert_eq!(reset["opacity"], json!(27.0));
    assert_eq!(reset["scale"], json!(60.0));
}

#[test]
fn rejected_or_disabled_overlays_do_not_replace_the_last_ok() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (_, expected) = commit_custom_overlay(&mut app);
    new_document(&mut app);

    let rejected = open_pattern_overlay(&mut app);
    let fx = first_of(&app, rejected, PATTERN);
    edit(&mut app, rejected, |draft| draft.set_param(fx, "pattern", StyleValue::Text("missing".into())));
    ok(&mut app, rejected);
    assert!(app.ui.status_error);
    assert!(layer_effects(&app.session).is_empty());

    let disabled = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, disabled), expected);
    let fx = first_of(&app, disabled, PATTERN);
    edit(&mut app, disabled, |draft| {
        draft.set_param(fx, "opacity", StyleValue::Number(80.0));
        draft.toggle(fx);
    });
    ok(&mut app, disabled);
    let applied = layer_effects(&app.session);
    assert_eq!(applied.len(), 1);
    assert!(!applied[0].enabled());

    new_document(&mut app);
    let next = open_pattern_overlay(&mut app);
    assert_eq!(params(&app, next), expected);
}

fn add_two_overlays(app: &mut PhotocraftApp) {
    let (pattern, _) = commit_custom_overlay(app);
    new_document(app);
    let effects = [40.0, 80.0].map(|opacity| json!({"kind": PATTERN.key(), "params": {"pattern": pattern.as_str(), "opacity": opacity}}));
    app.run("layer.layerStyle.replace", json!({"effects": effects})).unwrap();
}

fn open_with_two_overlays(app: &mut PhotocraftApp) -> DialogId {
    add_two_overlays(app);
    open_pattern_overlay(app)
}

fn assert_remembered_opacity(app: &mut PhotocraftApp, opacity: f64) {
    new_document(app);
    let next = open_pattern_overlay(app);
    assert_eq!(params(app, next)["opacity"], json!(opacity));
    cancel(app, next);
}

#[test]
fn remembers_an_overlay_edited_to_match_its_sibling() {
    use egui_kittest::{Harness, kittest::Queryable};

    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let dialog = open_with_two_overlays(&mut app);
    let first = first_of(&app, dialog, PATTERN);
    edit(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(80.0)));

    let mut harness = Harness::builder().with_size(egui::vec2(1000.0, 680.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    harness.run_steps(4);
    harness.get_by_label("OK").click();
    harness.run_steps(4);

    assert_remembered_opacity(harness.state_mut(), 80.0);
}

#[test]
fn remembers_a_new_overlay_that_matches_an_existing_one() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let dialog = open_with_two_overlays(&mut app);
    let style = &draft(&app, dialog).style;
    let second = style.effect(style.instances(PATTERN).nth(1).unwrap()).unwrap();
    let duplicate = style_params(PATTERN, &style_params_json(&second.params), None);

    edit(&mut app, dialog, |draft| {
        draft.add_instance(PATTERN, &duplicate);
    });
    ok(&mut app, dialog);

    assert_remembered_opacity(&mut app, 80.0);
}

#[test]
fn removing_an_overlay_does_not_remember_its_unchanged_sibling() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let dialog = open_with_two_overlays(&mut app);
    let first = first_of(&app, dialog, PATTERN);

    edit(&mut app, dialog, |draft| draft.remove_instance(first));
    ok(&mut app, dialog);

    assert_remembered_opacity(&mut app, 40.0);
}

fn two_overlay_ids(app: &PhotocraftApp, dialog: DialogId) -> [EffectId; 2] {
    [0, 1].map(|index| draft(app, dialog).style.instances(PATTERN).nth(index).unwrap())
}

fn edit_on_pass(app: &mut PhotocraftApp, dialog: DialogId, change: impl FnOnce(&mut LayerStyleDraft)) {
    edit(app, dialog, change);
    let ctx = app.ctx().clone();
    take(app, &ctx);
}

#[test]
fn remembers_the_last_edit_when_both_overlay_values_change() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let dialog = open_with_two_overlays(&mut app);
    let [first, second] = two_overlay_ids(&app, dialog);

    edit_on_pass(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(50.0)));
    edit_on_pass(&mut app, dialog, |draft| draft.set_param(second, "opacity", StyleValue::Number(90.0)));
    ok(&mut app, dialog);

    assert_remembered_opacity(&mut app, 90.0);
}

#[test]
fn remembers_the_last_edit_in_the_ok_result_even_when_it_is_first_in_the_effect_list() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let dialog = open_with_two_overlays(&mut app);
    let [first, second] = two_overlay_ids(&app, dialog);

    edit_on_pass(&mut app, dialog, |draft| draft.set_param(second, "opacity", StyleValue::Number(90.0)));
    edit(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(50.0)));
    ok(&mut app, dialog);

    assert_remembered_opacity(&mut app, 50.0);
}

#[test]
fn an_undone_or_disabled_last_edit_does_not_replace_the_previous_edit() {
    for undo in [true, false] {
        let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
        let dialog = open_with_two_overlays(&mut app);
        let [first, second] = two_overlay_ids(&app, dialog);

        edit_on_pass(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(50.0)));
        edit_on_pass(&mut app, dialog, |draft| draft.set_param(second, "opacity", StyleValue::Number(90.0)));
        edit(&mut app, dialog, |draft| {
            if undo {
                draft.set_param(second, "opacity", StyleValue::Number(80.0));
            } else {
                draft.toggle(second);
            }
        });
        ok(&mut app, dialog);

        assert_remembered_opacity(&mut app, 50.0);
    }
}

#[test]
fn remembers_a_new_overlay_that_reuses_a_deleted_overlays_id() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let dialog = open_with_two_overlays(&mut app);
    let [first, second] = two_overlay_ids(&app, dialog);
    let style = &draft(&app, dialog).style;
    let defaults = style_params(PATTERN, &style_params_json(&style.effect(second).unwrap().params), None);

    edit_on_pass(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(50.0)));
    edit_on_pass(&mut app, dialog, |draft| draft.remove_instance(second));
    edit(&mut app, dialog, |draft| assert_eq!(draft.add_instance(PATTERN, &defaults), second));
    ok(&mut app, dialog);

    assert_remembered_opacity(&mut app, 80.0);
}

#[test]
fn remembers_a_loaded_overlay_turned_on_in_the_dialog() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (pattern, _) = commit_custom_overlay(&mut app);
    new_document(&mut app);
    app.run("layer.layerStyle.patternOverlay", json!({"pattern": pattern, "opacity": 80, "enabled": false})).unwrap();
    let dialog = open(&mut app, Some(BLENDING)).unwrap();
    let overlay = first_of(&app, dialog, PATTERN);
    assert!(!draft(&app, dialog).style.effect(overlay).unwrap().on);

    edit(&mut app, dialog, |draft| draft.toggle(overlay));
    ok(&mut app, dialog);

    assert_remembered_opacity(&mut app, 80.0);
}

/// Resets `overlay` to a saved default that differs from its opening values only in Link with Layer, then links it again.
fn reset_then_relink(app: &mut PhotocraftApp, dialog: DialogId, overlay: EffectId) {
    let mut default = style_params_json(&draft(app, dialog).style.effect(overlay).unwrap().params);
    default["link"] = json!(false);
    app.run("layer.layerStyle.makeDefault", json!({"kind": PATTERN.key(), "params": default})).unwrap();
    reset_to_default(app, dialog, overlay);
    edit_on_pass(app, dialog, |draft| assert_eq!(draft.style.effect(overlay).unwrap().params.bool("link"), Some(false)));
    edit_on_pass(app, dialog, |draft| draft.set_param(overlay, "link", StyleValue::Bool(true)));
}

#[test]
fn a_reset_overlay_linked_again_does_not_replace_the_previous_edit() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let dialog = open_with_two_overlays(&mut app);
    let [first, second] = two_overlay_ids(&app, dialog);
    let loaded = layer_effects(&app.session);

    edit_on_pass(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(50.0)));
    reset_then_relink(&mut app, dialog, second);
    ok(&mut app, dialog);

    assert_eq!(layer_effects(&app.session)[1], loaded[1]);
    assert_remembered_opacity(&mut app, 50.0);
}

/// Away from the canvas origin the same reset leaves the pattern elsewhere: unlinked, the default's phase is on the canvas.
#[test]
fn remembers_a_reset_overlay_whose_pattern_moved() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    add_two_overlays(&mut app);
    app.run("edit.fill", json!({"color": "#654321"})).unwrap();
    app.run("layer.translate", json!({"dx": 5, "dy": 3})).unwrap();
    let dialog = open_pattern_overlay(&mut app);
    let [first, second] = two_overlay_ids(&app, dialog);

    edit_on_pass(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(50.0)));
    reset_then_relink(&mut app, dialog, second);
    ok(&mut app, dialog);

    new_document(&mut app);
    let next = open_pattern_overlay(&mut app);
    let remembered = params(&app, next);
    assert_eq!(["opacity", "phaseX", "phaseY"].map(|key| remembered[key].as_f64()), [Some(80.0), Some(-5.0), Some(-3.0)]);
}

/// OK gives an overlay that a file names by its pattern's name alone the pattern's id. That is no edit, nor is a reset to
/// a default with the same pattern.
#[test]
fn an_undone_edit_of_an_overlay_without_a_pattern_id_does_not_replace_the_previous_edit() {
    for reset in [false, true] {
        let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
        add_two_overlays(&mut app);
        app.session
            .edit("Drop the pattern's id", |doc, active| {
                let Effect::PatternOverlay { id, .. } = &mut doc.layer_mut(active.unwrap()).unwrap().effects.items[1] else { panic!("a Pattern Overlay") };
                id.clear();
                Ok(())
            })
            .unwrap();
        let dialog = open_pattern_overlay(&mut app);
        let [first, second] = two_overlay_ids(&app, dialog);

        edit_on_pass(&mut app, dialog, |draft| draft.set_param(first, "opacity", StyleValue::Number(50.0)));
        if reset {
            reset_then_relink(&mut app, dialog, second);
        } else {
            for opacity in [90.0, 80.0] {
                edit_on_pass(&mut app, dialog, |draft| draft.set_param(second, "opacity", StyleValue::Number(opacity)));
            }
        }
        ok(&mut app, dialog);

        let applied = layer_effects(&app.session);
        let [Effect::PatternOverlay { id: kept, .. }, Effect::PatternOverlay { id, .. }] = applied.as_slice() else { panic!("two overlays: {applied:?}") };
        assert_eq!(id, kept);
        assert_remembered_opacity(&mut app, 50.0);
    }
}

/// Applies the style preset `name` in the dialog and then presses Reset, which Alt makes of Cancel.
fn apply_preset_then_reset(app: Box<PhotocraftApp>, dialog: DialogId, name: &str) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    use egui_kittest::kittest::Queryable;

    let opened = draft(&app, dialog).style.effects.clone();
    let mut harness = super::tests::harness(app);
    apply_style_preset(harness.state_mut(), dialog, name);
    harness.run_steps(3);
    assert_ne!(draft(harness.state(), dialog).style.effects, opened);
    harness.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    harness.run_steps(2);
    harness.get_by_role_and_label(egui::accesskit::Role::Button, "Reset").click_modifiers(egui::Modifiers::ALT);
    harness.run_steps(3);
    assert_eq!(draft(harness.state(), dialog).style.effects, opened);
    harness
}

/// The preset, saved from the layer with a change, has an overlay with the id of the layer's own, which the dialog's Reset
/// brings back.
#[test]
fn an_overlay_brought_back_by_reset_is_the_layers_own() {
    type Then = fn(&mut PhotocraftApp, DialogId, EffectId);
    let nothing: Then = |_, _, _| {};
    let edit_to_80: Then = |app, dialog, overlay| edit_on_pass(app, dialog, |draft| draft.set_param(overlay, "opacity", StyleValue::Number(80.0)));
    let cases = [
        (json!({"opacity": 80}), nothing, 40.0),
        (json!({"opacity": 80}), edit_to_80, 80.0),
        (json!({"opacity": 80}), reset_then_relink, 40.0),
        (json!({"link": false}), nothing, 40.0),
        (json!({"link": false}), reset_then_relink, 40.0),
    ];
    for (change, then, remembered) in cases {
        let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
        let (pattern, _) = commit_custom_overlay(&mut app);
        new_document(&mut app);
        app.run("layer.layerStyle.patternOverlay", json!({"pattern": pattern, "opacity": 60})).unwrap();
        let own = layer_effects(&app.session).remove(0);
        app.run("style.presets.new", json!({"name": "Overlay", "effects": [[PATTERN.key(), change, own]]})).unwrap();
        let dialog = open_pattern_overlay(&mut app);

        let mut harness = apply_preset_then_reset(app, dialog, "Overlay");
        let app = harness.state_mut();
        let overlay = first_of(app, dialog, PATTERN);
        then(app, dialog, overlay);
        ok(app, dialog);

        assert_remembered_opacity(app, remembered);
    }
}

/// The record of what the dialog loaded is the same for every effect that starts from the last OK.
#[test]
fn another_effect_brought_back_by_reset_is_not_remembered() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    new_document(&mut app);
    app.run("layer.layerStyle.dropShadow", json!({"size": 9})).unwrap();
    app.run("style.presets.new", json!({"name": "Shadow", "effects": [["dropShadow", {"size": 12}]]})).unwrap();
    let dialog = open(&mut app, Some("dropShadow")).unwrap();

    let mut harness = apply_preset_then_reset(app, dialog, "Shadow");
    ok(harness.state_mut(), dialog);

    assert_eq!(last_committed_values(harness.state(), EffectKind::DropShadow), None);
}

/// Clicks Make Default on the open dialog's only overlay, deletes it and adds a new one, which reuses its id.
fn replace_with_made_default(app: Box<PhotocraftApp>, dialog: DialogId) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    use egui_kittest::kittest::Queryable;

    let removed = first_of(&app, dialog, PATTERN);
    let mut harness = super::tests::harness(app);
    harness.get_by_label("Make Default").click();
    harness.run_steps(4);
    harness.get_by_label("Delete effect").click();
    harness.run_steps(4);
    assert_eq!(draft(harness.state(), dialog).style.instances(PATTERN).count(), 0);
    harness.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Pattern Overlay").click();
    harness.run_steps(4);
    assert_eq!(first_of(harness.state(), dialog, PATTERN), removed);
    harness
}

#[test]
fn remembers_an_overlay_added_from_the_default_of_the_one_it_replaces() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let (pattern, _) = commit_custom_overlay(&mut app);
    new_document(&mut app);
    app.run("layer.layerStyle.patternOverlay", json!({"pattern": pattern, "opacity": 80})).unwrap();
    let dialog = open_pattern_overlay(&mut app);

    let mut harness = replace_with_made_default(app, dialog);
    ok(harness.state_mut(), dialog);

    assert_remembered_opacity(harness.state_mut(), 80.0);
}

/// Unlinked, the phase is on the canvas. Make Default converts it, and OK must not convert it again for the new overlay.
#[test]
fn an_overlay_added_from_an_unlinked_default_keeps_the_pattern_in_place() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let pattern = custom_pattern(&mut app);
    app.run("layer.translate", json!({"dx": 5, "dy": 3})).unwrap();
    app.run("layer.layerStyle.patternOverlay", json!({"pattern": pattern})).unwrap();
    let dialog = open_pattern_overlay(&mut app);
    let overlay = first_of(&app, dialog, PATTERN);
    edit_on_pass(&mut app, dialog, |draft| draft.set_param(overlay, "link", StyleValue::Bool(false)));

    let mut harness = replace_with_made_default(app, dialog);
    ok(harness.state_mut(), dialog);

    let applied = layer_effects(&harness.state().session);
    let [Effect::PatternOverlay { link: false, phase, .. }] = applied.as_slice() else { panic!("an unlinked Pattern Overlay: {applied:?}") };
    assert_eq!(*phase, (5.0, 3.0));
}
