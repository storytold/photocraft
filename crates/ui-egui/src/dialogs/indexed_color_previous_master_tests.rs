//! #29049 / #29050: the Indexed Color dialog's Previous and Master palettes: when they are greyed, the rows Previous
//! greys, the dialog opening on Previous after a Master conversion, and previews that leave the remembered table alone.

use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param};
use serde_json::{Value, json};

use crate::new_doc_remember_tests::{AppHarness, app, harness};

const COMMAND: &str = "image.mode.indexedColor";
const MASTERS: [&str; 3] = ["masterPerceptual", "masterSelective", "masterAdaptive"];

fn rows(h: &mut AppHarness) -> Vec<Param> {
    let spec = photocraft_engine::commands::find(COMMAND).unwrap().params;
    super::filter_dialog::params(h.state_mut(), COMMAND, spec)
}

fn palette_row(h: &mut AppHarness) -> Param {
    rows(h).into_iter().find(|p| p.key == "palette").expect("a Palette row")
}

fn fields(h: &AppHarness, id: craft::ui::dialog::DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the Indexed Color dialog").fields().clone()
}

fn field(h: &AppHarness, id: craft::ui::dialog::DialogId, key: &str) -> Option<Value> {
    serde_json::to_value(fields(h, id)).ok()?.get(key).cloned()
}

fn set(h: &mut AppHarness, id: craft::ui::dialog::DialogId, key: &str, value: Value) -> bool {
    let ctx = h.ctx.clone();
    let ok = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).is_ok();
    h.run_steps(2);
    ok
}

/// A document with more colours than a small table holds.
fn ramp(h: &mut AppHarness) {
    h.state_mut().run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    h.state_mut().run("filter.render.clouds", json!({})).unwrap();
}

fn table(h: &AppHarness) -> Vec<[u8; 3]> {
    h.state().session.active().unwrap().doc.color_table.clone().unwrap().colors
}

#[test]
fn previous_and_master_are_listed_and_greyed_until_they_can_convert() {
    let mut h = harness(app());
    ramp(&mut h);
    let row = palette_row(&mut h);
    for id in MASTERS.iter().chain(&["previous"]) {
        assert!(!row.option_enabled(id), "{id} greyed with one document and no table");
    }
    assert!(row.option_enabled("selective") && row.option_enabled("exact"));
    // A fixed palette leaves Previous greyed; a second document makes Master live.
    h.state_mut().run(COMMAND, json!({"palette": "web"})).unwrap();
    ramp(&mut h);
    let row = palette_row(&mut h);
    assert!(!row.option_enabled("previous"), "Web made no table for Previous");
    for id in MASTERS {
        assert!(row.option_enabled(id), "{id} live with two documents");
    }
    h.state_mut().run(COMMAND, json!({"palette": "adaptive", "colors": 8})).unwrap();
    assert!(palette_row(&mut h).option_enabled("previous"), "live after a Local conversion");
}

#[test]
fn previous_greys_colors_forced_and_transparency_and_going_back_keeps_their_values() {
    let mut h = harness(app());
    ramp(&mut h);
    h.state_mut().run(COMMAND, json!({"palette": "selective", "colors": 8})).unwrap();
    ramp(&mut h);
    let id = super::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert!(set(&mut h, id, "colors", json!(64)));
    assert!(set(&mut h, id, "forced", json!("primaries")));
    assert!(set(&mut h, id, "transparency", json!(false)));
    assert!(set(&mut h, id, "palette", json!("previous")));
    let rows = rows(&mut h);
    let enabled = |key: &str, f: &DialogFields| rows.iter().find(|p| p.key == key).unwrap().enabled(f);
    let f = fields(&h, id);
    for key in ["colors", "forced", "transparency"] {
        assert!(!enabled(key, &f), "{key} greyed with Previous");
    }
    assert!(enabled("dither", &f), "Dither stays live");
    for palette in ["selective", "masterAdaptive", "exact"] {
        assert!(set(&mut h, id, "palette", json!(palette)), "{palette}");
        let f = fields(&h, id);
        for key in ["colors", "forced", "transparency"] {
            assert!(enabled(key, &f), "{key} live with {palette}");
        }
    }
    assert_eq!(field(&h, id, "colors"), Some(json!(64)));
    assert_eq!(field(&h, id, "forced"), Some(json!("primaries")));
    assert_eq!(field(&h, id, "transparency"), Some(json!(false)));
}

#[test]
fn after_master_ok_the_dialog_opens_on_previous() {
    let mut h = harness(app());
    ramp(&mut h);
    h.state_mut().run("file.new", json!({"width": 16, "height": 16, "background": "black"})).unwrap();
    let id = super::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert!(set(&mut h, id, "palette", json!("masterAdaptive")));
    assert!(set(&mut h, id, "colors", json!(16)));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(6);
    let master = table(&h);
    assert_eq!(h.state().session.edit_state.previous_palette.as_ref(), Some(&master));
    // The next image: the first document.
    h.state_mut().session.set_active(0);
    let id = super::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert_eq!(field(&h, id, "palette"), Some(json!("previous")));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(6);
    assert_eq!(table(&h), master, "Previous converts with the Master table");
}

#[test]
fn a_remembered_previous_without_a_table_opens_on_the_default() {
    let mut h = harness(app());
    ramp(&mut h);
    let mut remembered = DialogFields::new();
    remembered.set("palette", craft::ui::patterns::form_dialogs::FieldValue::Text("previous".into()));
    let key = craft::ui::runtime::memory::SaveKey::named(super::params::memory_scope(COMMAND));
    craft::ui::runtime::memory::set_saved_value::<Option<DialogFields>>(&h.ctx, &key, Some(remembered));
    let id = super::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert_eq!(field(&h, id, "palette"), Some(json!("selective")));
}

#[test]
fn previews_use_the_remembered_table_and_never_change_it() {
    let mut h = harness(app());
    ramp(&mut h);
    h.state_mut().run(COMMAND, json!({"palette": "perceptual", "colors": 8})).unwrap();
    let remembered = table(&h);
    ramp(&mut h);
    ramp(&mut h);
    let app = h.state();
    let st = app.session.active().unwrap();
    let documents: Vec<_> = app.session.documents().iter().map(|d| d.doc.clone()).collect();
    let preview = |params: Value| {
        crate::filter_dialog::preview_document_for_target(
            &st.doc,
            st.active_layer,
            COMMAND,
            &params,
            1,
            None,
            photocraft_engine::channel_cmds::ChannelTarget::Composite,
            &documents,
            &Default::default(),
            None,
        )
    };
    // A Local and a Master preview convert their copies and leave the app's table as it was.
    let local = preview(json!({"palette": "adaptive", "colors": 4})).expect("a Local preview");
    assert_eq!(local.color_table.unwrap().colors.len(), 4);
    let master = preview(json!({"palette": "masterAdaptive", "colors": 4})).expect("a Master preview sees the other documents");
    assert!(master.color_table.is_some());
    assert_eq!(app.session.edit_state.previous_palette.as_ref(), Some(&remembered));
    // Previous previews with the app's table, which the canvas preview request carries.
    let params = crate::canvas::filter_preview::with_previous_palette(app, COMMAND, json!({"palette": "previous"}));
    let previous = preview(params).expect("a Previous preview");
    assert_eq!(previous.color_table.unwrap().colors, remembered);
    assert!(preview(json!({"palette": "previous"})).is_none(), "without it the preview's own session has no table");
}
