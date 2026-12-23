//! #28419: with the documents in several panes (Window › Arrange), a new document opens as the last tab of the pane
//! the active document is in, and the other panes keep their tabs and the document they show (real app).

use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::ViewKey;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with the documents W1..W4 in 3-up Vertical.
fn three_up() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for n in 1..=4 {
            app.run("file.new", json!({"width": 300, "height": 200, "name": format!("W{n}")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.set_active(0);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.threeUpVertical", json!({})).unwrap();
    h.run_steps(4);
    h
}

/// The tabs of each pane in order, and the view the pane shows.
fn panes(h: &H) -> Vec<(Vec<ViewKey>, Option<ViewKey>)> {
    h.state().ui.document_windows.docked.iter().map(|group| (group.documents.clone(), group.shown)).collect()
}

#[test]
fn a_new_document_opens_as_the_last_tab_of_the_active_pane() {
    struct Case {
        pane: usize,
        new_documents: usize,
    }
    let cases = [
        Case { pane: 0, new_documents: 1 },
        Case { pane: 1, new_documents: 1 },
        Case { pane: 2, new_documents: 1 },
        Case { pane: 1, new_documents: 2 },
        Case { pane: 2, new_documents: 3 },
    ];
    for Case { pane, new_documents } in cases {
        let mut h = three_up();
        assert_eq!(panes(&h).len(), 3, "3-up shows three panes");
        let front = panes(&h)[pane].1.expect("the pane shows a document");
        super::activate_view(h.state_mut(), front);
        h.run_steps(2);
        let mut expected = panes(&h);

        for i in 1..=new_documents {
            h.state_mut().run("file.new", json!({"width": 100, "height": 100, "name": format!("N{i}")})).unwrap();
            h.run_steps(4);

            let new = ViewKey::first(h.state().session.active().expect("a document is active").doc.id);
            assert_eq!(h.state().session.active().map(|st| st.doc.name.clone()), Some(format!("N{i}")), "the new document is active");
            expected[pane].0.push(new);
            expected[pane].1 = Some(new);
            assert_eq!(panes(&h), expected, "with pane {pane} active, only that pane gains new document {i} of {new_documents}, as its last tab");
        }
    }
}
