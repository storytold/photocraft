//! #30116: the Document page's Mode list greys the modes the Image › Mode commands refuse: Bitmap and Duotone in
//! an RGB document, where picking one only opened a dialog that could not apply.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::properties;
use crate::PhotocraftApp;

fn greyed(setup: &[&str]) -> Vec<(String, bool)> {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "resolution": 72, "background": "white"})).unwrap();
    for id in setup {
        app.run(id, json!({})).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(300.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Color Mode").click();
    h.run_steps(3);
    h.query_all_by_role(Role::ListBoxOption).map(|n| (n.accesskit_node().label().unwrap_or_default().to_string(), n.accesskit_node().is_disabled())).collect()
}

fn is_greyed(list: &[(String, bool)], label: &str) -> bool {
    list.iter().find(|(l, _)| l == label).map(|(_, g)| *g).unwrap()
}

#[test]
fn bitmap_and_duotone_are_greyed_in_an_rgb_document() {
    let list = greyed(&[]);
    assert!(is_greyed(&list, "Bitmap"));
    assert!(is_greyed(&list, "Duotone"));
    assert!(!is_greyed(&list, "RGB Color"), "the current mode stays pickable");
    assert!(!is_greyed(&list, "Grayscale"));
    let shown: Vec<&str> = list.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(shown, ["Bitmap", "Grayscale", "Duotone", "Indexed Color", "RGB Color", "CMYK Color", "Lab Color", "Multichannel"], "order unchanged");
}

#[test]
fn unmeasured_documents_keep_every_mode_pickable() {
    for setup in [&["image.mode.grayscale", "image.mode.bits16"][..], &["image.mode.bits16"][..]] {
        let list = greyed(setup);
        assert_eq!(list.len(), 8, "{setup:?}");
        assert!(list.iter().all(|(_, g)| !g), "{setup:?}: {list:?}");
    }
}

#[test]
fn bitmap_and_duotone_are_pickable_in_an_8_bit_grayscale_document() {
    let list = greyed(&["image.mode.grayscale"]);
    assert!(!is_greyed(&list, "Bitmap"));
    assert!(!is_greyed(&list, "Duotone"));
}
