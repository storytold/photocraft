//! #28409: closing the only document of a pane of Window › Arrange's layouts gives the pane's room to the other panes,
//! so no part of the document area stays empty. Measured in the reference application (real app).

use egui::{Rect, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with documents W1..W`count` tabbed in one strip, W1 active, then arranged by `layout`.
fn arranged(count: usize, layout: &str) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for i in 1..=count {
            app.run("file.new", json!({"width": 300, "height": 200, "name": format!("W{i}")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.set_active(0);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, &format!("window.arrange.{layout}"), json!({})).unwrap();
    h.run_steps(4);
    h
}

/// Makes `name` active and closes it with the File › Close command.
fn close(h: &mut H, name: &str) {
    let app = h.state_mut();
    let idx = app.session.documents().iter().position(|st| st.doc.name == name).expect("the document is open");
    app.session.set_active(idx);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().session.documents().iter().all(|st| st.doc.name != name), "{name} is closed");
}

/// The panes by the document they show, and the document area.
fn panes(h: &H) -> (Vec<(String, Rect)>, Rect) {
    let app = h.state();
    let area = app.last_canvas_rect;
    let docs = app.session.documents();
    let panes = super::arranged_panes(app, area).expect("the documents are arranged");
    (panes.into_iter().map(|(idx, pane)| (docs[idx].doc.name.clone(), pane)).collect(), area)
}

fn pane(panes: &[(String, Rect)], name: &str) -> Rect {
    panes.iter().find(|(shown, _)| shown == name).unwrap_or_else(|| panic!("{name} has a pane: {panes:?}")).1
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

#[test]
fn four_up_gives_a_closed_pane_to_the_one_below_and_leaves_the_other_column() {
    let mut h = arranged(4, "fourUp");
    let (before, _) = panes(&h);
    close(&mut h, "W1");
    let (after, area) = panes(&h);
    let left = pane(&after, "W4");
    assert!(near(left.height(), area.height()) && near(left.left(), area.left()), "W4 fills the left column of {area:?}: {after:?}");
    for name in ["W3", "W2"] {
        let (was, is) = (pane(&before, name), pane(&after, name));
        assert!(near(was.left(), is.left()) && near(was.top(), is.top()) && near(was.size().length(), is.size().length()), "{name} moved: {was:?} to {is:?}");
    }
}

#[test]
fn three_up_vertical_shares_the_width_after_any_pane_closes() {
    for name in ["W1", "W2", "W3"] {
        let mut h = arranged(3, "threeUpVertical");
        close(&mut h, name);
        let (after, area) = panes(&h);
        assert_eq!(after.len(), 2);
        assert!(after.iter().all(|(_, pane)| near(pane.width(), area.width() / 2.0)), "{name} closed: {after:?} in {area:?}");
    }
}

#[test]
fn a_pane_with_another_tab_stays_when_one_closes() {
    // W1..W4 in 3-up: the first pane holds W1 and W2.
    let mut h = arranged(4, "threeUpVertical");
    let (before, _) = panes(&h);
    close(&mut h, "W1");
    let (after, _) = panes(&h);
    assert_eq!(after.len(), 3, "{after:?}");
    assert!(before.iter().zip(&after).all(|((_, was), (_, is))| near(was.left(), is.left()) && near(was.width(), is.width())), "{before:?} to {after:?}");
}
