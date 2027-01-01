//! #25413: a Move-tool drag on a Multichannel document's Background moves its picture, which is its ink channels, in one
//! unsnapped "Move" step, live and committed, and leaves white paper. Targeting one ink edits that plate alone.

use egui::Modifiers;
use photocraft_doc::Document;
use serde_json::json;

use super::MESSAGE;
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// An 80 x 60 black RGB document converted to Multichannel (three solid inks), the Move tool picked.
fn black_inks(auto_select: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = auto_select;
    app
}

fn press_and_move(app: &mut PhotocraftApp, to_x: f64, mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: 40.0, y: 30.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to_x, y: 30.0, pressure: 1.0 }, mods);
}

fn release(app: &mut PhotocraftApp, x: f64, mods: Modifiers) {
    tool_event(app, ToolEvent::Up { x, y: 30.0 }, mods);
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    use craft::ui::dialog::StackDialog;
    let dialogs = &app.framework.dialogs;
    let alert = |id| dialogs.get_by_id::<craft::ui::dialog::HostedAlert>(id)?.json_fields()?.get("message")?.as_str().map(String::from);
    dialogs.stack().ids().filter_map(alert).collect()
}

fn doc(app: &PhotocraftApp) -> &Document {
    &app.session.active().unwrap().doc
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The density of every channel at `(x, 30)`.
fn densities(doc: &Document, x: i32) -> Vec<f32> {
    doc.channels.iter().map(|c| c.surface.pixel(x, 30)[0]).collect()
}

/// The printed picture at `(x, 30)` is white paper.
fn paper(doc: &Document, x: i32) -> bool {
    photocraft_compose::flatten(doc).get(x, 30).iter().all(|v| *v > 0.99)
}

#[test]
fn the_drag_moves_every_ink_and_leaves_white_paper() {
    for auto_select in [false, true] {
        let mut app = black_inks(auto_select);
        let before = steps(&app);
        assert!(!paper(doc(&app), 70), "ink before the move");

        press_and_move(&mut app, 20.0, Modifiers::NONE);
        let (live, key) = crate::canvas::display_doc(&mut app, 0);
        assert!(paper(&live, 70) && !paper(&live, 10), "the drag shows the inks at the pointer");
        let st = app.session.active().unwrap();
        // An area would leave the inks outside it undrawn; `None` redraws the whole canvas.
        let area = crate::move_ui::damage(&app, st.doc.id, st.revision, 0, key);
        assert!(area.is_none_or(|r| r.contains_rect(&st.doc.bounds())), "the canvas redraws the inks: {area:?}");

        release(&mut app, 20.0, Modifiers::NONE);
        assert!(alerts(&app).is_empty(), "no lock alert, Auto-Select {auto_select}");
        assert_eq!(steps(&app), before + 1);
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Move"));
        assert_eq!(densities(doc(&app), 70), [0.0; 3], "no ink on the uncovered strip");
        assert_eq!(densities(doc(&app), 10), [1.0; 3]);
        assert!(paper(doc(&app), 70) && !paper(doc(&app), 10));

        app.run("edit.undo", json!({})).unwrap();
        assert!(!paper(doc(&app), 70), "Undo brings the inks back");
    }
}

#[test]
fn the_drag_does_not_snap() {
    let mut app = black_inks(false);
    app.ui.extras.snap = true;
    // Two pixels: within the snap reach of the canvas edge the picture starts on.
    press_and_move(&mut app, 38.0, Modifiers::NONE);
    assert_eq!(app.canvas_tools.mover.offset(), Some((-2, 0)));
    release(&mut app, 38.0, Modifiers::NONE);
    assert_eq!((densities(doc(&app), 78), densities(doc(&app), 77)), (vec![0.0; 3], vec![1.0; 3]));
}

#[test]
fn an_alpha_channel_stays_and_a_solid_plate_leaves_paper() {
    let mut app = black_inks(false);
    app.session
        .edit("channels", |doc, _| {
            let format = doc.channels[0].surface.format();
            // Solid ink stored as the plate's default pixel, with no tiles.
            doc.channels[0].surface = photocraft_raster::Surface::with_default(format, &[1.0]);
            let mut alpha = photocraft_raster::Surface::new(format);
            alpha.fill_rect(doc.bounds(), &[1.0]);
            doc.channels.push(photocraft_doc::AlphaChannel::new("Mask", alpha));
            Ok(())
        })
        .unwrap();
    press_and_move(&mut app, 20.0, Modifiers::NONE);
    release(&mut app, 20.0, Modifiers::NONE);
    assert_eq!(densities(doc(&app), 70), [0.0, 0.0, 0.0, 1.0]);
}

/// Whole-image copy still refuses to duplicate the empty Background row.
#[test]
fn copying_the_whole_picture_is_refused() {
    let mut app = black_inks(false);
    let before = steps(&app);
    press_and_move(&mut app, 20.0, Modifiers::ALT);
    release(&mut app, 20.0, Modifiers::ALT);
    assert_eq!(alerts(&app), [MESSAGE]);
    assert_eq!(steps(&app), before);
    assert_eq!((densities(doc(&app), 70), doc(&app).layers.len()), (vec![1.0; 3], 1));
}

#[test]
fn targeting_one_ink_keeps_the_background_locked_and_moves_or_copies_only_its_samples() {
    for copy in [false, true] {
        let mut app = black_inks(false);
        app.session
            .edit("ink patch", |doc, _| {
                let magenta = &mut doc.channels[1].surface;
                *magenta = photocraft_raster::Surface::new(magenta.format());
                magenta.fill_rect(photocraft_geom::Rect::new(35, 25, 45, 35), &[1.0]);
                Ok(())
            })
            .unwrap();
        app.run("channel.target", json!({"channel": "Magenta"})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let background = before.layers[0].id.0;
        assert!(app.run("layer.translate", json!({"layer": background, "dx": -20, "dy": 0})).is_err());

        let history = steps(&app);
        let mods = if copy { Modifiers::ALT } else { Modifiers::NONE };
        press_and_move(&mut app, 20.0, mods);
        let (live, _) = crate::canvas::display_doc(&mut app, 0);
        assert_eq!(densities(&live, 40), [1.0, if copy { 1.0 } else { 0.0 }, 1.0]);
        assert_eq!(densities(&live, 20), [1.0; 3]);
        assert_eq!(doc(&app).channels, before.channels);

        release(&mut app, 20.0, mods);
        assert!(alerts(&app).is_empty());
        assert_eq!(steps(&app), history + 1);
        assert_eq!(doc(&app).channels, live.channels);
        assert_eq!(doc(&app).layers, before.layers);
    }
}
