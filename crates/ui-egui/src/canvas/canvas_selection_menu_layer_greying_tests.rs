//! #19571: the marquee and lasso selection menus grey Free Transform, Select and Mask, Layer Via
//! Copy/Cut, the fills and the filters by the state of the active layer, as measured. Last Filter
//! follows the rule of the filter it repeats.

use serde_json::json;

use super::super::count_tests::right_click;
use super::super::{MenuKind, Tool, choose, entry_enabled};
use crate::PhotocraftApp;

const ROWS: [&str; 11] = [
    "select.selectAndMask",
    "layer.new.layerViaCopy",
    "layer.new.layerViaCut",
    "edit.freeTransform",
    "edit.fill",
    "edit.stroke",
    "edit.contentAwareFill",
    "edit.deleteAndFillSelection",
    "filter.blur.gaussianBlur",
    "filter.lastFilter",
    "select.deselect",
];

/// Every filter row: Gaussian Blur and Last Filter, which repeats it.
const FILTERS: [&str; 2] = ["filter.blur.gaussianBlur", "filter.lastFilter"];

/// Puts the measured document into one layer state.
type SetUp = fn(&mut PhotocraftApp);

/// A white Background and a "Pixels" layer with a black rectangle, blurred once so Last Filter has
/// a filter to repeat; "Pixels" active.
fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 15})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    app
}

/// The rows greyed in `tool`'s selection menu.
fn greyed(app: &mut PhotocraftApp, tool: Tool) -> Vec<&'static str> {
    app.run("select.rect", json!({"x": 15, "y": 15, "width": 30, "height": 25})).unwrap();
    app.ui.tool = tool;
    app.sync_views();
    right_click(app, 20.0, 20.0);
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the secondary click opened a tool menu");
    assert_eq!((menu.tool, &menu.kind, menu.has_selection), (tool, &MenuKind::Tool, true));
    let mut greyed: Vec<&str> = ROWS.iter().copied().filter(|c| !entry_enabled(app, menu, c)).collect();
    greyed.sort_unstable();
    greyed
}

#[test]
fn the_selection_menu_greys_rows_by_the_active_layer() {
    const CUT_FILL: [&str; 3] = ["layer.new.layerViaCut", "edit.contentAwareFill", "edit.deleteAndFillSelection"];
    let locked: Vec<&str> = [&["edit.freeTransform", "edit.deleteAndFillSelection"][..], &FILTERS].concat();
    let states: Vec<(&str, SetUp, Vec<&str>)> = vec![
        ("pixel layer", |_| {}, vec![]),
        (
            "background",
            |app| {
                app.run("layer.select", json!({"layer": "Background"})).unwrap();
            },
            vec![],
        ),
        (
            "type layer",
            |app| {
                app.run("type.create", json!({"text": "Hi", "x": 20, "y": 40})).unwrap();
            },
            [&CUT_FILL[..], &["edit.freeTransform", "edit.fill", "edit.stroke"]].concat(),
        ),
        (
            "smart object",
            |app| {
                app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            },
            [&CUT_FILL[..], &["edit.freeTransform", "edit.fill", "edit.stroke"]].concat(),
        ),
        (
            "group",
            |app| {
                app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
            },
            [&CUT_FILL[..], &["edit.fill", "edit.stroke"], &FILTERS].concat(),
        ),
        (
            "pixels hidden",
            |app| {
                app.run("layer.hideLayers", json!({})).unwrap();
            },
            [&["select.selectAndMask", "edit.freeTransform", "edit.fill", "edit.stroke", "edit.contentAwareFill"][..], &FILTERS].concat(),
        ),
        (
            "lock all",
            |app| {
                app.run("layer.lockLayers", json!({"all": true})).unwrap();
            },
            locked.clone(),
        ),
        (
            "lock pixels",
            |app| {
                app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
            },
            locked.clone(),
        ),
        (
            "lock position",
            |app| {
                app.run("layer.lockLayers", json!({"position": true})).unwrap();
            },
            vec![],
        ),
        (
            "two layers",
            |app| {
                app.run("type.create", json!({"text": "Hi", "x": 20, "y": 40})).unwrap();
                app.run("layer.select", json!({"layer": "Pixels", "mode": "add"})).unwrap();
            },
            [&CUT_FILL[..], &["select.selectAndMask", "edit.fill", "edit.stroke"], &FILTERS].concat(),
        ),
        (
            "no layer",
            |app| {
                app.run("select.deselectLayers", json!({})).unwrap();
            },
            [&CUT_FILL[..], &["select.selectAndMask", "layer.new.layerViaCopy", "edit.freeTransform", "edit.fill", "edit.stroke"], &FILTERS].concat(),
        ),
        (
            "mask targeted",
            |app| {
                app.run("layer.layerMask.revealAll", json!({})).unwrap();
            },
            vec!["layer.new.layerViaCut", "edit.deleteAndFillSelection"],
        ),
        (
            "levels",
            |app| {
                app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
            },
            CUT_FILL.to_vec(),
        ),
    ];

    let mut wrong = Vec::new();
    for (state, set_up, want) in &states {
        let mut want = want.clone();
        want.sort_unstable();
        for tool in [Tool::RectMarquee, Tool::Lasso] {
            let mut app = document();
            set_up(&mut app);
            let got = greyed(&mut app, tool);
            if got != want {
                wrong.push(format!("{state} ({tool:?}): greyed {got:?}, measured {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "rows greyed unlike the measured menu:\n{}", wrong.join("\n"));
}

/// #30312: Flame draws on a new layer above a smart object or a group, but repeated it would need pixels there.
#[test]
fn last_filter_after_flame_is_greyed_on_a_smart_object_and_a_group() {
    for convert in ["layer.smartObjects.convertToSmartObject", "layer.groupLayers"] {
        let mut app = document();
        app.run("filter.render.flame", json!({})).unwrap();
        assert!(!greyed(&mut app, Tool::RectMarquee).contains(&"filter.lastFilter"), "the pixel layer");
        app.run("select.deselect", json!({})).unwrap();
        app.run(convert, json!({})).unwrap();
        assert!(greyed(&mut app, Tool::RectMarquee).contains(&"filter.lastFilter"), "{convert}");
    }
}

/// Last Filter runs as the filter it repeats, so on a Levels layer, where the menu now offers it, it
/// filters the targeted mask instead of refusing.
#[test]
fn last_filter_offered_on_a_levels_layer_runs_on_its_mask() {
    let mut app = document();
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    assert_eq!(greyed(&mut app, Tool::RectMarquee), ["edit.contentAwareFill", "edit.deleteAndFillSelection", "layer.new.layerViaCut"]);
    let steps = app.session.active().unwrap().history.past_len();
    let ctx = app.ctx().clone();
    choose(&mut app, &ctx, "filter.lastFilter");
    assert!(!app.ui.status_error, "Last Filter ran: {}", app.ui.status);
    assert!(app.session.active().unwrap().history.past_len() > steps, "Last Filter added a step");
}
