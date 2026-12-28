//! Channel-edit regressions retained across the shared UI migration.
use super::super::*;
use super::*;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, Size};

#[test]
fn pending_channel_float_keeps_its_target_through_drag_nudge_and_drop() {
    for tool in [Tool::Move, Tool::RectMarquee] {
        let (mut app, layer) = selected_pixels(16);
        app.ui.tool = tool;
        app.run("channel.target", json!({"channel":"green"})).unwrap();
        let st = app.session.active().unwrap();
        let before = st.doc.clone();
        let history = st.history.past_len();
        app.run("select.float", json!({"target":{"color":0},"dx":2,"copy":true})).unwrap();
        assert!(crate::canvas::transform_controls::frame(&app).is_none());
        if tool == Tool::Move {
            app.ui.tool_options.move_show_transform = true;
            assert_eq!(crate::canvas::transform_controls::frame(&app).unwrap().x0, 10.0);
            app.ui.tool_options.move_show_transform = false;
        }
        let m = if tool == Tool::Move { egui::Modifiers::NONE } else { egui::Modifiers { command: true, mac_cmd: true, ..Default::default() } };
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
        assert_eq!(offset(&app), Some((2, 0)), "{tool:?} press: {}", app.ui.status);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 19.0, y: 16.0, pressure: 1.0 }, m);
        assert_eq!(floating_offset(&app), Some((5, 0)), "{tool:?} drag: {}", app.ui.status);
        let shown = display_doc(&mut app, 0).unwrap().0;
        assert_eq!(shown.layer(layer).unwrap().surface().unwrap().sample_channel(28, 12, 0), 1.0);
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 19.0, y: 16.0 }, m);
        assert_eq!(offset(&app), Some((5, 0)), "{tool:?}");
        assert_eq!(display_doc(&mut app, 0).unwrap().0.layers, shown.layers);
        crate::move_mods::nudge(&mut app, 1.0, 0.0, false);
        assert_eq!(offset(&app), Some((6, 0)));
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
        app.run("select.drop", json!({})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.history.past_len(), history + 1);
        let pixels = st.doc.layer(layer).unwrap().surface().unwrap();
        assert_eq!(pixels.sample_channel(29, 12, 0), 1.0);
        assert_eq!(pixels.sample_channel(29, 12, 1), 0.0);
        assert!(app.session.undo());
        assert_eq!(app.session.active().unwrap().doc.layers, before.layers);
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn a_refused_marquee_copy_drag_leaves_the_original_channel_cut_in_place() {
    // Simulate reduced Memory Usage after a lift without affecting other tests.
    const CHILD: &str = "PHOTOCRAFT_MARQUEE_COPY_BUDGET_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "canvas::move_ui::tests::channel_merge_tests::a_refused_marquee_copy_drag_leaves_the_original_channel_cut_in_place",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    let (mut app, _) = selected_pixels(16);
    app.ui.tool = Tool::RectMarquee;
    app.run("select.float", json!({"target":{"colors":[0,1]},"dx":2})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let mods = egui::Modifiers { command: true, mac_cmd: true, alt: true, ..Default::default() };
    photocraft_engine::transform_cmds::set_budget(1);
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16., y: 16., pressure: 1. }, mods);
    assert!(app.ui.status_error && app.ui.status.contains("Memory Usage"), "{}", app.ui.status);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 19., y: 16., pressure: 1. }, mods);
    assert_eq!(floating_offset(&app), Some((2, 0)));
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 19., y: 16. }, mods);
    assert_eq!(offset(&app), Some((2, 0)));
    assert!(app.channel_drag.is_none());
    let st = app.session.active().unwrap();
    assert_eq!(st.doc, before);
    assert_eq!(st.history.past_len(), history);
}

#[test]
fn the_channel_framed_by_the_move_controls_is_the_one_that_transforms() {
    use crate::canvas::transform_controls::{ControlsPress, begin_controls, frame};
    for (controls, visible) in [(true, false), (true, true), (false, true)] {
        let (mut app, _) = selected_pixels(16);
        app.ui.tool_options.move_show_transform = true;
        app.run("channel.target", json!({"channel":"green"})).unwrap();
        app.run("channel.setVisible", json!({"channel":"red","visible":visible})).unwrap();
        app.run("select.float", json!({"target":{"color":0},"dx":2,"copy":true})).unwrap();
        let bounds = frame(&app).unwrap();
        let ctx = app.ctx().clone();
        if !visible {
            assert_eq!(begin_controls(&mut app, &ctx), ControlsPress::Refused);
            assert!(app.ui.transform.is_none());
            assert_eq!(offset(&app), Some((2, 0)), "refusal leaves the move pending");
            continue;
        }
        if controls {
            assert_eq!(begin_controls(&mut app, &ctx), ControlsPress::Started, "{}", app.ui.status);
        } else {
            crate::transform_tool::begin(&mut app, &ctx).unwrap();
        }
        let t = app.ui.transform.as_ref().unwrap();
        assert_eq!(t.target, Some(json!({"color":0})));
        assert_eq!(t.session.rect(), bounds);
        assert!(offset(&app).is_none());
        crate::transform_tool::cancel(&mut app);
    }
}

#[test]
fn a_mask_thumbnail_does_not_redirect_a_floating_colour_or_its_duplicate() {
    let (mut app, layer) = selected_pixels(8);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel":"mask"})).unwrap();
    let before = app.session.active().unwrap().doc.layer(layer).unwrap().mask.clone();
    app.run("select.float", json!({"target":{"color":0},"dx":2})).unwrap();
    app.run("select.float", json!({"dx":1})).unwrap();
    assert_eq!(offset(&app), Some((3, 0)));
    crate::move_mods::nudge(&mut app, 4.0, 0.0, true);
    assert_eq!(offset(&app), Some((4, 0)));
    app.run("select.drop", json!({})).unwrap();
    let l = app.session.active().unwrap().doc.layer(layer).unwrap();
    assert_eq!(l.mask, before);
    assert_eq!(l.surface().unwrap().sample_channel(30, 12, 0), 1.0);
}

#[test]
fn replacing_a_floating_channel_at_the_same_offset_refreshes_the_canvas() {
    let mut app = photo(64, 64, 8);
    app.run("select.rect", json!({"x":8,"y":8,"width":20,"height":18})).unwrap();
    let mut keys = Vec::new();
    for color in [0, 1] {
        app.session.execute("select.float", json!({"dx":4, "target":{"color":color}})).unwrap();
        let (shown, key) = display_doc(&mut app, 0).unwrap();
        let expected = photocraft_engine::float_cmds::displayed(app.session.active().unwrap(), (0, 0)).unwrap();
        assert_eq!(shown.layers, expected.layers);
        keys.push(key);
        app.session.execute("edit.undo", json!({})).unwrap();
    }
    assert_ne!(keys[0], keys[1]);
}

#[test]
fn move_drag_with_all_inks_targeted_previews_and_commits_the_whole_picture() {
    let mut app = photo(64, 64, 8);
    app.run("image.mode.multichannel", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert!(st.channel_view.all_inks);
    let before = st.doc.clone();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 24.0, y: 16.0, pressure: 1.0 }, m);
    let (preview, _) = crate::canvas::display_doc(&mut app, 0);
    for (shifted, original) in preview.channels.iter().zip(&before.channels) {
        assert_eq!(shifted.surface.sample_channel(4, 16, 0), 0.0, "the move uncovers paper");
        assert_eq!(shifted.surface.sample_channel(12, 16, 0), original.surface.sample_channel(4, 16, 0));
    }
    assert_eq!(app.session.active().unwrap().doc.channels, before.channels);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 24.0, y: 16.0 }, m);
    let st = app.session.active().unwrap();
    assert!(st.channel_view.all_inks);
    assert_eq!(st.doc.channels, preview.channels);
}

#[test]
fn channel_move_repaints_a_stationary_drag_after_changing_the_background() {
    for colors in [vec![0], vec![0, 2]] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width":32,"height":16,"background":"transparent"})).unwrap();
        app.run("edit.fill", json!({"color":"#804020"})).unwrap();
        app.run("channel.target", json!({"colors":colors})).unwrap();
        app.run("tools.setColors", json!({"background":"#000000"})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = false;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 8.0, y: 8.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 12.0, y: 8.0, pressure: 1.0 }, m);
        let (old, old_key) = super::super::display_doc(&mut app, 0).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let revision = app.session.active().unwrap().revision;
        let layer = app.session.active().unwrap().active_layer.unwrap();
        app.run("tools.setColors", json!({"background":"#ffffff"})).unwrap();
        assert_eq!(app.session.active().unwrap().revision, revision);
        let (shown, key) = super::super::display_doc(&mut app, 0).unwrap();
        let mut expected = (*before).clone();
        let target = photocraft_engine::color_channels::selected(&app.session).unwrap();
        photocraft_engine::channel_cmds::move_color_channels(&mut expected, layer, target, 4, 0, app.session.tools.background).unwrap();
        assert!(shown.layer(layer).unwrap().surface() == expected.layer(layer).unwrap().surface(), "changed background must reach the preview");
        assert!(!std::sync::Arc::ptr_eq(&old, &shown));
        assert_ne!(old_key, key, "the canvas needs a fresh preview key even when the pointer stays still");
        assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
        assert!(super::super::damage(&app, before.id, revision, old_key, key).is_some());
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 12.0, y: 8.0 }, m);
        assert!(
            app.session.active().unwrap().doc.layer(layer).unwrap().surface() == expected.layer(layer).unwrap().surface(),
            "preview must match the committed move"
        );
    }
}

#[test]
fn dragging_with_a_colour_channel_targeted_moves_that_channel_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#000000"})).unwrap();
    app.session.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    app.session.execute("channel.target", json!({"channel": "red"})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 36.0, y: 16.0, pressure: 1.0 }, m);
    let shown = super::super::display_doc(&mut app, 0).unwrap().0;
    let id = app.session.active().unwrap().active_layer.unwrap();
    let at = |d: &photocraft_doc::Document, x, y| d.layer(id).and_then(|l| l.surface()).map(|s| s.pixel(x, y)).unwrap();
    // The white square's red is now at x 28..44; its green and blue stayed at x 8..24.
    assert_eq!(at(&shown, 30, 16), vec![1.0, 0.0, 0.0, 1.0], "preview: red moved in");
    assert_eq!(at(&shown, 12, 16)[1..], [1.0, 1.0, 1.0], "preview: green, blue and the layer stay");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 36.0, y: 16.0 }, m);
    let d = &app.session.active().unwrap().doc;
    assert_eq!(at(d, 30, 16), vec![1.0, 0.0, 0.0, 1.0], "commit: red moved in");
    assert_eq!(at(d, 12, 16)[1..], [1.0, 1.0, 1.0], "commit: green, blue and the layer stay");
}

#[test]
fn refused_cpu_channel_move_recovers_at_the_previous_valid_offset() {
    for colors in [vec![1], vec![0, 2]] {
        let mut app = photo(100, 100, 8);
        app.session.execute("channel.target", json!({"colors":colors})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 50.0, y: 50.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 55.0, y: 50.0, pressure: 1.0 }, m);
        let (good, key) = super::super::display_doc(&mut app, 0).unwrap();
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 10_000_050.0, y: 50.0, pressure: 1.0 }, m);
        assert!(super::super::display_doc(&mut app, 0).is_none());
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 55.0, y: 50.0, pressure: 1.0 }, m);
        let (recovered, next) = super::super::display_doc(&mut app, 0).expect("returning to the previous good offset must redraw");
        assert_ne!(key, next, "the recovered frame receives a fresh damage key");
        assert_eq!(recovered.layers[1].surface(), good.layers[1].surface());
        assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    }
}

#[test]
fn selecting_several_colours_releases_a_retained_single_channel_gpu_preview() {
    let mut app = photo(100, 100, 8);
    app.ui.tool_options.move_auto_select = false;
    app.run("channel.target", json!({"colors":[0]})).unwrap();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 50.0, y: 50.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 55.0, y: 50.0, pressure: 1.0 }, m);
    assert_eq!(super::super::drag_offset(&app), Some((5, 0)));
    let st = app.session.active().unwrap();
    let layer = st.active_layer.unwrap();
    let before = st.doc.clone();
    app.move_gpu_preview = Some(Box::new(super::super::MoveGpuPreview {
        doc: st.doc.id,
        snapshot: std::sync::Arc::downgrade(&st.doc),
        layer: st.active_layer.unwrap(),
        colors: photocraft_engine::color_channels::ColorChannels::from_indices([0], 3).unwrap(),
        background: [1.0; 4],
        factor: 1,
        bounds: st.doc.bounds(),
        gpu: None,
        pending: false,
        shown: true,
    }));
    assert!(super::super::gpu_showing(&app, 0));
    app.session.execute("channel.target", json!({"colors":[0,2]})).unwrap();
    assert_eq!(super::super::drag_offset(&app), Some((5, 0)), "the gesture is still active");
    assert!(super::super::channel_texture(&mut app, 0, None).is_none());
    assert!(app.move_gpu_preview.is_none());
    let (shown, _) = super::super::display_doc(&mut app, 0).expect("the new target uses the CPU preview");
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    let old = before.layer(layer).unwrap().surface().unwrap();
    let new = shown.layer(layer).unwrap().surface().unwrap();
    assert_ne!(new.sample_channel(2, 50, 2), old.sample_channel(2, 50, 2), "the CPU preview moves the newly targeted blue component");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 55.0, y: 50.0 }, m);
    assert_eq!(app.session.active().unwrap().doc.layer(layer).unwrap().surface(), Some(new));
}

#[test]
fn colour_set_selected_move_redraws_stationary_transparency_between_frames() {
    for depth in [8, 16, 32] {
        for feather in [0, 3] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 2048, "height": 512, "depth": depth, "background": "transparent"})).unwrap();
            let id = app.session.active().unwrap().active_layer.unwrap();
            let square = Rect::new(768, 256, 800, 288);
            app.session
                .edit("stationary alpha", |doc, _| {
                    doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(square, &[1.0, 0.0, 0.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            app.run("select.all", json!({})).unwrap();
            if feather > 0 {
                app.run("select.modify.feather", json!({"radius": feather})).unwrap();
            }
            app.run("channel.target", json!({"colors": [0, 2]})).unwrap();
            app.session.tools.background = [1.0; 4];
            app.ui.tool = Tool::Move;
            app.ui.tool_options.move_auto_select = false;
            app.ui.extras.snap = false;
            app.ui.view.show.smart_guides = false;
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 780.0, y: 270.0, pressure: 1.0 }, egui::Modifiers::NONE);
            let mut frames = Vec::new();
            for x in [1280.0, 1780.0] {
                crate::canvas::tool_event(&mut app, ToolEvent::Move { x, y: 270.0, pressure: 1.0 }, egui::Modifiers::NONE);
                frames.push(super::super::display_doc(&mut app, 0).unwrap());
            }
            let pixel = |doc: &Document| photocraft_compose::render(doc, square).get(780, 270);
            assert_eq!(pixel(&frames[0].0), [0.0, 0.0, 0.0, 1.0]);
            assert_eq!(pixel(&frames[1].0), [1.0, 0.0, 1.0, 1.0]);
            let st = app.session.active().unwrap();
            let damage = super::super::damage(&app, st.doc.id, st.revision, frames[0].1, frames[1].1).unwrap();
            assert!(damage.contains(780, 270), "{depth}/{feather}: stationary alpha changed outside repaint {damage:?}");
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 1780.0, y: 270.0 }, egui::Modifiers::NONE);
            assert_eq!(app.session.active().unwrap().doc.layer(id), frames[1].0.layer(id));
        }
    }
}

#[test]
fn colour_set_selected_drag_previews_and_commits_only_selected_native_samples() {
    for colors in [vec![0, 1], vec![0, 2], vec![1, 2]] {
        let (mut app, id) = selected_pixels(8);
        app.run("select.modify.feather", json!({"radius":1})).unwrap();
        app.run("channel.target", json!({"colors":colors})).unwrap();
        app.ui.tool_options.move_auto_select = true;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        let before = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        let mut oracle = photocraft_engine::Session::new();
        oracle.tools.background = app.session.tools.background;
        oracle.add_document((*before).clone(), None);
        oracle.execute("edit.transform", json!({"target":{"colors":colors},"dx":10,"dy":4,"interpolation":"nearest"})).unwrap();
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 26.0, y: 20.0, pressure: 1.0 }, m);
        assert!(photocraft_engine::float_cmds::floating(app.session.active().unwrap()).is_none());
        let preview = super::super::display_doc(&mut app, 0).unwrap().0;
        assert_eq!(preview.layer(id).unwrap().surface(), oracle.active().unwrap().doc.layer(id).unwrap().surface());
        assert_eq!(preview.selection, oracle.active().unwrap().doc.selection);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 16.0, y: 16.0, pressure: 1.0 }, m);
        let reset = super::super::display_doc(&mut app, 0).unwrap().0;
        assert_eq!(reset.layer(id).unwrap().surface(), before.layer(id).unwrap().surface());
        assert_eq!(reset.selection, before.selection);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 26.0, y: 20.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 26.0, y: 20.0 }, m);
        assert!(!app.ui.status_error, "{}", app.ui.status);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.layer(id).unwrap().surface(), preview.layer(id).unwrap().surface());
        assert_eq!(st.doc.selection, preview.selection);
        assert_eq!(st.history.past_len(), history + 1);
        app.session.undo();
        assert_eq!(app.session.active().unwrap().doc.layer(id).unwrap().surface(), before.layer(id).unwrap().surface());
    }
}

#[test]
fn colour_set_selected_drag_outline_follows_the_pointer_and_resets_on_release() {
    for depth in [8, 16, 32] {
        for colors in [[0, 1], [0, 2], [1, 2]] {
            let (mut app, _) = selected_pixels(depth);
            app.run("select.modify.feather", json!({"radius": 1})).unwrap();
            app.run("channel.target", json!({"colors": colors})).unwrap();
            let original = app.session.active().unwrap().doc.selection.clone().unwrap();
            let m = egui::Modifiers::NONE;
            assert_eq!(
                super::super::native_selection_cursor(&app, craft::keymap::Mods::NONE, false),
                Some(craft::behavior::PaintedCursor::badged(craft::behavior::CursorIcon::Default, craft::behavior::CursorBadge::Scissors).into())
            );
            assert_eq!(
                super::super::native_selection_cursor(&app, craft::keymap::Mods::ALT, false),
                Some(craft::behavior::CursorIcon::Copy.into()),
                "Alt offers a copy of the selected samples"
            );
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
            for (x, y, delta) in [(26.0, 21.0, (10, 5)), (16.0, 16.0, (0, 0)), (12.0, 23.0, (-4, 7))] {
                crate::canvas::tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1.0 }, m);
                assert_eq!(crate::canvas::tools::selection::shown_offset(&app), Some(delta), "{depth}-bit, {colors:?}");
                assert_eq!(
                    super::super::native_selection_cursor(&app, craft::keymap::Mods::NONE, true),
                    Some(craft::behavior::PaintedCursor::arrow(true).into())
                );
                let shown = super::super::display_doc(&mut app, 0).unwrap().0;
                assert_eq!(shown.selection.as_ref().unwrap().content_bounds(), original.content_bounds().translate(delta.0, delta.1));
                assert_eq!(app.session.active().unwrap().doc.selection.as_ref(), Some(&original), "the live offset does not edit the source");
            }
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 12.0, y: 23.0 }, m);
            assert_eq!(crate::canvas::tools::selection::shown_offset(&app), None, "the committed outline must not be offset twice");
            assert_eq!(app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds(), original.content_bounds().translate(-4, 7));
        }
    }
}

#[test]
fn colour_set_selected_shift_drag_uses_diagonals_in_preview_and_commit() {
    for depth in [8, 16, 32] {
        for colors in [[0, 1], [0, 2], [1, 2]] {
            let (mut app, _) = selected_pixels(depth);
            app.run("channel.target", json!({"colors": colors})).unwrap();
            let original = app.session.active().unwrap().doc.selection.clone().unwrap();
            let m = egui::Modifiers::SHIFT;
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 28.0, pressure: 1.0 }, m);
            assert_eq!(super::super::drag_offset(&app), Some((13, 13)), "{depth}-bit, {colors:?}: 45 degrees");
            let shown = super::super::display_doc(&mut app, 0).unwrap().0;
            assert_eq!(shown.selection.as_ref().unwrap().content_bounds(), original.content_bounds().translate(13, 13));
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 28.0 }, m);
            assert_eq!(app.session.active().unwrap().doc.selection, shown.selection, "{depth}-bit, {colors:?}: release matches preview");
        }
    }
}

#[test]
fn colour_set_selected_drag_does_not_snap_to_its_starting_selection() {
    for colors in [[0, 1], [0, 2], [1, 2]] {
        let (mut app, _) = selected_pixels(8);
        app.run("channel.target", json!({"colors": colors})).unwrap();
        app.ui.extras.snap = true;
        app.ui.view.snap_to.document_bounds = false;
        app.ui.view.snap_to.layers = false;
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
        let response = crate::canvas::tool_event_response(&mut app, ToolEvent::Move { x: 18.0, y: 17.0, pressure: 1.0 }, m);
        assert_eq!(super::super::drag_offset(&app), Some((2, 1)), "{colors:?}: a small drag must not snap back to its own selection");
        assert!(response.snapped.iter().all(|line| line.kind != craft::behavior::geometry::SnapKind::Selection));
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 18.0, y: 17.0 }, m);
        assert_eq!(app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds(), Rect::new(10, 9, 26, 25));
    }
}

#[test]
fn colour_set_command_alt_drag_from_outside_the_selection_copies_the_patch() {
    for tool in [Tool::Move, Tool::RectMarquee, Tool::EllipseMarquee, Tool::Lasso, Tool::PolygonLasso, Tool::MagicWand] {
        let (mut app, _) = selected_pixels(16);
        app.run("channel.target", json!({"colors": [0, 2]})).unwrap();
        app.ui.tool = tool;
        let before = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        let view = app.session.active().unwrap().channel_view.clone();
        // Move with Auto-Select on would pick here outside a composite selection (#27053).
        let stand_in = tool != Tool::Move;
        let m = egui::Modifiers { command: stand_in, mac_cmd: stand_in, alt: true, ..Default::default() };
        drag(&mut app, [30.0, 30.0], [40.0, 30.0], m);
        let st = app.session.active().unwrap();
        let id = st.active_layer.unwrap();
        assert_eq!(st.doc.layers.len(), before.layers.len(), "{tool:?}: copy samples within their layer");
        let source = before.layer(id).unwrap().surface().unwrap();
        let copied = st.doc.layer(id).unwrap().surface().unwrap();
        assert_eq!(copied.pixel(12, 16), source.pixel(12, 16), "{tool:?}: preserve the original patch");
        assert_eq!(copied.sample_channel(31, 16, 0), source.sample_channel(21, 16, 0), "{tool:?}: copy the red sample at the drop");
        assert_eq!(copied.sample_channel(31, 16, 3), source.sample_channel(31, 16, 3), "{tool:?}: preserve transparency");
        assert_eq!(st.history.past_len(), history + 1, "{tool:?}");
        assert_eq!(st.channel_view, view, "{tool:?}");
        assert!(photocraft_engine::float_cmds::floating(st).is_none());
        assert!(!app.canvas_tools.mover.dragging());
    }
}

#[test]
fn colour_set_retained_behind_filter_mask_view_moves_the_whole_smart_object() {
    for colors in [vec![0], vec![0, 2]] {
        for mode in ["gray", "overlay"] {
            let (mut app, _) = selected_pixels(16);
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            let id = app.session.active().unwrap().active_layer.unwrap();
            app.session
                .edit("filter mask", |doc, _| {
                    let photocraft_doc::LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a smart object") };
                    sm.filter_mask = Some(photocraft_doc::LayerMask::hide_all());
                    Ok(())
                })
                .unwrap();
            app.run("channel.target", json!({"colors": colors})).unwrap();
            app.run("view.layerMask", json!({"mask": "filter", "mode": mode})).unwrap();
            app.ui.tool_options.move_auto_select = false;
            assert!(super::super::color_target(&app).is_none(), "{mode}, {colors:?}: the shown filter mask overrides colour rows");
            app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
            let before = app.session.active().unwrap().doc.clone();
            let selection = before.selection.as_ref().unwrap();
            let history = app.session.active().unwrap().history.past_len();
            let oracle = photocraft_engine::layer_multi_cmds::moved_target(&before, &[id], 10, 5, false).unwrap();
            let m = egui::Modifiers::NONE;
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 26.0, y: 21.0, pressure: 1.0 }, m);
            assert_eq!(crate::canvas::tools::selection::shown_offset(&app), Some((10, 5)), "the outline follows the whole object");
            let shown = super::super::display_doc(&mut app, 0).unwrap().0;
            assert_eq!(shown.layer(id), oracle.layer(id), "{mode}, {colors:?}: preview follows whole-object routing");
            assert_eq!(shown.selection, before.selection);
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 26.0, y: 21.0 }, m);
            let st = app.session.active().unwrap();
            assert_eq!(st.doc.layer(id), oracle.layer(id), "{mode}, {colors:?}: pixel lock permits object movement");
            assert_eq!(st.doc.selection, Some(selection.translated(10, 5, selection.content_bounds())));
            assert_eq!(st.history.past_len(), history + 1);
            assert!(app.session.undo());
            let undone = &app.session.active().unwrap().doc;
            assert_eq!(undone.layer(id), before.layer(id));
            assert_eq!(undone.selection, before.selection);
        }
    }
}

#[test]
fn colour_set_filter_mask_view_keeps_its_target_when_alt_drag_duplicates() {
    for mode in ["gray", "overlay"] {
        let (mut app, _) = selected_pixels(16);
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let original = app.session.active().unwrap().active_layer.unwrap();
        app.session
            .edit("filter mask", |doc, _| {
                let photocraft_doc::LayerContent::Smart(sm) = &mut doc.layer_mut(original).unwrap().content else { panic!("not a smart object") };
                sm.filter_mask = Some(photocraft_doc::LayerMask::hide_all());
                Ok(())
            })
            .unwrap();
        app.run("channel.target", json!({"colors": [0, 2]})).unwrap();
        app.run("view.layerMask", json!({"mask": "filter", "mode": mode})).unwrap();
        app.ui.tool_options.move_auto_select = false;
        let before = app.session.active().unwrap().doc.clone();
        let selection = before.selection.as_ref().unwrap();
        let history = app.session.active().unwrap().history.past_len();
        let oracle = photocraft_engine::layer_multi_cmds::moved_target(&before, &[original], 10, 5, false).unwrap();
        drag(&mut app, [16.0, 16.0], [26.0, 21.0], egui::Modifiers::ALT);
        assert!(!app.ui.status_error, "{mode}: {}", app.ui.status);
        let st = app.session.active().unwrap();
        let copy = st.active_layer.unwrap();
        assert_ne!(copy, original);
        assert_eq!(st.doc.layer(original), before.layer(original), "the original object stays put");
        let photocraft_doc::LayerContent::Smart(moved) = &st.doc.layer(copy).unwrap().content else { panic!("copy is not smart") };
        let photocraft_doc::LayerContent::Smart(expected) = &oracle.layer(original).unwrap().content else { panic!("oracle is not smart") };
        assert_eq!(moved.transform, expected.transform, "{mode}: the copy moves as a whole object");
        assert_eq!(st.doc.selection, Some(selection.translated(10, 5, selection.content_bounds())), "the outline follows the whole copy");
        assert_eq!(photocraft_engine::mask_view_cmds::current(st).unwrap().layer, copy, "view target follows the copied mask");
        assert_eq!(st.history.past_len(), history + 1, "copy and movement share one undo step");
        assert!(app.session.undo());
        let undone = &app.session.active().unwrap().doc;
        assert_eq!(undone.layers, before.layers);
        assert_eq!(undone.selection, before.selection);
    }
}

#[test]
fn colour_set_command_drags_from_selection_tools_use_native_selected_move() {
    for colors in [vec![0], vec![0, 2]] {
        for tool in
            [Tool::RectMarquee, Tool::EllipseMarquee, Tool::SingleRowMarquee, Tool::SingleColumnMarquee, Tool::Lasso, Tool::PolygonLasso, Tool::MagicWand]
        {
            for start in [[16.0, 16.0], [30.0, 30.0]] {
                let (mut app, id) = selected_pixels(16);
                app.run("channel.target", json!({"colors": colors})).unwrap();
                app.ui.tool = tool;
                app.ui.extras.snap = true;
                app.ui.view.snap_to.layers = false;
                app.ui.view.snap_to.document_bounds = false;
                let before = app.session.active().unwrap().doc.clone();
                let history = app.session.active().unwrap().history.past_len();
                let mut oracle = photocraft_engine::Session::new();
                oracle.tools.background = app.session.tools.background;
                oracle.add_document((*before).clone(), None);
                oracle.execute("edit.transform", json!({"target": {"colors": colors}, "dx": 2, "dy": 1, "interpolation": "nearest"})).unwrap();
                let m = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
                crate::canvas::tool_event(&mut app, ToolEvent::Down { x: start[0], y: start[1], pressure: 1.0 }, m);
                crate::canvas::tool_event(&mut app, ToolEvent::Move { x: start[0] + 2.0, y: start[1] + 1.0, pressure: 1.0 }, m);
                assert!(!app.ui.status_error, "{tool:?}, {start:?}: {}", app.ui.status);
                assert_eq!(super::super::drag_offset(&app), Some((2, 1)), "{tool:?}, {start:?}: native movement, without self-snapping");
                assert_eq!(crate::canvas::tools::selection::shown_offset(&app), Some((2, 1)));
                let shown = super::super::display_doc(&mut app, 0).unwrap().0;
                assert_eq!(shown.layer(id), oracle.active().unwrap().doc.layer(id));
                assert_eq!(shown.selection, oracle.active().unwrap().doc.selection);
                assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
                crate::canvas::tool_event(&mut app, ToolEvent::Up { x: start[0] + 2.0, y: start[1] + 1.0 }, m);
                let st = app.session.active().unwrap();
                assert_eq!(st.doc.layer(id), shown.layer(id));
                assert_eq!(st.doc.selection, shown.selection);
                assert_eq!(st.history.past_len(), history + 1);
                assert_eq!(app.ui.tool, tool, "the shortcut does not permanently change tools");
            }
        }
    }
}

#[test]
fn colour_set_temporary_move_keeps_shift_constraints_after_releasing_command() {
    for tool in [Tool::RectMarquee, Tool::Brush] {
        for start in [[16.0, 16.0], [30.0, 30.0]] {
            let (mut app, _) = selected_pixels(16);
            app.run("channel.target", json!({"colors": [0, 2]})).unwrap();
            app.ui.tool = tool;
            let m = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: start[0], y: start[1], pressure: 1.0 }, m);
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: start[0] + 14.0, y: start[1] + 12.0, pressure: 1.0 }, m | egui::Modifiers::SHIFT);
            assert_eq!(super::super::drag_offset(&app), Some((13, 13)), "{tool:?}: diagonal preview");
            let shown = super::super::display_doc(&mut app, 0).unwrap().0;
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: start[0] + 14.0, y: start[1] + 12.0 }, egui::Modifiers::SHIFT);
            assert_eq!(app.session.active().unwrap().doc.selection, shown.selection, "{tool:?}: release preserves the constrained offset");
            assert_eq!(app.ui.tool, tool);
        }
    }
}

#[test]
fn colour_set_copy_guard_rechecks_after_auto_select_ends_mask_view() {
    for filter in [false, true] {
        for mode in ["gray", "overlay"] {
            let (mut app, _) = selected_pixels(16);
            app.run("select.deselect", json!({})).unwrap();
            if filter {
                app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            }
            let source = app.session.active().unwrap().active_layer.unwrap();
            if filter {
                app.session
                    .edit("filter mask", |doc, _| {
                        let photocraft_doc::LayerContent::Smart(sm) = &mut doc.layer_mut(source).unwrap().content else { panic!("not smart") };
                        sm.filter_mask = Some(photocraft_doc::LayerMask::hide_all());
                        Ok(())
                    })
                    .unwrap();
            } else {
                app.run("layer.layerMask.revealAll", json!({})).unwrap();
            }
            app.run("layer.new.layer", json!({"name": "pick me"})).unwrap();
            let picked = app.session.active().unwrap().active_layer.unwrap();
            app.session
                .edit("other patch", |doc, _| {
                    doc.layer_mut(picked).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 8, 56, 24), &[1.0; 4]);
                    Ok(())
                })
                .unwrap();
            app.run("layer.select", json!({"layer": source.0})).unwrap();
            app.run("channel.target", json!({"colors": [0, 2]})).unwrap();
            app.run("view.layerMask", json!({"mask": if filter { "filter" } else { "layer" }, "mode": mode})).unwrap();
            assert!(super::super::color_target(&app).is_none());
            let before = app.session.active().unwrap().doc.clone();
            let history = app.session.active().unwrap().history.past_len();
            drag(&mut app, [46.0, 16.0], [56.0, 16.0], egui::Modifiers::ALT);
            let st = app.session.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "{filter}/{mode}: no copy or movement after the pick exposes a native set");
            assert_eq!(st.active_layer, Some(picked), "Auto-Select must exercise the changed target");
            assert_eq!(st.history.past_len(), history);
            assert!(app.ui.status_error);
            assert!(!app.canvas_tools.mover.dragging());
        }
    }
}

#[test]
fn colour_set_exposed_before_alt_drag_duplication_cancels_without_moving_the_original() {
    for selected in [false, true] {
        let (mut app, _) = selected_pixels(16);
        if selected {
            let original = app.session.active().unwrap().active_layer.unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("layer.select", json!({"layer": original.0, "mode": "add"})).unwrap();
        } else {
            app.run("select.deselect", json!({})).unwrap();
        }
        app.ui.tool_options.move_auto_select = false;
        let before = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, egui::Modifiers::ALT);
        app.session.execute("channel.target", json!({"colors": [0, 2]})).unwrap();
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 26.0, y: 16.0, pressure: 1.0 }, egui::Modifiers::ALT);
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 26.0, y: 16.0 }, egui::Modifiers::ALT);
        assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
        assert!(app.ui.status_error);
        assert!(!app.canvas_tools.mover.dragging());
    }
}

#[test]
fn selected_background_channel_drags_match_keyboard_and_native_oracles() {
    fn background(depth: u32, colors: &[usize]) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64, "depth": depth})).unwrap();
        app.session
            .edit("background patch", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 24, 24), &[0.9, 0.3, 0.2, 1.0]);
                Ok(())
            })
            .unwrap();
        app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
        app.run("channel.target", json!({"colors": colors})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = false;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        app
    }
    for depth in [8, 16, 32] {
        for colors in [vec![0], vec![0, 2]] {
            let mut app = background(depth, &colors);
            let id = app.session.active().unwrap().active_layer.unwrap();
            let before = app.session.active().unwrap().doc.clone();
            let mut oracle = photocraft_engine::Session::new();
            oracle.tools.background = app.session.tools.background;
            oracle.add_document((*before).clone(), None);
            oracle.execute("edit.transform", json!({"target": {"colors": colors}, "dx": 10, "dy": 5, "interpolation": "nearest"})).unwrap();
            let expected = oracle.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
            let modifiers = egui::Modifiers::NONE;
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, modifiers);
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 26.0, y: 21.0, pressure: 1.0 }, modifiers);
            let shown = super::super::display_doc(&mut app, 0).unwrap().0;
            assert_eq!(shown.layer(id).unwrap().surface().unwrap(), &expected);
            assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 26.0, y: 21.0 }, modifiers);
            assert!(offset(&app).is_none(), "native colour samples never float as RGBA");
            let st = app.session.active().unwrap();
            assert_eq!(st.doc.layer(id).unwrap().surface().unwrap(), &expected, "{depth}, {colors:?}");
            assert!(st.doc.is_background(id));
            assert!(app.session.undo());
            assert!(app.session.active().unwrap().doc.layers == before.layers);
            assert!(app.session.redo());
            assert_eq!(app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap(), &expected);
            let mut keyboard = background(depth, &colors);
            crate::move_mods::nudge(&mut keyboard, 10.0, 5.0, false);
            let st = keyboard.session.active().unwrap();
            assert!(photocraft_engine::float_cmds::floating(st).is_none());
            assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap(), &expected);
            assert_eq!(st.doc.selection, oracle.active().unwrap().doc.selection);
        }
    }
}

#[test]
fn viewed_mask_move_preview_agrees_with_edit_target_precedence() {
    for edit in ["composite", "alpha", "quick"] {
        let (mut app, _) = selected_pixels(16);
        app.run("select.deselect", json!({})).unwrap();
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.run("layer.layerMask.linked", json!({"linked": false})).unwrap();
        app.session
            .edit("mask patch", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface.fill_rect(Rect::new(4, 6, 8, 10), &[0.0]);
                Ok(())
            })
            .unwrap();
        if edit != "composite" {
            app.run("select.rect", json!({"x":8,"y":8,"width":16,"height":16})).unwrap();
            if edit == "alpha" {
                app.run("channel.new", json!({"name": "saved", "fill":"selection"})).unwrap();
                app.run("select.deselect", json!({})).unwrap();
            } else {
                app.run("select.editInQuickMaskMode", json!({})).unwrap();
            }
        }
        app.run("view.layerMask", json!({"mode": "overlay"})).unwrap();
        app.ui.tool_options.move_auto_select = false;
        if edit != "composite" {
            assert!(!app.layer_mask_targeted());
        }
        let before = app.session.active().unwrap().doc.clone();
        let id = app.session.active().unwrap().active_layer.unwrap();
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 26.0, y: 21.0, pressure: 1.0 }, m);
        let shown = super::super::display_doc(&mut app, 0).unwrap().0;
        if edit == "composite" {
            let expected = photocraft_engine::layer_multi_cmds::moved_target(&before, &[id], 10, 5, true).unwrap();
            assert_eq!(shown.layers, expected.layers, "the viewed unlinked mask moves in Composite");
        } else {
            assert_eq!(shown.layers, before.layers, "{edit}: the layer and viewed mask stay in place");
            let plane = if edit == "alpha" { &shown.channels[0].surface } else { &shown.quick_mask.as_ref().unwrap().surface };
            assert_eq!(plane.sample_channel(8, 8, 0), 0.0, "{edit}: the original patch moved");
            assert_eq!(plane.sample_channel(32, 27, 0), 1.0, "{edit}: the patch reached the new position");
        }
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 26.0, y: 21.0 }, m);
        let after = &app.session.active().unwrap().doc;
        assert_eq!(after.layers, shown.layers, "{edit}: preview and commit have the same layers and masks");
        assert_eq!(after.channels, shown.channels);
        assert_eq!(after.quick_mask, shown.quick_mask);
        assert!(app.session.undo());
        let undone = &app.session.active().unwrap().doc;
        assert_eq!(undone.layers, before.layers);
        assert_eq!(undone.channels, before.channels);
        assert_eq!(undone.quick_mask, before.quick_mask);
    }
}

#[test]
fn channel_drag_across_artboards_keeps_the_layer_on_its_board() {
    for colors in [vec![0], vec![0, 2]] {
        let (mut app, red, a, _) = two_boards();
        app.run("channel.target", json!({"colors":colors})).unwrap();
        let st = app.session.active().unwrap();
        let before = st.doc.clone();
        let steps = st.history.past_len();
        let mut oracle = photocraft_engine::Session::new();
        oracle.tools.background = app.session.tools.background;
        oracle.add_document((*before).clone(), None);
        oracle.execute("layer.translate", json!({"layer":red.0,"target":{"colors":colors},"dx":190,"dy":10})).unwrap();

        drag(&mut app, [20.0, 20.0], [210.0, 30.0], egui::Modifiers::NONE);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.artboard_of(red), Some(a));
        assert_eq!(st.doc.layer(red), oracle.active().unwrap().doc.layer(red));
        assert_eq!(st.history.past_len(), steps + 1);
        assert!(app.session.undo());
        assert_eq!(app.session.active().unwrap().doc.layers, before.layers);
    }
}

#[test]
fn pattern_preview_keeps_native_channel_move_preview_and_commit_equal() {
    for colors in [vec![0], vec![0, 2]] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 32, "height": 16})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.session
            .edit("opaque colour samples", |doc, active| {
                let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                surface.fill_rect(Rect::new(0, 0, 32, 16), &[0.2, 0.4, 0.6, 1.0]);
                surface.fill_rect(Rect::new(28, 4, 32, 12), &[0.8, 0.5, 0.1, 1.0]);
                Ok(())
            })
            .unwrap();
        app.run("channel.target", json!({"colors": colors})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.view.pattern_preview = true;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        let id = app.session.active().unwrap().active_layer.unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let mut expected = photocraft_engine::Session::new();
        expected.tools.background = app.session.tools.background;
        expected.add_document((*before).clone(), None);
        expected.execute("layer.translate", json!({"layer": id.0, "target": {"colors": colors}, "dx": 6, "dy": 0, "wrap": true})).unwrap();
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 30.0, y: 8.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 36.0, y: 8.0, pressure: 1.0 }, m);
        let (shown, _) = super::super::display_doc(&mut app, 0).unwrap();
        assert_eq!(shown.layer(id), expected.active().unwrap().doc.layer(id));
        app.ui.view.pattern_preview = false;
        assert_ne!(super::super::display_doc(&mut app, 0).unwrap().0.layer(id), shown.layer(id), "the unwrapped view must differ");
        app.ui.view.pattern_preview = true;
        crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 36.0, y: 8.0 }, m);
        assert_eq!(app.session.active().unwrap().doc.layer(id), shown.layer(id));
        assert!(app.session.undo());
        assert_eq!(app.session.active().unwrap().doc.layers, before.layers);
    }
}

#[test]
fn selected_colour_copy_gestures_copy_only_the_targeted_native_samples() {
    for tool in [
        Tool::Move,
        Tool::RectMarquee,
        Tool::EllipseMarquee,
        Tool::SingleRowMarquee,
        Tool::SingleColumnMarquee,
        Tool::Lasso,
        Tool::PolygonLasso,
        Tool::MagicWand,
    ] {
        for colors in [&[0][..], &[0, 2][..]] {
            let (mut app, layer) = selected_pixels(16);
            app.run("channel.target", json!({"colors":colors})).unwrap();
            app.ui.tool = tool;
            let before = app.session.active().unwrap().doc.clone();
            let history = app.session.active().unwrap().history.past_len();
            let modifiers = egui::Modifiers { alt: true, command: tool != Tool::Move, mac_cmd: tool != Tool::Move, ..Default::default() };
            drag(&mut app, [16.0, 16.0], [26.0, 21.0], modifiers);
            let st = app.session.active().unwrap();
            assert_eq!(st.doc.layers.len(), before.layers.len(), "{tool:?}: copy into the same layer");
            assert_eq!(st.history.past_len(), history + 1, "{tool:?}: one undo step");
            assert!(photocraft_engine::float_cmds::floating(st).is_none());
            let original = before.layer(layer).unwrap().surface().unwrap();
            let after = st.doc.layer(layer).unwrap().surface().unwrap();
            assert_eq!(after.pixel(10, 10), original.pixel(10, 10), "{tool:?}: retain the source");
            assert_eq!(after.sample_channel(30, 18, 0), 1.0, "{tool:?}: red from the source reaches the copy");
            for y in 0..64 {
                for x in 0..64 {
                    for component in (0..after.channels()).filter(|c| !colors.contains(c)) {
                        assert_eq!(after.sample_channel(x, y, component), original.sample_channel(x, y, component), "{tool:?}");
                    }
                }
            }
            assert!(app.session.undo());
            assert_eq!(app.session.active().unwrap().doc.layers, before.layers);
        }
    }
}

#[test]
fn cancelling_a_native_selection_tool_drag_releases_its_preview_without_editing() {
    let (mut app, _) = selected_pixels(16);
    app.run("channel.target", json!({"colors":[0,2]})).unwrap();
    app.ui.tool = Tool::RectMarquee;
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let m = egui::Modifiers::COMMAND;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 26.0, y: 21.0, pressure: 1.0 }, m);
    assert!(super::super::display_doc(&mut app, 0).is_some());
    assert!(app.move_preview.is_some());
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.move_preview.is_none());
    assert!(app.move_gpu_preview.is_none());
    assert!(app.canvas_tools.selection.pixel_drag_offset().is_none());
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
}

mod gpu_tests {
    use super::*;

    #[test]
    fn gpu_channel_move_matches_native_commit_and_tracks_visibility() {
        let _gpu_test = photocraft_testkit::gpu_lock();
        let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
        })) else {
            eprintln!("no GPU adapter for Move preview readback");
            return;
        };
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for colors in [vec![0], vec![0, 2]] {
                let mut doc = Document::with_background("Move GPU oracle", Size::new(320, 32), ColorMode::Rgb, depth, Color::WHITE);
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
                app.session.add_document(doc.clone(), None);
                app.session.tools.background = [0.35, 0.65, 0.85, 1.0];
                app.sync_views();
                app.session.execute("layer.new.layer", json!({})).unwrap();
                let layer = app.session.active().unwrap().active_layer.unwrap();
                app.session
                    .edit("opaque painted layer", |d, _| {
                        let s = d.layer_mut(layer).unwrap().surface_mut().unwrap();
                        let base = if depth == SampleType::F32 { [0.1, -0.2, 1.8, 1.0] } else { [0.1, 0.3, 0.5, 1.0] };
                        let square = if depth == SampleType::F32 { [2.25, 0.7, -0.1, 1.0] } else { [0.9, 0.7, 0.2, 1.0] };
                        s.fill_rect(Rect::new(0, 0, 320, 32), &base);
                        s.fill_rect(Rect::new(250, 4, 270, 28), &square);
                        Ok(())
                    })
                    .unwrap();
                app.session.execute("channel.target", json!({"colors":colors})).unwrap();
                app.ui.tool = Tool::Move;
                app.ui.extras.snap = false;
                app.ui.view.show.smart_guides = false;

                if !crate::channel_transform_gpu::test_supported(&rs) {
                    return;
                }
                app.set_wgpu(rs.clone());
                let ctx = app.ctx().clone();
                let navigator = crate::canvas::navigator_texture(&mut app, &ctx, 0).unwrap();
                let m = egui::Modifiers::NONE;
                crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 260.0, y: 16.0, pressure: 1.0 }, m);
                let mut cached_texture = None;
                let before = app.session.active().unwrap().doc.clone();
                crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 100_000_260.0, y: 16.0, pressure: 1.0 }, m);
                assert!(crate::move_ui::channel_texture(&mut app, 0, None).is_none(), "native work-area overflow cannot return a GPU preview");
                assert!(!crate::move_ui::gpu_showing(&app, 0));
                assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
                for (dx, visible) in [(1, false), (17, true), (-3, false)] {
                    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 260.0 + f64::from(dx), y: 16.0, pressure: 1.0 }, m);
                    for name in ["red", "green", "blue"] {
                        app.session.execute("channel.setVisible", json!({"channel":name,"visible":visible || name == "red"})).unwrap();
                    }
                    let tex = crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None));
                    assert!(
                        tex.is_some(),
                        "GPU path at {depth:?}, offset {dx}; drag={:?}, stack={:?}, source_cached={}",
                        crate::move_ui::drag_offset(&app),
                        app.session.active().unwrap().doc.layers.iter().map(|l| (l.id, l.visible, l.surface().is_some())).collect::<Vec<_>>(),
                        app.move_gpu_preview.as_ref().is_some_and(|p| p.gpu.is_some())
                    );
                    if let Some(previous) = cached_texture {
                        assert_eq!(tex, Some(previous), "eye changes and new offsets reuse the captured GPU source");
                    }
                    cached_texture = tex;
                    app.move_preview = None;
                    assert_eq!(crate::canvas::navigator_texture(&mut app, &ctx, 0), Some(navigator));
                    assert!(app.move_preview.is_none(), "the Navigator must not force a CPU resample during native GPU dragging");
                    if dx == 17 {
                        assert!(
                            crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, Some(999))).is_none(),
                            "another display uses its own CPU conversion"
                        );
                        assert!(crate::move_ui::gpu_showing(&app, 0), "a secondary display does not hide the main GPU preview");
                        let secondary = crate::move_ui::display_doc(&mut app, 0).unwrap().0;
                        crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).unwrap();
                        let again = crate::move_ui::display_doc(&mut app, 0).unwrap().0;
                        assert!(std::sync::Arc::ptr_eq(&secondary, &again), "main GPU frames must retain the secondary CPU cache");

                        assert!(
                            crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).is_some(),
                            "main display keeps its GPU source"
                        );
                    }
                    assert!(crate::move_ui::gpu_showing(&app, 0));
                    let actual = app.move_gpu_preview.as_ref().unwrap().gpu.as_ref().unwrap().readback();
                    doc = (*app.session.active().unwrap().doc).clone();
                    let mut moved = doc.clone();
                    photocraft_engine::channel_cmds::move_color_channels(
                        &mut moved,
                        layer,
                        photocraft_engine::color_channels::ColorChannels::from_indices(colors.iter().copied(), 3).unwrap(),
                        dx,
                        0,
                        app.session.tools.background,
                    )
                    .unwrap();
                    let view = &app.session.active().unwrap().channel_view;
                    let expected = crate::channel_view::render_for_display(
                        &moved,
                        view,
                        moved.bounds(),
                        1,
                        crate::channel_view::Look::default(),
                        None,
                        &crate::channel_view::Screen::default(),
                    )
                    .filter(|pixels| pixels.iter().all(|p| p.a() == 255))
                    .unwrap_or_else(|| crate::canvas::display_image(None, &photocraft_compose::flatten(&moved)).pixels);
                    let max = actual
                        .iter()
                        .zip(&expected)
                        .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(x, y)| x.abs_diff(y)))
                        .max()
                        .unwrap_or(0);
                    assert!(max <= 1, "{depth:?}, offset {dx}, visible {visible}: max display difference {max}");
                }
                app.set_wgpu(rs.clone());
                assert!(app.move_gpu_preview.is_none(), "replacing the GPU drops textures from the old device");
                assert!(
                    crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).is_some(),
                    "the current drag can recapture on the new GPU"
                );
                crate::gpu_status::fall_back(&mut app, &photocraft_gpu::Fault::Error("Validation Error".into()));
                assert!(app.move_gpu_preview.is_none(), "CPU fallback releases the GPU drag capture");
                // The new shared recovery prompt owns pointer input until dismissed.
                let ctx = app.ctx().clone();
                for dialog in app.framework.dialogs.open_dialogs() {
                    app.framework.dialogs.cancel_by_id(&ctx, dialog.id);
                }
                app.set_wgpu(rs.clone());
                assert!(
                    crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).is_some(),
                    "retry preserves the active drag"
                );
                crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 257.0, y: 16.0 }, m);
                assert!(app.move_gpu_preview.is_none(), "release drops cached GPU source");
                assert_eq!(
                    app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().pixel(260, 16)[1],
                    doc.layer(layer).unwrap().surface().unwrap().pixel(260, 16)[1]
                );
                // A translucent top pixel reveals Background. The one-layer shader must decline
                // that stack and keep the normal CPU preview, including on a reduced source.
                app.session
                    .edit("translucent top", |d, _| {
                        d.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 1, 1), &[0.0, 0.0, 0.0, 0.5]);
                        Ok(())
                    })
                    .unwrap();
                crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 260.0, y: 16.0, pressure: 1.0 }, m);
                crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 277.0, y: 16.0, pressure: 1.0 }, m);
                assert!(crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).is_none());
                assert!(crate::move_ui::display_doc(&mut app, 0).is_some(), "transparent stack keeps its CPU preview");
                app.canvas_tools.mover = Default::default();
                app.sync_views();
                assert!(app.move_gpu_preview.is_none(), "cancel releases the cached GPU source");
            }
        }
    }

    #[test]
    fn gpu_move_fills_only_the_sparse_source_bounds() {
        let _gpu_test = photocraft_testkit::gpu_lock();
        let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
        })) else {
            eprintln!("no GPU adapter for sparse Move preview readback");
            return;
        };
        let mut doc = Document::new("sparse Move", Size::new(320, 32), ColorMode::Rgb, SampleType::U8);
        let mut layer = Layer::raster("sparse", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(245, 4, 271, 28), &[0.8, 0.3, 0.1, 1.0]);
        let id = layer.id;
        doc.layers.push(layer);
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.add_document(doc.clone(), None);
        app.sync_views();
        app.session.execute("channel.target", json!({"channel":"red"})).unwrap();
        for channel in ["red", "green", "blue"] {
            app.session.execute("channel.setVisible", json!({"channel":channel,"visible":true})).unwrap();
        }
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;

        if !crate::channel_transform_gpu::test_supported(&rs) {
            return;
        }
        app.set_wgpu(rs.clone());
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 255.0, y: 16.0, pressure: 1.0 }, m);
        for dx in [10, -7, 28] {
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 255.0 + f64::from(dx), y: 16.0, pressure: 1.0 }, m);
            assert!(crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).is_some());
            let actual = app.move_gpu_preview.as_ref().unwrap().gpu.as_ref().unwrap().readback();
            let mut moved = doc.clone();
            photocraft_engine::channel_cmds::move_color_channel(&mut moved, id, 0, dx, 0, app.session.tools.background).unwrap();
            let expected = crate::canvas::display_image(None, &photocraft_compose::flatten(&moved)).pixels;
            let max = actual.iter().zip(&expected).flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(x, y)| x.abs_diff(y))).max().unwrap_or(0);
            assert!(max <= 1, "sparse Move at {dx}: max display difference {max}");
        }
    }

    #[test]
    fn switching_colour_sets_during_a_move_recaptures_the_gpu_source() {
        let _lock = photocraft_testkit::gpu_lock();
        let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
        })) else {
            return;
        };
        if !crate::channel_transform_gpu::test_supported(&rs) {
            return;
        }
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width":32,"height":24})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color":"#407fc0"})).unwrap();
        app.run("channel.target", json!({"channel":"red"})).unwrap();
        app.sync_views();
        app.set_wgpu(rs.clone());
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        app.ui.tool_options.move_auto_select = false;
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 8.0, y: 8.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 10.0, y: 9.0, pressure: 1.0 }, m);
        let old = crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        app.run("channel.target", json!({"colors":[0,2]})).unwrap();
        let next = crate::channel_transform_gpu::test_wait(&rs, || crate::move_ui::channel_texture(&mut app, 0, None)).unwrap();
        assert_ne!(old, next, "changing targets during an active drag must replace the captured preview");
        assert_eq!(app.move_gpu_preview.as_ref().unwrap().colors.indices().collect::<Vec<_>>(), vec![0, 2]);
        assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    }
}

#[test]
fn saved_channels_preview_and_commit_cmd_drag_and_copy_without_touching_layers() {
    for spot in [false, true] {
        for tool in [Tool::Move, Tool::RectMarquee, Tool::Lasso] {
            for copy in [false, true] {
                let (mut app, _) = selected_pixels(16);
                app.run("channel.new", json!({"name":"Untouched","fill":"white"})).unwrap();
                if spot {
                    app.run("channel.newSpot", json!({"name":"Target","fromSelection":true})).unwrap();
                } else {
                    app.run("channel.new", json!({"name":"Target","fill":"selection"})).unwrap();
                }
                app.run("channel.target", json!({"channel":"Target"})).unwrap();
                let target = app.session.active().unwrap().doc.channels.iter().position(|ch| ch.name == "Target").unwrap();
                app.ui.tool = tool;
                let cmd = tool != Tool::Move;
                let mods = egui::Modifiers { alt: copy, command: cmd, mac_cmd: cmd, ..Default::default() };
                let (before, history) = {
                    let st = app.session.active().unwrap();
                    (st.doc.clone(), st.history.past_len())
                };
                crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, mods);
                crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 35.0, y: 16.0, pressure: 1.0 }, egui::Modifiers::NONE);
                let shown = super::super::display_doc(&mut app, 0).expect("the channel's live preview").0;
                assert_eq!(shown.layers, before.layers);
                assert_eq!(shown.channels[1 - target], before.channels[1 - target]);
                let sample = |d: &Document, x| d.channels[target].surface.sample_channel(x, 16, 0);
                assert_eq!(sample(&shown, 16), if copy { 1.0 } else { 0.0 });
                assert_eq!(sample(&shown, 35), 1.0);
                assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
                crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 35.0, y: 16.0 }, egui::Modifiers::NONE);
                let st = app.session.active().unwrap();
                assert_eq!(st.doc.channels, shown.channels);
                assert_eq!(st.doc.layers, before.layers);
                assert_eq!(st.doc.selection, shown.selection);
                assert_eq!(st.history.past_len(), history + 1);
                assert!(app.channel_drag.is_none());
                assert!(app.session.undo());
                assert_eq!(app.session.active().unwrap().doc.channels, before.channels);
                assert!(app.session.redo());
                assert_eq!(app.session.active().unwrap().doc.channels, shown.channels);
            }
        }
    }
}

#[test]
fn quick_mask_and_raster_mask_move_and_copy_without_moving_the_layer() {
    for quick in [false, true] {
        for linked in [false, true] {
            if quick && linked {
                continue;
            }
            for copy in [false, true] {
                let (mut app, layer) = selected_pixels(8);
                if quick {
                    app.run("select.editInQuickMaskMode", json!({"on":true})).unwrap();
                } else {
                    app.run("layer.layerMask.revealSelection", json!({})).unwrap();
                    app.run("layer.layerMask.linked", json!({"linked":linked})).unwrap();
                    app.run("channel.target", json!({"channel":"mask"})).unwrap();
                    app.run("select.rect", json!({"x":8,"y":8,"width":16,"height":16})).unwrap();
                }
                let before = app.session.active().unwrap().doc.clone();
                let history = app.session.active().unwrap().history.past_len();
                let m = egui::Modifiers { alt: copy, ..Default::default() };
                crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
                crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 32.0, y: 16.0, pressure: 1.0 }, m);
                let shown = super::super::display_doc(&mut app, 0).unwrap().0;
                crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 32.0, y: 16.0 }, m);
                let st = app.session.active().unwrap();
                let sample = |d: &Document, x| {
                    let s = if quick { &d.quick_mask.as_ref().unwrap().surface } else { &d.layer(layer).unwrap().mask.as_ref().unwrap().surface };
                    s.sample_channel(x, 16, 0)
                };
                assert_eq!(sample(&st.doc, 16), if copy { 1.0 } else { 0.0 }, "quick={quick}, linked={linked}, copy={copy}");
                assert_eq!(sample(&st.doc, 32), 1.0, "quick={quick}, linked={linked}, copy={copy}");
                assert_eq!(st.doc.quick_mask, shown.quick_mask);
                assert_eq!(st.doc.layer(layer), shown.layer(layer));
                assert_eq!(st.doc.layer(layer).unwrap().surface(), before.layer(layer).unwrap().surface());
                assert_eq!(st.history.past_len(), history + 1);
            }
        }
    }
}

#[test]
fn switching_the_channel_during_a_copy_drag_never_commits_to_the_new_target() {
    let (mut app, _) = selected_pixels(8);
    app.run("channel.new", json!({"name":"Target","fill":"selection"})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let m = egui::Modifiers::ALT;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 32.0, y: 16.0, pressure: 1.0 }, m);
    assert!(super::super::display_doc(&mut app, 0).is_some());
    app.run("channel.target", json!({"channel":"composite"})).unwrap();
    assert!(super::super::display_doc(&mut app, 0).is_none());
    assert!(app.move_preview.is_none());
    assert_eq!(crate::canvas::tools::selection::shown_offset(&app), None);
    app.run("channel.target", json!({"channel":"Target"})).unwrap();
    assert!(super::super::display_doc(&mut app, 0).is_none(), "switching back does not revive the old drag");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 32.0, y: 16.0 }, m);
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    assert!(app.channel_drag.is_none());
}

#[test]
fn a_saved_channel_copy_nudge_only_copies_that_channel() {
    let (mut app, _) = selected_pixels(16);
    app.run("channel.new", json!({"name":"Untouched","fill":"white"})).unwrap();
    app.run("channel.new", json!({"name":"Target","fill":"selection"})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    crate::move_mods::nudge(&mut app, 1.0, 0.0, true);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layers, before.layers);
    assert_eq!(st.doc.channels[0], before.channels[0]);
    let channel = &st.doc.channels[1].surface;
    assert_eq!(channel.sample_channel(8, 16, 0), 1.0, "retain the source");
    assert_eq!(channel.sample_channel(24, 16, 0), 1.0, "write the new edge");
    assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(9, 8, 25, 24));
    assert_eq!(st.history.past_len(), history + 1);
}

#[test]
fn cancelling_a_saved_channel_copy_drag_leaves_the_document_and_history_alone() {
    let (mut app, _) = selected_pixels(8);
    app.run("channel.new", json!({"fill":"selection"})).unwrap();
    let (before, history) = {
        let st = app.session.active().unwrap();
        (st.doc.clone(), st.history.past_len())
    };
    let m = egui::Modifiers::ALT;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16.0, y: 16.0, pressure: 1.0 }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 32.0, y: 16.0, pressure: 1.0 }, m);
    assert!(super::super::display_doc(&mut app, 0).is_some());
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.channel_drag.is_none());
    assert!(app.move_preview.is_none());
    assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
}

#[test]
fn selection_brush_tint_wraps_with_a_floating_channel_before_drop() {
    let (mut app, _) = selected_pixels(16);
    app.ui.tool = Tool::SelectionBrush;
    app.run("select.float", json!({"target":{"color":0},"dx":54,"wrap":true})).unwrap();
    assert_eq!(crate::canvas::document_display::selection_look(&app, crate::canvas::CanvasHost::main(0)), (None, true));
    let (coverage, offset) = crate::canvas::document_display::selection_tint_source(&app, crate::canvas::CanvasHost::main(0)).unwrap();
    assert_eq!(offset, (0, 0));
    assert!(matches!(coverage, std::borrow::Cow::Borrowed(_)));
    assert_eq!(coverage.sample_channel(63, 12, 0), 1.);
    assert_eq!(coverage.sample_channel(2, 12, 0), 1.);
    assert_eq!(coverage.sample_channel(16, 12, 0), 0.);
    let shown = coverage.into_owned();
    app.run("select.drop", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.selection.as_ref(), Some(&shown));
}

#[test]
fn a_channel_lift_uses_the_active_documents_pattern_preview_before_the_next_frame() {
    let (mut app, layer) = selected_pixels(16);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "view.patternPreview", json!({})).unwrap();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "view.patternPreview", json!({})).unwrap();
    app.session.set_active(0);
    app.run("select.float", json!({"target":{"color":0},"copy":true,"dx":-10})).unwrap();
    let shown = display_doc(&mut app, 0).unwrap().0;
    assert_eq!(shown.layer(layer).unwrap().surface().unwrap().sample_channel(62, 12, 0), 1.);
    assert_eq!(shown.selection.as_ref().unwrap().sample_channel(62, 12, 0), 1.);
    app.run("select.drop", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layers, shown.layers);
    assert_eq!(st.doc.selection, shown.selection);
}

#[test]
fn pattern_preview_wraps_a_floated_channel_through_a_drag_and_nudge() {
    let (mut app, layer) = selected_pixels(16);
    app.ui.view.pattern_preview = true;
    let original = app.session.active().unwrap().doc.clone();
    app.run("select.float", json!({"target":{"color":0},"copy":true})).unwrap();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16., y: 16., pressure: 1. }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 6., y: 16., pressure: 1. }, m);
    let shown = display_doc(&mut app, 0).unwrap().0;
    // A drag ten pixels left on a 64-pixel tile has the same reduced offset
    // as release. The selection crosses the seam at both stages.
    let preview_offset = wrapped_selection_offset(&app, 0);
    assert_eq!(preview_offset, Some((54, 0)));
    let (coverage, tint_offset) = crate::canvas::document_display::selection_tint_source(&app, crate::canvas::CanvasHost::main(0)).unwrap();
    assert_eq!(tint_offset, (0, 0));
    assert_eq!(Some(coverage.as_ref()), shown.selection.as_ref());
    assert_eq!(shown.layer(layer).unwrap().surface().unwrap().sample_channel(62, 12, 0), 1.);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 6., y: 16. }, m);
    assert_eq!(offset(&app), preview_offset);
    assert_eq!(display_doc(&mut app, 0).unwrap().0.layers, shown.layers);
    crate::move_mods::nudge(&mut app, -1., 0., false);
    let shown = display_doc(&mut app, 0).unwrap().0;
    assert_eq!(shown.layer(layer).unwrap().surface().unwrap().sample_channel(61, 12, 0), 1.);
    assert_eq!(shown.selection.as_ref().unwrap().sample_channel(61, 12, 0), 1.);
    app.ui.tool_options.move_show_transform = true;
    let frame = crate::canvas::transform_controls::frame(&app).unwrap();
    assert_eq!((frame.x0, frame.x1), (0., 64.));
    app.run("select.drop", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.selection, shown.selection);
    assert_eq!(st.doc.layers, shown.layers);
    assert!(app.session.undo());
    assert_eq!(app.session.active().unwrap().doc.layers, original.layers);
}

#[test]
fn releasing_a_cancelled_channel_drag_cannot_lift_or_shift_another_selection() {
    for tool in [Tool::Move, Tool::RectMarquee] {
        for replace in [false, true] {
            let (mut app, _) = selected_pixels(16);
            app.ui.tool = tool;
            app.run("channel.target", json!({"channel":"green"})).unwrap();
            app.run("select.float", json!({"target":{"color":0},"dx":2})).unwrap();
            let m = if tool == Tool::Move { egui::Modifiers::NONE } else { egui::Modifiers { command: true, mac_cmd: true, ..Default::default() } };
            crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16., y: 16., pressure: 1. }, m);
            crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 19., y: 16., pressure: 1. }, m);
            assert_eq!(floating_offset(&app), Some((5, 0)));
            app.session.execute("edit.undo", json!({})).unwrap();
            if replace {
                // Even a replacement with an identical target and the same document revision is a different piece.
                app.session.execute("select.float", json!({"target":{"color":0},"dx":1})).unwrap();
                assert_eq!(floating_offset(&app), Some((1, 0)));
            }
            let before = app.session.active().unwrap().doc.clone();
            crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 19., y: 16. }, m);
            assert_eq!(offset(&app), replace.then_some((1, 0)), "{tool:?} replacement={replace}");
            assert!(app.channel_drag.is_none());
            assert!(std::sync::Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
        }
    }
}

#[test]
fn outline_only_floating_channel_preserves_the_resting_preview_until_release() {
    let (mut app, layer) = selected_pixels(16);
    app.session.edit_prefs(|p| p.interface.show_bounding_box_when_dragging_layer = true);
    app.run("select.float", json!({"target":{"color":0},"copy":true,"dx":2})).unwrap();
    let (rest, key) = display_doc(&mut app, 0).unwrap();
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16., y: 16., pressure: 1. }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 20., y: 16., pressure: 1. }, m);
    assert_eq!(floating_offset(&app), Some((6, 0)));
    let (shown, k) = display_doc(&mut app, 0).unwrap();
    assert_eq!(k, key);
    assert!(std::sync::Arc::ptr_eq(&shown, &rest));
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 20., y: 16. }, m);
    let landed = display_doc(&mut app, 0).unwrap().0;
    assert_eq!(landed.layer(layer).unwrap().surface().unwrap().sample_channel(29, 12, 0), 1.);
    app.run("select.drop", json!({})).unwrap();
    assert_eq!(landed.layers, app.session.active().unwrap().doc.layers);
}

#[test]
fn an_oversized_saved_channel_float_moves_only_the_outline_during_drag() {
    let (mut app, _) = selected_pixels(8);
    app.run("channel.new", json!({})).unwrap();
    app.session
        .edit("sparse selection", |doc, _| {
            doc.size = Size::new(8192, 8192);
            doc.selection.as_mut().unwrap().write_pixel(8191, 8191, &[1.]);
            Ok(())
        })
        .unwrap();
    app.run("select.float", json!({"target":{"channel":0}})).unwrap();
    assert!(display_doc(&mut app, 0).is_none());
    assert!(app.move_preview.as_ref().unwrap().too_big);
    let m = egui::Modifiers::NONE;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 16., y: 16., pressure: 1. }, m);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 20., y: 16., pressure: 1. }, m);
    assert_eq!(floating_offset(&app), Some((4, 0)));
    assert!(display_doc(&mut app, 0).is_none());
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 20., y: 16. }, m);
    assert_eq!(offset(&app), Some((4, 0)));
    app.run("edit.undo", json!({})).unwrap();
}

#[test]
fn floating_default_colour_samples_cannot_open_an_out_of_bounds_transform() {
    for dx in [4, 10] {
        let (mut app, _) = selected_pixels(8);
        app.run("select.rect", json!({"x":56,"y":8,"width":8,"height":8})).unwrap();
        app.run("select.float", json!({"target":{"color":0},"copy":true,"dx":dx})).unwrap();
        app.ui.tool_options.move_show_transform = true;
        let before = app.session.active().unwrap().history.past_len();
        let ctx = app.ctx().clone();
        let frame = crate::canvas::transform_controls::frame(&app);
        display_doc(&mut app, 0).unwrap();
        assert_eq!(crate::canvas::transform_controls::frame(&app), frame);
        if dx == 4 {
            let frame = frame.unwrap();
            assert_eq!((frame.x0, frame.x1), (60., 64.));
            crate::transform_tool::begin(&mut app, &ctx).unwrap();
            assert_eq!(app.ui.transform.as_ref().unwrap().session.rect(), frame);
            crate::transform_tool::cancel(&mut app);
        } else {
            assert!(frame.is_none());
            assert!(crate::transform_tool::begin(&mut app, &ctx).is_err());
            assert_eq!(offset(&app), Some((dx, 0)));
            assert_eq!(app.session.active().unwrap().history.past_len(), before);
        }
    }
}
