use super::*;
use crate::canvas::ToolEvent;
use photocraft_engine::presets::PresetsExt;

fn app_with_gradient(style: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_style = style.into();
    app
}

fn mods() -> egui::Modifiers {
    egui::Modifiers::NONE
}

fn drag(app: &mut PhotocraftApp, a: [f64; 2], b: [f64; 2]) {
    crate::canvas::tool_event(app, ToolEvent::Down { x: a[0], y: a[1], pressure: 1.0 }, mods());
    crate::canvas::tool_event(app, ToolEvent::Move { x: (a[0] + b[0]) / 2.0, y: (a[1] + b[1]) / 2.0, pressure: 1.0 }, mods());
    crate::canvas::tool_event(app, ToolEvent::Move { x: b[0], y: b[1], pressure: 1.0 }, mods());
    crate::canvas::tool_event(app, ToolEvent::Up { x: b[0], y: b[1] }, mods());
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

/// A live drag makes one Gradient Fill layer ending at the release; a later drag that starts away
/// from the live widget redraws the selected gradient instead of adding a layer.
#[test]
fn live_drag_creates_a_fill_layer_and_a_drag_away_from_the_widget_redraws_it() {
    let mut app = app_with_gradient("linear");
    drag(&mut app, [20.0, 60.0], [180.0, 60.0]);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 2, "a Gradient Fill layer");
    let g = get(&mut app);
    assert!((g["to"][0].as_f64().unwrap() - 180.0).abs() < 1e-3);
    // The press at [100, 10] is off the line, so the live overlay does not take it.
    drag(&mut app, [100.0, 10.0], [100.0, 110.0]);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 2, "no new layer");
    assert!((get(&mut app)["from"][1].as_f64().unwrap() - 10.0).abs() < 1e-3);
}

#[test]
fn shift_snaps_live_drags_to_45_degrees() {
    let mut app = app_with_gradient("linear");
    let shift = egui::Modifiers::SHIFT;
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, shift);
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 70.0, y: 62.0, pressure: 1.0 }, shift);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 90.0, y: 84.0 }, shift);
    let g = get(&mut app);
    let (fx, fy, tx, ty) = (g["from"][0].as_f64().unwrap(), g["from"][1].as_f64().unwrap(), g["to"][0].as_f64().unwrap(), g["to"][1].as_f64().unwrap());
    assert!(((tx - fx) - (ty - fy)).abs() < 1e-2 && tx > 80.0, "45°: {g}");
}

#[test]
fn classic_drag_preserves_preset_transparency_at_all_depths() {
    for depth in [8, 16, 32] {
        for reverse in [false, true] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 200, "height": 120, "depth": depth, "background": "transparent"})).unwrap();
            app.ui.tool = Tool::Gradient;
            app.ui.tool_options.gradient_classic = true;
            app.ui.tool_options.gradient_reverse = reverse;
            app.ui.tool_options.gradient_dither = false;
            // Classic's straight transparency ramp: Smooth, the default since #12004, follows the
            // reference's own measured curve (#12010).
            app.ui.tool_options.gradient_method = "classic".into();
            app.ui.tool_options.fill_opacity = 50.0;
            app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
            app.run("gradient.presets.select", json!({"preset": "Foreground to Transparent", "applyToLayer": false})).unwrap();
            let before = app.session.active().unwrap().history.past_len();
            drag(&mut app, [20.0, 60.0], [180.0, 60.0]);
            let st = app.session.active().unwrap();
            let surface = st.doc.layers[0].surface().unwrap();
            for x in [0, 100, 199] {
                let u = ((x as f32 - 20.0) / 160.0).clamp(0.0, 1.0);
                let expected = 0.5 * if reverse { u } else { 1.0 - u };
                let px = surface.pixel(x, 60);
                assert!((px[3] - expected).abs() < 0.01, "depth {depth}, reverse {reverse}, x {x}: {px:?}");
                if expected > 0.01 {
                    assert!(px[0] > 0.99 && px[1] < 0.01 && px[2] < 0.01, "preset colour: {px:?}");
                }
            }
            assert_eq!(st.history.past_len(), before + 1);
            app.run("edit.undo", json!({})).unwrap();
            assert_eq!(app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(100, 60)[3], 0.0);
            app.run("gradient.presets.select", json!({"stops": [[0, "#00ff00"], [1, "#00ff00"]], "transparency": [[0, 60], [1, 20]], "applyToLayer": false}))
                .unwrap();
            drag(&mut app, [20.0, 60.0], [180.0, 60.0]);
            let px = app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(100, 60);
            assert!((px[3] - 0.2).abs() < 0.01 && px[1] > 0.99 && px[0] < 0.01, "custom semi-transparent colour: {px:?}");
        }
    }
}

/// The Classic blend mode and opacity apply to classic drags only: a live drag makes a Normal,
/// full-opacity fill layer whatever Classic holds, and a classic drag adds no layer and blends
/// its pixels per mode.

#[test]
fn sidebar_transparent_preset_reaches_classic_canvas_over_existing_art() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = app_with_gradient("linear");
    app.run("paint.gradient", json!({"from": [0, 0], "to": [199, 0], "colors": ["#ff0000", "#ff0000"]})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool_options.gradient_classic = true;
    app.ui.tool_options.gradient_dither = false;
    // Classic's straight ramp (Smooth, the default since #12004, has its own measured curve).
    app.ui.tool_options.gradient_method = "classic".into();
    // On the app's own context, which carries the runtime the panel's browser takes its input through.
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(420.0, 600.0))
        .build_ui_state(|ui, app| crate::preset_panels::gradients_panel(app, ui), app);
    h.run_steps(4);
    // A pointer click on the preset's tile, as a user gives it.
    let at = h.get_by_label("Foreground to Transparent").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run();
    assert_eq!(h.state().session.presets().gradient.name, "Foreground to Transparent");
    // With a pixel layer active the click also adds a clipped Gradient Fill layer above it (#17722, measured after this
    // test was written); undoing that layer keeps the chosen gradient for the Classic drag into the pixel layer.
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("New Gradient Fill Layer"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.presets().gradient.name, "Foreground to Transparent", "undo keeps the chosen gradient");
    drag(h.state_mut(), [20.0, 60.0], [180.0, 60.0]);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layers.len(), 2);
    let surface = st.doc.layers[1].surface().unwrap();
    assert!(surface.pixel(0, 60)[3] > 0.99);
    assert!((surface.pixel(100, 60)[3] - 0.5).abs() < 0.01);
    assert!(surface.pixel(199, 60)[3] < 0.01, "transparent end reveals existing art");
    assert_eq!(st.doc.layers[0].surface().unwrap().pixel(100, 60), vec![1.0, 0.0, 0.0, 1.0], "existing art is unchanged");
}

#[test]
fn gradient_blend_mode_reaches_classic_drags_not_the_live_fill_layer() {
    use photocraft_color::BlendMode;
    for mode in [BlendMode::Difference, BlendMode::Multiply, BlendMode::Screen, BlendMode::Exclusion] {
        let mut live = app_with_gradient("linear");
        live.ui.tool_options.gradient_blend_mode = mode;
        live.ui.tool_options.fill_opacity = 40.0;
        drag(&mut live, [20.0, 60.0], [180.0, 60.0]);
        let layer = live.session.active().unwrap().doc.layers.last().unwrap();
        assert!(matches!(layer.content, photocraft_doc::LayerContent::Fill(_)), "a fill layer");
        assert_eq!(
            (layer.blend, layer.opacity),
            (BlendMode::Normal, 1.0),
            "the live fill layer is Normal at 100 % whatever the Classic mode and opacity hold ({mode:?})"
        );

        let mut classic = app_with_gradient("linear");
        classic.ui.tool_options.gradient_classic = true;
        classic.ui.tool_options.gradient_blend_mode = mode;
        classic.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        classic.session.tools.background = [1.0, 0.0, 0.0, 1.0];
        drag(&mut classic, [20.0, 60.0], [180.0, 60.0]);
        let st = classic.session.active().unwrap();
        assert_eq!(st.doc.layers.len(), 1, "no fill layer in classic mode");
        let px = st.doc.layers[0].surface().unwrap().pixel(60, 60);
        let expected = match mode {
            BlendMode::Difference | BlendMode::Exclusion => [0.0, 1.0, 1.0],
            BlendMode::Multiply => [1.0, 0.0, 0.0],
            BlendMode::Screen => [1.0, 1.0, 1.0],
            _ => [1.0, 1.0, 1.0],
        };
        for (actual, want) in px.iter().zip(expected) {
            assert!((actual - want).abs() < 0.02, "classic {mode:?}: {px:?}");
        }
    }
}

#[test]
fn preview_shows_the_drag_before_commit() {
    let mut app = app_with_gradient("radial");
    let layers = app.session.active().unwrap().doc.layers.len();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 60.0, pressure: 1.0 }, mods());
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 140.0, y: 60.0, pressure: 1.0 }, mods());
    let (doc, _) = display_doc(&mut app, 0, None).expect("a preview while drawing");
    assert_eq!(doc.layers.len(), layers + 1, "the shown document has the new layer");
    assert!(doc.layer(PREVIEW_LAYER).is_some(), "the new layer previews");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "nothing committed yet");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 140.0, y: 60.0 }, mods());
    assert!(display_doc(&mut app, 0, None).is_none(), "no preview after release");
}

/// With no gradient fill layer selected the editor edits the Gradient tool's current gradient in
/// place: a stop added through the editor changes the tool gradient and leaves the document and
/// its history alone.
#[test]
fn the_editor_edits_the_current_gradient_without_a_layer() {
    let mut h = super::editor_tests::editor(false);
    let before = h.state().session.presets().gradient.stops.len();
    let doc = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    super::editor_tests::add_stop(&mut h);
    assert_eq!(h.state().session.presets().gradient.stops.len(), before + 1, "the stop went into the current gradient");
    assert_eq!(h.state().session.active().unwrap().doc, doc, "the document is untouched");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history, "no history step");
}

/// A hidden gradient fill layer is still editable from the editor (the Properties panel edits
/// it whether or not it is drawn), so the editor must not require visibility.
#[test]
fn the_editor_finds_a_hidden_gradient_layer() {
    let mut app = app_with_gradient("linear");
    drag(&mut app, [10.0, 10.0], [150.0, 90.0]);
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
    assert!(active_gradient(&app).is_none(), "the canvas widget skips a hidden layer");
    assert!(selected_gradient(&app).is_some(), "the editor still edits it");
}

/// #9311 review: with an artboard selected, the live preview puts the new gradient layer where
/// the commit will, on top of that board's contents, so it doesn't jump on release (#9147).
#[test]
fn the_preview_of_a_new_gradient_goes_inside_the_selected_artboard() {
    let mut app = app_with_gradient("linear");
    app.run("layer.new.artboard", json!({"x": 0, "y": 0, "width": 90, "height": 120, "name": "Board A"})).unwrap();
    let b = app.run("layer.new.artboard", json!({"x": 100, "y": 0, "width": 100, "height": 120, "name": "Board B"})).unwrap();
    let board = LayerId(b["layer"].as_u64().unwrap());
    // Existing content on the board, so a preview at its bottom wouldn't pass.
    app.run("layer.select", json!({"name": "Board B"})).unwrap();
    app.run("layer.new.layer", json!({"name": "content"})).unwrap();
    app.run("layer.select", json!({"name": "Board B"})).unwrap();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 110.0, y: 60.0, pressure: 1.0 }, mods());
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 190.0, y: 60.0, pressure: 1.0 }, mods());
    let (doc, _) = display_doc(&mut app, 0, None).expect("a preview while drawing");
    let top = |d: &Document| d.layer(board).and_then(photocraft_doc::Layer::children).and_then(<[photocraft_doc::Layer]>::last).map(|l| l.id);
    assert_eq!(top(&doc), Some(PREVIEW_LAYER), "the preview sits on top of Board B's contents");
    let kids = doc.layer(board).and_then(photocraft_doc::Layer::children).map(<[photocraft_doc::Layer]>::len);
    assert_eq!(kids, Some(2), "beside the board's existing layer");
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 190.0, y: 60.0 }, mods());
    let committed = app.session.active().unwrap().active_layer;
    assert_eq!(top(&app.session.active().unwrap().doc), committed, "and so does the committed layer");
}

/// The canvas is memoized: a stop dragged in Properties previews on it while no input reaches the canvas.
#[test]
fn a_stop_dragged_in_a_panel_changes_the_canvas_version() {
    let mut app = app_with_gradient("linear");
    let layer = app.session.active().unwrap().doc.layers.first().map_or(LayerId(0), |l| l.id);
    let before = crate::panels::region_versions::canvas(&app);
    testing::drag_in_panel(&mut app, layer, json!({"angle": 30}));
    let first = crate::panels::region_versions::canvas(&app);
    assert_ne!(first, before);
    testing::drag_in_panel(&mut app, layer, json!({"angle": 60}));
    assert_ne!(crate::panels::region_versions::canvas(&app), first);
}

#[test]
fn a_drag_previews_and_commits_above_a_collapsed_canvas_artboard() {
    let mut app = app_with_gradient("linear");
    let result = app.run("layer.new.artboard", json!({"rect": [0, 0, 200, 120]})).unwrap();
    let board = LayerId(result["layer"].as_u64().unwrap());
    app.run("layer.new.layer", json!({"name": "Inside"})).unwrap();
    app.run("layer.select", json!({"layer": board.0})).unwrap();
    app.run("layer.setExpanded", json!({"layer": board.0, "expanded": false})).unwrap();
    let board_at = app.session.active().unwrap().doc.path_of(board).unwrap()[0];
    let history = app.session.active().unwrap().history.past_len();

    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 60.0, pressure: 1.0 }, mods());
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 180.0, y: 60.0, pressure: 1.0 }, mods());
    let (preview, _) = display_doc(&mut app, 0, None).expect("a preview while drawing");
    assert_eq!(preview.path_of(PREVIEW_LAYER), Some(vec![board_at + 1]));
    assert_eq!(app.session.active().unwrap().history.past_len(), history);

    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 180.0, y: 60.0 }, mods());
    let state = app.session.active().unwrap();
    assert_eq!(state.doc.path_of(state.active_layer.unwrap()), Some(vec![board_at + 1]));
    assert_eq!(state.history.past_len(), history + 1);
}

/// A pending Properties preview belongs only to the document where its drag began, even when
/// another open document has the same layer id.
#[test]
fn properties_preview_does_not_cross_documents_with_the_same_layer_id() {
    let mut app = app_with_gradient("linear");
    let first = app.run("gradient.fill.create", json!({"from": [20, 60], "to": [180, 60]})).unwrap();
    let first_layer = photocraft_doc::LayerId(first["layer"].as_u64().unwrap());
    let first_document = app.session.active().unwrap().doc.id;

    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    let second = app.run("gradient.fill.create", json!({"from": [20, 60], "to": [180, 60]})).unwrap();
    let second_layer = photocraft_doc::LayerId(second["layer"].as_u64().unwrap());
    let second_document = app.session.active().unwrap().doc.id;
    assert_ne!(first_document, second_document);
    // New layer ids are process-global, so explicitly make this fresh document's fill collide with A.
    assert!(app.session.set_active(1));
    app.session
        .edit("Set up colliding document layer id", |doc, active_layer| {
            let layer = doc.layer_mut(second_layer).ok_or_else(|| photocraft_engine::EngineError::Other("fixture gradient layer is missing".into()))?;
            layer.id = first_layer;
            *active_layer = Some(first_layer);
            Ok(())
        })
        .unwrap();
    let second_doc = app.session.tracked(second_document).unwrap();
    assert!(second_doc.doc.path_of(first_layer).is_some());
    assert!(
        second_doc
            .doc
            .layer(first_layer)
            .is_some_and(|layer| matches!(&layer.content, photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Gradient { .. })))
    );

    app.session.set_active(0);
    assert!(
        app.session
            .active()
            .unwrap()
            .doc
            .layer(first_layer)
            .is_some_and(|layer| matches!(&layer.content, photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Gradient { .. })))
    );
    testing::drag_in_panel(&mut app, first_layer, json!({"layer": first_layer.0, "angle": 37.0}));
    app.session.set_active(1);
    assert_eq!(app.session.active_index(), Some(1));
    assert!(app.gradient.panel_in_document(second_document).is_none(), "Properties on document two uses its committed fill");
    assert!(canvas_key(&app).is_none(), "the foreign preview does not affect the canvas key");
    assert!(display_doc(&mut app, 1, None).is_none(), "document two keeps its committed fill");

    app.session.set_active(0);
    assert_eq!(app.session.active().unwrap().doc.id, first_document);
    let (shown, _) = display_doc(&mut app, 0, None).expect("the originating document retains its preview");
    let photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Gradient { angle, .. }) = &shown.layer(first_layer).unwrap().content else {
        panic!("the originating layer remains a gradient fill")
    };
    assert!((*angle - 37.0).abs() < 1e-5, "the originating document shows its pending angle");
}

/// #28530: in a CMYK document with its own profile, the preview of a drag and of an edit in
/// Properties holds the same colours as the layer they commit.
#[test]
fn a_cmyk_documents_preview_has_the_committed_colours() {
    let shown = |doc: &photocraft_doc::Document, id| match &doc.layer(id).unwrap().content {
        photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Gradient { stops, .. }) => stops.clone(),
        _ => panic!("not a gradient fill"),
    };
    let mut app = app_with_gradient("linear");
    app.run("file.new", json!({"width": 200, "height": 120, "mode": "cmyk"})).unwrap();
    app.run("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    crate::canvas::tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 60.0, pressure: 1.0 }, mods());
    crate::canvas::tool_event(&mut app, ToolEvent::Move { x: 180.0, y: 60.0, pressure: 1.0 }, mods());
    let at = app.session.active_index().unwrap();
    let preview = shown(&display_doc(&mut app, at, None).expect("a preview while drawing").0, PREVIEW_LAYER);
    crate::canvas::tool_event(&mut app, ToolEvent::Up { x: 180.0, y: 60.0 }, mods());
    let id = app.session.active().unwrap().active_layer.unwrap();
    assert_eq!(preview, shown(&app.session.active().unwrap().doc, id));

    let params = json!({"layer": id.0, "stops": [[0, "#ff0000"], [1, "#0000ff"]]});
    testing::drag_in_panel(&mut app, id, params.clone());
    let preview = shown(&display_doc(&mut app, at, None).expect("a preview of the edit").0, id);
    app.run(cmds::SET, params).unwrap();
    let committed = shown(&app.session.active().unwrap().doc, id);
    assert_eq!(preview, committed);
    assert_ne!(committed[0].1.to_rgb(), [1.0, 0.0, 0.0], "red starts from the red the profile prints");
}
