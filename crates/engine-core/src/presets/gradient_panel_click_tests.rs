//! #17722: a click on a gradient in the Gradients panel acts on the active layer. A pixel layer
//! or group gets a clipped Gradient Fill layer above it, a Gradient Fill layer takes the
//! gradient, and a Background, shape, type or fully locked layer takes nothing. The Gradient
//! tool's gradient is set in every case.

use photocraft_doc::{Fill, GradientStyle, LayerContent, LayerId};
use serde_json::json;

use crate::Session;
use crate::presets::PresetsExt;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s
}

fn new_layer(s: &mut Session) -> LayerId {
    LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap())
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn last_step(s: &Session) -> Option<String> {
    s.active().unwrap().history.undo_label().map(str::to_string)
}

fn layer_count(s: &Session) -> usize {
    s.active().unwrap().doc.layers.len()
}

fn click(s: &mut Session, name: &str) -> serde_json::Value {
    s.execute("gradient.presets.select", json!({"preset": name})).unwrap()
}

/// Nothing in the document changes, but the Gradient tool's gradient is the clicked one.
fn assert_tool_only(s: &mut Session) {
    let (steps, layers) = (past(s), layer_count(s));
    click(s, "Green_01");
    assert_eq!(s.presets().gradient.name, "Green_01");
    assert_eq!((past(s), layer_count(s)), (steps, layers));
}

#[test]
fn a_click_with_a_pixel_layer_active_adds_one_clipped_fill_layer_above_it() {
    let mut s = session();
    let pixel = new_layer(&mut s);
    let steps = past(&s);
    let r = click(&mut s, "Red_01");
    assert_eq!(past(&s), steps + 1, "one history step");
    assert_eq!(last_step(&s).as_deref(), Some("New Gradient Fill Layer"));
    let doc = &s.active().unwrap().doc;
    let id = active(&s);
    assert_ne!(id, pixel);
    assert_eq!(r["layer"], json!(id.0));
    let order: Vec<LayerId> = doc.layers.iter().map(|l| l.id).collect();
    let (below, above) = (order.iter().position(|&l| l == pixel).unwrap(), order.iter().position(|&l| l == id).unwrap());
    assert_eq!(above, below + 1, "directly above the pixel layer");
    let layer = doc.layer(id).unwrap();
    assert!(layer.clipped);
    let LayerContent::Fill(Fill::Gradient { angle, style, dither, align, .. }) = &layer.content else { panic!("not a gradient fill") };
    assert_eq!((*angle, *style, *dither, *align), (90.0, GradientStyle::Linear, true, false));
    assert_eq!(s.presets().gradient.name, "Red_01");
}

#[test]
fn a_click_with_a_selection_masks_the_new_fill_layer_with_it() {
    let mut s = session();
    new_layer(&mut s);
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 8, "height": 8})).unwrap();
    click(&mut s, "Red_01");
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(active(&s)).unwrap().mask.is_some());
}

#[test]
fn a_click_with_a_group_active_adds_the_clipped_fill_layer_above_the_group() {
    let mut s = session();
    new_layer(&mut s);
    s.execute("layer.new.group", json!({})).unwrap();
    let group = active(&s);
    click(&mut s, "Red_01");
    assert_eq!(last_step(&s).as_deref(), Some("New Gradient Fill Layer"));
    let doc = &s.active().unwrap().doc;
    let id = active(&s);
    let order: Vec<LayerId> = doc.layers.iter().map(|l| l.id).collect();
    assert_eq!(order.iter().position(|&l| l == id), order.iter().position(|&l| l == group).map(|i| i + 1));
    assert!(doc.layer(id).unwrap().clipped);
}

#[test]
fn a_click_with_a_gradient_fill_layer_active_replaces_its_gradient_in_one_step() {
    let mut s = session();
    new_layer(&mut s);
    click(&mut s, "Red_01");
    let fill = active(&s);
    let (steps, layers) = (past(&s), layer_count(&s));
    click(&mut s, "Green_01");
    assert_eq!((past(&s), layer_count(&s)), (steps + 1, layers));
    assert_eq!(last_step(&s).as_deref(), Some("Change gradient preset"));
    assert_eq!(active(&s), fill);
}

#[test]
fn a_click_with_the_background_active_changes_nothing_in_the_document() {
    let mut s = session();
    assert!(s.active().unwrap().doc.is_background(active(&s)));
    assert_tool_only(&mut s);
}

#[test]
fn a_click_with_a_shape_or_type_layer_active_changes_nothing_in_the_document() {
    let mut s = session();
    s.execute("shape.create", json!({"rect": [8, 8, 40, 30], "fill": "#336699"})).unwrap();
    assert_tool_only(&mut s);
    s.execute("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap();
    assert_tool_only(&mut s);
}

#[test]
fn a_click_with_a_fully_locked_layer_active_changes_nothing_in_the_document() {
    let mut s = session();
    new_layer(&mut s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert_tool_only(&mut s);
}

#[test]
fn a_click_without_a_document_only_sets_the_tool_gradient() {
    let mut s = crate::session();
    click(&mut s, "Green_01");
    assert_eq!(s.presets().gradient.name, "Green_01");
}

#[test]
fn a_click_with_apply_to_layer_off_only_sets_the_tool_gradient() {
    let mut s = session();
    new_layer(&mut s);
    let (steps, layers) = (past(&s), layer_count(&s));
    s.execute("gradient.presets.select", json!({"preset": "Green_01", "applyToLayer": false})).unwrap();
    assert_eq!((past(&s), layer_count(&s)), (steps, layers));
}

fn session_32() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": 32})).unwrap();
    s
}

/// 32-bit documents were not measured: a click keeps the earlier behaviour, so a pixel layer
/// leaves only the Gradient tool's gradient changed.
#[test]
fn a_click_with_a_pixel_layer_active_in_a_32_bit_document_only_sets_the_tool_gradient() {
    let mut s = session_32();
    new_layer(&mut s);
    assert_tool_only(&mut s);
}

/// ... and a selected Gradient Fill layer or shape is changed the way it was before.
#[test]
fn a_click_in_a_32_bit_document_keeps_the_earlier_effect_on_a_shape() {
    let mut s = session_32();
    s.execute("shape.create", json!({"rect": [8, 8, 40, 30], "fill": "#336699"})).unwrap();
    let steps = past(&s);
    click(&mut s, "Green_01");
    assert_eq!(past(&s), steps + 1, "the shape takes the gradient");
    assert_eq!(last_step(&s).as_deref(), Some("Edit Shape"));
}

/// #32956: the Next Gradient Preset key walks the presets on the layer, past two that look the same with the default
/// colours, and leaves the Gradient tool's gradient alone.
#[test]
fn next_preset_steps_the_active_gradient_layer_only() {
    let mut s = session();
    new_layer(&mut s);
    let steps = past(&s);
    s.execute("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(past(&s), steps, "a pixel layer: nothing changes");
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    let tool = s.presets().gradient.clone();
    let order: Vec<String> = s.presets().gradients.iter().flat_map(|g| g.all_items()).map(|g| g.name.clone()).collect();
    assert_eq!(tool.name, order[0]);
    let content = |s: &Session| s.active().unwrap().doc.layer(active(s)).unwrap().content.clone();
    for name in &order[1..5] {
        let (steps, before) = (past(&s), content(&s));
        let r = s.execute("gradient.fill.nextPreset", json!({})).unwrap();
        assert_eq!(r["preset"], json!(name));
        assert_ne!(content(&s), before, "the layer takes {name}");
        assert_eq!((past(&s), last_step(&s).as_deref()), (steps + 1, Some("Change gradient preset")));
    }
    assert_eq!(s.presets().gradient, tool);
}

/// #32956: "Foreground to Background" and "Black, White" look the same with the default colours. The step still starts
/// from the one the layer has, after an undo, a click in the panel, a step on another layer and a colour change.
#[test]
fn next_preset_tells_look_alike_presets_apart() {
    let mut s = session();
    let next = |s: &mut Session| s.execute("gradient.fill.nextPreset", json!({})).unwrap()["preset"].as_str().unwrap().to_string();
    let draw = |s: &mut Session| {
        s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
        active(s)
    };
    let order: Vec<String> = s.presets().gradients.iter().flat_map(|g| g.all_items()).map(|g| g.name.clone()).collect();
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    let first = draw(&mut s);
    for name in &order[1..=twin + 1] {
        assert_eq!(&next(&mut s), name);
    }
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(next(&mut s), order[twin + 1], "undone to the second twin");
    for _ in 0..=twin {
        s.execute("edit.undo", json!({})).unwrap();
    }
    assert_eq!(next(&mut s), order[1], "undone to the first twin");
    click(&mut s, &order[twin]);
    click(&mut s, &order[0]);
    assert_eq!(next(&mut s), order[1], "clicked the first twin");
    click(&mut s, &order[twin]);
    s.presets_mut().gradient = crate::presets::gradients::GradientPreset::foreground_to_background();
    draw(&mut s);
    s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    assert_eq!(next(&mut s), order[1], "drawn with other colours than now");
    s.execute("layer.select", json!({"layer": first.0})).unwrap();
    assert_eq!(next(&mut s), order[twin + 1], "the first layer still has the second twin");
}

/// #32956: the last preset and a fully locked layer stay as they are.
#[test]
fn next_preset_stops_at_the_last_preset_and_at_a_full_lock() {
    let mut s = session();
    let last = s.presets().gradients.iter().flat_map(|g| g.all_items()).last().unwrap().clone();
    s.presets_mut().gradient = last;
    let id = LayerId(s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap()["layer"].as_u64().unwrap());
    let steps = past(&s);
    s.execute("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(past(&s), steps, "the last preset");
    s.presets_mut().gradient = crate::presets::gradients::GradientPreset::foreground_to_background();
    s.execute("gradient.presets.select", json!({"preset": "Black, White"})).unwrap();
    s.execute("layer.setProps", json!({"layer": id.0, "locks": {"all": true}})).unwrap();
    let steps = past(&s);
    s.execute("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(past(&s), steps, "a full lock");
}

fn order(s: &Session) -> Vec<String> {
    s.presets().gradients.iter().flat_map(|g| g.all_items()).map(|g| g.name.clone()).collect()
}

fn step(s: &mut Session) -> String {
    s.execute("gradient.fill.nextPreset", json!({})).unwrap()["preset"].as_str().unwrap().to_string()
}

/// #32956: a copy of a layer has no note. Its preset is found by its stops in the forms a layer holds them: a drawn
/// Smooth gradient of a CMYK document keeps its source stops in RGB, and a transparent preset dropped on the canvas
/// merges its transparency into the colours' alpha.
#[test]
fn next_preset_finds_the_preset_of_a_copied_layer_in_a_cmyk_document() {
    for mode in ["cmyk", "grayscale", "lab"] {
        for (preset, drop) in [("Blue_01", false), ("Foreground to Transparent", true)] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 64, "height": 48, "mode": mode, "background": "white"})).unwrap();
            let order = order(&s);
            let at = order.iter().position(|n| n == preset).unwrap();
            s.execute("gradient.presets.select", json!({"preset": preset, "applyToLayer": false})).unwrap();
            if drop {
                s.execute("gradient.presets.apply", json!({"preset": preset})).unwrap();
            } else {
                s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
            }
            s.execute("gradient.presets.select", json!({"preset": "Green_01", "applyToLayer": false})).unwrap();
            s.execute("layer.duplicate", json!({})).unwrap();
            assert_eq!(step(&mut s), order[at + 1], "{mode}, {preset}: the copy steps from its own preset, not the tool's");
        }
    }
}

/// #32956: a Grayscale layer made before the document's tones (#32936) holds its preset's colours themselves, as they
/// are or converted to gray. A copy of it, which has no note, still steps from its own preset.
#[test]
fn next_preset_finds_the_preset_of_a_grayscale_layer_made_before_the_document_tones() {
    for convert in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48, "mode": "grayscale", "background": "white"})).unwrap();
        let order = order(&s);
        let at = order.iter().position(|n| n == "Blue_01").unwrap();
        s.execute("gradient.presets.select", json!({"preset": "Blue_01", "applyToLayer": false})).unwrap();
        let id = LayerId(s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap()["layer"].as_u64().unwrap());
        let (fg, bg) = (s.tools.foreground, s.tools.background);
        let (colors, _) = s.presets().gradient.fill_stops(fg, bg);
        let old: Vec<_> = colors.into_iter().map(|(t, c)| (t, if convert { c.in_mode(photocraft_color::ColorMode::Grayscale) } else { c })).collect();
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        let Some(LayerContent::Fill(Fill::Gradient { stops, interpolation, .. })) = doc.layer_mut(id).map(|l| &mut l.content) else {
            panic!("a Gradient Fill layer")
        };
        assert_ne!(*stops, old, "converted: {convert}: the tones change the preset's colours");
        *stops = old;
        *interpolation = None;
        s.execute("gradient.presets.select", json!({"preset": "Green_01", "applyToLayer": false})).unwrap();
        s.execute("layer.duplicate", json!({})).unwrap();
        assert_eq!(step(&mut s), order[at + 1], "converted: {convert}: the copy steps from its own preset");
    }
}

/// #32956: the Legacy Gradients group holds copies of three Basics presets. After a click on the copy the step goes on
/// in its group, for a click, a drop on a layer and a drop on the canvas.
#[test]
fn next_preset_continues_from_the_copy_in_the_legacy_group() {
    let path = json!(["Legacy Gradients", "Legacy Default Gradients", "Black, White"]);
    let mut s = session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    s.execute("gradient.presets.select", json!({"preset": "Black, White", "presetPath": path})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "a click");
    s.execute("gradient.presets.apply", json!({"preset": "Black, White", "presetPath": path, "layer": active(&s).0})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "a drop on the layer");
    s.execute("gradient.presets.apply", json!({"preset": "Black, White", "presetPath": path})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "a drop on the canvas");
}

/// #32956: a layer keeps its preset when History trims the state it got it in.
#[test]
fn next_preset_keeps_the_preset_of_a_layer_whose_history_state_is_trimmed() {
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    let id = LayerId(s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("gradient.presets.select", json!({"preset": &order[twin], "applyToLayer": false})).unwrap();
    s.active_mut().unwrap().history.max_states = 3;
    for _ in 0..4 {
        new_layer(&mut s);
    }
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    assert_eq!(step(&mut s), order[1], "the layer still has the first preset");
}

/// #32956: a pending floating selection stays when the key changes nothing.
#[test]
fn next_preset_that_changes_nothing_leaves_a_floating_selection_floating() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    let steps = past(&s);
    let r = s.execute("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(r, json!({"unchanged": true}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    assert_eq!(past(&s), steps);
}

/// #32956: the step follows the panel's order, which sorts a group's presets by their folders.
#[test]
fn next_preset_follows_the_panels_folder_order() {
    use crate::presets::{Group, gradients::GradientPreset};
    let mut s = session();
    let preset = |name: &str, folder: &[&str], color: &str| {
        let mut g = GradientPreset::new(name, &[color, "#ffffff"]);
        g.folder = folder.iter().map(|f| f.to_string()).collect();
        g
    };
    s.presets_mut().gradients.push(Group::new("Sky", vec![preset("Dawn Glow", &["Dawn"], "#ff8800"), preset("Plain Sky", &[], "#0088ff")]));
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    s.execute("gradient.presets.select", json!({"preset": "Plain Sky"})).unwrap();
    assert_eq!(step(&mut s), "Dawn Glow", "the panel shows the preset without a folder first");
}

/// Draws a layer with "Foreground to Background", gives it the look-alike "Black, White" with `give`, and undoes that.
/// Returns the layer, the library's preset names, and the position of the twin in them.
fn layer_after_undone_twin(s: &mut Session, give: impl Fn(&mut Session, &str)) -> (LayerId, Vec<String>, usize) {
    let order = order(s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    let id = LayerId(s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap()["layer"].as_u64().unwrap());
    give(s, &order[twin]);
    s.execute("edit.undo", json!({})).unwrap();
    (id, order, twin)
}

/// #32956: an edit after an undo does not bring back the preset the undo took off, with History's non-linear option
/// (which moves the undone state before the new one) and without it, also once Clear History took the older rows off.
#[test]
fn next_preset_ignores_a_preset_an_undo_took_off() {
    for (non_linear, clear) in [(true, false), (false, true), (true, true)] {
        let mut s = session();
        s.active_mut().unwrap().history.non_linear = non_linear;
        let (id, order, _) = layer_after_undone_twin(&mut s, |s, name| {
            click(s, name);
        });
        s.execute("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
        if clear {
            assert!(s.active_mut().unwrap().history.clear_states());
        }
        assert_eq!(step(&mut s), order[1], "non-linear {non_linear}, cleared {clear}: the layer has the first preset");
    }
}

/// #32956: a layer keeps its preset when History trims the state it got it in, also while an older state is the
/// History Brush's source, which History then keeps in front of the states it trims.
#[test]
fn next_preset_keeps_the_preset_of_a_trimmed_state_behind_a_pinned_source() {
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    assert!(s.active_mut().unwrap().history.set_brush_source(0) || s.active().unwrap().history.past_len() == 0);
    let id = LayerId(s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("gradient.presets.select", json!({"preset": &order[twin], "applyToLayer": false})).unwrap();
    s.active_mut().unwrap().history.max_states = 3;
    for _ in 0..4 {
        new_layer(&mut s);
    }
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    assert_eq!(step(&mut s), order[1], "the layer still has the first preset");
}

/// #32956: the step follows the folders as the user ordered them in the panel (`groupOrder`), also past the library's
/// last group.
#[test]
fn next_preset_follows_the_panels_group_order() {
    let mut s = session();
    let groups: Vec<Vec<String>> = s.presets().gradients.iter().map(crate::presets::gradients::panel_names).collect();
    let last = groups.len() - 1;
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    // The second group first, the first after it, the others as they are.
    let mut moved: Vec<usize> = vec![1, 0];
    moved.extend(2..groups.len());
    click(&mut s, groups[1].last().unwrap());
    let r = s.execute("gradient.fill.nextPreset", json!({"groupOrder": moved})).unwrap();
    assert_eq!(r["preset"], json!(groups[0][0]), "the first group now follows the second");
    // The last group first: its last preset is followed by the next group's first, where it was the last of the library.
    let mut first_last: Vec<usize> = vec![last];
    first_last.extend(0..last);
    click(&mut s, groups[last].last().unwrap());
    let steps = past(&s);
    s.execute("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(past(&s), steps, "in library order nothing follows the last preset");
    let r = s.execute("gradient.fill.nextPreset", json!({"groupOrder": first_last})).unwrap();
    assert_eq!(r["preset"], json!(groups[0][0]));
}

fn legacy_black_white() -> serde_json::Value {
    json!(["Legacy Gradients", "Legacy Default Gradients", "Black, White"])
}

/// #32956: a preset chosen for the tool alone keeps its row for the layers drawn with it, so the step after the Legacy
/// "Black, White" is the Legacy group's next preset, not the one after the equal Basics preset.
#[test]
fn next_preset_continues_from_the_row_selected_for_the_tool() {
    let mut s = session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.presets.select", json!({"preset": "Black, White", "presetPath": legacy_black_white(), "applyToLayer": false})).unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    assert_eq!(step(&mut s), "Spectrum");
    // Another gradient for the tool leaves the row to the preset it names.
    s.execute("gradient.presets.select", json!({"preset": "Black, White", "applyToLayer": false})).unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    assert_eq!(step(&mut s), "Blue_01", "the Basics copy");
}

/// #32956: a note keeps its row when the library changes: deleting a group before the preset's moves its position.
#[test]
fn next_preset_keeps_the_row_when_a_group_before_it_is_deleted() {
    let mut s = session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    s.execute("gradient.presets.select", json!({"preset": "Black, White", "presetPath": legacy_black_white()})).unwrap();
    s.execute("gradient.presets.edit", json!({"action": "deleteGroup", "group": "Blues"})).unwrap();
    assert_eq!(step(&mut s), "Spectrum");
}

/// #32956: an Action that gives a layer a preset folds into one history state, which keeps the preset it gave over
/// an older note of the layer.
#[test]
fn next_preset_follows_a_preset_an_action_gave() {
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    let id = LayerId(s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap()["layer"].as_u64().unwrap());
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    s.execute("actions.record", json!({"name": "Twin"})).unwrap();
    click(&mut s, &order[twin]);
    s.execute("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = past(&s);
    for _ in 0..2 {
        s.execute("edit.undo", json!({})).unwrap();
    }
    assert!(past(&s) < steps);
    let played = s.execute("actions.play", json!({"action": "Twin"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(step(&mut s), order[twin + 1], "the layer has the preset the action gave");
}

/// #32956: a note keeps its row when an edit renames its preset or its group, or moves the preset, instead of
/// the step going on from the equal Basics preset.
#[test]
fn next_preset_keeps_the_row_when_its_preset_or_group_is_renamed_or_moved() {
    let legacy = || {
        let mut s = session();
        s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
        s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
        s.execute("gradient.presets.select", json!({"preset": "Black, White", "presetPath": legacy_black_white()})).unwrap();
        s
    };
    let mut s = legacy();
    s.execute("gradient.presets.edit", json!({"action": "renameGroup", "group": "Legacy Gradients", "name": "Old Gradients"})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "the top group renamed");

    let mut s = legacy();
    s.execute("gradient.presets.edit", json!({"action": "renameGroup", "parent": "Legacy Gradients", "group": "Legacy Default Gradients", "name": "Defaults"}))
        .unwrap();
    assert_eq!(step(&mut s), "Spectrum", "the subgroup renamed");

    let mut s = legacy();
    let path = json!(["Legacy Gradients", "Legacy Default Gradients", "Black, White"]);
    s.execute("gradient.presets.edit", json!({"action": "rename", "preset": "Black, White", "presetPath": path, "name": "Mono"})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "the preset renamed");

    let mut s = legacy();
    let before = s.presets().gradients.iter().map(crate::presets::gradients::panel_names).collect::<Vec<_>>().concat();
    s.execute("gradient.presets.edit", json!({"action": "move", "preset": "Black, White", "presetPath": legacy_black_white(), "to": "Metals"})).unwrap();
    let groups = &s.presets().gradients;
    let flat: Vec<String> = groups.iter().map(crate::presets::gradients::panel_names).collect::<Vec<_>>().concat();
    assert_eq!(flat.len(), before.len());
    let top = groups.iter().position(|g| g.subgroups.iter().any(|sub| sub.name == "Metals")).expect("a Metals subgroup");
    let metals = groups[top].subgroups.iter().position(|sub| sub.name == "Metals").unwrap();
    let ahead: usize = groups[..top].iter().map(|g| crate::presets::gradients::panel_names(g).len()).sum::<usize>()
        + groups[top].subgroups[..=metals].iter().map(|sub| crate::presets::gradients::panel_names(sub).len()).sum::<usize>();
    let expected = flat.get(ahead).cloned();
    assert_ne!(expected.as_deref(), Some("Blue_01"));
    let r = s.execute("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(r.get("preset").and_then(|p| p.as_str()).map(str::to_string), expected, "the moved preset");
}

/// #32956: with the Legacy group appended twice (two groups of one name), the step goes from the last preset of the
/// first into the second and on to its end, instead of starting over in the first.
#[test]
fn next_preset_walks_on_through_two_groups_of_the_same_name() {
    let mut s = session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    let names: Vec<Vec<String>> = s.presets().gradients.iter().map(crate::presets::gradients::panel_names).collect();
    let (first, second) = {
        let at: Vec<usize> = s.presets().gradients.iter().enumerate().filter(|(_, g)| g.name == "Legacy Gradients").map(|(i, _)| i).collect();
        assert_eq!(at.len(), 2);
        (at[0], at[1])
    };
    assert_eq!(second, names.len() - 1, "the second copy is the last group");
    let last_of_first = names[first].last().unwrap().clone();
    s.execute("gradient.presets.select", json!({"preset": last_of_first, "group": "Legacy Gradients"})).unwrap();
    for name in &names[second] {
        assert_eq!(&step(&mut s), name, "{name}");
    }
    let steps = past(&s);
    assert_eq!(s.execute("gradient.fill.nextPreset", json!({})).unwrap(), json!({"unchanged": true}), "the end of the library");
    assert_eq!(past(&s), steps);
}

/// #32956: renaming the first of two groups of one name takes the notes of its presets along, not those of the second.
#[test]
fn next_preset_keeps_the_copy_when_the_first_of_two_same_named_groups_is_renamed() {
    let mut s = session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    s.execute("gradient.presets.select", json!({"preset": "Black, White", "presetPath": legacy_black_white()})).unwrap();
    s.execute("gradient.presets.edit", json!({"action": "renameGroup", "group": "Legacy Gradients", "name": "Old Legacy"})).unwrap();
    assert_eq!(step(&mut s), "Spectrum");
    let groups = &s.presets().gradients;
    assert!(groups.iter().any(|g| g.name == "Old Legacy") && groups.iter().any(|g| g.name == "Legacy Gradients"));
}

/// #32956: a preset the task bar's picker sets through `gradient.fill.set` is noted like a click in the panel, so the
/// step starts from it and not from the look-alike the layer was drawn with.
#[test]
fn next_preset_follows_a_preset_set_with_its_stops_and_name() {
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    let stops = json!([[0, "#000000"], [1, "#ffffff"]]);
    s.execute("gradient.fill.set", json!({"stops": stops, "preset": &order[twin], "presetPath": [&order[twin]]})).unwrap();
    assert_eq!(step(&mut s), order[twin + 1], "the layer has the preset the task bar set");
    // A name that is no preset notes nothing.
    let mut s = session();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    s.execute("gradient.fill.set", json!({"stops": stops, "preset": "No such preset"})).unwrap();
    assert_eq!(step(&mut s), order[1]);
}

/// #32956: selecting a snapshot gives the layers the snapshot's gradients; the presets noted after the snapshot was
/// taken say nothing about them, and an undo of the selection brings the notes back.
#[test]
fn next_preset_forgets_the_notes_of_the_states_a_snapshot_replaced() {
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    let snapshot = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    for name in &order[1..=twin] {
        assert_eq!(&step(&mut s), name);
    }
    s.execute("history.selectSnapshot", json!({"snapshot": snapshot})).unwrap();
    assert_eq!(step(&mut s), order[1], "the layer is the first preset again");
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(step(&mut s), order[twin + 1], "undone to the second twin");
}

/// #32956: an Action that sets a look-alike preset and leaves the document as it was keeps the preset it gave.
#[test]
fn next_preset_follows_a_preset_an_action_gave_that_left_the_document_as_it_was() {
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    // The layer holds what the twin gives it too: a click resets Photoshop's interpolation, so the action changes nothing.
    click(&mut s, &order[0]);
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    s.execute("actions.record", json!({"name": "Twin"})).unwrap();
    click(&mut s, &order[twin]);
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let played = s.execute("actions.play", json!({"action": "Twin"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(s.active().unwrap().doc, before, "the action left the document as it was");
    assert_eq!(step(&mut s), order[twin + 1], "the layer has the preset the action gave");
}

/// #32956: a plan the dispatcher made before it dropped a floating selection is the step the call takes, whatever the
/// notes say after the drop; a plan an earlier call left is not taken.
#[test]
fn next_preset_takes_the_step_planned_before_a_floating_selection_dropped() {
    use crate::presets::gradients::{GivenPresets, plan_next_preset_before_drop as plan};
    // The call as the dispatcher's drop leaves it: `next_preset` itself, after the plan.
    let next = |s: &mut Session| super::next_preset(s, &json!({})).unwrap()["preset"].as_str().unwrap().to_string();
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    let id = LayerId(s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap()["layer"].as_u64().unwrap());
    click(&mut s, &order[twin]);
    let doc = s.active().unwrap().doc.id;
    assert!(plan(&mut s, &json!({}), true).unwrap());
    // The note the plan started from is gone, as when the drop's state cuts History's chain short.
    s.slot_or_default_mut::<GivenPresets>().forget_doc(doc);
    s.presets_mut().gradient = crate::presets::gradients::GradientPreset::foreground_to_background();
    assert_eq!(next(&mut s), order[twin + 1], "the planned step");
    assert_eq!(next(&mut s), order[twin + 2], "the plan was used up");
    click(&mut s, &order[0]);
    assert!(plan(&mut s, &json!({}), true).unwrap());
    assert!(plan(&mut s, &json!({}), false).unwrap());
    s.execute("gradient.presets.apply", json!({"preset": &order[2], "layer": id.0})).unwrap();
    assert_eq!(next(&mut s), order[3], "no plan is left from the call before");
}

/// #32956: with the Legacy group appended twice and a preset deleted from the first copy, the step goes from the first
/// copy into the second and walks it as it is, its presets keeping their rows.
#[test]
fn next_preset_walks_the_second_copy_of_a_group_after_a_preset_is_deleted_from_the_first() {
    let mut s = session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    let path = json!(["Legacy Gradients", "Legacy Default Gradients", "Foreground to Transparent"]);
    s.execute("gradient.presets.edit", json!({"action": "delete", "preset": "Foreground to Transparent", "presetPath": path})).unwrap();
    let at: Vec<usize> = s.presets().gradients.iter().enumerate().filter(|(_, g)| g.name == "Legacy Gradients").map(|(i, _)| i).collect();
    assert_eq!(at.len(), 2);
    let names: Vec<Vec<String>> = at.iter().map(|i| crate::presets::gradients::panel_names(&s.presets().gradients[*i])).collect();
    assert_eq!(names[0].len() + 1, names[1].len(), "only the first copy lost the preset");
    s.execute("gradient.presets.select", json!({"preset": names[0].last().unwrap(), "group": "Legacy Gradients"})).unwrap();
    for name in &names[1] {
        assert_eq!(&step(&mut s), name, "{name}");
    }
}

/// #32956: deleting a preset drops the rows noted for it, and a library edit keeps those of the others.
#[test]
fn next_preset_drops_the_rows_of_a_deleted_preset_only() {
    use super::{GivenPresets, ToolRow};
    let mut s = session();
    let order = order(&s);
    let twin = order.iter().position(|n| n == "Black, White").unwrap();
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    click(&mut s, &order[twin]);
    let noted =
        |s: &Session| s.slot_or_default::<GivenPresets>().0.last().is_some_and(|given| given.row.is_some()) && s.slot_or_default::<ToolRow>().0.is_some();
    assert!(noted(&s));
    s.execute("gradient.presets.edit", json!({"action": "delete", "preset": &order[1], "presetPath": [&order[1]]})).unwrap();
    assert!(noted(&s), "the preset before it was deleted: its row stays");
    assert_eq!(step(&mut s), order[twin + 1]);
    click(&mut s, &order[twin]);
    s.execute("gradient.presets.edit", json!({"action": "delete", "preset": &order[twin], "presetPath": [&order[twin]]})).unwrap();
    assert!(!noted(&s), "its preset was deleted: the rows go");
}

/// #32956: the default library appended once more has groups of other names and presets of the same ones. A row path
/// of the group and the name reaches the copy picked, so the step from the last preset of the appended library stops
/// there instead of going on from the original one.
#[test]
fn next_preset_stops_at_the_last_preset_of_an_appended_default_library() {
    let mut s = session();
    s.execute("gradient.presets.reset", json!({"append": true})).unwrap();
    let appended = s.presets().gradients.last().unwrap().name.clone();
    assert_ne!(appended, "Neutrals", "the appended group has a name of its own");
    let path = json!([appended, "Sand_02"]);
    let drawn = |s: &mut Session| {
        s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    };
    s.execute("gradient.presets.select", json!({"preset": "Sand_02", "presetPath": path, "applyToLayer": false})).unwrap();
    drawn(&mut s);
    assert_eq!(s.execute("gradient.fill.nextPreset", json!({})).unwrap(), json!({"unchanged": true}), "a layer drawn with the appended copy");

    // The task bar's picker sets the preset with its stops and the same path.
    let mut s = session();
    s.execute("gradient.presets.reset", json!({"append": true})).unwrap();
    drawn(&mut s);
    let stops = json!([[0, "#a89070"], [0.5, "#d4c4a8"], [1, "#f0e6d2"]]);
    s.execute("gradient.fill.set", json!({"stops": stops, "preset": "Sand_02", "presetPath": path})).unwrap();
    assert_eq!(s.execute("gradient.fill.nextPreset", json!({})).unwrap(), json!({"unchanged": true}), "a layer set to the appended copy");

    // A path that names no group of the preset is refused, and one with the original group reaches the original copy.
    assert!(s.execute("gradient.presets.select", json!({"preset": "Sand_02", "presetPath": ["No such group", "Sand_02"]})).is_err());
    s.execute("gradient.presets.select", json!({"preset": "Sand_02", "presetPath": ["Neutrals", "Sand_02"], "applyToLayer": false})).unwrap();
    drawn(&mut s);
    assert_eq!(step(&mut s), order(&s)[order(&s).iter().position(|n| n == "Sand_02").unwrap() + 1], "the original copy goes on into the appended library");
}

/// #32956: a command that takes the current gradient (no `preset`, no `stops`) keeps the row the tool's gradient was
/// selected from, for the layer it makes or changes and for the tool. (Explicit stops have no row, and the step finds
/// them by their stops.)
#[test]
fn next_preset_continues_from_the_tool_row_for_a_command_that_uses_the_current_gradient() {
    let legacy = || {
        let mut s = session();
        s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
        s.execute("gradient.presets.select", json!({"preset": "Black, White", "presetPath": legacy_black_white(), "applyToLayer": false})).unwrap();
        s
    };
    // Apply makes a layer.
    let mut s = legacy();
    s.execute("gradient.presets.apply", json!({})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "a layer applied with the current gradient");

    // Select changes the active Gradient Fill layer, and the tool keeps its row for the next layer.
    let mut s = legacy();
    s.execute("gradient.fill.create", json!({"gradient": "Sand_02", "from": [6, 24], "to": [58, 24]})).unwrap();
    s.execute("gradient.presets.select", json!({})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "a layer changed to the current gradient");
    s.execute("gradient.fill.create", json!({"from": [6, 24], "to": [58, 24]})).unwrap();
    assert_eq!(step(&mut s), "Spectrum", "the tool kept its row");
}

/// #32956: an explicit transparency makes the layer a gradient of its own, which is no preset of the library: the step
/// starts from the layer's stops, falling back to the tool's gradient. A transparency that leaves the ramp as it is
/// keeps the preset.
#[test]
fn next_preset_does_not_take_a_layer_with_its_own_transparency_for_the_named_preset() {
    let mut s = session();
    let order = order(&s);
    let last = order.last().unwrap().clone();
    let draw = |s: &mut Session, transparency: serde_json::Value| {
        s.execute("gradient.fill.create", json!({"gradient": last, "transparency": transparency, "from": [6, 24], "to": [58, 24]})).unwrap();
    };
    draw(&mut s, json!([[0, 100], [1, 37]]));
    assert_eq!(step(&mut s), order[1], "a changed ramp steps from the tool's gradient, not from the last preset");

    let mut s = session();
    draw(&mut s, json!([[0, 100], [1, 100]]));
    assert_eq!(s.execute("gradient.fill.nextPreset", json!({})).unwrap(), json!({"unchanged": true}), "an opaque override leaves the preset as it was");
}
