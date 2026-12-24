//! #27795: resting the pointer on a document tab shows its full title in a tooltip, wherever the tab is.

use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with a new document per name in `names`, the last one active, after `arrange` ran on it.
fn harness(names: &[&str], arrange: &[&str]) -> H {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for name in names {
            app.run("file.new", json!({"width": 400, "height": 300, "name": name})).unwrap();
        }
        app.sync_views();
        app
    });
    h.run_steps(4);
    for id in arrange {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
        h.run_steps(6);
    }
    h
}

/// The title and place of the one document tab whose title starts with `name`.
fn tab(h: &H, name: &str) -> (String, Rect) {
    let tabs: Vec<(String, Rect)> = h
        .query_all_by_role(Role::Tab)
        .filter_map(|node| Some((node.accesskit_node().label()?, node.rect())))
        .filter(|(label, _)| label.starts_with(name))
        .collect();
    assert_eq!(tabs.len(), 1, "one tab for {name}: {tabs:?}");
    tabs.into_iter().next().unwrap()
}

fn tips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|label| !label.is_empty()).collect()
}

/// Moves the clock on while the pointer stays where it is.
fn wait(h: &mut H, seconds: f64) {
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + seconds);
    h.step();
    h.input_mut().time = None;
    h.step();
}

/// Rests the pointer on the title of `name`'s tab; returns the title and the tooltips shown.
fn rest_on(h: &mut H, name: &str) -> (String, Vec<String>) {
    let (title, rect) = tab(h, name);
    h.hover_at(pos2(600.0, 795.0));
    h.step();
    wait(h, 1.0);
    assert!(tips(h).is_empty(), "no tooltip away from the tabs: {:?}", tips(h));
    h.hover_at(rect.center());
    h.step();
    wait(h, 1.0);
    (title, tips(h))
}

/// Whether some text painted in the last frame is `text`, whole.
fn painted_whole(h: &H, text: &str) -> bool {
    fn any(shape: &Shape, text: &str) -> bool {
        match shape {
            Shape::Text(shape) => shape.galley.text() == text && !shape.galley.elided,
            Shape::Vec(shapes) => shapes.iter().any(|shape| any(shape, text)),
            Shape::PaintChunk(shapes) => shapes.iter().any(|clipped| any(&clipped.shape, text)),
            _ => false,
        }
    }
    h.output().shapes.iter().any(|clipped| any(&clipped.shape, text))
}

#[test]
fn a_document_tab_shows_its_title_active_or_not_and_no_path() {
    let mut h = harness(&["First", "Second"], &[]);
    h.state_mut().session.active_mut().unwrap().path = Some("folder-of-the-file/Second.psd".into());
    h.run_steps(2);
    for name in ["First", "Second"] {
        let (title, shown) = rest_on(&mut h, name);
        assert!(title.contains("(RGB/8)"), "the tab shows the whole title: {title}");
        assert_eq!(shown, [title], "{name}: the tooltip is the tab's title, without the file's path");
    }
}

#[test]
fn tabs_of_arranged_panes_and_of_a_floating_window_show_their_titles() {
    for arrange in [&["window.arrange.twoUpVertical"][..], &["window.arrange.floatAllInWindows"][..]] {
        let mut h = harness(&["First", "Second", "Third"], arrange);
        let floats = arrange[0].contains("float");
        if floats {
            // A document opened while the active one floats joins its window, which then has a tab row.
            h.state_mut().run("file.new", json!({"width": 400, "height": 300, "name": "Joined"})).unwrap();
            h.run_steps(6);
        } else {
            assert!(h.state().ui.document_windows.docked.len() > 1, "the documents are laid out in panes");
        }
        let names: &[&str] = if floats { &["Third", "Joined"] } else { &["First", "Second", "Third"] };
        for name in names {
            let (title, shown) = rest_on(&mut h, name);
            assert_eq!(shown, [title], "{arrange:?}: {name}");
        }
    }
}

#[test]
fn a_cut_title_shows_once_in_the_tooltip() {
    let long = "Quarterly report for the board of directors, final revision with every appendix ".repeat(4);
    let mut h = harness(&[long.trim()], &[]);
    let (title, _) = tab(&h, "Quarterly");
    assert!(!painted_whole(&h, &title), "the strip cuts the title");
    assert_eq!(rest_on(&mut h, "Quarterly").1, [title]);
}

#[test]
fn tooltips_switched_off_hide_the_tabs_tooltip() {
    let mut h = harness(&["First"], &[]);
    h.state_mut().run("prefs.set", json!({"values": {"interface.showTooltips": false}})).unwrap();
    h.run_steps(2);
    assert!(rest_on(&mut h, "First").1.is_empty(), "no tooltip with Tooltips off");
}
