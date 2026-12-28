//! #18482: single layer-name menus offer actions that apply to the clicked layer.

use craft::layers::ui::panel::MenuTarget;
use craft::layers::ui::tree::{LayerPart, LayerRowKey, LayerTree};
use craft::ui::contract::Entry;
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use super::{PhotoLayers, row_menu};
use crate::PhotocraftApp;

const BLENDING: &str = "layer.layerStyle.blendingOptions";
const SELECT_LINKED: &str = "layer.selectLinkedLayers";
const FLATTEN: &str = "layer.flattenImage";
const MERGE_VISIBLE: &str = "layer.mergeVisible";
const FRAME: &str = "layer.new.frameFromLayers";

fn fixture() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    crate::layers_panel_nodes::full_layer_menus(&mut app);
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    let background = active_layer(&app);
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let pixel = active_layer(&app);
    (app, pixel, background)
}

fn active_layer(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn target(layer: LayerId) -> MenuTarget<LayerId> {
    MenuTarget::new(Some(LayerRowKey::Layer(layer)))
}

fn menu(app: &PhotocraftApp, target: &MenuTarget<LayerId>) -> (Vec<Entry<String>>, bool) {
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    (row_menu(app, &tree, target), tree.label_colors_in_menu(target))
}

fn entry(menu: &[Entry<String>], id: &str) -> Option<bool> {
    menu.iter().find(|item| item.value().is_some_and(|value| value == id)).map(Entry::is_enabled)
}

fn assert_clean(rows: &[Entry<String>]) {
    // Commands that cannot run are left out; the panel's own entries (Collapse All Groups) and Mask All Objects keep
    // their measured greyed state (#18483).
    let off: Vec<_> = rows
        .iter()
        .filter_map(|row| row.value().filter(|_| !row.is_enabled()))
        .filter(|id| !id.starts_with("layersPanel:") && !crate::layer_menu_ui::listed_while_off(id))
        .collect();
    assert!(off.is_empty(), "unavailable actions are absent: {off:?}");
    assert!(rows.first().is_some_and(Entry::is_item) && rows.last().is_some_and(Entry::is_item), "no separator at the ends");
    assert!(!rows.windows(2).any(|pair| pair[0].is_separator() && pair[1].is_separator()), "no adjacent separators");
}

#[test]
fn a_plain_pixel_name_menu_leaves_out_unavailable_actions() {
    let (app, pixel, _) = fixture();
    let (rows, colors) = menu(&app, &target(pixel));
    for id in ["layer.rasterize.layer", "layer.linkLayers", SELECT_LINKED, "layer.layerStyle.pasteLayerStyle"] {
        assert_eq!(entry(&rows, id), None, "{id} is absent");
    }
    for id in [BLENDING, "layer.duplicate", "layer.mergeDown", MERGE_VISIBLE, FLATTEN, FRAME] {
        assert_eq!(entry(&rows, id), Some(true), "{id} still applies");
    }
    assert!(colors);
    assert_clean(&rows);
}

#[test]
fn a_locked_or_hidden_name_menu_drops_only_the_inapplicable_actions() {
    let (mut app, pixel, _) = fixture();
    app.run("layer.setProps", json!({"layer": pixel.0, "locks": {"all": true}})).unwrap();
    let (rows, _) = menu(&app, &target(pixel));
    for id in ["layer.delete", BLENDING, "layer.smartObjects.convertToSmartObject"] {
        assert_eq!(entry(&rows, id), None, "{id} is absent for a fully locked layer");
    }
    assert_eq!(entry(&rows, "layer.duplicate"), Some(true));
    assert_clean(&rows);

    app.run("layer.setProps", json!({"layer": pixel.0, "locks": {"all": false}, "visible": false})).unwrap();
    let (rows, _) = menu(&app, &target(pixel));
    assert_eq!(entry(&rows, MERGE_VISIBLE), None, "Merge Visible does not apply to the hidden row");
    assert_eq!(entry(&rows, FLATTEN), Some(true), "Flatten Image applies to the document");
    let main_menu = crate::menus::menu_rows(&app);
    assert!(main_menu.iter().any(|row| row.command.id == MERGE_VISIBLE && row.enabled), "the main menu still offers Merge Visible");
    assert_clean(&rows);
}

/// #27146: with nothing it can merge into, Merge Down is left out and its key changes nothing.
#[test]
fn a_pixel_name_menu_above_a_hidden_layer_leaves_out_merge_down_and_the_key_does_nothing() {
    let (mut app, pixel, background) = fixture();
    app.run("layer.setProps", json!({"layer": background.0, "visible": false})).unwrap();
    let (rows, _) = menu(&app, &target(pixel));
    assert_eq!(entry(&rows, "layer.mergeDown"), None);
    assert_clean(&rows);

    let (before, steps) = (app.session.active().unwrap().doc.clone(), app.session.active().unwrap().history.past_len());
    let ctx = app.ctx().clone();
    crate::shortcut_dispatch::dispatch(&mut app, &ctx, "layer.mergeLayers");
    let st = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "the layers stay");
    assert_eq!(st.history.past_len(), steps);
}

#[test]
fn a_background_name_menu_omits_layer_only_actions_and_label_color() {
    let (mut app, _, background) = fixture();
    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    let (rows, colors) = menu(&app, &target(background));
    assert_eq!(rows.first().and_then(Entry::value).map(String::as_str), Some("layer.new.layerFromBackground"));
    assert_eq!(entry(&rows, "layer.new.layerFromBackground"), Some(true));
    for id in [BLENDING, "layer.mergeDown", "layer.createClippingMask", FRAME] {
        assert_eq!(entry(&rows, id), None, "{id} does not apply to the Background");
    }
    // The Background takes a layer mask (#30511): the command turns it into Layer 0 with the mask.
    assert_eq!(entry(&rows, "layer.layerMask.revealAll"), Some(true), "Reveal All applies to the Background");
    assert_eq!(entry(&rows, "layer.duplicate"), Some(true));
    assert!(!colors, "the Background name menu has no label color submenu");
    let main_menu = crate::menus::menu_rows(&app);
    assert!(main_menu.iter().any(|row| row.command.id == BLENDING && !row.enabled), "the main menu retains disabled Blending Options");
    assert_clean(&rows);

    let mut thumbnail = target(background);
    thumbnail.part = Some(LayerPart::Pixels);
    let (rows, colors) = menu(&app, &thumbnail);
    assert_eq!(entry(&rows, BLENDING), Some(false), "the thumbnail menu still greys inapplicable commands");
    assert!(colors, "the thumbnail menu retains its color submenu");
}

#[test]
fn an_artboard_name_menu_omits_frame_from_layers() {
    let (mut app, _, _) = fixture();
    app.run("layer.new.artboard", json!({"rect": [40, 0, 32, 24], "name": "Board"})).unwrap();
    let artboard = active_layer(&app);
    let (rows, _) = menu(&app, &target(artboard));
    assert_eq!(entry(&rows, FRAME), None, "an artboard cannot be grouped into a frame");
    assert_clean(&rows);
}

/// Group rows trim their own menu (#17356); a multi-selection's menu keeps greying what does not apply.
#[test]
fn a_multiselection_name_menu_keeps_its_disabled_actions() {
    let (mut app, pixel, _) = fixture();
    app.run("layer.new.layer", json!({"name": "Second"})).unwrap();
    app.run("layer.select", json!({"layer": pixel.0, "mode": "add"})).unwrap();
    let mut several = target(pixel);
    several.on_selection = true;
    let (rows, _) = menu(&app, &several);
    assert_eq!(entry(&rows, BLENDING), Some(false), "the multi-selection menu keeps its disabled row");
}

#[test]
fn a_linked_layer_with_only_its_position_locked_keeps_applicable_actions() {
    let (mut app, pixel, _) = fixture();
    app.run("layer.new.layer", json!({"name": "Second"})).unwrap();
    app.run("layer.select", json!({"layer": pixel.0, "mode": "add"})).unwrap();
    app.run("layer.linkLayers", json!({})).unwrap();
    app.run("layer.select", json!({"layer": pixel.0, "mode": "replace"})).unwrap();
    app.run("layer.setProps", json!({"layer": pixel.0, "locks": {"position": true}})).unwrap();

    let (rows, _) = menu(&app, &target(pixel));
    for id in [SELECT_LINKED, BLENDING, "layer.delete"] {
        assert_eq!(entry(&rows, id), Some(true), "{id} still applies to the linked layer");
    }
    assert_clean(&rows);
}

// #18302: a single layer's name menu ends with Copy CSS, right before the Label Color submenu, with the Layer menu's
// state. The Background row and a multi-selection have no such entry; Copy SVG joins the block once its command
// exists (#18300).

/// The name menus of an RGB document with a white Background, a filled pixel layer, a point type layer, a shape
/// layer and a smart object: Copy CSS closes the menu of each single layer, after Rename Layer… and before the Label
/// Color submenu, with the Layer menu's state, and stays listed when greyed. The Background row and a selection of two
/// layers have no Copy CSS.
#[test]
fn copy_css_closes_a_single_layers_name_menu_with_the_layer_menus_state() {
    use craft::layers::ui::panel::MenuTarget;
    use craft::layers::ui::tree::{LayerRowKey, LayerTree};
    use craft::ui::contract::Entry;
    use craft::ui::menu::MenuRow;
    use photocraft_doc::LayerId;
    use photocraft_engine::Session;
    use serde_json::{Value, json};

    use super::{PhotoLayers, RENAME, row_menu, row_menu_rows};
    use crate::PhotocraftApp;

    const COPY_CSS: &str = "layer.copyCSS";
    const COPY_SVG: &str = photocraft_engine::layer_svg_cmds::ID;

    fn made(v: Value) -> LayerId {
        LayerId(v["layer"].as_u64().unwrap())
    }

    fn active(app: &PhotocraftApp) -> LayerId {
        app.session.active().unwrap().active_layer.unwrap()
    }

    /// The right-click target on `on`'s name, part of the selection when several layers are selected.
    fn target(app: &PhotocraftApp, on: LayerId) -> MenuTarget<LayerId> {
        let mut target = MenuTarget::new(Some(LayerRowKey::Layer(on)));
        target.on_selection = app.session.active().unwrap().selected_layers().len() > 1;
        target
    }

    /// The menu a right-click on `on`'s name opens with `selected` selected (a right-click selects the row first),
    /// whether the host adds the Label Color submenu after it, and the menu's last row with submenus counted.
    fn menu(app: &mut PhotocraftApp, selected: &[LayerId], on: LayerId) -> (Vec<Entry<String>>, bool, Option<MenuRow<String>>) {
        app.run("layer.select", json!({"layers": selected.iter().map(|id| id.0).collect::<Vec<_>>()})).unwrap();
        let target = target(app, on);
        let st = app.session.active().unwrap();
        let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
        (row_menu(app, &tree, &target), tree.label_colors_in_menu(&target), row_menu_rows(app, &tree, &target).pop())
    }

    fn position(menu: &[Entry<String>], id: &str) -> Option<usize> {
        menu.iter().position(|e| e.value().is_some_and(|v| v == id))
    }

    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    crate::layers_panel_nodes::full_layer_menus(&mut app);
    app.run("file.new", json!({"width": 120, "height": 80, "background": "white"})).unwrap();
    let background = active(&app);
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let pixel = active(&app);
    let text = made(app.run("type.create", json!({"x": 6, "y": 70, "text": "Hi", "size": 10})).unwrap());
    let shape = made(app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 30], "fill": "#00c800"})).unwrap());

    // Placement on pixel, shape and type rows: its own block at the end of the menu, after Rename Layer…, where the
    // Label Color submenu follows it.
    for on in [pixel, shape, text] {
        let (m, colors, last) = menu(&mut app, &[on], on);
        let at = position(&m, COPY_CSS).unwrap_or_else(|| panic!("layer {} offers Copy CSS", on.0));
        // #18302 (later, measured) adds Copy SVG right after Copy CSS where the layer offers it; the block stays last.
        let end = position(&m, COPY_SVG).map_or(at, |svg| {
            assert_eq!(svg, at + 1, "Copy SVG follows Copy CSS on layer {}", on.0);
            svg
        });
        assert_eq!(end + 1, m.len(), "the Copy CSS block is the last on layer {}", on.0);
        assert!(at > 0 && m[at - 1].is_separator(), "a separator starts its block on layer {}", on.0);
        let rename = position(&m, RENAME).expect("Rename Layer…");
        assert!(rename < at, "after Rename Layer… on layer {}", on.0);
        assert!(colors, "the Label Color submenu follows it on layer {}", on.0);
        assert!(
            matches!(&last, Some(MenuRow::Entry(e) | MenuRow::Shortcut(e, _)) if e.value().is_some_and(|v| v == COPY_CSS || v == COPY_SVG)),
            "no submenu comes after it on layer {}",
            on.0
        );
    }

    // The Background row and a multi-selection have none.
    let (m, _, _) = menu(&mut app, &[background], background);
    assert!(!m.is_empty(), "the Background has a menu");
    assert_eq!(position(&m, COPY_CSS), None, "the Background row");
    let (m, _, _) = menu(&mut app, &[pixel, shape], pixel);
    assert!(!m.is_empty(), "the selection has a menu");
    assert_eq!(position(&m, COPY_CSS), None, "a multi-selection");

    // The Layer menu's state, listed when greyed: the Layer menu greys it on a hidden shape layer and a smart object.
    app.run("layer.new.layer", json!({"name": "SO"})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    let smart = made(app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap());
    app.run("layer.setProps", json!({"layer": shape.0, "visible": false})).unwrap();
    let mut greyed = 0;
    for on in [pixel, text, shape, smart] {
        let (m, _, _) = menu(&mut app, &[on], on);
        let entry = position(&m, COPY_CSS).map(|at| &m[at]).unwrap_or_else(|| panic!("layer {} lists Copy CSS", on.0));
        let layer_menu = crate::menus::is_enabled(&app, COPY_CSS);
        assert_eq!(entry.is_enabled(), layer_menu, "the Layer menu's state on layer {}", on.0);
        greyed += usize::from(!layer_menu);
        if on == pixel {
            assert!(layer_menu, "live on a visible pixel layer");
        }
    }
    assert_eq!(greyed, 2, "the hidden shape and the smart object are greyed, not left out");
}

/// Picking the entry on the clicked layer's row puts that layer's CSS on the clipboard, as Layer › Copy CSS does.
#[test]
fn picking_copy_css_copies_the_clicked_layers_css() {
    use craft::layers::ui::panel::{LayersEvent, MenuTarget};
    use craft::layers::ui::tree::LayerRowKey;
    use photocraft_engine::Session;
    use serde_json::json;

    use crate::PhotocraftApp;

    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    crate::layers_panel_nodes::full_layer_menus(&mut app);
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "First"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let first = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({"name": "Second"})).unwrap();
    app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
    // The right-click selected the row before the menu opened.
    app.run("layer.select", json!({"layers": [first.0]})).unwrap();
    let ctx = app.ctx().clone();
    let mut pick = Some(LayersEvent::menu(MenuTarget::new(Some(LayerRowKey::Layer(first))), "layer.copyCSS"));
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        crate::panels::layers_events::apply_layers_events(&mut app, ui.ctx(), pick.take().into_iter().collect());
    });
    out.textures_delta.clear();
    let copied: Vec<_> =
        out.platform_output.commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None }).collect();
    assert_eq!(copied.len(), 1, "one clipboard write: {copied:?}");
    assert!(copied[0].starts_with(".First {"), "the clicked layer's rule: {}", copied[0]);
    assert!(!copied[0].contains(".Second"), "not the other layer's: {}", copied[0]);
}
