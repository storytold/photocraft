//! #30960: choose linked placement at release, before the queued drop is processed.
use super::tests::painted_pdf;
use super::*;
use egui::Modifiers;
use photocraft_doc::{LayerContent, SmartSource};
use serde_json::json;

fn canvas() -> Box<PhotocraftApp> {
    canvas_of(40, 30)
}

fn canvas_of(width: u32, height: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": width, "height": height, "depth": 8})).unwrap();
    app
}

/// A 70 × 25 PNG file in a fresh folder.
fn png_in(dir: &std::path::Path) -> std::path::PathBuf {
    png_sized(dir, 70, 25)
}

/// A `width` × `height` PNG file in a fresh folder.
fn png_sized(dir: &std::path::Path, width: u32, height: u32) -> std::path::PathBuf {
    let path = dir.join("drop.png");
    let mut source = photocraft_engine::Session::new();
    source.execute("file.new", json!({"width": width, "height": height, "background": "white"})).unwrap();
    let png = photocraft_io::export(&source.active().unwrap().doc, "drop.png", &Default::default()).unwrap();
    std::fs::write(&path, png.bytes).unwrap();
    path
}

fn path_file(path: &std::path::Path) -> OsFile {
    let mut file = OsFile::default();
    file.name = path.file_name().unwrap().to_string_lossy().into_owned();
    file.path = Some(path.to_path_buf());
    file
}

/// The content of the active layer.
fn active_content(app: &PhotocraftApp) -> &LayerContent {
    let st = app.session.active().unwrap();
    &st.doc.layer(st.active_layer.unwrap()).unwrap().content
}

#[test]
fn alt_at_release_links_the_same_placement_even_after_the_key_is_up() {
    let dir = tempfile::tempdir().unwrap();
    let path = png_in(dir.path());
    let mut plain = None;
    for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT] {
        let mut app = canvas();
        let ctx = app.ctx().clone();
        // The keys of the pass that carried the drop; the keys of the pass that routes it are up.
        app.drag_keys.observe(true, mods, None);
        ctx.input_mut(|i| i.modifiers = Modifiers::NONE);
        app.open_dropped(&ctx, vec![path_file(&path)], DropTo::Canvas { at: None });
        app.place_next_dropped(&ctx);
        let transform = app.ui.transform.as_ref().expect("in Free Transform");
        assert_eq!(transform.made, Some(crate::state::MadeLayer::Place));
        let state = *transform.session.state();
        assert_eq!(*plain.get_or_insert(state), state);
        crate::transform_tool::commit(&mut app);
        let st = app.session.active().unwrap();
        let LayerContent::Smart(sm) = active_content(&app) else { panic!("expected smart object") };
        if mods.alt {
            assert!(matches!(&sm.source, SmartSource::Linked { path: p } if std::path::Path::new(p) == path));
            assert_eq!(st.history.undo_label(), Some("Place Linked Smart Object"));
        } else {
            assert!(matches!(sm.source, SmartSource::Embedded { .. }));
            assert_eq!(st.history.undo_label(), Some("Place Embedded Smart Object"));
        }
    }
}

#[test]
fn alt_held_only_after_the_release_does_not_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = png_in(dir.path());
    let mut app = canvas();
    let ctx = app.ctx().clone();
    app.drag_keys.observe(true, Modifiers::NONE, None);
    ctx.input_mut(|i| i.modifiers = Modifiers::ALT);
    app.open_dropped(&ctx, vec![path_file(&path)], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    crate::transform_tool::commit(&mut app);
    let LayerContent::Smart(sm) = active_content(&app) else { panic!("expected smart object") };
    assert!(matches!(sm.source, SmartSource::Embedded { .. }), "the key pressed after the release is not the release's");
}

/// The keys of a release are read once. (The name is older than the rule: a hovering pass before the release no
/// longer stands for its keys, only the drop's own pass does.)
#[test]
fn the_keys_of_a_release_are_read_once_and_a_hovering_pass_before_it_counts() {
    let mut keys = DragKeys::default();
    // Alt held while the files hover, up in the batch that carries the drop: the earlier Alt does not link it.
    keys.observe(true, Modifiers::NONE, None);
    assert!(keys.take_released().is_some_and(|mods| !picks_linked_place(mods)));
    assert_eq!(keys.take_released(), None, "one drop reads them once");
    // Alt held in the pass that carries the drop.
    keys.observe(true, Modifiers::ALT, None);
    assert!(keys.take_released().is_some_and(picks_linked_place));
    // Passes without a drop note nothing.
    keys.observe(false, Modifiers::ALT, None);
    assert_eq!(keys.take_released(), None);
    // Other keys with Alt keep the ordinary drop.
    keys.observe(true, Modifiers::ALT | Modifiers::SHIFT, None);
    assert!(keys.take_released().is_some_and(|mods| !picks_linked_place(mods)));
}

#[test]
fn the_keys_of_a_pass_are_those_its_last_modifier_event_leaves_held() {
    let ctx = egui::Context::default();
    ctx.input_mut(|i| i.modifiers = Modifiers::ALT);
    let mut raw = egui::RawInput::default();
    assert_eq!(pass_keys(&ctx, &raw), Modifiers::ALT, "no event: the keys held after the pass before");
    // Alt let go and the files dropped in one batch: no order is known, so Alt is not counted.
    raw.events.push(egui::Event::ModifiersChanged(Modifiers::NONE));
    assert_eq!(pass_keys(&ctx, &raw), Modifiers::NONE);
    // Alt pressed, let go, pressed again.
    raw.events.push(egui::Event::ModifiersChanged(Modifiers::ALT));
    assert_eq!(pass_keys(&ctx, &raw), Modifiers::ALT);
}

#[test]
fn a_linked_multi_page_pdf_is_one_placement_without_a_page() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two.pdf");
    std::fs::write(&path, painted_pdf(&[(100, 60), (60, 100)])).unwrap();
    // The range selects one page of two: a linked PDF still shows every page of its file.
    let mut placed: Vec<[f64; 6]> = Vec::new();
    for range in [(0, 0), (2, 2)] {
        let mut app = canvas_of(2000, 2000);
        app.session.edit_prefs(|p| (p.file_handling.pdf_first_page, p.file_handling.pdf_last_page) = range);
        let ctx = app.ctx().clone();
        let layers = app.session.active().unwrap().doc.layers.len();
        app.drag_keys.observe(true, Modifiers::ALT, None);
        app.open_dropped(&ctx, vec![path_file(&path)], DropTo::Canvas { at: None });
        app.place_next_dropped(&ctx);
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1, "{range:?}: {}", app.ui.status);
        assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place), "{range:?}: in Free Transform");
        crate::transform_tool::commit(&mut app);
        let LayerContent::Smart(sm) = active_content(&app) else { panic!("expected smart object") };
        assert!(matches!(&sm.source, SmartSource::Linked { path: p } if std::path::Path::new(p) == path), "{range:?}");
        placed.push(sm.transform.m);
        assert!(app.drop_places.is_empty(), "{range:?}: no page waits");
        app.place_next_dropped(&ctx);
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1, "{range:?}: no second placement: {}", app.ui.status);
    }
    // The first decode shows every page, as the link's later renders do: the range changes nothing.
    assert_eq!(placed[0], placed[1], "the page range does not reach a linked PDF");
    // Embedded, the same file is still split into its pages.
    let mut app = canvas_of(2000, 2000);
    let ctx = app.ctx().clone();
    let layers = app.session.active().unwrap().doc.layers.len();
    app.drag_keys.observe(true, Modifiers::NONE, None);
    app.open_dropped(&ctx, vec![path_file(&path)], DropTo::Canvas { at: None });
    for page in 1..=2 {
        app.place_next_dropped(&ctx);
        assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + page, "page {page}: {}", app.ui.status);
        crate::transform_tool::commit(&mut app);
    }
}

#[test]
fn pathless_alt_drop_warns_before_the_browser_reads_the_file() {
    let mut app = canvas();
    let ctx = app.ctx().clone();
    app.drop_canvas_rect = Some(egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(200.0, 200.0)));
    app.services.cursor_pos = Some(Box::new(|_| Some(egui::pos2(100.0, 100.0))));
    // The keyboard state of this pass is empty: the drop event reported Alt.
    ctx.input_mut(|i| i.modifiers = Modifiers::NONE);
    assert_eq!(app.dropped_on_canvas(&ctx, &["drop.png".into()], Modifiers::ALT).0, [crate::file_open::CanvasDropFate::Place]);
    assert!(app.ui.status.contains("without a path"), "{}", app.ui.status);
    assert!(!app.ui.status.contains("embed"), "placement follows the smart object preference: {}", app.ui.status);
    // The keys of this pass do not stand in for the drop's.
    app.ui.status.clear();
    ctx.input_mut(|i| i.modifiers = Modifiers::ALT);
    assert_eq!(app.dropped_on_canvas(&ctx, &["drop.png".into()], Modifiers::NONE).0, [crate::file_open::CanvasDropFate::Place]);
    assert!(!app.ui.status.contains("without a path"), "{}", app.ui.status);
}

#[test]
fn a_pathless_alt_drop_is_placed_as_the_smart_object_preference_says() {
    let dir = tempfile::tempdir().unwrap();
    let bytes: std::sync::Arc<[u8]> = std::fs::read(png_in(dir.path())).unwrap().into();
    for smart in [true, false] {
        let mut app = canvas();
        app.session.edit_prefs(|p| p.general.always_create_smart_objects_when_placing = smart);
        let ctx = app.ctx().clone();
        let mut file = OsFile::default();
        file.name = "drop.png".into();
        file.bytes = Some(bytes.clone());
        app.drag_keys.observe(true, Modifiers::ALT, None);
        app.open_dropped(&ctx, vec![file], DropTo::Canvas { at: None });
        assert!(app.ui.status.contains("without a path") && !app.ui.status.contains("embed"), "{smart}: {}", app.ui.status);
        app.place_next_dropped(&ctx);
        crate::transform_tool::commit(&mut app);
        let placed = matches!(active_content(&app), LayerContent::Smart(sm) if matches!(sm.source, SmartSource::Embedded { .. }));
        assert_eq!(placed, smart, "a file without a path is never linked: {}", app.ui.status);
    }
}

/// Whether the release of a drop reads as Alt alone, for the passes `observe` is given: each is whether it carries
/// the drop, the keys its events leave held and the keys the system reports.
fn released_links(passes: &[(bool, Modifiers, Option<Modifiers>)]) -> bool {
    let mut keys = DragKeys::default();
    for &(dropped, modifiers, native) in passes {
        keys.observe(dropped, modifiers, native);
    }
    keys.take_released().is_some_and(picks_linked_place)
}

#[test]
fn the_keys_the_system_reports_at_a_drop_stand_for_the_release() {
    let (none, alt) = (Modifiers::NONE, Modifiers::ALT);
    // Alt held in the application the files come from: the window had no focus and saw no key at all.
    assert!(released_links(&[(false, none, None), (false, none, None), (true, none, Some(alt))]));
    // Alt let go before the release: the keys of earlier passes do not count, whether the system says it was up or not.
    assert!(!released_links(&[(false, alt, None), (true, alt, Some(none))]));
    assert!(!released_links(&[(false, alt, None), (true, none, None)]));
    // Alt with another key is no link, whichever source says so.
    assert!(!released_links(&[(true, none, Some(alt | Modifiers::SHIFT))]));
    assert!(!released_links(&[(true, alt | Modifiers::SHIFT, None)]));
    // Without a system read the events of the drop's own pass decide.
    assert!(released_links(&[(true, alt, None)]));
}

#[test]
fn an_alt_the_window_never_saw_links_a_drop_routed_after_its_key_is_up() {
    let dir = tempfile::tempdir().unwrap();
    let path = png_in(dir.path());
    let mut app = canvas();
    let ctx = app.ctx().clone();
    // The drop pass, its events without a key, and the system's read of Alt; no key is down by the time of routing.
    app.drag_keys.observe(true, Modifiers::NONE, Some(Modifiers::ALT));
    ctx.input_mut(|i| i.modifiers = Modifiers::NONE);
    app.open_dropped(&ctx, vec![path_file(&path)], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    crate::transform_tool::commit(&mut app);
    let LayerContent::Smart(sm) = active_content(&app) else { panic!("expected smart object") };
    assert!(matches!(&sm.source, SmartSource::Linked { path: p } if std::path::Path::new(p) == path));
}

/// The transform of the smart object a drop over a 320 × 200 frame placed in it, with Alt at the release or not.
fn frame_drop_transform(alt: bool, (width, height): (u32, u32)) -> [f64; 6] {
    let dir = tempfile::tempdir().unwrap();
    let path = png_sized(dir.path(), width, height);
    let mut app = canvas_of(480, 340);
    let frame = app.run("layer.new.frame", json!({"x": 40, "y": 50, "width": 320, "height": 200})).unwrap()["layer"].as_u64().unwrap();
    let ctx = app.ctx().clone();
    app.drag_keys.observe(true, if alt { Modifiers::ALT } else { Modifiers::NONE }, None);
    app.open_dropped(&ctx, vec![path_file(&path)], DropTo::Canvas { at: Some([200.0, 150.0]) });
    app.place_next_dropped(&ctx);
    crate::transform_tool::commit(&mut app);
    let st = app.session.active().unwrap();
    let container = st.doc.layer(photocraft_doc::LayerId(frame)).unwrap();
    let child = &container.children().unwrap()[0];
    let LayerContent::Smart(sm) = &child.content else { panic!("expected smart object in the frame") };
    assert_eq!(matches!(sm.source, SmartSource::Linked { .. }), alt, "the source follows Alt");
    sm.transform.m
}

#[test]
fn an_alt_drop_over_a_frame_is_sized_as_the_plain_drop_is() {
    // Smaller than the frame, it keeps its size; larger, it covers the frame: the same with Alt.
    for size in [(200, 100), (700, 500)] {
        assert_eq!(frame_drop_transform(false, size), frame_drop_transform(true, size), "{size:?}");
    }
}

/// The Free Transform state a drop of a 20 × 25 file on a 40 × 30 canvas opens in, with Alt at the release or not and
/// Always Create Smart Objects When Placing on or off.
fn canvas_drop_state(alt: bool, smart: bool) -> craft::behavior::geometry::quad::BoxState {
    let dir = tempfile::tempdir().unwrap();
    let path = png_sized(dir.path(), 20, 25);
    let mut app = canvas();
    app.session.edit_prefs(|p| p.general.always_create_smart_objects_when_placing = smart);
    let ctx = app.ctx().clone();
    app.drag_keys.observe(true, if alt { Modifiers::ALT } else { Modifiers::NONE }, None);
    app.open_dropped(&ctx, vec![path_file(&path)], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    *app.ui.transform.as_ref().expect("in Free Transform").session.state()
}

#[test]
fn an_alt_drop_lands_where_the_plain_drop_does_whatever_the_smart_object_preference() {
    // Off, the plain drop's pixels sit on whole pixels; the linked smart object is placed there too.
    for smart in [true, false] {
        assert_eq!(canvas_drop_state(false, smart), canvas_drop_state(true, smart), "smart objects {smart}");
    }
}
