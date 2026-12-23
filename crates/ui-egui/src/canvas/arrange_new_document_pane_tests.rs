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
        /// The pane whose front document gets New Window for Document, the extra view then moved to `pane` as its
        /// front tab: the previous document's front view is an extra view, in another pane than its first view when
        /// this is not `pane`. `None`: the front view is the document's first view.
        extra_view_of: Option<usize>,
    }
    let cases = [
        Case { pane: 0, new_documents: 1, extra_view_of: None },
        Case { pane: 1, new_documents: 1, extra_view_of: None },
        Case { pane: 2, new_documents: 1, extra_view_of: None },
        Case { pane: 1, new_documents: 2, extra_view_of: None },
        Case { pane: 2, new_documents: 3, extra_view_of: None },
        Case { pane: 1, new_documents: 1, extra_view_of: Some(1) },
        Case { pane: 1, new_documents: 1, extra_view_of: Some(2) },
        Case { pane: 2, new_documents: 2, extra_view_of: Some(0) },
        Case { pane: 0, new_documents: 1, extra_view_of: Some(2) },
    ];
    for Case { pane, new_documents, extra_view_of } in cases {
        let mut h = three_up();
        assert_eq!(panes(&h).len(), 3, "3-up shows three panes");
        let front = panes(&h)[extra_view_of.unwrap_or(pane)].1.expect("the pane shows a document");
        super::activate_view(h.state_mut(), front);
        h.run_steps(2);
        if extra_view_of.is_some() {
            let ctx = h.ctx.clone();
            crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
            h.run_steps(4);
            let active = h.state().session.active_index().expect("a document is active");
            let extra = super::front_key(h.state(), active).expect("the active document has a front view");
            assert_ne!(extra.view, 0, "New Window for Document makes an extra view the front view");
            // Move the extra view to the active pane, in front.
            let groups = &mut h.state_mut().ui.document_windows.docked;
            for group in groups.iter_mut() {
                group.documents.retain(|key| *key != extra);
                if group.shown == Some(extra) {
                    group.shown = group.documents.first().copied();
                }
            }
            groups[pane].documents.push(extra);
            groups[pane].shown = Some(extra);
            h.run_steps(2);
            assert_eq!(panes(&h)[pane].1, Some(extra), "the extra view is the front view of pane {pane}");
        }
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
