//! #33788: after a formatting key at the caret then Backspace, the character controls show the
//! style the next typed character gets: the caret's inherited style with only the explicitly
//! chosen settings on top. The chosen settings survive the deletion, and a deletion that moves
//! the caret into a run with other metrics shows that run's metrics.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;

fn harness(text: &str) -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let id = app.run("type.create", json!({"text": text, "size": 24, "x": 40, "y": 120})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(1280.0, 800.0)).build_eframe(move |_cc| app);
    h.run_steps(4);
    (h, LayerId(id))
}

fn edit_at_caret(h: &mut Harness<'static, Box<PhotocraftApp>>, caret: usize) {
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    if let Some(ed) = h.state_mut().ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (caret, caret);
    }
    h.run_steps(3);
}

fn layer(h: &Harness<'static, Box<PhotocraftApp>>, id: LayerId) -> photocraft_doc::TextLayer {
    let LayerContent::Text(t) = &h.state().session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a type layer") };
    t.clone()
}

/// The style the options bar / Character panel shows at the caret, as typed next.
fn shown(h: &PhotocraftApp) -> photocraft_doc::text::CharStyle {
    super::options_bar::styles_at(h).expect("a shown style").0
}

/// AB with A at 150 % and B at 80 % horizontal scale. Caret after B, faux bold toggled for the
/// next typed characters, then Backspace deletes B: the controls show A's 150 % with faux bold on,
/// not B's 80 %. Typing the next character gets 150 % with faux bold and the settings survive.
#[test]
fn backspace_after_a_caret_toggle_shows_the_new_inherited_metrics_with_the_chosen_toggle() {
    let (mut h, id) = harness("AB");
    h.state_mut().run("type.setStyle", json!({"layer": id.0, "range": [0, 1], "horizontalScale": 150, "fauxBold": false})).unwrap();
    h.state_mut().run("type.setStyle", json!({"layer": id.0, "range": [1, 2], "horizontalScale": 80})).unwrap();
    edit_at_caret(&mut h, 2);
    // Toggle faux bold for the characters typed next.
    crate::type_tool::toggle_char_style(h.state_mut(), crate::type_tool::CharToggle::FauxBold);
    h.run_steps(3);
    assert!(h.state().ui.type_insertion_style.is_some(), "a pending style at the caret");
    assert!(shown(h.state()).faux_bold, "faux bold shown after the toggle");
    // Backspace deletes B; the caret inherits A's 150 % but the pending faux bold stays.
    crate::canvas::testing::key(h.state_mut(), Key::Backspace, Modifiers::NONE);
    h.run_steps(3);
    let t = layer(&h, id);
    assert_eq!(t.text, "A", "B was deleted");
    let s = shown(h.state());
    assert!((s.horizontal_scale - 1.5).abs() < 1e-4, "the controls show A's 150 %, not B's 80 %: {}", s.horizontal_scale);
    assert!(s.faux_bold, "the chosen faux bold survives the deletion");
    // The next typed character gets A's 150 % with faux bold.
    crate::tools::type_tool::host::type_text(h.state_mut(), "X");
    super::commit(h.state_mut());
    let t = layer(&h, id);
    assert_eq!(t.text, "AX");
    let last = t.char_runs().last().unwrap().style.clone();
    assert!((last.horizontal_scale - 1.5).abs() < 1e-4, "X inherits A's 150 %: {}", last.horizontal_scale);
    assert!(last.faux_bold, "X gets the chosen faux bold");
}

/// A reset key at the caret (⇧⌘X horizontal scale back to 100 %) then Backspace: the controls show
/// the caret's inherited size, not the deleted run's, while the reset stays chosen for typing.
#[test]
fn a_reset_key_survives_backspace_and_the_shown_size_follows_the_new_neighbour() {
    let (mut h, id) = harness("AB");
    h.state_mut().run("type.setStyle", json!({"layer": id.0, "range": [0, 1], "size": 24, "horizontalScale": 100})).unwrap();
    h.state_mut().run("type.setStyle", json!({"layer": id.0, "range": [1, 2], "size": 48, "horizontalScale": 150})).unwrap();
    edit_at_caret(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::X);
    h.run_steps(3);
    assert!(h.state().ui.type_insertion_style.is_some(), "the reset keys a pending style");
    assert!((shown(h.state()).horizontal_scale - 1.0).abs() < 1e-4, "the reset shows 100 %");
    crate::canvas::testing::key(h.state_mut(), Key::Backspace, Modifiers::NONE);
    h.run_steps(3);
    let s = shown(h.state());
    assert!((s.size_pt - 24.0).abs() < 1e-4, "the controls show A's 24 pt, not B's 48 pt: {}", s.size_pt);
    assert!((s.horizontal_scale - 1.0).abs() < 1e-4, "the reset still shows 100 %");
    crate::tools::type_tool::host::type_text(h.state_mut(), "X");
    super::commit(h.state_mut());
    let t = layer(&h, id);
    let last = t.char_runs().last().unwrap().style.clone();
    assert!((last.size_pt - 24.0).abs() < 1e-4, "X takes A's 24 pt: {}", last.size_pt);
    assert!((last.horizontal_scale - 1.0).abs() < 1e-4, "X takes the reset 100 %: {}", last.horizontal_scale);
}
