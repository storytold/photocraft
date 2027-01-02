//! #18124: while ⇧ is held over the canvas with a marquee, the options bar shows Add to selection as the chosen mode,
//! and the stored mode again once the key is released. ⌥, ⇧⌥, the pointer off the canvas and the other selection tools
//! keep showing the stored mode.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const NEW: &str = "New selection";
const ADD: &str = "Add to selection";

/// The whole app with a new document and `tool` chosen, in the New mode.
fn harness(tool: Tool) -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.ui.tool = tool;
        app
    });
    h.run_steps(8);
    h
}

/// Whether the mode segment `label` shows as chosen.
fn chosen(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

/// The pointer at `at`, then `m` held; a few frames run after each.
fn hold(h: &mut H, at: Pos2, m: Modifiers) {
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    h.event(Event::ModifiersChanged(m));
    h.run_steps(2);
}

/// The middle of the canvas.
fn canvas(h: &H) -> Pos2 {
    h.state().last_canvas_rect.center()
}

/// One app for every case; the bar shows the other mode before each one, so it has to change for it.
#[test]
fn shift_alone_over_the_canvas_shows_add_for_the_marquees_and_nothing_else_does() {
    let mut h = harness(Tool::RectMarquee);
    assert!(chosen(&h, NEW) && !chosen(&h, ADD), "New is the stored mode");
    let focus = h.ctx.memory(|m| m.focused());
    let at = canvas(&h);
    hold(&mut h, at, Modifiers::SHIFT);
    assert!(chosen(&h, ADD), "Shift held over the canvas shows Add as chosen");
    assert!(!chosen(&h, NEW), "and New unselected");
    assert_eq!(h.state().ui.selection_mode(), 0, "holding the key leaves the stored mode");
    assert_eq!(h.ctx.memory(|m| m.focused()), focus, "the keyboard focus stays where it was");
    hold(&mut h, at, Modifiers::NONE);
    assert!(chosen(&h, NEW) && !chosen(&h, ADD), "the release shows the stored mode again");
    for m in [Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT] {
        hold(&mut h, at, Modifiers::SHIFT);
        assert!(chosen(&h, ADD), "before {m:?}");
        hold(&mut h, at, m);
        assert!(chosen(&h, NEW) && !chosen(&h, ADD), "{m:?} keeps the stored mode");
    }

    hold(&mut h, at, Modifiers::SHIFT);
    for (tool, adds) in [
        (Tool::Lasso, false),
        (Tool::EllipseMarquee, true),
        (Tool::MagicWand, false),
        (Tool::SingleRowMarquee, true),
        (Tool::Lasso, false),
        (Tool::SingleColumnMarquee, true),
    ] {
        h.state_mut().ui.tool = tool;
        h.run_steps(2);
        assert_eq!((chosen(&h, ADD), chosen(&h, NEW)), (adds, !adds), "{tool:?}");
    }
    let off = h.get_by_role_and_label(Role::RadioButton, NEW).rect().center();
    hold(&mut h, off, Modifiers::SHIFT);
    assert!(chosen(&h, NEW) && !chosen(&h, ADD), "the pointer over the options bar");
    assert_eq!(h.state().ui.selection_mode(), 0);
}
