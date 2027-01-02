//! #31511: the Bullets and Numbering section on a type layer's Properties page has the Paragraph panel's list buttons.

use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::text::ListMarker;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const NAMES: [&str; 2] = ["Bulleted list", "Numbered list"];

/// The Properties panel over a new document.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
    app.sync_views();
    let h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(600.0, 2400.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn pressed(h: &H) -> [bool; 2] {
    NAMES.map(|name| h.get_by_label(name).accesskit_node().toggled() == Some(Toggled::True))
}

fn click(h: &mut H, name: &str) {
    h.get_by_label(name).click_accesskit();
    h.run_steps(4);
}

/// The marker of each paragraph run of `layer`: 'b' bulleted, 'n' numbered, '-' none.
fn markers(app: &PhotocraftApp, layer: LayerId) -> Vec<char> {
    let LayerContent::Text(text) = &app.session.active().unwrap().doc.layer(layer).unwrap().content else { panic!("a type layer") };
    let marker = |list: Option<&ListMarker>| match list {
        Some(ListMarker::Bullet { .. }) => 'b',
        Some(ListMarker::Numbered { .. }) => 'n',
        None => '-',
    };
    let mut found: Vec<char> = text.paragraphs.iter().map(|run| marker(run.style.list.as_ref().map(|list| &list.marker))).collect();
    found.dedup();
    found
}

#[test]
fn the_type_page_has_the_list_buttons_in_a_section_of_their_own() {
    let mut h = harness();
    let made = h.state_mut().run("type.create", json!({"text": "One\nTwo\nThree", "x": 300, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    h.run_steps(6);
    let steps = |h: &H| h.state().session.active().unwrap().history.past_len();
    let top = |name: &str| h.query_all_by_label(name).map(|node| node.rect().top()).reduce(f32::min).unwrap_or_else(|| panic!("no {name}"));
    let header = h.query_all_by_label("Bullets and Numbering").find_map(|node| node.accesskit_node().data().is_expanded());
    assert_eq!(header, Some(true), "a section, open at first");
    assert!(top("Dynamic Text") < top("Bullets and Numbering") && top("Bullets and Numbering") < top("Type Options"));

    let before = steps(&h);
    click(&mut h, NAMES[0]);
    assert_eq!((markers(h.state(), id), pressed(&h)), (vec!['b'], [true, false]));
    click(&mut h, NAMES[1]);
    assert_eq!((markers(h.state(), id), pressed(&h)), (vec!['n'], [false, true]));
    assert_eq!(steps(&h), before + 2, "one step for each click");
    click(&mut h, NAMES[1]);
    assert_eq!(markers(h.state(), id), ['-']);

    // While the text is edited, the caret's paragraph alone, as in the Paragraph panel.
    h.state_mut().ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 5,
        anchor: 5,
        session: "type-page-lists".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    });
    h.run_steps(4);
    click(&mut h, NAMES[0]);
    assert_eq!((markers(h.state(), id), pressed(&h)), (vec!['-', 'b', '-'], [true, false]));
}
