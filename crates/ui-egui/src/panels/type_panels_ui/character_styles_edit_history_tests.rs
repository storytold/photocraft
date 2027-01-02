//! #27592: a character style clicked during a text edit is part of the edit's one state, Edit Type
//! Layer, as in the reference application.

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

type PanelHarness = Harness<'static, Box<PhotocraftApp>>;

/// A document with the styles "Loud" (30 pt) and "Centered", drawn with one styles panel.
fn harness(paragraph: bool) -> PanelHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("type.characterStyle.new", json!({"name": "Loud", "attrs": {"size": 30}, "fromSelection": false})).unwrap();
    app.run("type.paragraphStyle.new", json!({"name": "Centered", "attrs": {"align": "center"}, "fromSelection": false})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(400.0, 500.0))
        .with_max_steps(64)
        .build_app(move |ui, app: &mut PhotocraftApp| super::panel(app, ui, paragraph), app);
    h.run_steps(4);
    h
}

fn add_type(h: &mut PanelHarness) -> u64 {
    h.state_mut().run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 12})).unwrap()["layer"].as_u64().unwrap()
}

fn edit(h: &mut PanelHarness, layer: u64, anchor: usize, caret: usize) {
    let app = h.state_mut();
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    (ed.anchor, ed.caret) = (anchor, caret);
    h.run_steps(4);
}

fn click(h: &mut PanelHarness, style: &str) {
    h.get_by_label(style).click();
    h.run_steps(4);
}

fn type_x(h: &mut PanelHarness, start: usize, end: usize) {
    let app = h.state_mut();
    let ed = app.ui.text_edit.clone().expect("the edit is running");
    app.run("type.edit", json!({"layer": ed.layer, "replace": {"start": start, "end": end, "text": "x"}, "coalesce": ed.session})).unwrap();
    h.run_steps(2);
}

fn entries(h: &PanelHarness) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

fn sizes(h: &PanelHarness, layer: u64) -> Vec<f32> {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.char_runs().iter().map(|r| r.style.size_pt).collect(),
        other => panic!("not type: {other:?}"),
    }
}

#[test]
fn a_style_clicked_first_leaves_one_edit_type_layer_after_the_commit() {
    let mut h = harness(false);
    let layer = add_type(&mut h);
    let before = entries(&h).len();
    edit(&mut h, layer, 0, 5);
    click(&mut h, "Loud");
    assert_eq!(sizes(&h, layer), [30.0, 12.0], "the selected characters took the style");
    type_x(&mut h, 10, 11);
    crate::type_tool::commit(h.state_mut());
    assert_eq!(entries(&h)[before..], ["Edit Type Layer"]);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(sizes(&h, layer), [12.0], "one Undo takes the whole edit back");
}

#[test]
fn a_style_clicked_after_typing_joins_the_same_state() {
    let mut h = harness(false);
    let layer = add_type(&mut h);
    let before = entries(&h).len();
    edit(&mut h, layer, 0, 5);
    type_x(&mut h, 10, 11);
    click(&mut h, "Loud");
    crate::type_tool::commit(h.state_mut());
    assert_eq!(entries(&h)[before..], ["Edit Type Layer"]);
    assert_eq!(sizes(&h, layer), [30.0, 12.0]);
}

#[test]
fn a_new_layer_still_being_typed_keeps_new_type_layer() {
    let mut h = harness(false);
    let before = entries(&h).len();
    let look = json!({"x": 20, "y": 80, "text": "Hello world", "size": 12, "coalesce": "type-new"});
    let layer = h.state_mut().run("type.create", look).unwrap()["layer"].as_u64().unwrap();
    let document = Some(h.state().session.active().unwrap().doc.id.0);
    h.state_mut().ui.text_edit = Some(crate::state::TextEdit {
        layer,
        document,
        caret: 5,
        anchor: 0,
        session: "type-new".into(),
        created: true,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    h.run_steps(4);
    click(&mut h, "Loud");
    assert_eq!(sizes(&h, layer), [30.0, 12.0]);
    assert_eq!(entries(&h)[before..], ["New Type Layer"]);
}

#[test]
fn a_style_clicked_without_an_edit_is_its_own_state() {
    let mut h = harness(false);
    let layer = add_type(&mut h);
    h.run_steps(4);
    let before = entries(&h).len();
    click(&mut h, "Loud");
    assert_eq!(sizes(&h, layer), [30.0]);
    assert_eq!(entries(&h)[before..], ["Apply named Character Style"]);
}

/// Not measured: None in the list, and Basic Paragraph.
#[test]
fn none_and_basic_paragraph_keep_the_names_they_had_in_an_edit() {
    for (paragraph, row, name) in [(false, "None", "Apply Character Style"), (true, "Basic Paragraph", "Apply Paragraph Style")] {
        let mut h = harness(paragraph);
        let layer = add_type(&mut h);
        if paragraph {
            click(&mut h, "Centered");
        }
        let before = entries(&h).len();
        edit(&mut h, layer, 0, 5);
        click(&mut h, row);
        crate::type_tool::commit(h.state_mut());
        assert_eq!(entries(&h)[before..], [name], "{row}");
    }
}

/// #31560: Delete in the Paragraph Styles panel, as the first step of a text edit.
#[test]
fn cancel_takes_back_an_edit_that_deleted_a_paragraph_style() {
    let mut h = harness(true);
    let layer = add_type(&mut h);
    let style = h.state().session.active().unwrap().doc.text_styles.paragraph[0].id;
    h.state_mut().run("type.paragraphStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    let kept = |h: &PanelHarness| {
        let st = h.state().session.active().unwrap();
        (st.doc.text_styles.clone(), format!("{:?}", st.doc.layer(LayerId(layer)).unwrap().content), st.history.entries())
    };
    let before = kept(&h);
    edit(&mut h, layer, 0, 5);
    h.state_mut().ui.type_panels.style_selection[1] = craft::behavior::Selection::single(u64::from(style));
    h.run_steps(4);
    // The panel asks first (#31491); this harness draws no dialogs, so the question is turned off.
    crate::dialogs::alerts::remember_skip(h.state_mut(), "type.paragraphStyle.delete.confirmation");
    click(&mut h, "Delete the paragraph style");
    assert!(h.state().session.active().unwrap().doc.text_styles.paragraph.is_empty(), "deleted");
    type_x(&mut h, 0, 1);
    assert_eq!(entries(&h)[before.2.len()..], ["Edit Type Layer"], "one state for the whole edit");
    crate::type_tool::cancel(h.state_mut());
    let after = kept(&h);
    assert_eq!((&after.0, &after.2), (&before.0, &before.2));
    assert!(after.1 == before.1, "the text is as before the edit");
}
