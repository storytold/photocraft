//! Paragraph Style Options is a dialog with pages and no include checks (#29166): it edits a copy of the style, OK is one
//! history step and Cancel leaves everything as it was. The parts both kinds share are tested for character styles.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::character_style_options_dialog_tests::name_alert::{EMPTY, USED};
use crate::character_style_options_dialog_tests::{SETTLE, Window, call, click, fields, has, is_open, key, pointer, row, set, state, type_over, window};
use crate::panels::type_panels_ui::color_picker::Kind;
use crate::panels::type_panels_ui::options_dialog;

fn open(h: &mut Window, style: u32) {
    options_dialog::open_kind(h.state_mut(), Kind::Paragraph, style).unwrap();
    h.run_steps(SETTLE);
}

/// The attributes the stored style sets, character and paragraph ones.
fn stored(h: &Window) -> (Value, Value) {
    let style = &h.state().session.active().unwrap().doc.text_styles.paragraph[0];
    (json!(style.char_attrs), json!(style.para_attrs))
}

#[test]
fn a_double_click_opens_the_dialog_on_its_pages_and_new_does_not() {
    let (mut h, _, style) = window(true);
    click(&mut h, "Create new style (from the selected type)");
    assert!(!is_open(&h), "New opens no options");
    let at = row(&h, "Strong");
    pointer(&mut h, at, Modifiers::NONE, 2);
    assert!(is_open(&h) && has(&h, "Paragraph Style Options"));
    let tops: Vec<f32> = ["Basic Character Formats", "Advanced Character Formats", "Indents and Spacing", "Hyphenation"]
        .map(|page| {
            let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().as_deref() == Some(page);
            h.query_all_by_role(Role::ListItem).chain(h.query_all_by_role(Role::ListBoxOption)).find(named).expect(page).rect().top()
        })
        .to_vec();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "{tops:?}");
    assert!(set(&mut h, "page", json!("openType")).is_err(), "a page without settings is not there");
    set(&mut h, "page", json!("indents")).unwrap();
    let labels = ["Alignment", "Indent left margin", "Indent right margin", "Indent first line", "Add space before paragraph", "Add space after paragraph"];
    let named = |n: &egui_kittest::Node<'_>, name: &str| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':').eq_ignore_ascii_case(name));
    let tops: Vec<f32> = labels
        .map(|field| {
            h.query_all_by_role(Role::SpinButton)
                .chain(h.query_all_by_role(Role::ComboBox))
                .find(|n| named(n, field))
                .unwrap_or_else(|| panic!("{field} is shown"))
                .rect()
                .top()
        })
        .to_vec();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "{tops:?}");
    assert!(h.query_all_by_label_contains("Include ").next().is_none(), "no include checks");
    key(&mut h, Key::Escape);
    open(&mut h, style);
    assert_eq!(fields(&h)["page"], "basic", "it always opens on the first page");
}

#[test]
fn ok_is_one_step_and_stores_only_what_changed() {
    let (mut h, layer, style) = window(true);
    let (before, own) = (state(&h, layer), stored(&h));
    open(&mut h, style);
    // Tracking is not set by the style. The value it opened with is no attribute, also after another one.
    let tracking = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Tracking");
    let at = h.query_all_by_role(Role::SpinButton).find(tracking).expect("the Tracking field").rect().center();
    for typed in ["0", "50", "0", "50"] {
        pointer(&mut h, at, Modifiers::NONE, 1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(2);
        h.event(Event::Text(typed.to_owned()));
        h.run_steps(2);
        key(&mut h, Key::Enter);
        assert_eq!(fields(&h)["attrs"].get("tracking").is_some(), typed != "0", "{typed}: {}", fields(&h));
    }
    set(&mut h, "name", json!("Loud")).unwrap();
    let mut attrs = fields(&h)["attrs"].clone();
    attrs["space_before_pt"] = json!(7.0);
    set(&mut h, "attrs", attrs).unwrap();
    assert_eq!(state(&h, layer), before, "nothing reaches the document before OK");
    let shown = crate::canvas::display_doc(h.state_mut(), 0).0;
    assert_eq!(shown.text_styles.paragraph[0].para_attrs["space_before_pt"], 7.0, "the canvas shows the pending style");
    click(&mut h, "OK");
    let after = state(&h, layer);
    assert_eq!((after.2, &after.0["paragraph"][0]["name"]), (before.2 + 1, &json!("Loud")));
    let mut character = own.0;
    character["tracking"] = json!(50.0);
    assert_eq!(stored(&h), (character, json!({"space_before_pt": 7.0})));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(state(&h, layer), before);
}

/// Basic Paragraph sets no colour itself: the picker starts from the one it results in, and keeps its name.
#[test]
fn the_colour_of_basic_paragraph_is_pending_until_ok() {
    let (mut h, layer, _) = window(true);
    let before = state(&h, layer);
    for ok in [false, true] {
        open(&mut h, 0);
        assert!(set(&mut h, "name", json!("Other")).is_err());
        click(&mut h, "Text color");
        assert!(has(&h, "Color Picker (Text Color)"));
        let picker = h.state().framework.dialogs.stack().top().unwrap();
        set(&mut h, "color", json!("#00ff00")).unwrap();
        crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
        h.run_steps(SETTLE);
        assert!(is_open(&h) && fields(&h)["attrs"].get("color").is_some(), "the picker's OK sets the pending colour");
        assert_eq!(state(&h, layer), before);
        click(&mut h, if ok { "OK" } else { "Cancel" });
        assert_eq!(state(&h, layer) != before, ok);
    }
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(state(&h, layer), before, "one Undo restores the style and the layers");
}

#[test]
fn an_open_text_edit_is_committed_first() {
    let (mut h, layer, style) = window(true);
    let app = h.state_mut();
    app.sync_views();
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let session = app.ui.text_edit.as_ref().expect("the edit starts").session.clone();
    app.run("type.edit", json!({"layer": layer, "replace": {"start": 0, "end": 1, "text": "x"}, "coalesce": session})).unwrap();
    let entries = |app: &crate::PhotocraftApp| app.session.active().unwrap().history.entries();
    let earlier = entries(app).len();
    crate::menus::invoke(app, &ctx, "window.panel.paragraphStyles", json!({"options": style})).unwrap();
    assert_eq!((entries(app).len(), entries(app).last().map(String::as_str)), (earlier, Some("Edit Type Layer")));
    h.run_steps(SETTLE);
    assert!(is_open(&h) && h.state().ui.text_edit.is_none());
    let before = state(&h, layer);
    set(&mut h, "attrs", json!({"align": "Center"})).unwrap();
    click(&mut h, "OK");
    assert_eq!(state(&h, layer).2, before.2 + 1, "the options are a step of their own");
    let doc = &h.state().session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Text(text) = &doc.layer(LayerId(layer)).unwrap().content else { panic!("a type layer") };
    assert!(text.text.starts_with('x'), "the typed text stays");
}

/// OK with an empty name or another paragraph style's name shows a message and keeps the options open (#29179).
#[test]
fn ok_with_an_empty_or_used_name_shows_a_message_and_keeps_the_options_open() {
    let (mut h, layer, style) = window(true);
    let before = state(&h, layer);
    open(&mut h, style);
    for (typed, message) in [(" ", EMPTY), ("Basic Paragraph", USED)] {
        type_over(&mut h, Role::TextInput, "Style name", typed);
        click(&mut h, "OK");
        assert!(has(&h, message), "{typed:?}: the message says why");
        let inspected = call(&mut h, "ui.inspect", json!({}));
        let top = inspected["result"]["dialogs"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(top["fields"], json!({"title": "Paragraph Style Options", "message": message}), "{typed:?}");
        assert_eq!(top["key"], "paragraphStyleName");
        key(&mut h, Key::Enter);
        assert!(is_open(&h) && !has(&h, message), "{typed:?}: its OK closes the message alone");
        assert_eq!(fields(&h)["name"], typed.trim(), "{typed:?}: the typed name stays");
        assert_eq!(state(&h, layer), before, "{typed:?}: nothing reaches the document");
        let reply = call(&mut h, "ui.dialog.confirm", json!({"dialog": "top"}));
        assert!(reply["error"].to_string().contains(message), "{typed:?}: automation gets the reason: {reply}");
        h.run_steps(SETTLE);
        key(&mut h, Key::Enter);
    }
    set(&mut h, "name", json!("Loud")).unwrap();
    click(&mut h, "OK");
    assert!(!is_open(&h), "a free name is taken");
    assert_eq!(state(&h, layer).0["paragraph"][0]["name"], "Loud");
}
