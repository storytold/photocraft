//! #14176: with Check All Layers on, Change All and Ignore All act on the layer of the word being checked only; the
//! same word in another layer is still flagged when the run gets there, and Ignore All is forgotten by the next run.

use craft::ui::dialog::StackDialog as _;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Type layers "Lower" and "Upper" (bottom to top) with these texts, the upper one active, under the dialog host.
fn harness(lower: &str, upper: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 40, "text": lower, "name": "Lower"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 120, "text": upper, "name": "Upper"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.checkSpelling", json!({"allLayers": true})).unwrap();
    h.run_steps(3);
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// The (layer name, word) the dialog shows.
fn shown(h: &H) -> Option<(String, String)> {
    let app = h.state();
    let item = app.framework.dialogs.get::<CheckSpellingDialog>()?.current()?;
    let name = app.session.active()?.doc.layer(LayerId(item.object))?.name.clone();
    Some((name, item.word.clone()))
}

fn at(layer: &str, word: &str) -> Option<(String, String)> {
    Some((layer.into(), word.into()))
}

fn text(h: &H, name: &str) -> String {
    let doc = &h.state().session.active().unwrap().doc;
    let layer = doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2;
    let photocraft_doc::LayerContent::Text(t) = &layer.content else { panic!("not a type layer") };
    t.text.clone()
}

#[test]
fn change_all_with_all_layers_changes_the_current_layer_only() {
    let mut h = harness("Teh brwn fox", "brwn dog brwn");
    open(&mut h);
    assert_eq!(shown(&h), at("Upper", "brwn"));
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap().set_json_field(&ctx, "changeTo", json!("brown")).unwrap();
    click(&mut h, "Change All");
    assert_eq!(text(&h, "Upper"), "brown dog brown", "every occurrence in the current layer");
    assert_eq!(text(&h, "Lower"), "Teh brwn fox", "not in another layer");
    click(&mut h, "Ignore");
    assert_eq!(shown(&h), at("Lower", "brwn"), "flagged again when the run gets there");
}

#[test]
fn ignore_all_skips_the_word_for_the_rest_of_its_layer_only() {
    let mut h = harness("Teh fox", "Teh dog Teh");
    open(&mut h);
    assert_eq!(shown(&h), at("Upper", "Teh"));
    click(&mut h, "Ignore All");
    assert_eq!(shown(&h), at("Lower", "Teh"), "the second one in the same layer is skipped, the other layer's is flagged");
    click(&mut h, "Done");
    open(&mut h);
    assert_eq!(shown(&h), at("Upper", "Teh"), "the next run flags it again");
}
