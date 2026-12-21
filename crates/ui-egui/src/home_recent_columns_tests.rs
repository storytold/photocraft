//! #19553: the Home screen's recent list is a table of Name, Type, Recent and Size, filled from each file's last open,
//! format and size; a grid card shows the name without its extension and the extension as a badge.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};

use crate::PhotocraftApp;
use craft::ui::shell::RecentView;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Home screen in `view` over `recent`, oldest first as they were opened.
fn home(view: RecentView, recent: &[&str]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.chrome.home_recent_view = view;
    for path in recent {
        app.push_recent(path);
    }
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 760.0)).with_max_steps(64).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| crate::canvas::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

/// A temporary folder with `shot.tif`, a real file, and the path of `gone.psd`, which does not exist.
fn files() -> (tempfile::TempDir, String, String) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let real = dir.path().join("shot.tif");
    std::fs::write(&real, vec![0u8; 3000]).expect("the file is written");
    let gone = dir.path().join("gone.psd");
    (dir, real.to_string_lossy().into_owned(), gone.to_string_lossy().into_owned())
}

/// Every node of `role` with its name and bounds.
fn nodes(h: &H, role: Role) -> Vec<(String, egui::Rect)> {
    h.query_all(By::new().role(role))
        .filter_map(|node| {
            let name = node.accesskit_node().label().unwrap_or_default();
            node.accesskit_node()
                .bounding_box()
                .map(|b| (name, egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))))
        })
        .collect()
}

/// The list view heads the recent files with Name, Type, Recent and Size, and fills a real file's row with its format,
/// how long ago it opened and its size. A file that no longer exists keeps its row, with no size.
#[test]
fn the_recent_list_shows_type_recent_and_size_for_each_file() {
    let (_dir, real, gone) = files();
    let h = home(RecentView::List, &[&gone, &real]);
    let mut headers = nodes(&h, Role::ColumnHeader);
    headers.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    let names: Vec<&str> = headers.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Name", "Type", "Recent", "Size"], "the list is headed by the four columns, in reading order");

    let rows = nodes(&h, Role::ListItem);
    let row =
        |name: &str| rows.iter().find(|(label, _)| label.starts_with(name)).map(|(_, rect)| *rect).unwrap_or_else(|| panic!("{name} has a row: {rows:?}"));
    let cells = nodes(&h, Role::Cell);
    // The text of the cell on `row` under the header `column`, if there is one.
    let cell = |row: egui::Rect, column: &str| {
        let span = headers.iter().find(|(name, _)| name == column).map(|(_, rect)| *rect).expect("the header shows");
        cells
            .iter()
            .find(|(_, rect)| row.contains(rect.center()) && span.x_range().contains(rect.center().x))
            .map(|(text, _)| text.clone())
            .filter(|text| !text.is_empty())
    };

    let shot = row("shot");
    assert_eq!(cell(shot, "Name").as_deref(), Some("shot"), "the name shows without its extension");
    let kind = cell(shot, "Type").expect("a real file has a type");
    assert_ne!(kind, "TIF", "the type names the format, not only the extension");
    assert!(cell(shot, "Recent").is_some(), "a file opened in this session says when");
    assert!(cell(shot, "Size").is_some(), "a real file has a size");

    let gone_row = row("gone");
    assert_eq!(cell(gone_row, "Name").as_deref(), Some("gone"), "a missing file keeps its row");
    assert_eq!(cell(gone_row, "Size"), None, "a missing file has no size");
}

/// A recent card shows the name without its extension and the extension, in capitals, as a badge that is part of the
/// card's accessible name.
#[test]
fn recent_cards_show_the_name_without_its_extension_and_badge_the_type() {
    let (_dir, real, _) = files();
    let h = home(RecentView::Grid, &[&real]);
    assert!(h.query_by_label("shot.tif").is_none(), "the card does not show the whole file name");
    let card = h.query_all_by_label_contains("File type: TIF").next().expect("the card carries the extension badge");
    let name = card.accesskit_node().label().unwrap_or_default();
    assert!(name.starts_with("shot") && !name.starts_with("shot.tif"), "the card is named for the file without its extension: {name}");
}

/// Emptying the recent list in Preferences (or by an agent) forgets when its files were opened, not only the paths;
/// a path still listed keeps its time.
#[test]
fn clearing_the_recent_list_in_preferences_forgets_the_open_times() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.push_recent("/work/a.psd");
    app.push_recent("/work/b.png");
    app.run("prefs.set", serde_json::json!({"values": {"fileHandling.recentFiles": ["/work/b.png"]}})).expect("the list is set");
    app.sync_recent();
    let opened = &app.session.prefs().file_handling.recent_opened;
    assert!(!opened.contains_key("/work/a.psd"), "a path taken off the list loses its time: {opened:?}");
    assert!(opened.contains_key("/work/b.png"), "a path still listed keeps its time: {opened:?}");
    app.run("prefs.set", serde_json::json!({"values": {"fileHandling.recentFiles": []}})).expect("the list is cleared");
    app.sync_recent();
    assert!(app.session.prefs().file_handling.recent_opened.is_empty(), "an empty list keeps no times");
}
