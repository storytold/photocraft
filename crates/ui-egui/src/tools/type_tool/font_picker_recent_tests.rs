//! #17343: families picked in the options bar's font popup head its list, newest first, in a recent section.
//! Only the bundled families (Inter, JetBrains Mono) are relied on: test machines differ in their installed fonts.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::font_picker_first_style_tests::{WHOLE_LIST, family_list, reveal, wheel};
use crate::{PhotocraftApp, Services};

const SETTLE_STEPS: u64 = 64;

type H = Harness<'static, Box<PhotocraftApp>>;

fn bar_harness() -> H {
    Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        app.sync_views();
        app
    })
}

fn field(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_label("Font family").next().expect("the family field")
}

fn open(h: &mut H) {
    field(h).click();
    h.run();
}

/// The rows in view of the open popup, top to bottom, with their node ids: family rows, and the style rows a search
/// lists.
fn rows_in_view(h: &H) -> Vec<(egui::accesskit::NodeId, String)> {
    let nodes = h.query_all_by_role(Role::TreeItem).chain(h.query_all_by_role(Role::ListBoxOption));
    let mut rows: Vec<_> = nodes.filter_map(|n| n.accesskit_node().label().map(|l| (n.rect().top(), n.accesskit_node().locate().0, l.to_string()))).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, id, l)| (id, l)).collect()
}

/// Whether a row names a bundled family. The class column beside the list is left out.
fn bundled(label: &str) -> bool {
    label.starts_with("Inter") || label.starts_with("JetBrains Mono")
}

/// The rows a search lists in view that name a bundled family, top to bottom.
fn found(h: &H) -> Vec<String> {
    rows_in_view(h).into_iter().map(|(_, l)| l).filter(|l| bundled(l)).collect()
}

/// The rows of the whole open list that name a bundled family, top to bottom: the list draws only the rows in view, so
/// it is read page by page from its top, each row once.
fn rows(h: &mut H) -> Vec<String> {
    wheel(h, WHOLE_LIST);
    let mut rows = rows_in_view(h);
    for _ in 0..400 {
        let page = family_list(h).height() * 0.75;
        wheel(h, -page);
        let more: Vec<_> = rows_in_view(h).into_iter().filter(|(id, _)| rows.iter().all(|(seen, _)| seen != id)).collect();
        if more.is_empty() {
            return rows.into_iter().map(|(_, l)| l).filter(|l| bundled(l)).collect();
        }
        rows.extend(more);
    }
    panic!("the family list never ended");
}

fn close(h: &mut H) {
    h.key_press(egui::Key::Escape);
    h.run();
}

/// Picks `family` from a freshly opened popup: by its row (a click or a right-click), or typed and committed by Enter.
fn pick(h: &mut H, family: &str, how: &str) {
    open(h);
    match how {
        "enter" => {
            field(h).type_text(family);
            h.run();
            h.key_press(egui::Key::Enter);
        }
        _ => {
            reveal(h, Role::TreeItem, family);
            let row = h.query_all_by_role(Role::TreeItem).find(|n| n.accesskit_node().label().as_deref() == Some(family)).expect("the family row");
            if how == "right" { row.click_secondary() } else { row.click() }
        }
    }
    h.run();
    h.run_steps(4);
}

#[test]
fn picks_by_click_right_click_and_enter_head_the_reopened_list_newest_first() {
    let mut h = bar_harness();
    h.run_steps(8);
    open(&mut h);
    let before = rows(&mut h);
    assert!(before.iter().filter(|r| *r == "Inter").count() <= 1, "no recent section before a pick: {before:?}");
    close(&mut h);

    pick(&mut h, "JetBrains Mono", "right");
    assert_eq!(h.state().ui.recent_fonts.first().map(String::as_str), Some("JetBrains Mono"), "a right-click pick is recent");
    pick(&mut h, "Inter", "click");
    open(&mut h);
    let shown = rows(&mut h);
    assert_eq!(shown[..2], ["Inter", "JetBrains Mono"], "the recents come first, newest first: {shown:?}");
    assert_eq!(shown.iter().filter(|r| *r == "Inter").count(), 2, "the recent family is listed again with all families: {shown:?}");
    close(&mut h);

    pick(&mut h, "JetBrains", "enter");
    open(&mut h);
    let shown = rows(&mut h);
    assert_eq!(shown[..2], ["JetBrains Mono", "Inter"], "an Enter pick moves its family to the top: {shown:?}");
    close(&mut h);

    // At most the preference's number of families shows.
    h.state_mut().run("prefs.set", json!({"path": "type.recentFonts", "value": 1})).unwrap();
    h.run();
    open(&mut h);
    let shown = rows(&mut h);
    assert_eq!(shown.iter().filter(|r| *r == "Inter").count(), 1, "the older recent leaves the section: {shown:?}");
    assert_eq!(shown[0], "JetBrains Mono", "the newest stays: {shown:?}");
}

#[test]
fn a_search_hides_the_recent_section() {
    let mut h = bar_harness();
    h.run_steps(8);
    pick(&mut h, "JetBrains Mono", "click");
    pick(&mut h, "Inter", "click");
    open(&mut h);
    assert_eq!(rows(&mut h).iter().filter(|r| *r == "Inter").count(), 2, "the recent section shows without a search");
    field(&h).type_text("Mono");
    h.run();
    let shown = found(&h);
    assert!(shown.iter().any(|r| r.starts_with("JetBrains Mono")), "the match is listed: {shown:?}");
    assert!(!shown.iter().any(|r| r.starts_with("Inter")), "a search lists only what matches, no recent section: {shown:?}");
    assert_eq!(shown.iter().filter(|r| r.starts_with("JetBrains Mono")).count(), 1, "a recent family that matches is listed once: {shown:?}");
}
