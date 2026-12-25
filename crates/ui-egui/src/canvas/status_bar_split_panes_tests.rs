//! #28304: in the n-up and Tile layouts each pane shows its whole status bar, and no other one lies under the window
//! (real app).

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn arrange(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(6);
}

/// Every status bar on screen with the Zoom field in it, by the parts of them that show.
fn bars(h: &H) -> Vec<(Rect, Rect)> {
    let fields: Vec<Rect> = h.query_all_by_role(Role::SpinButton).filter(|n| n.accesskit_node().label().as_deref() == Some("Zoom")).map(|n| n.rect()).collect();
    h.query_all_by_role_and_label(Role::Group, "Status")
        .map(|bar| {
            let bar = bar.rect();
            let field = fields.iter().find(|field| bar.contains(field.center())).expect("the bar has a Zoom field");
            (bar, *field)
        })
        .collect()
}

#[test]
fn every_pane_shows_its_whole_status_bar_and_the_window_no_other() {
    let mut h: H = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        for _ in 0..6 {
            app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        }
        app
    });
    h.run_steps(8);
    let single = bars(&h);
    let &[(single_bar, single_field)] = single.as_slice() else { panic!("one status bar for one tab bar: {single:?}") };

    for id in ["window.arrange.sixUp", "window.arrange.tile"] {
        arrange(&mut h, id);
        let area = h.state().last_canvas_rect;
        assert!((area.bottom() - single_bar.bottom()).abs() <= 1.0, "{id}: the panes reach down to where the single bar ended");
        let panes = super::arranged_panes(h.state(), area).expect("the documents are arranged");
        let shown = bars(&h);
        assert_eq!((panes.len(), shown.len()), (6, 6), "{id}: a status bar per pane and no other");
        for (_, pane) in panes {
            let (bar, field) = shown.iter().find(|(bar, _)| pane.contains(bar.center())).expect("the pane's status bar");
            assert!((bar.height() - single_bar.height()).abs() <= 1.0 && pane.expand(0.5).contains_rect(*bar), "{id}: {bar:?} in {pane:?}");
            assert!((field.height() - single_field.height()).abs() <= 0.5, "{id}: the field shows at full height: {field:?}, {single_field:?}");
            assert!(bar.expand(0.5).contains_rect(*field), "{id}: {field:?} in {bar:?}");
        }
    }

    // The message the bar under the window showed is in the active pane's bar, with no input to bring it there.
    h.state_mut().ui.status = "A plain message".into();
    h.run_steps(3);
    let app = h.state();
    let active = app.session.active_index().unwrap();
    let panes = super::arranged_panes(app, app.last_canvas_rect).unwrap();
    let pane = panes.iter().find(|(shown, _)| *shown == active).expect("the active pane").1;
    assert!(pane.contains(h.get_by_label("A plain message").rect().center()), "the active pane's bar shows the message");
}
