//! #32282: Tree's custom leaf and branch colours start at the reference swatches
//! (`107, 130, 59` for leaves and `138, 128, 99` for branches), start greyed
//! under unchecked boxes, recolour the tree at once when ticked without waiting
//! on `Default Leaves`, and keep legacy command/action colour calls unchanged.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use craft::color_ui::ui::ColorPickerDialog;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};

use crate::PhotocraftApp;

const CMD: &str = "filter.render.tree";
const LEAF_HEX: &str = "#6b823b";
const BRANCH_HEX: &str = "#8a8063";

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 96, "height": 96})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

fn open_in_harness(h: &mut Harness<'_, Box<PhotocraftApp>>) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, CMD, json!({})).unwrap();
    h.run_steps(4);
    h.state().framework.dialogs.stack().top().expect("Tree dialog opens")
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

fn rgb_bytes(fields: &Value, key: &str) -> Vec<u32> {
    fields.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).map(|c| (c * 255.0).round() as u32).collect()
}

fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 96, 96))
}

fn drawn(params: Value) -> Vec<f32> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 96})).unwrap();
    app.run(CMD, params).unwrap();
    pixels(&app)
}

#[test]
fn tree_custom_color_checkboxes_start_off_and_grey_reference_swatches() {
    let mut h = harness();
    let id = open_in_harness(&mut h);

    let values = serde_json::to_value(fields_of(h.state(), id)).unwrap();
    assert_eq!(rgb_bytes(&values, "leavesColor"), vec![107, 130, 59]);
    assert_eq!(rgb_bytes(&values, "branchesColor"), vec![138, 128, 99]);
    assert_eq!(values.get("defaultLeaves").and_then(Value::as_bool), Some(true));
    assert_eq!(values.get("customLeavesColor").and_then(Value::as_bool), Some(false));
    assert_eq!(values.get("customBranchColor").and_then(Value::as_bool), Some(false));

    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Default Leaves").accesskit_node().toggled(), Some(Toggled::True));
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Custom Leaves Color").accesskit_node().toggled(), Some(Toggled::False));
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Custom Branch Color").accesskit_node().toggled(), Some(Toggled::False));

    assert!(h.get_by_role_and_label(Role::ColorWell, "Leaves Color").accesskit_node().is_disabled());
    assert!(h.get_by_role_and_label(Role::ColorWell, "Branches Color").accesskit_node().is_disabled());
    // Default Leaves decides nothing yet, so it is greyed too.
    assert!(h.get_by_role_and_label(Role::CheckBox, "Default Leaves").accesskit_node().is_disabled());

    // Enabling leaves swatch enables only that swatch and opens the Color Picker on 107, 130, 59.
    h.get_by_role_and_label(Role::CheckBox, "Custom Leaves Color").click();
    h.run_steps(3);
    assert!(!h.get_by_role_and_label(Role::ColorWell, "Leaves Color").accesskit_node().is_disabled());
    assert!(h.get_by_role_and_label(Role::ColorWell, "Branches Color").accesskit_node().is_disabled());

    h.get_by_role_and_label(Role::ColorWell, "Leaves Color").click();
    h.run_steps(4);
    let picker = crate::color_picker_ui::top(h.state()).expect("enabled Leaves Color opens Color Picker");
    let picked = h.state().framework.dialogs.get_by_id::<ColorPickerDialog>(picker).and_then(ColorPickerDialog::current).expect("picker color");
    let picked_bytes = [picked.color.r, picked.color.g, picked.color.b].map(|c| (c * 255.0).round() as u32);
    assert_eq!(picked_bytes, [107, 130, 59]);
}

#[test]
fn ticking_custom_color_checkbox_recolours_oak_without_picking_and_ignores_default_leaves() {
    let default_oak = drawn(json!({}));

    // Ticking Custom Leaves Color while Default Leaves remains true recolours at once to #6b823b.
    let mut h_leaves = harness();
    let id = open_in_harness(&mut h_leaves);
    let ctx = h_leaves.ctx.clone();
    h_leaves.get_by_role_and_label(Role::CheckBox, "Custom Leaves Color").click();
    h_leaves.run_steps(2);
    crate::dialogs::confirm(h_leaves.state_mut(), &ctx, id).unwrap();
    h_leaves.run_steps(3);
    let custom_leaves_px = pixels(h_leaves.state());
    assert_ne!(custom_leaves_px, default_oak, "ticking Custom Leaves Color recolours Oak without picking");
    assert_eq!(custom_leaves_px, drawn(json!({"customLeavesColor": true, "leavesColor": LEAF_HEX})));

    // Ticking Custom Branch Color recolours at once to #8a8063 (distinct from Oak's bark).
    let mut h_branches = harness();
    let id = open_in_harness(&mut h_branches);
    let ctx = h_branches.ctx.clone();
    h_branches.get_by_role_and_label(Role::CheckBox, "Custom Branch Color").click();
    h_branches.run_steps(2);
    crate::dialogs::confirm(h_branches.state_mut(), &ctx, id).unwrap();
    h_branches.run_steps(3);
    let custom_branches_px = pixels(h_branches.state());
    assert_ne!(custom_branches_px, default_oak, "ticking Custom Branch Color recolours Oak without picking");
    assert_eq!(custom_branches_px, drawn(json!({"customBranchColor": true, "branchesColor": BRANCH_HEX})));

    // Default Leaves alone no longer decides leaf colour.
    assert_eq!(drawn(json!({"defaultLeaves": false})), default_oak);
}

#[test]
fn tree_commands_and_recorded_steps_keep_legacy_color_semantics() {
    let default_oak = drawn(json!({}));
    let red_leaves = drawn(json!({"leavesColor": "#ff0000"}));
    assert_ne!(red_leaves, default_oak);
    assert_eq!(drawn(json!({"leavesColor": [1.0, 0.0, 0.0]})), red_leaves);
    assert_eq!(drawn(json!({"leavesColor": "#ff0000", "defaultLeaves": false})), red_leaves);
    assert_eq!(drawn(json!({"leavesColor": "#ff0000", "customLeavesColor": true, "defaultLeaves": true})), red_leaves);
    assert_eq!(drawn(json!({"leavesColor": "#ff0000", "defaultLeaves": true})), default_oak);
    assert_eq!(drawn(json!({"leavesColor": "#ff0000", "customLeavesColor": false})), default_oak);

    let blue_branches = drawn(json!({"branchesColor": "#0000ff"}));
    assert_ne!(blue_branches, default_oak);
    assert_eq!(drawn(json!({"branchesColor": [0.0, 0.0, 1.0]})), blue_branches);
    assert_eq!(drawn(json!({"branchesColor": "#0000ff", "customBranchColor": true})), blue_branches);
    assert_eq!(drawn(json!({"branchesColor": "#0000ff", "customBranchColor": false})), default_oak);

    assert_eq!(drawn(json!({"leavesColor": "not-a-color", "customLeavesColor": true})), default_oak);
}

/// Record Again on `step`, confirm untouched and return the pixels the document shows.
fn record_again_drawn(step: Value) -> Vec<f32> {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), CMD, &step).unwrap();
    h.run_steps(4);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    pixels(h.state())
}

#[test]
fn record_again_keeps_the_colours_of_recorded_tree_steps() {
    let default_oak = drawn(json!({}));

    // A step the dialog recorded: its swatch key sorts before the flag that enables it.
    let blue = json!({"branchesColor": "#0000ff", "customBranchColor": true});
    assert_ne!(drawn(blue.clone()), default_oak);
    assert_eq!(record_again_drawn(blue.clone()), drawn(blue));
    let red = json!({"leavesColor": "#ff0000", "customLeavesColor": true, "defaultLeaves": true});
    assert_eq!(record_again_drawn(red.clone()), drawn(red));

    // Steps from before the flags existed apply their colours by the engine's rules.
    for legacy in [
        json!({"leavesColor": "#ff0000", "defaultLeaves": false}),
        json!({"leavesColor": "#ff0000"}),
        json!({"branchesColor": "#0000ff"}),
        json!({"leavesColor": "#ff0000", "defaultLeaves": true}),
    ] {
        assert_eq!(record_again_drawn(legacy.clone()), drawn(legacy));
    }

    // A flag a step names off stays off, whatever colour it carries.
    let off = json!({"leavesColor": "#ff0000", "customLeavesColor": false, "branchesColor": "#0000ff", "customBranchColor": false});
    assert_eq!(record_again_drawn(off), default_oak);

    // A swatch the engine drops leaves the colour off, inferred or named on; an absent one leaves a named flag on.
    for invalid in [
        json!({"leavesColor": "not-a-color"}),
        json!({"branchesColor": "not-a-color"}),
        json!({"leavesColor": "not-a-color", "customLeavesColor": true}),
        json!({"branchesColor": "#12345", "customBranchColor": true}),
        json!({"leavesColor": 7, "branchesColor": [1.0, 0.0]}),
    ] {
        assert_eq!(drawn(invalid.clone()), default_oak);
        assert_eq!(record_again_drawn(invalid), default_oak);
    }
    let bare = json!({"customBranchColor": true});
    assert_eq!(record_again_drawn(bare.clone()), drawn(bare));
}
