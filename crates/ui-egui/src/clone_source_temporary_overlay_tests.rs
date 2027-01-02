//! #27608: with Show Overlay off, holding Alt+Shift with the Clone Stamp shows the Clone Source
//! overlay for as long as both keys are held. Driven through real egui input on the real canvas.

use craft::ui::canvas::{PixelRect, RasterSource};
use egui::{Color32, ColorImage, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const OVERLAY: &str = "Clone source overlay";
const ALT_SHIFT: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };

fn held(h: &mut Harness<'static, Box<PhotocraftApp>>, m: Modifiers) -> bool {
    h.event(egui::Event::ModifiersChanged(m));
    h.run_steps(2);
    h.query_by_label(OVERLAY).is_some()
}

/// The harness with a clone source set, Show Overlay off and the pointer resting on the canvas.
fn overlay_off(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(tool);
    h.state_mut().run("cloneSource.set", json!({"source": [100, 100]})).unwrap();
    h.state_mut().session.presets_mut().clone.overlay.show = false;
    h.state_mut().session.presets_mut().clone.overlay.auto_hide = false;
    hover(&mut h, 150.0, 150.0, Modifiers::NONE);
    h
}

#[test]
fn alt_shift_shows_the_overlay_only_while_both_keys_are_held() {
    let mut h = overlay_off(Tool::CloneStamp);
    let revision = h.state().session.active().unwrap().revision;
    assert!(!held(&mut h, Modifiers::NONE), "no keys");
    assert!(held(&mut h, ALT_SHIFT), "Alt+Shift");
    assert!(!held(&mut h, Modifiers::ALT), "Shift released, Alt alone");
    assert!(held(&mut h, ALT_SHIFT), "again");
    assert!(!held(&mut h, Modifiers::SHIFT), "Alt released");
    assert!(!held(&mut h, ALT_SHIFT | Modifiers::CTRL), "with Ctrl");
    assert!(!held(&mut h, ALT_SHIFT | Modifiers::COMMAND), "with Command");
    assert!(held(&mut h, ALT_SHIFT), "Command released");
    assert!(!h.state().session.presets().clone.overlay.show, "the setting is untouched");
    assert_eq!(h.state().session.active().unwrap().revision, revision, "no edit");
}

/// The held overlay's pixels at the pointer, as the canvas draws them; `None` when none shows.
fn overlay_image(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Option<ColorImage> {
    let source = crate::canvas::strokes::clone_source(h.state_mut(), [150.0, 150.0])?;
    let size = source.size();
    let mut image = ColorImage::filled([size.width as usize, size.height as usize], Color32::TRANSPARENT);
    source.read(PixelRect::of_size(size), 1, &mut image);
    Some(image)
}

fn centre(image: &ColorImage) -> Color32 {
    image.pixels[image.height() / 2 * image.width() + image.width() / 2]
}

/// An opaque grey within a few levels of `level` (the display's colour management rounds).
fn is_near(c: Color32, level: i32) -> bool {
    c.a() >= 250 && [c.r(), c.g(), c.b()].iter().all(|&v| (i32::from(v) - level).abs() <= 8)
}

#[test]
fn the_held_overlay_uses_the_panels_current_settings() {
    let mut h = overlay_off(Tool::CloneStamp);
    h.state_mut().session.tools.brush.size = 20.0;
    assert!(held(&mut h, ALT_SHIFT), "Alt+Shift");
    let plain = overlay_image(&mut h).expect("the held overlay draws");
    assert!(is_near(centre(&plain), 255), "the white source at full strength: {:?}", centre(&plain));
    assert_eq!(plain.pixels[0].a(), 0, "Clipped: the brush's circle, not its square");

    h.state_mut().session.presets_mut().clone.overlay.clipped = false;
    assert_eq!(overlay_image(&mut h).unwrap().pixels[0].a(), 255, "Clipped off: the whole square");
    h.state_mut().session.presets_mut().clone.overlay.clipped = true;

    h.state_mut().session.presets_mut().clone.overlay.opacity = 40.0;
    let faded = centre(&overlay_image(&mut h).unwrap()).a();
    assert!((i32::from(faded) - 102).abs() <= 2, "40 % Opacity: {faded}");
    h.state_mut().session.presets_mut().clone.overlay.opacity = 100.0;

    h.state_mut().session.presets_mut().clone.overlay.invert = true;
    assert!(is_near(centre(&overlay_image(&mut h).unwrap()), 0), "Invert turns white black");
    h.state_mut().session.presets_mut().clone.overlay.invert = false;

    h.state_mut().session.presets_mut().clone.overlay.blend = "difference".into();
    assert!(is_near(centre(&overlay_image(&mut h).unwrap()), 0), "Difference with the same white under the brush is black");
}

#[test]
fn alt_shift_keeps_the_overlay_hidden_during_a_stroke() {
    // With Auto Hide off, only the stroke check of the held overlay hides it during a stroke.
    let mut h = overlay_off(Tool::CloneStamp);
    h.state_mut().session.presets_mut().clone.overlay.auto_hide = false;
    let from = crate::guide_cursor_tests::screen(&h, 150.0, 150.0);
    let to = crate::guide_cursor_tests::screen(&h, 170.0, 150.0);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_some(), "a stroke is in progress");
    assert!(!held(&mut h, ALT_SHIFT), "stroke in progress");
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_none(), "the stroke ended");
    assert!(held(&mut h, ALT_SHIFT), "between strokes again");
}

#[test]
fn alt_shift_shows_the_overlay_whatever_show_overlay_and_auto_hide_say() {
    for (show, auto_hide) in [(true, true), (true, false), (false, true)] {
        let mut h = overlay_off(Tool::CloneStamp);
        h.state_mut().session.presets_mut().clone.overlay.show = show;
        h.state_mut().session.presets_mut().clone.overlay.auto_hide = auto_hide;
        assert_eq!(held(&mut h, Modifiers::NONE), show, "no keys follows Show Overlay");
        assert!(held(&mut h, ALT_SHIFT), "Alt+Shift with Show Overlay {show}, Auto Hide {auto_hide}");
        assert!(!held(&mut h, Modifiers::ALT), "Alt alone picks a source");
    }
}

#[test]
fn alt_shift_keeps_the_overlay_hidden_in_the_other_cases() {
    let mut h = overlay_off(Tool::Healing);
    assert!(!held(&mut h, ALT_SHIFT), "Healing Brush");

    let mut h = harness(Tool::CloneStamp);
    h.state_mut().session.presets_mut().clone.overlay.show = false;
    h.state_mut().session.presets_mut().clone.overlay.auto_hide = false;
    hover(&mut h, 150.0, 150.0, Modifiers::NONE);
    assert!(!held(&mut h, ALT_SHIFT), "no source");
}

/// The reported steps, with the overlay settings a new install has: Alt-click on one frame, step to
/// the next, hold Alt+Shift. The overlay shows the frame the source was picked on.
#[test]
fn alt_shift_on_the_next_frame_shows_the_frame_the_source_was_picked_on() {
    let mut h = harness(Tool::CloneStamp);
    let id = h.state_mut().run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap();
    for (frame, level) in [(0, 0.0), (1, 1.0)] {
        h.state_mut().run("timeline.setFrame", json!({"frame": frame})).unwrap();
        h.state_mut()
            .session
            .edit("fill frame", |doc, _| {
                let rect = doc.bounds();
                let surf = doc.layer_mut(photocraft_doc::LayerId(id)).unwrap().surface_mut().unwrap();
                let px = photocraft_raster::from_rgba(&surf.format(), [level, level, level, 1.0]);
                surf.write_region(rect, &px.repeat((rect.width() * rect.height()) as usize));
                Ok(())
            })
            .unwrap();
    }
    h.state_mut().run("timeline.setFrame", json!({"frame": 0})).unwrap();
    h.state_mut().session.tools.brush.size = 20.0;
    hover(&mut h, 100.0, 100.0, Modifiers::ALT);
    let at = crate::guide_cursor_tests::screen(&h, 100.0, 100.0);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(2);
    }
    assert!(h.state().session.presets().clone.active().source.is_some(), "Alt-click picked a source");
    hover(&mut h, 150.0, 150.0, Modifiers::NONE);
    h.state_mut().run("timeline.nextFrame", json!({})).unwrap();
    assert!(held(&mut h, ALT_SHIFT), "the overlay shows");
    let shown = centre(&overlay_image(&mut h).unwrap());
    assert!(is_near(shown, 0), "the black frame the source was picked on, not the white one shown: {shown:?}");
}
