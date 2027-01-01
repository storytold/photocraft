//! #29025: the order, labels and separators of the Indexed Color dialog's four lists.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

use super::filter_dialog::open;
use crate::PhotocraftApp;

/// The options of the list whose closed menu shows `value`, with `―` where a separator sits, in list order.
fn list_of(value: &str) -> Vec<String> {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.state_mut().run("file.new", json!({"width": 2, "height": 1})).unwrap();
    open(h.state_mut(), "image.mode.indexedColor").unwrap();
    h.run_steps(3);
    h.query_all_by_role(Role::ComboBox).find(|node| node.value().as_deref() == Some(value)).expect("the menu at its default").click();
    h.run_steps(3);
    h.query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| if n.accesskit_node().role() == Role::ListBoxOption { n.accesskit_node().label().unwrap_or_default() } else { "―".into() })
        .collect()
}

#[test]
fn indexed_color_lists_are_ordered_labelled_and_grouped() {
    assert_eq!(
        list_of("Local (Selective)"),
        [
            "Exact",
            "System (Mac OS)",
            "System (Windows)",
            "Web",
            "Uniform",
            "―",
            "Local (Perceptual)",
            "Local (Selective)",
            "Local (Adaptive)",
            "―",
            "Master (Perceptual)",
            "Master (Selective)",
            "Master (Adaptive)",
            "―",
            "Previous"
        ]
    );
    assert_eq!(list_of("Black and White"), ["None", "―", "Black and White", "Primaries", "Web"]);
    assert_eq!(list_of("None"), ["None", "―", "Foreground Color", "Background Color", "White", "Black", "50% Gray", "Netscape Gray", "―", "Custom…"]);
    assert_eq!(list_of("Diffusion"), ["None", "―", "Diffusion", "Pattern", "Noise"]);
}
