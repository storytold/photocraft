use super::*;
use craft::imaging::ui::mask_view::MaskViewMode;

/// A 160 × 100 document: warm on the left (x < 80), cool on the right, with the top-left
/// 20 × 20 selected.
fn app_with_selection() -> Box<PhotocraftApp> {
    app_sized(160, 100)
}

fn app_sized(w: i32, h: i32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": w, "height": h, "depth": 8})).unwrap();
    app.session
        .edit("paint", |doc, _| {
            let s = doc.layers[0].surface_mut().unwrap();
            s.fill_rect(Rect::new(0, 0, w / 2, h), &[0.85, 0.55, 0.25, 1.0]);
            s.fill_rect(Rect::new(w / 2, 0, w, h), &[0.15, 0.35, 0.75, 1.0]);
            Ok(())
        })
        .unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    app.sync_views();
    app
}

/// Sends `v` to the open workspace the way `ui.menu.invoke`'s `{ui: …}` does; the reply merges the workspace's
/// fields with the app facts.
fn try_ui(app: &mut PhotocraftApp, v: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::control::dialogs::workspace_ui(app, &ctx, "select.selectAndMask", &v)
}

fn ui(app: &mut PhotocraftApp, v: Value) -> Value {
    try_ui(app, v).unwrap()
}

/// The workspace's fields and app facts as the control reply gives them.
fn fields(app: &mut PhotocraftApp) -> Value {
    ui(app, json!({}))
}

/// Runs `n` frames of the app (its key route, document area and hosted dialogs, with the app's per-frame checks): the
/// workspace asks for its preview in its pass, and the framework's job runtime runs only inside the app's frame.
fn frames(app: &mut PhotocraftApp, n: usize) {
    for _ in 0..n {
        crate::canvas::testing::frame(app);
    }
}

/// The reduced-copy pixels selected by the preview that lands after the frames the pending edits need.
fn selected(app: &mut PhotocraftApp) -> u64 {
    frames(app, 3);
    ui(app, json!({"waitPreview": true}));
    frames(app, 2);
    describe(app).unwrap()["selectedProxyPixels"].as_u64().unwrap()
}

/// The open workspace.
fn workspace(app: &PhotocraftApp) -> &SelectMaskWorkspace {
    let (id, ..) = app.select_mask_target.as_ref().expect("Select and Mask is open");
    app.framework.dialogs.get_by_id::<Hosted>(*id).expect("the workspace is on the dialog host").workspace()
}

/// The tool edits and Refine Edge Brush strokes the workspace has recorded.
fn recorded(app: &PhotocraftApp) -> (usize, usize) {
    let session = workspace(app).session();
    (session.edits.len(), session.strokes.len())
}

fn cov(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    app.session.active().unwrap().doc.selection.as_ref().map_or(0.0, |s| s.sample_channel(x, y, 0))
}

/// The source the open workspace shows.
fn src(app: &PhotocraftApp) -> &PcSelectMaskSource {
    source(app).expect("Select and Mask is open")
}

/// The `select.refineEdge` params OK would run now: the workspace's command as `run_held_ok` sends it.
fn commit_params(app: &PhotocraftApp) -> Value {
    let (id, ..) = app.select_mask_target.as_ref().expect("Select and Mask is open");
    let hosted = app.framework.dialogs.get_by_id::<Hosted>(*id).expect("the workspace is on the dialog host");
    command_params(&hosted.workspace().command(), src(app).target_mask)
}

/// The request the last preview job was started for.
fn last_request(app: &PhotocraftApp) -> Option<SelectMaskPreviewRequest> {
    lock(&src(app).shared.last_request).clone()
}

/// How many edits the preview's cached selection already has applied.
fn cached_edits(app: &PhotocraftApp) -> Option<usize> {
    lock(&src(app).shared.cache).as_ref().map(|cache| cache.base.edits.len())
}

/// The document revision the preview's cached selection was computed from.
fn cached_revision(app: &PhotocraftApp) -> Option<u64> {
    lock(&src(app).shared.cache).as_ref().map(|cache| cache.base.revision)
}

/// The reduction of the preview the ants outline; 0 while there are no ants.
fn ants_k(app: &PhotocraftApp) -> u32 {
    src(app).ants().map_or(0, |(_, k)| k)
}

/// Lets the workspace's source follow the document, as the app does each pass.
fn follow(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    take(app, &ctx);
}

/// A layer mask without a selection (or the targeted mask) is refined and output to the mask.
#[test]
fn a_layer_mask_opens_on_the_mask() {
    let mut app = app_with_selection();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    // Revealing the selection uses it up (#8381), leaving the mask alone.
    app.session.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.selection.is_none());
    open(&mut app).unwrap();
    assert_eq!(workspace(&app).settings().refine.output, OutputTo::LayerMask);
    assert_eq!(selected(&mut app), 400, "the mask is what is shown");
}

/// OK runs `select.refineEdge` with the edits, strokes and settings: one history step, the same
/// result as the command with those params, and the workspace closes.
#[test]
fn ok_is_one_step_and_matches_the_command() {
    let mut app = app_with_selection();
    let mut direct = app_with_selection();
    open(&mut app).unwrap();
    ui(&mut app, json!({"refine": {"radius": 2.0}}));
    ui(&mut app, json!({"stroke": {"points": [[120.0, 50.0]]}}));
    ui(&mut app, json!({"tool": "brush"}));
    ui(&mut app, json!({"stroke": {"points": [[40.0, 60.0], [60.0, 60.0]]}}));
    frames(&mut app, 2);
    let params = commit_params(&app);
    let steps = app.session.active().unwrap().history.past_len();
    ui(&mut app, json!({"commit": true}));
    assert!(!app.dialog_open(), "OK closes");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Select and Mask"));
    direct.session.execute(crate::select_mask_view::COMMAND, params).unwrap();
    for (x, y) in [(5, 5), (120, 50), (50, 60), (50, 80), (79, 50)] {
        assert_eq!(cov(&app, x, y), cov(&direct, x, y), "({x}, {y})");
    }
    assert!(cov(&app, 120, 50) > 0.5 && cov(&app, 50, 60) > 0.5 && cov(&app, 50, 80) < 0.5);
}

/// #21541: the workspace's own OK button closes it without holding OK, and its result used to be dropped, so a click
/// on OK changed nothing. A click and a control `commit` (a held OK) each apply the refinement once, as the command
/// does, also after the frames that follow the close.
#[test]
fn a_clicked_ok_applies_the_refinement_once() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    for route in ["click", "commit"] {
        let app = app_with_selection();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1440.0, 900.0))
            .with_max_steps(64)
            .with_context(app.ctx().clone())
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        open(h.state_mut()).unwrap();
        h.run_steps(4);
        ui(h.state_mut(), json!({"refine": {"feather": 6.0}}));
        h.run_steps(4);
        let params = commit_params(h.state());
        let steps = h.state().session.active().unwrap().history.past_len();
        let outside = cov(h.state(), 22, 10);
        match route {
            "click" => h.get_by_role_and_label(Role::Button, "OK").click(),
            _ => _ = ui(h.state_mut(), json!({"commit": true})),
        }
        h.run_steps(8);
        let app = h.state();
        assert!(!app.dialog_open(), "{route}: OK closes");
        let st = app.session.active().unwrap();
        assert_eq!(st.history.past_len(), steps + 1, "{route}: one step");
        assert_eq!(st.history.undo_label(), Some("Select and Mask"), "{route}");
        assert!(cov(app, 22, 10) > outside, "{route}: the feather reaches past the old edge");
        let mut direct = app_with_selection();
        direct.session.execute(crate::select_mask_view::COMMAND, params).unwrap();
        for (x, y) in [(5, 5), (19, 10), (22, 10), (10, 24)] {
            assert_eq!(cov(app, x, y), cov(&direct, x, y), "{route}: ({x}, {y}) as the command gives it");
        }
    }
}

/// Remember Settings keeps the settings for the next time, written on OK; without it the workspace opens on
/// Photoshop's defaults.
#[test]
fn remember_settings() {
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    ui(&mut app, json!({"remember": true, "refine": {"radius": 7.0}, "view": "overlay", "overlayColor": [0, 0, 255]}));
    ui(&mut app, json!({"commit": true}));
    frames(&mut app, 2);
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    open(&mut app).unwrap();
    // The workspace reads the stored settings in its first pass.
    frames(&mut app, 1);
    let s = workspace(&app).settings();
    assert_eq!((s.refine.radius, s.view, s.overlay_color), (7.0, MaskViewMode::Overlay, [0, 0, 255]));
    ui(&mut app, json!({"remember": false}));
    ui(&mut app, json!({"commit": true}));
    frames(&mut app, 2);
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    open(&mut app).unwrap();
    frames(&mut app, 1);
    let s = workspace(&app).settings();
    assert_eq!((s.refine.radius, s.view), (0.0, MaskViewMode::OnionSkin));
}

/// High Quality Preview runs on the document at full size; otherwise on a copy at most 1600 px.
#[test]
fn high_quality_preview_is_full_size() {
    let mut app = app_sized(3300, 60);
    open(&mut app).unwrap();
    assert_eq!(describe(&app).unwrap()["proxyScale"].as_u64(), Some(3));
    let reduced = selected(&mut app);
    assert!((40..=60).contains(&reduced), "{reduced} reduced px of the 20 × 20 selection");
    ui(&mut app, json!({"highQuality": true}));
    assert_eq!(selected(&mut app), 400);
    assert_eq!(describe(&app).unwrap()["proxyScale"].as_u64(), Some(1));
}

/// Queues one pointer event and runs frames, so the tool host delivers it to the workspace's canvas.
fn pointer(app: &mut PhotocraftApp, event: Value) {
    call(app, "ui.pointer", json!({"events": [event]}));
    frames(app, 3);
}

/// With Real-Time Refinement the preview request carries the stroke being drawn; without it, it does not.
#[test]
fn real_time_refinement_previews_the_stroke_being_drawn() {
    for real_time in [true, false] {
        let mut app = app_with_selection();
        open(&mut app).unwrap();
        frames(&mut app, 3);
        ui(&mut app, json!({"realTime": real_time}));
        selected(&mut app);
        pointer(&mut app, json!({"kind": "down", "x": 120, "y": 50, "pressure": 1.0}));
        pointer(&mut app, json!({"kind": "move", "x": 130, "y": 50, "pressure": 1.0}));
        selected(&mut app);
        let during = last_request(&app).expect("a preview was requested").session.edits.len();
        assert_eq!(during, usize::from(real_time), "real time {real_time}: the stroke so far in the request");
        pointer(&mut app, json!({"kind": "up", "x": 130, "y": 50}));
        selected(&mut app);
        assert_eq!(recorded(&app).0, 1);
        assert_eq!(last_request(&app).unwrap().session.edits.len(), 1, "the released stroke is in the request");
    }
}

/// Opening again while the workspace is open keeps its work and says why.
#[test]
fn opening_again_keeps_the_open_workspace() {
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    ui(&mut app, json!({"stroke": {"points": [[120.0, 50.0], [130.0, 50.0]]}}));
    let ctx = app.ctx().clone();
    let e = crate::menus::invoke(&mut app, &ctx, "select.selectAndMask", json!({}));
    assert!(e.is_err_and(|e| e.contains("already open")));
    assert_eq!(recorded(&app).0, 1, "the edit survives");
}

/// The preview keeps the selection after the edits it applied and starts the next from there:
/// after undo it starts over.
#[test]
fn the_preview_reuses_the_edits_it_applied() {
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    ui(&mut app, json!({"stroke": {"points": [[120.0, 50.0]]}}));
    selected(&mut app);
    assert_eq!(cached_edits(&app), Some(1));
    ui(&mut app, json!({"tool": "brush"}));
    ui(&mut app, json!({"stroke": {"points": [[40.0, 60.0]]}}));
    let both = selected(&mut app);
    assert_eq!(cached_edits(&app), Some(2));
    ui(&mut app, json!({"undo": true}));
    let one = selected(&mut app);
    assert!(one < both);
    assert_eq!(cached_edits(&app), Some(1));
}

/// The selection the edits made on an older document is not reused: a Quick Selection stroke
/// on a repainted image previews what OK would commit.
#[test]
fn the_preview_recomputes_the_edits_after_the_document_changes() {
    let warm = |app: &mut PhotocraftApp| {
        app.session
            .edit("paint", |doc, _| {
                doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 160, 100), &[0.85, 0.55, 0.25, 1.0]);
                Ok(())
            })
            .unwrap();
    };
    let stroke = json!({"stroke": {"points": [[120.0, 50.0], [130.0, 50.0]]}});
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    ui(&mut app, stroke.clone());
    let two_tone = selected(&mut app);
    // The pixels change under the workspace (a control-channel command) before it redraws.
    warm(&mut app);
    follow(&mut app);
    let after = selected(&mut app);
    let mut fresh = app_with_selection();
    warm(&mut fresh);
    open(&mut fresh).unwrap();
    ui(&mut fresh, stroke);
    let expected = selected(&mut fresh);
    assert_ne!(two_tone, expected, "the repaint changes what the stroke selects");
    assert_eq!(after, expected);
    assert_eq!(cached_revision(&app), app.session.active().map(|s| s.revision));
}

/// A request with a bad field is refused for that field: the reply names it and its value stays.
#[test]
fn a_refused_request_changes_nothing() {
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    let before = fields(&mut app);
    for (bad, key) in [(json!({"mode": "invalid"}), "mode"), (json!({"stroke": {"points": "x"}}), "stroke"), (json!({"stroke": {"points": [[1.0]]}}), "stroke")]
    {
        let err = try_ui(&mut app, bad.clone()).expect_err(&bad.to_string());
        assert!(err.contains(key), "{bad}: the refusal names the key: {err}");
        let now = fields(&mut app);
        assert_eq!(now[key], before[key], "{bad}: the refused key keeps its value");
        assert_eq!(recorded(&app), (0, 0), "{bad}");
    }
}

/// With nothing selected OK refines nothing, so Show Edge shows no Refine Edge Brush stroke.
#[test]
fn show_edge_shows_no_stroke_without_a_selection() {
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    ui(&mut app, json!({"clearSelection": true, "showEdge": true}));
    let empty = selected(&mut app);
    ui(&mut app, json!({"tool": "refineEdge"}));
    ui(&mut app, json!({"stroke": {"points": [[40.0, 20.0], [40.0, 80.0]]}}));
    assert_eq!(selected(&mut app), empty);
    ui(&mut app, json!({"commit": true}));
    assert_eq!(cov(&app, 40, 50), 0.0, "and OK selects nothing there");
}

/// A preview of pixels the document no longer has is not shown: after a document edit the old view is gone
/// until the preview of the new pixels lands.
#[test]
fn a_preview_of_an_old_revision_is_dropped() {
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    selected(&mut app);
    assert_eq!(describe(&app).unwrap()["previewReady"].as_bool(), Some(true));
    app.session.execute("select.all", json!({})).unwrap();
    follow(&mut app);
    assert_eq!(describe(&app).unwrap()["previewReady"].as_bool(), Some(false), "the old preview is not shown");
    assert_eq!(selected(&mut app), 160 * 100, "the new preview shows the new selection");
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let (req, _rx) = crate::control::ControlRequest::new(method, params);
    let ctx = app.ctx().clone();
    match crate::control::handle(app, &ctx, &req) {
        crate::control::Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

/// A second document with its own selection, the first one active again.
fn two_documents() -> Box<PhotocraftApp> {
    let mut app = app_with_selection();
    app.session.execute("file.new", json!({"width": 160, "height": 100, "depth": 8})).unwrap();
    app.session.execute("select.rect", json!({"x": 100, "y": 50, "width": 30, "height": 30})).unwrap();
    assert!(app.session.set_active(0));
    app.sync_views();
    app
}

fn fingerprint(app: &PhotocraftApp, i: usize) -> (u64, Option<f32>, Option<f32>) {
    let st = &app.session.documents()[i];
    let sel = st.doc.selection.as_ref();
    (st.revision, sel.map(|s| s.sample_channel(10, 10, 0)), sel.map(|s| s.sample_channel(120, 50, 0)))
}

/// The #8896 review: a document switch and OK queued on the control channel, with no frame
/// between them, must not apply the first document's edits to the second.
#[test]
fn ok_after_a_document_switch_changes_neither_document() {
    let mut app = two_documents();
    open(&mut app).unwrap();
    ui(&mut app, json!({"stroke": {"points": [[120.0, 50.0], [130.0, 50.0]]}}));
    frames(&mut app, 1);
    let before = (fingerprint(&app, 0), fingerprint(&app, 1));
    let switched = call(&mut app, "engine.execute", json!({"command": "document.activate", "params": {"document": 1}}));
    assert_eq!(switched["ok"], false, "external edits respect the modal gate");
    assert_eq!(app.session.active_index(), Some(0));
    assert!(app.session.set_active(1), "simulate a trusted native target change before the next frame");
    let ctx = app.ctx().clone();
    crate::distort_ui::drop_foreign(&mut app, &ctx);
    assert!(!app.dialog_open(), "the stale workspace is closed");
    assert!(try_ui(&mut app, json!({"commit": true})).is_err(), "the stale OK is refused");
    assert_eq!((fingerprint(&app, 0), fingerprint(&app, 1)), before, "neither document changed");
}

/// Control requests on another document close the workspace, and none of them edits that document.
#[test]
fn control_and_preview_on_another_document_close_the_workspace() {
    for route in ["control", "preview"] {
        let mut app = two_documents();
        open(&mut app).unwrap();
        let before = fingerprint(&app, 1);
        assert!(app.session.set_active(1));
        let request = match route {
            "control" => json!({"stroke": {"points": [[120.0, 50.0], [130.0, 50.0]]}}),
            _ => json!({"waitPreview": true}),
        };
        let _ = try_ui(&mut app, request);
        frames(&mut app, 2);
        assert!(!app.dialog_open(), "{route}: the stale workspace is closed");
        assert_eq!(fingerprint(&app, 1), before, "{route}: the other document is untouched");
    }
}

/// Selecting another layer in the same document (a shortcut, or the control channel between
/// requests) must not send a layer-mask OK to that layer.
#[test]
fn ok_after_a_layer_switch_leaves_the_new_layer_alone() {
    let mut app = app_with_selection();
    let first = app.session.active().unwrap().active_layer.unwrap();
    let other = app.run("layer.new.layer", json!({"name": "Other"})).unwrap()["layer"].as_u64().map(LayerId).unwrap();
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    open(&mut app).unwrap();
    ui(&mut app, json!({"refine": {"output": "layerMask"}}));
    let revision = app.session.active().unwrap().revision;
    let blocked = call(&mut app, "engine.execute", json!({"command": "layer.select", "params": {"layer": other.0}}));
    assert_eq!(blocked["ok"], false, "external edits respect the modal gate");
    app.session.execute("layer.select", json!({"layer":other.0})).unwrap();
    let revision_after_select = app.session.active().unwrap().revision;
    let _ = try_ui(&mut app, json!({"commit": true}));
    let st = app.session.active().unwrap();
    assert!(st.doc.layer(other).unwrap().mask.is_none(), "no mask on the newly selected layer");
    assert!(st.doc.layer(first).unwrap().mask.is_none(), "nor on the first");
    assert!(st.doc.selection.is_some(), "the selection stands");
    assert!(revision_after_select >= revision && st.revision == revision_after_select, "nothing was edited after the switch");
    assert!(!app.dialog_open());
}

/// A stale workspace is closed with a reason that is shown in the status bar and returned to the
/// control channel (#8896).
#[test]
fn the_reason_a_stale_workspace_closed_is_reported() {
    let document = "Select and Mask was closed: its document is no longer the active one";
    let layer = "Select and Mask was closed: another layer was selected";
    for (reason, english) in [("document", document), ("layer", layer)] {
        let mut app = if reason == "document" { two_documents() } else { app_with_selection() };
        let first = app.session.active().unwrap().active_layer.unwrap();
        let other = (reason == "layer").then(|| app.run("layer.new.layer", json!({"name": "Other"})).unwrap()["layer"].as_u64().map(LayerId).unwrap());
        app.run("layer.select", json!({"layer": first.0})).unwrap();
        open(&mut app).unwrap();
        match other {
            Some(other) => drop(app.session.execute("layer.select", json!({"layer": other.0}))),
            None => assert!(app.session.set_active(1)),
        }
        let _ = try_ui(&mut app, json!({"commit": true}));
        assert!(!app.dialog_open(), "{reason}: the stale OK closes the workspace");
        assert_eq!(app.ui.status, english, "{reason}: the status");
    }
}

/// Selected pixels are counted tile by tile, so a sparse selection on a huge canvas costs nothing.
#[test]
fn sparse_large_preview_counts_its_selected_pixels() {
    let area = Rect::new(0, 0, 100_000, 100_000);
    let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
    selection.write_pixel(99_999, 99_999, &[1.0]);
    selection.write_pixel(2, 3, &[0.5]);
    selection.write_pixel(-1, -1, &[1.0]);
    assert_eq!(selected_pixels(Some(&selection), area), 2);
    let small = Rect::new(0, 0, 10, 10);
    assert_eq!(selected_pixels(Some(&selection), small), 1);

    let mut inverted = Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]);
    inverted.write_pixel(2, 3, &[0.0]);
    let smaller = Rect::new(0, 0, 1000, 1000);
    assert_eq!(selected_pixels(Some(&inverted), smaller), 999_999);
    assert_eq!(selected_pixels(None, area), 0);
}

/// Until the preview at the new scale arrives, the ants keep the reduction of the preview they outline.
#[test]
fn the_outline_keeps_its_previews_scale_while_high_quality_is_toggled() {
    let mut app = app_sized(3300, 60);
    app.session.execute("select.rect", json!({"x": 30, "y": 15, "width": 30, "height": 30})).unwrap();
    open(&mut app).unwrap();
    ui(&mut app, json!({"view": "marchingAnts"}));
    selected(&mut app);
    assert_eq!(ants_k(&app), 3);
    ui(&mut app, json!({"highQuality": true}));
    assert_eq!(ants_k(&app), 3, "the new scale shows once its preview lands");
    selected(&mut app);
    assert_eq!(ants_k(&app), 1);
}

/// A document edit while the workspace is open drops the old preview's ants with its image.
#[test]
fn a_document_edit_clears_the_old_ants() {
    let mut app = app_with_selection();
    open(&mut app).unwrap();
    ui(&mut app, json!({"view": "marchingAnts"}));
    selected(&mut app);
    assert_ne!(ants_k(&app), 0, "the preview has ants");
    app.session
        .edit("paint", |doc, _| {
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    follow(&mut app);
    assert_eq!(ants_k(&app), 0);
}

/// A 3300 × 60 document (reduced by 3) of `depth` bits: a red object on a blue canvas whose edges fall inside preview
/// blocks, with a one-pixel selection.
fn wide_doc(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 3300, "height": 60, "depth": depth})).unwrap();
    app.session
        .edit("paint", |doc, _| {
            let s = doc.layers[0].surface_mut().unwrap();
            s.fill_rect(Rect::new(0, 0, 3300, 60), &[0.0, 0.0, 1.0, 1.0]);
            s.fill_rect(Rect::new(1576, 10, 2026, 50), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
    app.sync_views();
    app
}

/// [`wide_doc`] with Select and Mask open on an empty selection, in the Marching Ants view.
fn wide_app(depth: u32) -> Box<PhotocraftApp> {
    let mut app = wide_doc(depth);
    open(&mut app).unwrap();
    frames(&mut app, 3);
    ui(&mut app, json!({"clearSelection": true}));
    ui(&mut app, json!({"view": "marchingAnts"}));
    app
}

/// The selection the next preview shows (the Marching Ants view keeps it), its size and its reduction.
fn preview_mask(app: &mut PhotocraftApp) -> (Vec<f32>, [u32; 2], u32) {
    selected(app);
    let shared = &src(app).shared;
    let k = shared.ants.reduction();
    let cell = lock(&shared.ants.cell);
    let (surface, _, size) = cell.as_ref().expect("the Marching Ants view keeps the preview's selection");
    let values = photocraft_algo::selection::mask_from_surface(Some(surface), Rect::new(0, 0, size[0] as i32, size[1] as i32));
    (values, *size, k)
}

/// Each preview pixel is selected exactly where its `k × k` block of `full` (`w × h`) has a selected pixel.
fn assert_preview_blocks(preview: &(Vec<f32>, [u32; 2], u32), full: &[f32], w: u32, h: u32) {
    let (values, size, k) = (&preview.0, preview.1, preview.2);
    assert_eq!(size, [w.div_ceil(k), h.div_ceil(k)], "scale {k}");
    for by in 0..size[1] {
        for bx in 0..size[0] {
            let block = (by * k..((by + 1) * k).min(h)).flat_map(|y| (bx * k..((bx + 1) * k).min(w)).map(move |x| (y * w + x) as usize));
            let covered = block.map(|i| full[i]).fold(0.0_f32, f32::max) >= 0.5;
            assert_eq!(values[(by * size[0] + bx) as usize] >= 0.5, covered, "block ({bx}, {by}) at scale {k}");
        }
    }
}

/// The full-size selection OK committed.
fn committed(app: &PhotocraftApp, w: u32, h: u32) -> Vec<f32> {
    let selection = app.session.active().unwrap().doc.selection.as_ref();
    photocraft_algo::selection::mask_from_surface(selection, Rect::new(0, 0, w as i32, h as i32))
}

/// A Quick Selection stroke previews, at both qualities, the pixels OK commits, block by block (#10502).
#[test]
fn quick_selection_agrees_with_ok_at_both_preview_qualities() {
    for depth in [8, 16, 32] {
        let mut app = wide_app(depth);
        ui(&mut app, json!({"size": 30}));
        ui(&mut app, json!({"stroke": {"points": [[1800.0, 30.0]]}}));
        let low = preview_mask(&mut app);
        ui(&mut app, json!({"highQuality": true}));
        let high = preview_mask(&mut app);
        ui(&mut app, json!({"highQuality": false}));
        let low_again = preview_mask(&mut app);
        assert_eq!(low.0, low_again.0, "switching back keeps the same selection");
        ui(&mut app, json!({"commit": true}));
        let full = committed(&app, 3300, 60);
        let picked = full.iter().filter(|v| **v >= 0.5).count();
        assert!(picked > 0 && picked < 3300 * 60, "{picked}: the stroke selects the object, not the canvas");
        assert_preview_blocks(&high, &full, 3300, 60);
        assert_preview_blocks(&low, &full, 3300, 60);
    }
}

/// Brush edits, undo and redo after a quality change: the cached selection stays in document coordinates.
#[test]
fn brush_edits_and_undo_keep_the_cached_selection_in_document_coordinates() {
    let mut app = wide_app(8);
    ui(&mut app, json!({"tool": "brush"}));
    ui(&mut app, json!({"size": 18}));
    ui(&mut app, json!({"stroke": {"points": [[1800.0, 30.0]]}}));
    let first = preview_mask(&mut app);
    ui(&mut app, json!({"highQuality": true}));
    selected(&mut app);
    ui(&mut app, json!({"highQuality": false}));
    ui(&mut app, json!({"stroke": {"points": [[2400.0, 30.0]]}}));
    let both = preview_mask(&mut app);
    assert_ne!(first.0, both.0, "the second stroke adds to the preview");
    ui(&mut app, json!({"undo": true}));
    assert_eq!(preview_mask(&mut app).0, first.0, "undo drops the second stroke only");
    ui(&mut app, json!({"redo": true}));
    assert_eq!(preview_mask(&mut app).0, both.0);
    ui(&mut app, json!({"commit": true}));
    assert_preview_blocks(&both, &committed(&app, 3300, 60), 3300, 60);
}

/// A targeted layer mask supplies the starting pixels even when the document also has a selection.
#[test]
fn reduced_preview_edits_the_targeted_layer_mask() {
    let mut app = wide_doc(8);
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 90, "y": 15, "width": 60, "height": 30})).unwrap();
    app.session.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 2700, "y": 30, "width": 3, "height": 3})).unwrap();
    app.ui.mask_target = true;
    open(&mut app).unwrap();
    ui(&mut app, json!({"view": "marchingAnts"}));
    ui(&mut app, json!({"tool": "brush"}));
    ui(&mut app, json!({"size": 18}));
    ui(&mut app, json!({"stroke": {"points": [[1800.0, 30.0]]}}));
    let low = preview_mask(&mut app);
    ui(&mut app, json!({"highQuality": true}));
    let high = preview_mask(&mut app);
    ui(&mut app, json!({"commit": true}));
    let st = app.session.active().unwrap();
    let mask = &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
    let full = photocraft_algo::selection::mask_from_surface(Some(mask), Rect::new(0, 0, 3300, 60));
    assert!(full[30 * 3300 + 100] >= 0.5 && full[31 * 3300 + 2701] < 0.5, "the mask, rather than the separate selection");
    assert_preview_blocks(&low, &full, 3300, 60);
    assert_preview_blocks(&high, &full, 3300, 60);
}

/// A one-pixel brush edit between the reduced copy's sample positions stays in the reduced preview.
#[test]
fn reduced_preview_keeps_a_one_pixel_brush_edit() {
    let mut app = wide_app(8);
    ui(&mut app, json!({"tool": "brush"}));
    ui(&mut app, json!({"size": 1}));
    ui(&mut app, json!({"stroke": {"points": [[1.5, 1.5]]}}));
    let low = preview_mask(&mut app);
    ui(&mut app, json!({"commit": true}));
    let full = committed(&app, 3300, 60);
    assert!(full[3300 + 1] >= 0.5, "the edit selects pixel (1, 1)");
    assert_eq!(low.0.iter().filter(|v| **v >= 0.5).count(), 1, "the edited pixel survives the reduction");
    assert_preview_blocks(&low, &full, 3300, 60);
}

/// The reduction keeps each block's highest coverage, also from a nonzero default outside the stored tiles and in the
/// last, partial blocks.
#[test]
fn reduced_selection_keeps_each_blocks_highest_coverage() {
    let (w, h, k) = (6401_u32, 5_u32, 4_u32);
    let format = photocraft_color::PixelFormat { sample: photocraft_color::SampleType::U16, ..photocraft_color::PixelFormat::GRAY8 };
    let mut mask = Surface::with_default(format, &[0.75]);
    mask.fill_rect(Rect::new(0, 0, 5, 5), &[0.0]);
    mask.write_pixel(9, 1, &[0.0]);
    mask.write_pixel(6400, 4, &[0.25]);
    let canvas = Rect::new(0, 0, w as i32, h as i32);
    let reduced = reduced_selection(&mask, canvas, k).unwrap();
    let size = [w.div_ceil(k), h.div_ceil(k)];
    let values = photocraft_algo::selection::mask_from_surface(Some(&reduced), Rect::new(0, 0, size[0] as i32, size[1] as i32));
    assert!(values[0] < 0.5, "a block of unselected stored pixels stays empty");
    assert!(values[1] >= 0.5, "a block that also covers default pixels takes their coverage");
    let full = photocraft_algo::selection::mask_from_surface(Some(&mask), canvas);
    assert_preview_blocks(&(values, size, k), &full, w, h);
}

/// #22023: in Select and Mask, the Undo and Redo keys step the workspace's history, as in Content-Aware Fill, and
/// leave the document's alone; Edit › Undo stays blocked while the workspace is open.
#[test]
fn undo_redo_keys_step_the_workspace_history_only() {
    use egui::{Key, Modifiers};
    let mut app = app_with_selection();
    let history = app.session.active().unwrap().history.past_len();
    open(&mut app).unwrap();
    ui(&mut app, json!({"tool": "brush"}));
    ui(&mut app, json!({"stroke": {"points": [[40.0, 60.0]]}}));
    frames(&mut app, 2);
    let edited = recorded(&app);
    assert!(!crate::menus::allows(&app, &craft::keymap::CommandRef::new("edit.undo")), "the document's Undo stays blocked");
    crate::canvas::testing::key(&mut app, Key::Z, Modifiers::COMMAND);
    frames(&mut app, 2);
    assert!(recorded(&app).0 < edited.0, "Undo takes the workspace's edit back: {:?} after {edited:?}", recorded(&app));
    crate::canvas::testing::key(&mut app, Key::Z, Modifiers { shift: true, ..Modifiers::COMMAND });
    frames(&mut app, 2);
    assert_eq!(recorded(&app), edited, "Redo puts it back");
    assert_eq!(app.session.active().unwrap().history.past_len(), history, "the document's history is left alone");
    assert!(app.select_mask_target.is_some(), "the workspace stays open");
}
