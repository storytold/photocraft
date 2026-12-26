//! #28376: a plain click on the name of an artboard with a layer mask selects the board and targets its mask, as in the
//! reference application. Thumbnails, modified clicks, selects without a click, boards without a mask, pixel layers and
//! plain groups keep their target.

use craft::behavior::SelectionChange;
use craft::keymap::Mods;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::apply_layers_events;
use crate::PhotocraftApp;
use crate::state::Tool;

struct Rows {
    masked: LayerId,
    inside: LayerId,
    plain: LayerId,
    pixel: LayerId,
    group: LayerId,
}

/// Two artboards, one with a mask and a layer in it, and a masked pixel layer and a masked group outside them. The
/// layer inside the board is active and nothing targets a mask.
fn app() -> (Box<PhotocraftApp>, Rows) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    fn add(app: &mut PhotocraftApp, command: &str, params: Value) -> LayerId {
        LayerId(app.run(command, params).unwrap()["layer"].as_u64().unwrap())
    }
    let pixel = add(&mut app, "layer.new.layer", json!({"name": "Pixel"}));
    let loose = add(&mut app, "layer.new.layer", json!({"name": "Loose"}));
    let group = add(&mut app, "layer.groupLayers", json!({"layer": loose.0, "name": "Group"}));
    app.run("layer.select", json!({"name": "Background"})).unwrap();
    let plain = add(&mut app, "layer.new.artboard", json!({"name": "Plain", "x": 210, "y": 20, "width": 120, "height": 100}));
    app.run("layer.select", json!({"name": "Background"})).unwrap();
    let masked = add(&mut app, "layer.new.artboard", json!({"name": "Masked", "x": 20, "y": 20, "width": 120, "height": 100}));
    let inside = add(&mut app, "layer.new.layer", json!({"name": "Inside"}));
    for id in [masked, pixel, group] {
        app.run("layer.layerMask.revealAll", json!({"layer": id.0})).unwrap();
    }
    app.sync_views();
    crate::tool_memory::select(&mut app, Tool::RectMarquee);
    let rows = Rows { masked, inside, plain, pixel, group };
    start(&mut app, &rows);
    (app, rows)
}

/// Back to the layer inside the board, with no mask targeted.
fn start(app: &mut PhotocraftApp, rows: &Rows) {
    click(app, rows.inside, Some(LayerPart::Pixels));
    assert!(!app.layer_mask_targeted());
}

fn select(app: &mut PhotocraftApp, select: LayerSelect<LayerId>) {
    let ctx = app.ctx().clone();
    apply_layers_events(app, &ctx, vec![LayersEvent::Select(select)]);
}

fn click(app: &mut PhotocraftApp, id: LayerId, part: Option<LayerPart>) {
    select(app, LayerSelect::new(SelectionChange::Set(vec![id]), part).by_click());
    assert_eq!(app.session.active().unwrap().active_layer, Some(id), "the click selects its row");
}

#[test]
fn a_click_on_a_masked_artboards_name_targets_its_mask() {
    for tool in [Tool::RectMarquee, Tool::Move] {
        let (mut app, rows) = app();
        crate::tool_memory::select(&mut app, tool);
        click(&mut app, rows.masked, None);
        assert!(app.layer_mask_targeted(), "{tool:?}: the name targets the mask");
        click(&mut app, rows.masked, None);
        assert!(app.layer_mask_targeted(), "{tool:?}: a second click keeps it");
    }
}

#[test]
fn a_masked_artboards_thumbnails_keep_their_targets() {
    let (mut app, rows) = app();
    click(&mut app, rows.masked, Some(LayerPart::LayerMask));
    assert!(app.layer_mask_targeted());
    click(&mut app, rows.masked, Some(LayerPart::Pixels));
    assert!(!app.layer_mask_targeted());
}

#[test]
fn other_rows_names_target_no_mask() {
    let (mut app, rows) = app();
    for (case, id) in [("artboard without a mask", rows.plain), ("masked pixel layer", rows.pixel), ("masked group", rows.group)] {
        // From the board's targeted mask, so a target left behind shows as well.
        click(&mut app, rows.masked, None);
        click(&mut app, id, None);
        assert!(!app.layer_mask_targeted(), "{case}");
    }
}

/// The mask takes the Channels panel off a colour channel left targeted, as a pixel layer's mask does. A click on another
/// layer's row already makes the composite the channel target (#29031); the mask then takes the channel target.
#[test]
fn a_click_on_a_masked_artboards_name_takes_a_targeted_colour_channel_off() {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let (mut app, rows) = app();
    app.run("channel.target", json!({"colors": [0]})).unwrap();
    assert!(matches!(app.session.active().unwrap().channel_view.target, ChannelTarget::Color(_)), "a colour channel is targeted");
    click(&mut app, rows.masked, None);
    let view = &app.session.active().unwrap().channel_view;
    assert_eq!(view.target, ChannelTarget::LayerMask, "the mask is the channel target");
    assert!(view.selected_colors.is_empty(), "no colour row stays selected");
    assert!(app.layer_mask_targeted());
}

/// A click on the name of the board that is active already keeps a colour channel as the click on another row does not
/// (#29031), so the mask takes the Channels panel off it.
#[test]
fn a_second_click_on_a_masked_artboards_name_takes_a_targeted_colour_channel_off() {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let (mut app, rows) = app();
    click(&mut app, rows.masked, Some(LayerPart::Pixels));
    app.run("channel.target", json!({"colors": [0]})).unwrap();
    assert!(matches!(app.session.active().unwrap().channel_view.target, ChannelTarget::Color(_)), "a colour channel is targeted");
    click(&mut app, rows.masked, None);
    let view = &app.session.active().unwrap().channel_view;
    assert_eq!(view.target, ChannelTarget::LayerMask, "the mask is the channel target");
    assert!(view.selected_colors.is_empty(), "no colour row stays selected");
    assert!(app.layer_mask_targeted());
}

/// A vector mask targeted on the board gives way to the layer mask the name click targets.
#[test]
fn a_click_on_a_masked_artboards_name_takes_its_targeted_vector_mask_off() {
    let (mut app, rows) = app();
    let path = json!({"subpaths": [{"knots": [[30, 30], [80, 30], [80, 80]]}]});
    app.run("layer.vectorMask.add", json!({"layer": rows.masked.0, "path": path})).unwrap();
    app.sync_views();
    click(&mut app, rows.masked, Some(LayerPart::VectorMask));
    app.run("channel.target", json!({"channel": "vectorMask"})).unwrap();
    assert!(app.ui.vector_mask_target, "the vector mask is targeted");
    assert_eq!(app.session.active().unwrap().channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::VectorMask);
    click(&mut app, rows.masked, None);
    assert!(app.ui.mask_target && !app.ui.vector_mask_target, "the layer mask is targeted instead");
    assert!(app.layer_mask_targeted());
}

/// The target waits for the select: one that never lands (refused over automation) must not target the mask of the layer
/// that stays active, and leaves it as a click on a layer that was not active did before: its mask untargeted.
#[test]
fn a_name_click_whose_select_is_refused_targets_no_mask() {
    for pixel_mask_targeted in [false, true] {
        let (mut app, rows) = app();
        click(&mut app, rows.pixel, Some(if pixel_mask_targeted { LayerPart::LayerMask } else { LayerPart::Pixels }));
        assert_eq!(app.layer_mask_targeted(), pixel_mask_targeted, "the pixel layer's mask starts as set up");
        app.services.automation_command =
            Some(Box::new(|id, _| if id == "layer.select" { Err(photocraft_engine::EngineError::Other("selects denied".into())) } else { Ok(()) }));
        app.automation_input = true;
        select(&mut app, LayerSelect::new(SelectionChange::Set(vec![rows.masked]), None).by_click());
        assert_eq!(app.session.active().unwrap().active_layer, Some(rows.pixel), "the refused select leaves the pixel layer active");
        assert!(!app.layer_mask_targeted(), "pixel_mask_targeted {pixel_mask_targeted}: no mask is targeted");
    }
}

/// Not measured, so unchanged: these select the board and leave its mask untargeted.
#[test]
fn a_select_that_is_no_plain_click_on_the_name_targets_no_mask() {
    let (mut app, rows) = app();
    let board = || LayerSelect::new(SelectionChange::Set(vec![rows.masked]), None);
    let mut shift = board().by_click();
    shift.mods = Mods { shift: true, ..Mods::default() };
    let sub_row = board().by_click().on_row(&LayerRowKey::Effects(rows.masked, None));
    for (case, event) in [("no click", board()), ("Shift click", shift), ("effects sub-row", sub_row)] {
        start(&mut app, &rows);
        select(&mut app, event);
        assert_eq!(app.session.active().unwrap().active_layer, Some(rows.masked), "{case}");
        assert!(!app.layer_mask_targeted(), "{case}");
    }
}
