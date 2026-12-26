//! #17343: families picked in the options bar's font popup head its list, newest first, in a recent section.
//! Only the bundled families (Inter, JetBrains Mono) are relied on: test machines differ in their installed fonts.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::font_picker_first_style_tests::{scroll_until, shown_rows};
use crate::{PhotocraftApp, Services};

/// The most passes a harness may take to settle. The list asks for a pass after each one while job threads read the
/// rows' sample faces, so how many it takes depends on the machine: only a list that never settles reaches this.
const SETTLE_STEPS: u64 = 4096;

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

/// The rows of the open popup that name a bundled family, top to bottom: family rows, and the style rows a search
/// lists. The class column beside the list is left out.
fn rows(h: &H) -> Vec<String> {
    let nodes = h.query_all_by_role(Role::TreeItem).chain(h.query_all_by_role(Role::ListBoxOption));
    let mut rows: Vec<(f32, String)> = nodes.filter_map(|n| n.accesskit_node().label().map(|l| (n.rect().top(), l.to_string()))).collect();
    rows.retain(|(_, l)| l.starts_with("Inter") || l.starts_with("JetBrains Mono"));
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, l)| l).collect()
}

/// Scrolls to where the open list has `family` again, below its recent section: a second row of that name, or one under
/// a family that is not a recent.
fn find_below_the_recents(h: &mut H, family: &str) {
    scroll_until(h, &format!("{family} among all families"), |rows| {
        let below = |pair: &[String]| pair[1] == family && !["Inter", "JetBrains Mono"].contains(&pair[0].as_str());
        rows.iter().filter(|row| *row == family).count() == 2 || rows.windows(2).any(below)
    });
}

/// The shown rows below the first one named `last_recent`: where the full list starts when that is the last recent.
fn rows_below(h: &H, last_recent: &str) -> Vec<String> {
    shown_rows(h).into_iter().skip_while(|row| row != last_recent).skip(1).collect()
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
            scroll_until(h, family, |rows| rows.iter().any(|row| row == family));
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
    let before = rows(&h);
    assert!(before.iter().filter(|r| *r == "Inter").count() <= 1, "no recent section before a pick: {before:?}");
    close(&mut h);

    pick(&mut h, "JetBrains Mono", "right");
    assert_eq!(h.state().ui.recent_fonts.first().map(String::as_str), Some("JetBrains Mono"), "a right-click pick is recent");
    pick(&mut h, "Inter", "click");
    open(&mut h);
    let shown = rows(&h);
    assert_eq!(shown[..2], ["Inter", "JetBrains Mono"], "the recents come first, newest first: {shown:?}");
    find_below_the_recents(&mut h, "Inter");
    close(&mut h);

    pick(&mut h, "JetBrains", "enter");
    open(&mut h);
    let shown = rows(&h);
    assert_eq!(shown[..2], ["JetBrains Mono", "Inter"], "an Enter pick moves its family to the top: {shown:?}");
    let all_families = rows_below(&h, "Inter");
    assert!(!all_families.is_empty(), "the full list follows the recents");
    close(&mut h);

    // At most the preference's number of families shows.
    h.state_mut().run("prefs.set", json!({"path": "type.recentFonts", "value": 1})).unwrap();
    h.run();
    open(&mut h);
    let shown = rows(&h);
    assert_eq!(shown[0], "JetBrains Mono", "the newest stays: {shown:?}");
    let below = rows_below(&h, "JetBrains Mono");
    assert!(below.starts_with(&all_families), "the older recent leaves the section, so the full list follows the newest: {below:?}");
}

#[test]
fn a_search_hides_the_recent_section() {
    let mut h = bar_harness();
    h.run_steps(8);
    pick(&mut h, "JetBrains Mono", "click");
    pick(&mut h, "Inter", "click");
    open(&mut h);
    assert_eq!(rows(&h)[..2], ["Inter", "JetBrains Mono"], "the recent section shows without a search");
    find_below_the_recents(&mut h, "Inter");
    // Not just "Mono": a machine's other monospaced families could fill the shown rows.
    field(&h).type_text("JetBrains");
    h.run();
    let shown = rows(&h);
    assert!(shown.iter().any(|r| r.starts_with("JetBrains Mono")), "the match is listed: {shown:?}");
    assert!(!shown.iter().any(|r| r.starts_with("Inter")), "a search lists only what matches, no recent section: {shown:?}");
    assert_eq!(shown.iter().filter(|r| r.starts_with("JetBrains Mono")).count(), 1, "a recent family that matches is listed once: {shown:?}");
}
