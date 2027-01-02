//! #30958: a file dropped on the canvas is centred on the selection, which goes away with the placed file's own step, as
//! File › Place Embedded does (#14102).

use super::*;
use photocraft_geom::Rect;
use serde_json::json;

/// The selection measured: 500,100 to 700,250.
const SELECTION: Rect = Rect { x0: 500, y0: 100, x1: 700, y1: 250 };

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app
}

fn select(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": SELECTION.x0, "y": SELECTION.y0, "width": SELECTION.width(), "height": SELECTION.height()})).unwrap();
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, vec![128; (w * h * 3) as usize]).unwrap();
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

/// A PDF of two painted pages of 200 x 150.
fn two_pages() -> Vec<u8> {
    let page = |n: u32| format!("{n} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 150] /Resources << >> /Contents 5 0 R >>\nendobj\n");
    let mut out =
        String::from("%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n");
    out.push_str(&page(3));
    out.push_str(&page(4));
    let paint = "1 0 0 rg 0 0 200 150 re f";
    out.push_str(&format!("5 0 obj\n<< /Length {} >>\nstream\n{paint}\nendstream\nendobj\n", paint.len()));
    out.push_str("trailer\n<< /Root 1 0 R /Size 6 >>\n%%EOF\n");
    out.into_bytes()
}

fn queue_files(app: &mut PhotocraftApp, files: Vec<(&str, Vec<u8>)>) {
    let ctx = app.ctx().clone();
    let files = files
        .into_iter()
        .map(|(name, bytes)| {
            let mut f = OsFile::default();
            f.name = name.into();
            f.bytes = Some(bytes.into());
            f
        })
        .collect();
    app.open_dropped(&ctx, files, DropTo::Canvas { at: None });
}

fn drop_files(app: &mut PhotocraftApp, files: Vec<(&str, Vec<u8>)>) {
    queue_files(app, files);
    app.place_next_dropped(&app.ctx().clone());
}

/// The box of the placed layer, the active one.
fn placed(app: &PhotocraftApp) -> Rect {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Smart(_)), "a file was placed");
    photocraft_engine::transform_cmds::transform_bounds(&st.doc, layer)
}

fn selected(app: &PhotocraftApp) -> Option<Rect> {
    app.session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds())
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// Twice the centre of `r`, in whole pixels.
fn centre(r: Rect) -> [i32; 2] {
    [r.x0 + r.x1, r.y0 + r.y1]
}

const MIDDLE: [i32; 2] = [800, 600];

#[test]
fn a_dropped_file_lands_on_the_selection_which_goes_with_the_one_step() {
    let mut app = app();
    select(&mut app);
    let before = steps(&app);
    drop_files(&mut app, vec![("photo.png", png(200, 150))]);
    assert_eq!(placed(&app), SELECTION);
    crate::transform_tool::commit(&mut app);
    assert_eq!((placed(&app), selected(&app)), (SELECTION, None));
    assert_eq!(steps(&app), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Place Embedded Smart Object"));
    assert!(app.session.undo());
    assert_eq!(selected(&app), Some(SELECTION), "Undo brings the selection back");
}

#[test]
fn cancelling_the_place_keeps_the_selection() {
    let mut app = app();
    select(&mut app);
    let before = steps(&app);
    drop_files(&mut app, vec![("photo.png", png(200, 150))]);
    assert_eq!(placed(&app), SELECTION);
    crate::transform_tool::cancel(&mut app);
    assert_eq!((selected(&app), steps(&app)), (Some(SELECTION), before));
}

/// A desktop drop carries a path. A larger image keeps its size, and one larger than the document is fitted to it.
#[test]
fn a_dropped_path_is_centred_on_the_selection_at_its_own_size() {
    let dir = tempfile::tempdir().unwrap();
    for (w, h, fits) in [(300, 200, true), (3000, 2000, false)] {
        let path = dir.path().join(format!("{w}.png"));
        std::fs::write(&path, png(w, h)).unwrap();
        let mut app = app();
        select(&mut app);
        let ctx = app.ctx().clone();
        let mut f = OsFile::default();
        f.path = Some(path);
        app.open_dropped(&ctx, vec![f], DropTo::Canvas { at: None });
        app.place_next_dropped(&ctx);
        let r = placed(&app);
        let near = centre(r).into_iter().zip(centre(SELECTION)).all(|(a, b)| (a - b).abs() <= 1);
        assert!(near, "{w} x {h}: {r:?}");
        assert_eq!((r.width(), r.height()) == (w, h), fits, "{w} x {h}: {r:?}");
        assert!(r.width() > SELECTION.width() && r.width() <= 800, "not scaled to the selection: {r:?}");
    }
}

/// Without a selection, and in the cases that weren't measured, a drop is centred as before and the selection stays.
#[test]
fn other_drops_stay_in_the_middle_of_the_document() {
    let mut plain = app();
    drop_files(&mut plain, vec![("photo.png", png(200, 150))]);
    assert_eq!(centre(placed(&plain)), MIDDLE, "no selection");

    let several = vec![("a.png", png(200, 150)), ("b.png", png(200, 150))];
    for (what, files) in [("several files", several), ("a PDF of several pages", vec![("two.pdf", two_pages())])] {
        let mut app = app();
        select(&mut app);
        let ctx = app.ctx().clone();
        drop_files(&mut app, files);
        for n in 1..=2 {
            assert_eq!(centre(placed(&app)), MIDDLE, "{what}, layer {n}");
            crate::transform_tool::commit(&mut app);
            assert_eq!(selected(&app), Some(SELECTION), "{what}, layer {n}");
            app.place_next_dropped(&ctx);
        }
        assert_eq!(app.session.active().unwrap().doc.layers.len(), 3, "{what}: two layers over the Background");
    }
}

#[test]
fn a_queued_drop_keeps_its_centre_after_the_previous_place_removes_the_selection() {
    let mut app = app();
    select(&mut app);
    app.session.set_cooperative_jobs(true);
    let ctx = app.ctx().clone();
    drop_files(&mut app, vec![("first.png", png(200, 150))]);
    assert!(app.jobs.place.is_some());
    queue_files(&mut app, vec![("second.png", png(200, 150))]);
    for _ in 0..10_000 {
        crate::jobs_ui::tick(&mut app, &ctx);
        if app.jobs.place.is_none() {
            break;
        }
    }
    assert!(app.jobs.place.is_none());
    assert_eq!(placed(&app), SELECTION);
    crate::transform_tool::commit(&mut app);
    assert_eq!(selected(&app), None);
    app.session.set_cooperative_jobs(false);
    app.place_next_dropped(&ctx);
    assert_eq!(placed(&app), SELECTION);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 3);
}

fn browser_app() -> Box<PhotocraftApp> {
    let mut app = app();
    app.drop_canvas_rect = Some(egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(700.0, 550.0)));
    app.services.cursor_pos = Some(Box::new(|_: &egui::Context| Some(egui::pos2(400.0, 300.0))));
    app
}

fn deliver_browser_drop(app: &mut PhotocraftApp, target: Option<CanvasDropTarget>) {
    let doc = app.session.active().unwrap().doc.id;
    app.services.place_inbox = Some(std::sync::Arc::new(std::sync::Mutex::new(vec![(doc, "photo.png".into(), png(200, 150), target)])));
    app.queue_web_places();
    app.place_next_dropped(&app.ctx().clone());
}

/// The shell sends the selection target with the bytes it reads.
#[test]
fn a_browser_drop_is_centred_on_the_selection() {
    let mut app = browser_app();
    let ctx = app.ctx().clone();
    let names = ["photo.png".to_string(), "other.png".to_string()];
    assert_eq!(app.dropped_on_canvas(&ctx, &names[..1], egui::Modifiers::NONE), (vec![CanvasDropFate::Place], None), "no selection");
    select(&mut app);
    assert_eq!(app.dropped_on_canvas(&ctx, &names, egui::Modifiers::NONE), (vec![CanvasDropFate::Place, CanvasDropFate::Place], None), "several files");
    let (_, target) = app.dropped_on_canvas(&ctx, &names[..1], egui::Modifiers::NONE);
    deliver_browser_drop(&mut app, target);
    assert_eq!(placed(&app), SELECTION);
}

#[test]
fn a_browser_drop_keeps_its_centre_and_leaves_a_replacement_selection_intact() {
    for x in [SELECTION.x0, 50] {
        let mut app = browser_app();
        select(&mut app);
        let (_, target) = app.dropped_on_canvas(&app.ctx().clone(), &["photo.png".into()], egui::Modifiers::NONE);
        app.run("select.deselect", json!({})).unwrap();
        app.run("select.rect", json!({"x": x, "y": SELECTION.y0, "width": SELECTION.width(), "height": SELECTION.height()})).unwrap();
        let replacement = selected(&app).unwrap();
        deliver_browser_drop(&mut app, target);
        assert_eq!(placed(&app), SELECTION);
        crate::transform_tool::commit(&mut app);
        assert_eq!(selected(&app), Some(replacement));
    }
}

#[test]
fn a_preset_counts_towards_the_drop_size_on_desktop_and_in_the_browser() {
    let mut desktop = app();
    select(&mut desktop);
    drop_files(&mut desktop, vec![("photo.png", png(200, 150)), ("brushes.abr", Vec::new())]);
    assert_eq!(centre(placed(&desktop)), MIDDLE);
    crate::transform_tool::commit(&mut desktop);
    assert_eq!(selected(&desktop), Some(SELECTION));

    let mut browser = browser_app();
    select(&mut browser);
    let ctx = browser.ctx().clone();
    assert_eq!(
        browser.dropped_on_canvas(&ctx, &["photo.png".into(), "brushes.abr".into()], egui::Modifiers::NONE),
        (vec![CanvasDropFate::Place, CanvasDropFate::Open], None)
    );
}

/// A browser drop beside the active frame fills that frame, with a selection too.
#[test]
fn a_browser_drop_with_a_frame_active_still_goes_to_the_frame() {
    let mut app = browser_app();
    let ctx = app.ctx().clone();
    app.run("layer.new.frame", json!({"x": 20, "y": 20, "width": 100, "height": 80})).unwrap();
    let names = ["photo.png".to_string()];
    let before = app.dropped_on_canvas(&ctx, &names, egui::Modifiers::NONE);
    select(&mut app);
    assert_eq!(app.dropped_on_canvas(&ctx, &names, egui::Modifiers::NONE), before);
}

#[test]
fn a_browser_drop_can_fill_a_frame_activated_while_the_file_is_read() {
    for ellipse in [false, true] {
        let mut app = browser_app();
        app.run("select.rect", json!({"x": 500, "y": 100, "width": 200, "height": 150, "ellipse": ellipse})).unwrap();
        let (_, target) = app.dropped_on_canvas(&app.ctx().clone(), &["photo.png".into()], egui::Modifiers::NONE);
        assert_eq!(target.is_none(), ellipse);
        if !ellipse {
            app.run("select.deselect", json!({})).unwrap();
        }
        app.run("layer.new.frame", json!({"x": 20, "y": 20, "width": 100, "height": 80})).unwrap();
        let frame = app.session.active().unwrap().active_layer.unwrap();
        let before = selected(&app);
        deliver_browser_drop(&mut app, target);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.layer(frame).unwrap().children().unwrap().len(), 1);
        assert_eq!(selected(&app), before);
    }
}
