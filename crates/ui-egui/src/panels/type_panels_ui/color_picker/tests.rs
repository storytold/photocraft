use super::*;
use crate::canvas;
use craft::color_ui::ui::PickedColor;

fn fixture(kind: Kind, depth: u32) -> (Box<PhotocraftApp>, u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path":"interface.language","value":"en"})).unwrap();
    app.run("file.new", json!({"width":320,"height":160,"depth":depth,"background":"transparent"})).unwrap();
    let layer = app.run("type.create", json!({"x":10,"y":55,"text":"Shared color","size":30})).unwrap()["layer"].as_u64().unwrap();
    let prefix = if kind.paragraph() { "type.paragraphStyle" } else { "type.characterStyle" };
    let id = app.run(&format!("{prefix}.new"), json!({"fromSelection":false,"attrs":{"color":"#ff0000"}})).unwrap()["id"].as_u64().unwrap() as u32;
    app.run(&format!("{prefix}.apply"), json!({"id":id,"layer":layer})).unwrap();
    (app, id)
}

fn set(app: &mut PhotocraftApp, id: DialogId, color: &str) {
    let color = Srgba::from_hex(color).unwrap();
    app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).unwrap().set_color(PickedColor::rgb(color));
}

/// OK, as the dialog's button gives it: the app's taker files the answer with [`answered`].
fn confirm_picker(app: &mut PhotocraftApp, id: DialogId) {
    crate::dialogs::testing::confirm(app, id).expect("OK is enabled");
}

/// OK in the picker, then in the options dialog it stands on.
fn confirm_style(app: &mut PhotocraftApp, id: DialogId) {
    confirm_picker(app, id);
    if let Some(options) = app.framework.dialogs.stack().top() {
        crate::dialogs::testing::confirm(app, options).expect("OK is enabled");
    }
}

fn cancel_picker(app: &mut PhotocraftApp, id: DialogId) {
    crate::dialogs::testing::cancel(app, id).expect("Cancel is enabled");
}

#[test]
fn preview_is_cached_cancel_is_clean_and_ok_is_one_undo_step_at_all_depths() {
    for kind in [Kind::Character, Kind::Paragraph] {
        for depth in [8, 16, 32] {
            let (mut app, id) = fixture(kind, depth);
            let st = app.session.active().unwrap();
            let (doc, rev, dirty, history) = (st.doc.clone(), st.revision, st.is_dirty(), st.history.past_len());
            let original_pixels = photocraft_compose::flatten(&doc);
            let (x, y) =
                (0..160).flat_map(|y| (0..320).map(move |x| (x, y))).find(|&(x, y)| original_pixels.get(x, y)[3] > 0.1).expect("fixture renders visible text");
            let picker = open(&mut app, kind, id).unwrap();
            set(&mut app, picker, "#00ff00");
            let (shown, key) = canvas::display_doc(&mut app, 0);
            let again = canvas::display_doc(&mut app, 0);
            assert!(Arc::ptr_eq(&shown, &again.0));
            assert_eq!(key, again.1);
            assert_ne!(photocraft_compose::flatten(&shown).get(x, y), photocraft_compose::flatten(&doc).get(x, y));
            let st = app.session.active().unwrap();
            assert!(Arc::ptr_eq(&st.doc, &doc));
            assert_eq!((st.revision, st.is_dirty(), st.history.past_len()), (rev, dirty, history));
            set(&mut app, picker, "#0000ff");
            assert_ne!(canvas::display_doc(&mut app, 0).1, key);
            cancel_picker(&mut app, picker);
            assert!(app.text_style_preview.is_none());
            assert!(Arc::ptr_eq(&canvas::display_doc(&mut app, 0).0, &doc));
            let picker = open(&mut app, kind, id).unwrap();
            set(&mut app, picker, "#00ff00");
            let shown = canvas::display_doc(&mut app, 0).0;
            confirm_style(&mut app, picker);
            let st = app.session.active().unwrap();
            assert_eq!(st.history.past_len(), history + 1);
            assert_eq!(serde_json::to_value(&st.doc.text_styles).unwrap(), serde_json::to_value(&shown.text_styles).unwrap());
            assert_eq!(photocraft_compose::flatten(&st.doc).get(x, y), photocraft_compose::flatten(&shown).get(x, y));
            assert!(app.text_style_preview.is_none());
            app.run("edit.undo", json!({})).unwrap();
            assert_eq!(serde_json::to_value(&app.session.active().unwrap().doc.text_styles).unwrap(), serde_json::to_value(&doc.text_styles).unwrap());
            app.run("edit.redo", json!({})).unwrap();
            assert_eq!(color(&app.session.active().unwrap().doc.text_styles, kind, id).unwrap().to_rgb(), [0.0, 1.0, 0.0]);
        }
    }
}

#[test]
fn no_op_keeps_precise_imported_color_and_returning_to_original_removes_preview() {
    let (mut app, id) = fixture(Kind::Character, 32);
    app.run("type.characterStyle.set", json!({"id":id,"attrs":{"color":photocraft_doc::Color::rgba(0.12345,0.67891,0.33333,0.45678)}})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let picker = open(&mut app, Kind::Character, id).unwrap();
    let original = app.framework.dialogs.get_by_id::<ColorPickerDialog>(picker).unwrap().opening().unwrap();
    set(&mut app, picker, "#ffffff");
    canvas::display_doc(&mut app, 0);
    app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(picker).unwrap().set_color(original);
    assert!(Arc::ptr_eq(&canvas::display_doc(&mut app, 0).0, &before));
    assert!(app.text_style_preview.is_none());
    confirm_picker(&mut app, picker);
    assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
}

#[test]
fn hdr_style_preview_and_commit_keep_exact_channels_and_cancel_keeps_the_document() {
    let kind = Kind::Character;
    let (mut app, id) = fixture(kind, 32);
    let original = Color::rgba(1.2, -0.2, 0.33333, 0.45678);
    let changed = Color::rgba(1.25, -0.25, 0.33334, original.alpha);
    app.run("type.characterStyle.set", json!({"id": id, "attrs": {"color": original}})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    assert_eq!(color_picker_ui::hex(original.to_rgb()), color_picker_ui::hex(changed.to_rgb()));

    let picker = open(&mut app, kind, id).unwrap();
    let edited = Srgba { a: changed.alpha, ..Srgba::from_rgb_array(changed.to_rgb()) };
    app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(picker).unwrap().set_color(PickedColor::rgb(edited));
    let (shown, _) = canvas::display_doc(&mut app, 0);
    assert_eq!(color(&shown.text_styles, kind, id).unwrap(), changed);
    assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
    cancel_picker(&mut app, picker);
    assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
    assert_eq!(app.session.active().unwrap().history.past_len(), history);

    let picker = open(&mut app, kind, id).unwrap();
    app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(picker).unwrap().set_color(PickedColor::rgb(edited));
    confirm_style(&mut app, picker);
    let st = app.session.active().unwrap();
    assert_eq!(color(&st.doc.text_styles, kind, id).unwrap(), changed);
    assert_eq!(st.history.past_len(), history + 1);
}

/// The picker goes with the document and the style, as its options dialog does; an edit from outside takes only the
/// picker.
#[test]
fn an_invalidated_picker_never_redirects() {
    let ctx = egui::Context::default();
    for kind in [Kind::Character, Kind::Paragraph] {
        for (command, params, options_stay) in
            [("file.new", json!({"width":10,"height":10}), false), ("delete", json!({}), false), ("set", json!({"attrs":{"size":42}}), true)]
        {
            let (mut app, id) = fixture(kind, 8);
            let picker = open(&mut app, kind, id).unwrap();
            set(&mut app, picker, "#00ff00");
            canvas::display_doc(&mut app, 0);
            let (mut command, mut params) = (command.to_owned(), params);
            if command != "file.new" {
                command = format!("type.{}Style.{command}", kind.name());
                params["id"] = json!(id);
            }
            app.run(&command, params).unwrap();
            let doc = app.session.active().unwrap().doc.clone();
            options_dialog::check(&mut app, &ctx);
            check(&mut app, &ctx);
            crate::dialogs::take_results(&mut app, &ctx);
            assert!(!app.framework.dialogs.stack().contains(picker), "{command}: the picker is gone");
            assert_eq!(options_dialog::current(&app).is_some(), options_stay, "{command}: the options dialog");
            assert!(app.ui.type_panels.color_target.is_none());
            assert!(app.text_style_preview.is_none());
            assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &doc));
        }
    }
}

/// A command changes the colour after the options dialog took its draft and before the next pass: the picker opens on the
/// colour the draft has now, not the one it had.
#[test]
fn a_picker_opens_on_the_colour_a_command_gave_the_style_since_the_last_pass() {
    for kind in [Kind::Character, Kind::Paragraph] {
        let (mut app, id) = fixture(kind, 8);
        options_dialog::open_kind(&mut app, kind, id).unwrap();
        app.run(&format!("type.{}Style.set", kind.name()), json!({"id": id, "attrs": {"color": "#0000ff"}})).unwrap();
        let picker = open(&mut app, kind, id).unwrap();
        let opened = app.framework.dialogs.get_by_id::<ColorPickerDialog>(picker).unwrap().opening().unwrap();
        assert_eq!(opened.color, Srgba::from_hex("#0000ff").unwrap(), "{}", kind.name());
    }
}

/// A deleted style's id is given out again: the options dialog does not go on to the style that took it over.
#[test]
fn a_style_that_takes_over_the_id_gets_no_draft() {
    let ctx = egui::Context::default();
    for kind in [Kind::Character, Kind::Paragraph] {
        let (mut app, id) = fixture(kind, 8);
        options_dialog::open_kind(&mut app, kind, id).unwrap();
        app.run(&format!("type.{}Style.delete", kind.name()), json!({"id": id})).unwrap();
        let new = app.run(&format!("type.{}Style.new", kind.name()), json!({"fromSelection": false})).unwrap();
        assert_eq!(new["id"], id, "the id is given out again");
        options_dialog::check(&mut app, &ctx);
        crate::dialogs::take_results(&mut app, &ctx);
        assert!(options_dialog::current(&app).is_none(), "{}", kind.name());
    }
}

/// History can jump from a style to one that had its id before, in one step and in both directions. The jump back from
/// a later edit of the same style is none.
#[test]
fn a_jump_in_the_history_to_another_style_of_the_id_closes_the_options() {
    let ctx = egui::Context::default();
    let kind = Kind::Paragraph;
    let (mut app, id) = fixture(kind, 8);
    let past = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let jump = |app: &mut PhotocraftApp, target: usize| {
        options_dialog::open_kind(app, kind, id).unwrap();
        app.run("history.selectState", json!({"state": target})).unwrap();
        options_dialog::check(app, &ctx);
        crate::dialogs::take_results(app, &ctx);
        options_dialog::current(app).is_some()
    };
    let first = past(&app);
    app.run("type.paragraphStyle.delete", json!({"id": id})).unwrap();
    let new = app.run("type.paragraphStyle.new", json!({"fromSelection": false})).unwrap();
    assert_eq!(new["id"], id, "the id is given out again");
    let second = past(&app);
    assert!(!jump(&mut app, first), "back to the deleted style");
    assert!(!jump(&mut app, second), "on to the new one");
    app.run("type.paragraphStyle.set", json!({"id": id, "attrs": {"size": 42}})).unwrap();
    assert!(jump(&mut app, second), "the same style before an edit");
}

#[test]
fn inherited_colors_and_invalid_open_requests_are_atomic() {
    let (mut app, _) = fixture(Kind::Character, 8);
    let inherited = app.run("type.characterStyle.new", json!({"fromSelection":false})).unwrap()["id"].as_u64().unwrap() as u32;
    let panels = app.ui.type_panels.clone();
    for (kind, id) in [(Kind::Character, 0), (Kind::Character, u32::MAX), (Kind::Character, inherited), (Kind::Paragraph, u32::MAX)] {
        assert!(open(&mut app, kind, id).is_err());
        assert_eq!(app.ui.type_panels, panels);
        assert!(app.framework.dialogs.stack().is_empty());
    }
    app.run("type.paragraphStyle.set", json!({"id":0,"attrs":{"color":"#112233"}})).unwrap();
    let picker = open(&mut app, Kind::Paragraph, 0).unwrap();
    set(&mut app, picker, "#abcdef");
    confirm_style(&mut app, picker);
    assert_eq!(color_picker_ui::hex(color(&app.session.active().unwrap().doc.text_styles, Kind::Paragraph, 0).unwrap().to_rgb()), "#abcdef");
}
