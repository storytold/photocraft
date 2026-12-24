//! #16886: every pane of Window › Arrange's n-up and Tile layouts has a tab bar of its own over the documents in that
//! pane, in place of the window's single tab bar, and a status bar of its own with the zoom field and the readout of
//! the document it shows (real app).

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The six documents' sizes: each different, so each readout differs.
const SIZES: [(u32, u32); 6] = [(640, 480), (480, 640), (800, 360), (360, 360), (560, 400), (400, 560)];

/// The app at `width` points with six documents named W1..W6 followed by `suffix` in one tab strip, W1 active.
fn six_documents(width: f32, suffix: &str) -> H {
    let suffix = suffix.to_owned();
    let mut h = Harness::builder().with_size(vec2(width, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for (n, (width, height)) in SIZES.iter().enumerate() {
            app.run("file.new", json!({"width": width, "height": height, "name": format!("W{}{suffix}", n + 1)})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.set_active(0);
    h.run_steps(2);
    h
}

/// [`six_documents`] after 3-up Vertical.
fn three_up(width: f32, suffix: &str) -> H {
    let mut h = six_documents(width, suffix);
    run(&mut h, "window.arrange.threeUpVertical");
    h
}

fn run(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
}

/// A pane: the names of its group's documents (sorted), the document it shows, its rect and its canvas's.
struct Pane {
    names: Vec<String>,
    shown: usize,
    rect: Rect,
    canvas: Rect,
}

fn panes(h: &H) -> Vec<Pane> {
    let app = h.state();
    let area = app.last_canvas_rect;
    let placed = crate::canvas::document_area::arranged_panes(app, area).expect("the documents are arranged");
    let cells = crate::canvas::arranged_cells(app, area).expect("the documents are arranged");
    let groups = &app.ui.document_windows.docked;
    assert_eq!(placed.len(), groups.len(), "every group shows a document");
    groups
        .iter()
        .zip(placed.into_iter().zip(cells))
        .map(|(group, ((shown, rect), (_, canvas)))| {
            let mut names: Vec<String> = group
                .documents
                .iter()
                .filter_map(|&key| crate::canvas::tabs::document_index(app, key.doc))
                .map(|i| app.session.documents()[i].doc.name.clone())
                .collect();
            names.sort();
            Pane { names, shown, rect, canvas }
        })
        .collect()
}

/// The document tabs on screen: the name of each (its label up to " @") and its rect.
fn doc_tabs(h: &H) -> Vec<(String, Rect)> {
    h.query_all_by_role(Role::Tab)
        .filter_map(|n| {
            let label = n.accesskit_node().label()?.to_string();
            let name = label.split(" @").next()?.to_owned();
            name.starts_with('W').then(|| (name, n.rect()))
        })
        .collect()
}

/// The status bar zoom fields on screen.
fn zoom_fields(h: &H) -> Vec<Rect> {
    h.query_all_by_role(Role::SpinButton)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Zoom") && n.accesskit_node().bounding_box().is_some())
        .map(|n| n.rect())
        .collect()
}

fn click_at(h: &mut H, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

#[test]
fn each_pane_shows_a_tab_bar_of_exactly_its_documents() {
    // Wide enough for the first pane's four tabs side by side (W1..W4; W6 and W5 split off the end).
    let h = three_up(2400.0, "");
    let panes = panes(&h);
    assert_eq!(panes.len(), 3, "3-up shows three panes");
    let tabs = doc_tabs(&h);
    for n in 1..=SIZES.len() {
        let name = format!("W{n}");
        assert_eq!(tabs.iter().filter(|(tab, _)| *tab == name).count(), 1, "{name} has one tab: the window's tab bar is gone");
    }
    for (i, pane) in panes.iter().enumerate() {
        let mut inside: Vec<String> = tabs.iter().filter(|(_, rect)| pane.rect.contains_rect(*rect)).map(|(name, _)| name.clone()).collect();
        inside.sort();
        assert_eq!(inside, pane.names, "pane {i}'s tab bar holds its documents");
        for (name, rect) in tabs.iter().filter(|(_, rect)| pane.rect.contains_rect(*rect)) {
            assert!(rect.bottom() <= pane.canvas.top() + 0.5, "{name}'s tab is above its pane's canvas");
        }
    }
}

/// #32247: the first pane's tab bar, left to right, after 3-up from Tile All with W4 active, as measured. A second view
/// stays beside its document's first one, and a tab moved in the pane stays where it was put when the layout changes.
#[test]
fn a_pane_tab_bar_keeps_the_panes_own_order() {
    let first_pane = |h: &H| {
        let pane = panes(h)[0].rect;
        let mut tabs: Vec<(String, Rect)> = doc_tabs(h).into_iter().filter(|(_, rect)| pane.contains_rect(*rect)).collect();
        tabs.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
        tabs.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
    };
    let index = |h: &H, name: &str| h.state().session.documents().iter().position(|st| st.doc.name == name).expect("the document is open");

    // Wide enough for five tabs side by side in one pane.
    let mut h = six_documents(2800.0, "");
    run(&mut h, "window.arrange.tileAllVertically");
    let w4 = index(&h, "W4");
    h.state_mut().session.set_active(w4);
    h.run_steps(2);
    run(&mut h, "window.arrange.threeUpVertical");
    assert_eq!(first_pane(&h), ["W4", "W3", "W5", "W6"]);
    assert_eq!(panes(&h)[0].shown, index(&h, "W4"), "W4 stays shown");
    assert_eq!(h.state().session.active_index(), Some(index(&h, "W4")), "and active");

    let (from, to) = (index(&h, "W6"), index(&h, "W4"));
    h.state_mut().run("document.move", json!({"document": from, "to": to})).unwrap();
    h.run_steps(2);
    run(&mut h, "window.arrange.threeUpHorizontal");
    run(&mut h, "window.arrange.threeUpVertical");
    assert_eq!(first_pane(&h), ["W6", "W4", "W3", "W5"], "the moved tab stays in front");

    run(&mut h, "window.arrange.newWindowForDocument");
    // The fifth tab may not fit.
    assert_eq!(first_pane(&h)[..4], ["W6", "W4", "W4", "W3"], "W4's second view is beside its first");
}

#[test]
fn a_pane_tab_shows_its_document_in_that_pane_and_activates_it() {
    let mut h = three_up(1600.0, "");
    let before = panes(&h);
    let (p, pane) = before.iter().enumerate().find(|(_, pane)| pane.names.len() > 1).expect("a pane with more than one document");
    let shown_name = h.state().session.documents()[pane.shown].doc.name.clone();
    let name = pane.names.iter().find(|name| **name != shown_name).expect("a document the pane does not show").clone();
    let at = doc_tabs(&h).into_iter().find(|(tab, _)| *tab == name).expect("its tab").1.center();
    click_at(&mut h, at);
    let after = panes(&h);
    let active = h.state().session.active_index().unwrap();
    assert_eq!(h.state().session.documents()[active].doc.name, name, "the clicked tab's document is active");
    assert_eq!(after[p].shown, active, "and its pane shows it");
    for (q, (was, now)) in before.iter().zip(&after).enumerate().filter(|(q, _)| *q != p) {
        assert_eq!(was.shown, now.shown, "pane {q} keeps its document");
    }

    // A tab of another pane, whose canvas lies under the hit surface of an inactive pane, takes its own click.
    let (_, other) = after.iter().enumerate().find(|(q, _)| *q != p).unwrap();
    let other_name = h.state().session.documents()[other.shown].doc.name.clone();
    let at = doc_tabs(&h).into_iter().find(|(tab, _)| *tab == other_name).expect("the other pane's tab").1.center();
    click_at(&mut h, at);
    assert_eq!(h.state().session.active_index(), Some(other.shown), "a tab of an inactive pane activates its document");
}

#[test]
fn each_pane_has_its_own_zoom_field_and_readout() {
    let mut h = three_up(1600.0, "");
    let panes = panes(&h);
    let fields = zoom_fields(&h);
    let mut readouts = Vec::new();
    for (i, pane) in panes.iter().enumerate() {
        let status = Rect::from_x_y_ranges(pane.rect.x_range(), pane.canvas.bottom()..=pane.rect.bottom());
        let mine: Vec<&Rect> = fields.iter().filter(|rect| pane.rect.contains_rect(**rect)).collect();
        assert_eq!(mine.len(), 1, "pane {i} has one zoom field");
        assert!(mine[0].top() >= pane.canvas.bottom() - 0.5, "pane {i}'s zoom field is below its canvas");
        let mut labels: Vec<String> = h
            .query_all(by().predicate(|_| true))
            .filter(|n| n.accesskit_node().bounding_box().is_some() && status.contains_rect(n.rect()))
            .filter_map(|n| n.accesskit_node().label().map(|label| label.to_string()))
            .collect();
        labels.sort();
        readouts.push(labels);
    }
    for i in 1..readouts.len() {
        assert_ne!(readouts[i], readouts[0], "pane {i}'s status bar reads its own document, not pane 0's");
    }

    // A zoom typed into the field of a pane that is not active zooms only that pane's document.
    let active = h.state().session.active_index().unwrap();
    let pane = panes.iter().find(|pane| pane.shown != active).expect("an inactive pane");
    let zooms: Vec<f32> = h.state().ui.views.iter().map(|view| view.zoom).collect();
    let target = zooms[pane.shown] * 0.5;
    let field = *fields.iter().find(|rect| pane.rect.contains_rect(**rect)).unwrap();
    click_at(&mut h, field.center());
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(format!("{}", target * 100.0)));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(10);
    let now: Vec<f32> = h.state().ui.views.iter().map(|view| view.zoom).collect();
    assert!((now[pane.shown] - target).abs() < 1e-3, "the pane's document zooms to {target}, not {}", now[pane.shown]);
    for (d, (was, is)) in zooms.iter().zip(&now).enumerate().filter(|(d, _)| *d != pane.shown) {
        assert!((was - is).abs() < 1e-4, "document {d} keeps its zoom {was}, not {is}");
    }
}

#[test]
fn consolidate_all_to_tabs_brings_back_the_window_tab_bar() {
    let mut h = three_up(1600.0, "");
    run(&mut h, "window.arrange.consolidateAllToTabs");
    assert!(h.state().ui.document_windows.arrangement.is_none(), "the documents are in tabs again");
    let canvas = h.state().last_canvas_rect;
    let tabs = doc_tabs(&h);
    for n in 1..=SIZES.len() {
        let name = format!("W{n}");
        let mine: Vec<&Rect> = tabs.iter().filter(|(tab, _)| *tab == name).map(|(_, rect)| rect).collect();
        assert_eq!(mine.len(), 1, "{name} has one tab");
        assert!(mine[0].bottom() <= canvas.top() + 0.5, "{name}'s tab is on the window's tab bar above the canvas");
    }
}

#[test]
fn a_narrow_pane_cuts_its_tabs_inside_the_pane() {
    let h = three_up(900.0, " edited photograph with a long title.psd");
    let panes = panes(&h);
    let tabs = doc_tabs(&h);
    for (i, pane) in panes.iter().enumerate() {
        let name = h.state().session.documents()[pane.shown].doc.name.clone();
        let (_, rect) = tabs.iter().find(|(tab, _)| *tab == name).expect("the shown document's tab");
        assert!(pane.rect.contains_rect(*rect), "pane {i}'s shown tab {rect:?} stays inside the pane {:?}", pane.rect);
        // The full title is far wider than the pane: inside it, the tab shows only part of it.
        let full =
            h.ctx.fonts_mut(|fonts| fonts.layout_no_wrap(format!("{name} @ 100% (RGB/8)"), egui::FontId::proportional(11.0), egui::Color32::WHITE).size().x);
        assert!(full > pane.rect.width(), "the title ({full}) is wider than pane {i} ({})", pane.rect.width());
    }
    for (name, rect) in &tabs {
        assert!(panes.iter().any(|pane| pane.rect.contains_rect(*rect)), "{name}'s tab {rect:?} lies inside a pane");
    }
}
