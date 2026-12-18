//! Canvas gesture tests for the Pattern Fill drag with Link with Layer off: the drag moves the pattern and shows the move
//! cursor as it does linked, OK stores the phase and Cancel discards it.

use craft::draw::ui::pattern::PatternFillDialog;
use craft::ui::dialog::{DialogId, StackDialog};
use egui::Modifiers;
use photocraft_doc::{Document, Fill, LayerContent, LayerId};
use serde_json::json;

use super::testing::{clear_of_dialogs, ctx, frame, move_to, press, release};
use crate::PhotocraftApp;
use crate::dialogs::canvas_input::{self, DialogPick};

const NONE: Modifiers = Modifiers::NONE;
const START: [f64; 2] = [5.0, 5.0];
const END: [f64; 2] = [35.0, 25.0];

/// A document with a Pattern Fill layer at phase 0/0, Link with Layer `link`, and the dialog editing it open.
fn edit_app(link: bool) -> (Box<PhotocraftApp>, DialogId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let params = json!({"pattern": "Checkerboard", "phase": [0.0, 0.0], "scale": 100, "angle": 0, "link": link});
    let id = app.run(photocraft_engine::pattern_fill_cmds::CREATE, params).unwrap()["layer"].as_u64().unwrap();
    let dialog = crate::pattern_fill_ui::open(&mut app).unwrap();
    frame(&mut app);
    app.ui.views[0].zoom = 1.0;
    clear_of_dialogs(&mut app, START);
    (app, dialog, LayerId(id))
}

/// The phase the hosted dialog shows.
fn phase(app: &PhotocraftApp) -> [f64; 2] {
    app.framework.dialogs.get::<PatternFillDialog>().expect("dialog").current().phase
}

/// The phase and link a Pattern Fill layer of `doc` stores.
fn stored(doc: &Document, id: LayerId) -> ([f64; 2], bool) {
    let LayerContent::Fill(Fill::Pattern { phase, link, .. }) = &doc.layer(id).unwrap().content else { panic!("not a Pattern Fill") };
    ([f64::from(phase.0), f64::from(phase.1)], *link)
}

/// Asserts two phases agree within float noise.
fn assert_near(got: [f64; 2], want: [f64; 2], why: &str) {
    assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "{why}: {got:?} != {want:?}");
}

/// A press at `START`, a move and a release at `END`.
fn drag(app: &mut PhotocraftApp) {
    move_to(app, START, NONE);
    press(app, START, NONE);
    move_to(app, END, NONE);
    release(app, END, NONE);
}

#[test]
fn an_unlinked_pattern_drag_moves_the_phase_and_ok_stores_it() {
    for link in [false, true] {
        let (mut app, dialog, id) = edit_app(link);
        assert_eq!(canvas_input::armed(&app), Some(DialogPick::PatternPhase), "link {link}: the canvas arms the pattern drag");
        drag(&mut app);
        assert_near(phase(&app), [30.0, 20.0], &format!("link {link}: a drag of (+30, +20) moves the phase by 30/20"));
        let (shown, _) = crate::pattern_fill_ui::display_doc(&mut app, 0).unwrap();
        assert_near(stored(&shown, id).0, [30.0, 20.0], "the preview follows the drag");
        let ctx = ctx(&app);
        crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
        let (committed, kept) = stored(&app.session.active().unwrap().doc, id);
        assert_near(committed, [30.0, 20.0], "OK stores the dragged phase");
        assert_eq!(kept, link, "the drag leaves Link with Layer as it was");
    }
}

#[test]
fn cancel_discards_an_unlinked_pattern_drag() {
    let (mut app, dialog, id) = edit_app(false);
    let before = app.session.active().unwrap().doc.clone();
    drag(&mut app);
    assert_ne!(phase(&app), [0.0, 0.0], "the drag moved the pattern");
    let ctx = ctx(&app);
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(*app.session.active().unwrap().doc, *before, "Cancel discards the drag");
    assert_near(stored(&app.session.active().unwrap().doc, id).0, [0.0, 0.0], "the stored phase is unchanged");
}
