//! #14643: the Fill dialog's Contents list shows separators after Color… and after History, as in the reference: the
//! colours, then Content-Aware, Pattern and History, then Black, 50% Gray and White. Entries, order and keys stay the
//! same. The Mode list that Fill and Stroke share keeps the separators of its blend row.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with a selection and the dialog `open` opens, hosted.
fn dialog(open: fn(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    open(&mut app);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 1400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

fn fill(app: &mut PhotocraftApp) {
    super::open(app);
}

fn stroke(app: &mut PhotocraftApp) {
    crate::dialogs::stroke_ui::open(app);
}

/// Opens the dropdown labelled `label` and reads the vertical centres of `options` in its list.
fn positions<const N: usize>(h: &mut H, label: &str, options: [&str; N]) -> [f32; N] {
    let combo = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} dropdown"));
    combo.click();
    h.run_steps(3);
    let positions = options.map(|option| h.get_by_role_and_label(Role::ListBoxOption, option).rect().center().y);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    positions
}

/// Whether the gap between `above` and `below` holds a separator: wider than one entry step by more than a pixel.
fn separated(above: f32, below: f32, step: f32) -> bool {
    below - above > step + 1.0
}

#[test]
fn contents_has_separators_after_color_and_after_history() {
    let mut h = dialog(fill);
    let labels = ["Foreground Color", "Background Color", "Color…", "Content-Aware", "Pattern", "History", "Black", "50% Gray", "White"];
    let y = positions(&mut h, "Contents", labels);
    let step = y[1] - y[0];
    assert!(step > 0.0, "the entries are listed top to bottom: {y:?}");
    for i in 1..y.len() {
        let gap = separated(y[i - 1], y[i], step);
        assert_eq!(gap, i == 3 || i == 6, "a separator between {} and {} only after Color… and History: {y:?}", labels[i - 1], labels[i]);
    }
}

#[test]
fn contents_keeps_its_entries_and_keys_in_order() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let row = rows(&app, None, None, false).into_iter().find(|r| r.key == "contents").expect("a Contents row");
    let ParamKind::Choice { options, .. } = &row.kind else { panic!("Contents is a choice row") };
    let keys: Vec<&str> = options.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["foreground", "background", "color", "contentAware", "pattern", "history", "black", "gray", "white"]);
}

#[test]
fn fill_and_stroke_mode_lists_keep_their_group_separators() {
    for (name, open) in [("Fill", fill as fn(&mut PhotocraftApp)), ("Stroke", stroke)] {
        let mut h = dialog(open);
        let [darker, lighten, screen] = positions(&mut h, "Mode", ["Darker Color", "Lighten", "Screen"]);
        assert!(separated(darker, lighten, screen - lighten), "{name}: a separator above Lighten");
    }
}
