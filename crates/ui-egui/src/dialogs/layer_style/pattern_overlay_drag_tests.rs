//! #14966: with a Pattern Overlay page selected, a drag on the image adds its travel in document pixels to the pattern's
//! phase, linked with the layer or not, and under the Hand tool the options bar shows the Move tool and the hint
//! `Click and drag to reposition the pattern.` (`canvas_drag_hint`: the bar shows the Move tool whenever it gives a hint)
//! until the dialog closes. The draft-level tests call the drag as the
//! dialog tool does; the canvas tests drive the dialog tool through `canvas::testing`, as a press, moves and a release.
use craft::imaging::layer_style::{EffectId, EffectKind, LayerStylePage};
use craft::ui::dialog::DialogId;
use egui::Modifiers;
use photocraft_color::PixelFormat;
use photocraft_doc::pattern::Pattern;
use photocraft_doc::{Effect, FxCommon, LayerContent};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::tests::{app_with_layer, cancel, draft, edit, first_of, ok};
use super::{canvas_drag_hint, open};
use crate::PhotocraftApp;
use crate::canvas::testing::{clear_of_dialogs, frame, move_to, press, release};
use crate::dialogs::canvas_input::{self, DialogPick};
use crate::state::Tool;

const HINT: &str = "Click and drag to reposition the pattern.";

/// An app whose active layer holds an orange rectangle under a Pattern Overlay of a 20 px tile at `phase`, linked with
/// the layer or not.
fn app_with_overlay(link: bool, phase: (f32, f32)) -> Box<PhotocraftApp> {
    let mut app = app_with_layer(300);
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(10, 0, 20, 10), &[0.0, 1.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(0, 10, 10, 20), &[0.0, 0.0, 1.0, 1.0]);
    tile.fill_rect(Rect::new(10, 10, 20, 20), &[0.0, 0.0, 0.0, 1.0]);
    let pattern = Pattern::new("Drag Quadrant", tile, 20, 20);
    let mut shape = Surface::new(PixelFormat::RGBA8);
    shape.fill_rect(Rect::new(100, 75, 250, 225), &[1.0, 0.5, 0.0, 1.0]);
    app.session
        .edit("Shape", |doc, active| {
            doc.patterns.push(pattern.clone());
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            layer.content = LayerContent::Raster(shape);
            layer.effects.items = vec![Effect::PatternOverlay {
                common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
                name: pattern.name.clone(),
                id: pattern.id.clone(),
                scale: 1.0,
                angle: 0.0,
                link,
                phase,
            }];
            Ok(())
        })
        .unwrap();
    app.session.patterns.items.push(pattern);
    app
}

/// The Layer Style dialog open on the Pattern Overlay page of [`app_with_overlay`], with `tool` active.
fn opened(link: bool, phase: (f32, f32), tool: Tool) -> (Box<PhotocraftApp>, DialogId, EffectId) {
    let mut app = app_with_overlay(link, phase);
    app.ui.tool = tool;
    let id = open(&mut app, Some(EffectKind::PatternOverlay.key())).expect("the Layer Style dialog opens");
    let fx = first_of(&app, id, EffectKind::PatternOverlay);
    (app, id, fx)
}

/// The phase the dialog shows for the Pattern Overlay `fx`.
fn shown(app: &PhotocraftApp, id: DialogId, fx: EffectId) -> (f64, f64) {
    let params = &draft(app, id).style.effect(fx).expect("the Pattern Overlay is in the draft").params;
    (params.number("phaseX").expect("a phaseX"), params.number("phaseY").expect("a phaseY"))
}

/// The phase of the topmost Pattern Overlay of `doc` (the fixture has one).
fn phase_of(doc: &photocraft_doc::Document) -> Option<(f32, f32)> {
    doc.layers.iter().rev().find_map(|l| {
        l.effects.items.iter().find_map(|e| match e {
            Effect::PatternOverlay { phase, .. } => Some(*phase),
            _ => None,
        })
    })
}

/// The phase the document holds.
fn stored(app: &PhotocraftApp) -> Option<(f32, f32)> {
    phase_of(&app.session.active().expect("a document").doc)
}

/// A press and a drag by `total`, as the dialog tool calls them.
fn drag(app: &mut PhotocraftApp, total: [f64; 2]) {
    assert!(canvas_input::drag_pattern(app, true, [0.0, 0.0]), "the Pattern Overlay page takes the press");
    assert!(canvas_input::drag_pattern(app, false, total), "and the drag");
    canvas_input::release(app, DialogPick::PatternOverlayDrag);
}

/// A press, two moves and (unless `hold`) a release on the image, from `start` by `delta` document pixels.
fn canvas_drag(app: &mut PhotocraftApp, start: [f64; 2], delta: [f64; 2], hold: bool) {
    let end = [start[0] + delta[0], start[1] + delta[1]];
    move_to(app, start, Modifiers::NONE);
    press(app, start, Modifiers::NONE);
    move_to(app, [start[0] + delta[0] / 2.0, start[1] + delta[1] / 2.0], Modifiers::NONE);
    move_to(app, end, Modifiers::NONE);
    if !hold {
        release(app, end, Modifiers::NONE);
    }
}

/// The measured drags: +30, +20 px from 5 / 3 gives 35 / 23 with Link with Layer on and off, and from 0 / 0 with Link
/// with Layer off gives 30 / 20.
#[test]
fn a_drag_adds_its_travel_to_the_phase_linked_or_not() {
    for (link, from, want) in [(true, (5.0, 3.0), (35.0, 23.0)), (false, (5.0, 3.0), (35.0, 23.0)), (false, (0.0, 0.0), (30.0, 20.0))] {
        let (mut app, id, fx) = opened(link, from, Tool::Hand);
        assert_eq!(canvas_input::armed(&app), Some(DialogPick::PatternOverlayDrag), "the page arms its drag (link {link})");
        assert_eq!(shown(&app, id, fx), (f64::from(from.0), f64::from(from.1)), "the dialog opens on the stored phase");
        drag(&mut app, [30.0, 20.0]);
        assert_eq!(shown(&app, id, fx), want, "link {link}, from {from:?}");
    }
}

/// Each press starts from the phase shown then, so two drags add up.
#[test]
fn a_second_drag_starts_where_the_first_left_the_pattern() {
    let (mut app, id, fx) = opened(true, (5.0, 3.0), Tool::Hand);
    drag(&mut app, [30.0, 20.0]);
    drag(&mut app, [-10.0, 5.0]);
    assert_eq!(shown(&app, id, fx), (25.0, 28.0));
}

/// Through the canvas under the Hand tool: the preview follows the drag while the document keeps its style, and OK
/// stores the dragged phase.
#[test]
fn on_the_canvas_the_preview_follows_and_ok_stores_the_phase() {
    let (mut app, id, fx) = opened(true, (5.0, 3.0), Tool::Hand);
    frame(&mut app);
    let start = [200.0, 150.0];
    clear_of_dialogs(&mut app, start);
    canvas_drag(&mut app, start, [30.0, 20.0], true);
    assert_eq!(shown(&app, id, fx), (35.0, 23.0), "live while the button is held");
    let (preview, _) = super::preview_document(&app).expect("the dialog previews its draft");
    assert_eq!(phase_of(&preview), Some((35.0, 23.0)), "the preview shows the dragged pattern");
    assert_eq!(stored(&app), Some((5.0, 3.0)), "the document is untouched while the dialog is open");
    release(&mut app, [230.0, 170.0], Modifiers::NONE);
    assert_eq!(shown(&app, id, fx), (35.0, 23.0), "the release lands where the drag ended");
    ok(&mut app, id);
    assert!(app.framework.dialogs.stack().top().is_none());
    assert_eq!(stored(&app), Some((35.0, 23.0)), "OK stores the dragged phase");
}

/// Through the canvas: Cancel puts the old phase back.
#[test]
fn cancel_restores_the_old_phase() {
    let (mut app, id, fx) = opened(true, (5.0, 3.0), Tool::Hand);
    frame(&mut app);
    let start = [200.0, 150.0];
    clear_of_dialogs(&mut app, start);
    canvas_drag(&mut app, start, [30.0, 20.0], false);
    assert_eq!(shown(&app, id, fx), (35.0, 23.0), "the drag moved the pattern");
    cancel(&mut app, id);
    assert!(app.framework.dialogs.stack().top().is_none());
    assert_eq!(stored(&app), Some((5.0, 3.0)), "Cancel leaves the phase as it was");
}

/// Under the Hand tool the bar shows the Move tool and the hint while the page is shown; the Hand stays the active tool,
/// so after OK or Cancel its own bar is back.
#[test]
fn under_the_hand_tool_the_page_gives_the_bar_its_move_tool_hint_until_the_dialog_closes() {
    for confirm in [true, false] {
        let (mut app, id, _) = opened(true, (5.0, 3.0), Tool::Hand);
        assert_eq!(canvas_drag_hint(&app), Some(HINT), "the bar shows the Move tool and the hint");
        assert_eq!(canvas_input::drag_hint(&app), None, "no Satin hint besides it");
        assert_eq!(app.ui.tool, Tool::Hand, "the active tool itself is kept");
        if confirm {
            ok(&mut app, id);
        } else {
            cancel(&mut app, id);
        }
        assert!(app.framework.dialogs.stack().top().is_none());
        assert_eq!(app.ui.tool, Tool::Hand, "the Hand tool is active again (OK {confirm})");
        assert_eq!(canvas_drag_hint(&app), None, "no hint and the Hand's own bar once the dialog is closed (OK {confirm})");
    }
}

/// The other pages keep their own drags and show no pattern hint.
#[test]
fn other_pages_keep_their_drags_and_show_no_pattern_hint() {
    let (mut app, id, fx) = opened(true, (5.0, 3.0), Tool::Hand);
    edit(&mut app, id, |d| d.open_on(EffectKind::DropShadow));
    assert_eq!(canvas_input::armed(&app), Some(DialogPick::ShadowDrag));
    assert_ne!(canvas_drag_hint(&app), Some(HINT), "the shadow page keeps its own hint");
    assert!(!canvas_input::drag_pattern(&mut app, true, [0.0, 0.0]), "the shadow page does not move the pattern");
    edit(&mut app, id, |d| d.open_on(EffectKind::GradientOverlay));
    assert_eq!(canvas_input::armed(&app), Some(DialogPick::GradientDrag));
    assert_ne!(canvas_drag_hint(&app), Some(HINT), "the gradient page keeps its own hint");
    edit(&mut app, id, |d| d.page = LayerStylePage::Blending);
    assert_eq!(canvas_input::armed(&app), None, "a page without a drag arms none");
    assert_eq!(canvas_drag_hint(&app), None);
    edit(&mut app, id, |d| d.page = LayerStylePage::Effect(fx));
    assert_eq!(canvas_input::armed(&app), Some(DialogPick::PatternOverlayDrag), "back on the page, its drag is armed again");
    assert_eq!(canvas_drag_hint(&app), Some(HINT), "and its hint is back");
    assert_eq!(shown(&app, id, fx), (5.0, 3.0), "the other pages left the phase alone");
}

/// A tool other than the Hand was not measured, so it keeps today's behaviour: no pattern drag is armed, the bar is its
/// own, and a drag on the image leaves the pattern where it was.
#[test]
fn another_tool_keeps_its_bar_and_does_not_move_the_pattern() {
    let (mut app, id, fx) = opened(true, (5.0, 3.0), Tool::Brush);
    assert_eq!(canvas_input::armed(&app), None, "no pattern drag under the Brush");
    assert_eq!(canvas_drag_hint(&app), None, "the Brush keeps its own bar");
    frame(&mut app);
    let start = [200.0, 150.0];
    clear_of_dialogs(&mut app, start);
    canvas_drag(&mut app, start, [30.0, 20.0], false);
    assert_eq!(shown(&app, id, fx), (5.0, 3.0), "the drag leaves the pattern alone");
    cancel(&mut app, id);
    assert_eq!(stored(&app), Some((5.0, 3.0)));
}
