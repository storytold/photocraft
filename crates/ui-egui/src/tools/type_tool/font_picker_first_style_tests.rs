//! #17344: a family row clicked in the options bar's font popup applies that family's first listed style (the first
//! row under its chevron), not the current style name; a style row applies its own style. One history step each.
//! #17345: a typed search lists "Family Style" rows, and picking one applies exactly that style.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// The most passes a harness may take to settle. The list asks for a pass after each one while job threads read the
/// rows' sample faces, so how many it takes depends on the machine: only a list that never settles reaches this.
const SETTLE_STEPS: u64 = 4096;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A type layer in `font` / `style`, with the options bar shown.
fn bar_harness(font: &'static str, style: &'static str) -> H {
    Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("type.create", json!({"text": "Hello World", "font": font, "fontStyle": style, "size": 18})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        app.sync_views();
        app
    })
}

fn field(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_label("Font family").next().expect("the family field")
}

/// The names of the open font list's rows, top to bottom: the list holds only the rows it has room to show.
pub(super) fn shown_rows(h: &H) -> Vec<String> {
    let list = h.get_by_role_and_label(Role::ListBox, "Fonts").rect();
    let rows = h.query_all_by_role(Role::TreeItem).filter(|row| list.contains(row.rect().center()));
    let mut rows: Vec<(f32, String)> = rows.filter_map(|row| row.accesskit_node().label().map(|l| (row.rect().top(), l.to_string()))).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

/// Scrolls the open font list with the wheel until its rows meet `found`, from its top down: how far down a row is
/// depends on the fonts the test machine has, and the list opens on the current font (#32328).
pub(super) fn scroll_until(h: &mut H, what: &str, found: impl Fn(&[String]) -> bool) {
    let list = h.get_by_role_and_label(Role::ListBox, "Fonts").rect();
    let wheel = |h: &mut H, by: f32| {
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, by),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.run();
    };
    h.hover_at(list.center());
    h.run();
    if found(&shown_rows(h)) {
        return;
    }
    loop {
        let rows = shown_rows(h);
        wheel(h, list.height());
        if shown_rows(h) == rows {
            break;
        }
    }
    loop {
        let rows = shown_rows(h);
        if found(&rows) {
            return;
        }
        wheel(h, -list.height() / 3.0);
        assert_ne!(shown_rows(h), rows, "the list ends without {what}");
    }
}

/// The layer's family and style name.
fn face(app: &PhotocraftApp) -> (String, String) {
    let st = app.session.active().unwrap();
    let photocraft_doc::LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("type layer") };
    let style = &t.char_runs()[0].style;
    (style.font_family.clone(), crate::type_tool::selected_style(style))
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

#[test]
fn a_family_row_click_applies_the_familys_first_listed_style_as_one_step() {
    // The layer's style is one Inter also has, but not Inter's first: today's code would keep it.
    let mut h = bar_harness("JetBrains Mono", "SemiBold");
    h.run_steps(8);
    let before = history_len(h.state());
    field(&h).click();
    h.run();
    scroll_until(&mut h, "Inter", |rows| rows.iter().any(|row| row == "Inter"));
    h.get_by_role_and_label(Role::TreeItem, "Inter").click();
    h.run();
    h.run_steps(4);
    assert_eq!(face(h.state()), ("Inter".into(), "Regular".into()), "the first style under Inter's chevron, not SemiBold");
    assert_eq!(history_len(h.state()), before + 1, "the pick is one history step");
}

#[test]
fn a_style_row_under_the_chevron_still_applies_that_style() {
    let mut h = bar_harness("JetBrains Mono", "Regular");
    h.run_steps(8);
    let before = history_len(h.state());
    field(&h).click();
    h.run();
    scroll_until(&mut h, "Inter", |rows| rows.iter().any(|row| row == "Inter"));
    h.get_by_label("Expand Inter").click();
    h.run();
    scroll_until(&mut h, "SemiBold", |rows| rows.iter().any(|row| row == "SemiBold"));
    h.get_by_role_and_label(Role::TreeItem, "SemiBold").click();
    h.run();
    h.run_steps(4);
    assert_eq!(face(h.state()), ("Inter".into(), "SemiBold".into()));
    assert_eq!(history_len(h.state()), before + 1, "the pick is one history step");
}

#[test]
fn a_search_lists_family_style_rows_and_a_pick_applies_exactly_that_style() {
    for enter in [false, true] {
        let mut h = bar_harness("JetBrains Mono", "Regular");
        h.run_steps(8);
        let before = history_len(h.state());
        field(&h).click();
        h.run();
        // Any part of the name, any case, and every word in the same face.
        field(&h).type_text("mIBo TE");
        h.run();
        assert!(h.query_by_role_and_label(Role::ListBoxOption, "Inter SemiBold").is_some(), "the style row is named \"Family Style\"");
        assert!(h.query_by_role_and_label(Role::ListBoxOption, "Inter Regular").is_none(), "every word must match the same face");
        assert!(h.query_by_label("Expand Inter").is_none(), "a search result has no chevron");
        if enter {
            h.key_press(egui::Key::Enter);
        } else {
            h.get_by_role_and_label(Role::ListBoxOption, "Inter SemiBold").click();
        }
        h.run();
        h.run_steps(4);
        assert_eq!(face(h.state()), ("Inter".into(), "SemiBold".into()), "enter: {enter}");
        assert_eq!(history_len(h.state()), before + 1, "the pick is one history step (enter: {enter})");
    }
}
