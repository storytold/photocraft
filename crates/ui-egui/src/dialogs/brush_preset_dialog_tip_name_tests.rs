//! #20184: the New Brush dialog suggests the brush tip's own name plus size and first free number
//! for every brush (non-preset brushes, user presets, defined brushes, and ahead-of-session panel
//! copies), rather than falling back to "Brush N" or using a user preset's name.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::state::Tool;
use crate::{PhotocraftApp, dialogs::brush_preset_dialog};

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(6);
    h
}

fn open_for(h: &mut Harness<'static, Box<PhotocraftApp>>, brush: Option<&photocraft_paint::BrushSettings>) {
    brush_preset_dialog::open(h.state_mut(), brush);
    h.run_steps(6);
}

fn name_field(h: &Harness<'_, Box<PhotocraftApp>>) -> String {
    h.get_by_role_and_label(Role::TextInput, "Name").accesskit_node().value().expect("a name is suggested").to_string()
}

fn cancel(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
}

#[test]
fn non_preset_brush_suggests_tip_name_size_and_number() {
    let mut h = harness();
    assert!(h.state().session.tools.current_preset.is_none(), "fresh session has no current preset");
    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Hard Round 20 1", "default 20 px hard round suggests its tip name, not Brush 1");
    cancel(&mut h);

    h.state_mut().run("tools.setBrush", json!({"reset": true, "size": 13, "hardness": 0.0})).unwrap();
    h.run_steps(2);
    assert!(h.state().session.tools.current_preset.is_none(), "reset brush has no current preset");
    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Soft Round 13 1", "13 px soft round suggests Soft Round 13 1");
    cancel(&mut h);

    h.state_mut().run("tools.setBrush", json!({"brush": {"roundness": 0.6}})).unwrap();
    h.run_steps(2);
    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Soft Elliptical 13 1", "below full roundness the tip is elliptical");
}

#[test]
fn user_preset_suggests_tip_name_not_preset_name() {
    let mut h = harness();
    h.state_mut().run("tools.setBrush", json!({"preset": "Soft Round", "size": 45})).unwrap();
    h.state_mut().run("brush.presets.save", json!({"name": "My soft brush"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset": "Hard Round"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset": "My soft brush"})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("My soft brush"));
    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Soft Round 45 1", "user preset made from Soft Round suggests Soft Round, not the preset name");
    cancel(&mut h);

    h.state_mut().run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    h.state_mut().run("brush.presets.save", json!({"name": "My chalk brush"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset": "Hard Round"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset": "My chalk brush"})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("My chalk brush"));
    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Chalk 40 1", "user preset made from Chalk suggests Chalk, not the preset name");
}

#[test]
fn saving_through_dialog_then_reopening_advances_number_on_tip_name() {
    let mut h = harness();
    h.state_mut().run("tools.setBrush", json!({"preset": "Hard Round", "size": 40})).unwrap();
    h.run_steps(2);
    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Hard Round 40 1");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Hard Round 40 1"));

    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Hard Round 40 2", "reopening after save increments the number on the tip name");
}

#[test]
fn defined_brush_user_preset_keeps_defined_tip_name() {
    let mut h = harness();
    h.state_mut().run("file.new", json!({"width": 100, "height": 100, "background": "#ffffff"})).unwrap();
    h.state_mut().run("paint.stroke", json!({"points": [[30, 50], [70, 50]], "preset": "Hard Round", "size": 20})).unwrap();
    h.state_mut().run("edit.defineBrushPreset", json!({"name": "Leaf Stamp"})).unwrap();
    let size = h.state().session.tools.brush.size.round() as i64;
    h.state_mut().run("brush.presets.save", json!({"name": "My Leaf Variant"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset": "Hard Round"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"preset": "My Leaf Variant"})).unwrap();
    h.run_steps(2);
    open_for(&mut h, None);
    assert_eq!(name_field(&h), format!("Leaf Stamp {size} 1"), "user preset from a defined brush keeps the defined tip name");
}

#[test]
fn dialog_uses_shown_brush_tip_and_size_over_session_brush() {
    let mut h = harness();
    h.state_mut().run("tools.setBrush", json!({"preset": "Hard Round", "size": 40})).unwrap();
    h.run_steps(2);
    let ahead = photocraft_paint::BrushSettings { size: 25.0, hardness: 0.0, ..(*h.state().session.tools.brush).clone() };
    open_for(&mut h, Some(&ahead));
    assert_eq!(name_field(&h), "Soft Round 25 1", "both tip name and size come from the shown brush");
}

#[test]
fn replacing_sampled_tip_with_round_clears_sampled_tip_name() {
    let mut h = harness();
    h.state_mut().run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"tip": "round", "hardness": 0.0, "size": 30})).unwrap();
    h.run_steps(2);
    open_for(&mut h, None);
    assert_eq!(name_field(&h), "Soft Round 30 1", "switching to a round tip clears the sampled tip name");
}

#[test]
fn unnamed_sampled_tip_and_legacy_builtin_bitmap_fallback() {
    let mut h = harness();
    let custom_tip = photocraft_paint::GrayTile::from_fn(8, 8, |x, y| if (x + y) % 2 == 0 { 1.0 } else { 0.0 });
    let custom = photocraft_paint::BrushSettings { tip: photocraft_paint::TipShape::Sampled(custom_tip).into(), size: 32.0, ..Default::default() };
    open_for(&mut h, Some(&custom));
    assert_eq!(name_field(&h), "Sampled Brush 32 1", "unnamed sampled tip suggests Sampled Brush");
    cancel(&mut h);

    let chalk_tip = h.state().session.tools.presets.iter().find(|p| p.name == "Chalk").unwrap().brush.tip.clone();
    let legacy = photocraft_paint::BrushSettings { tip: chalk_tip, size: 40.0, ..Default::default() };
    open_for(&mut h, Some(&legacy));
    assert_eq!(name_field(&h), "Chalk 40 1", "sampled tip matching a built-in resolves to that tip's name");
}

#[test]
fn a_tip_saved_without_a_name_goes_by_the_preset_it_came_with() {
    // A library from before tips kept their names: the defined brush, a variant of it saved through
    // the dialog, and an import that made up a number for its unnamed tip.
    let mut h = harness();
    let stamp = photocraft_paint::GrayTile::from_fn(8, 8, |x, _| if x < 4 { 1.0 } else { 0.0 });
    let import = photocraft_paint::GrayTile::from_fn(8, 8, |_, y| if y < 4 { 1.0 } else { 0.0 });
    let grass = photocraft_paint::GrayTile::from_fn(8, 8, |x, y| if x < y { 1.0 } else { 0.0 });
    let brush = |tip: &photocraft_paint::GrayTile| photocraft_paint::BrushSettings {
        tip: photocraft_paint::TipShape::Sampled(tip.clone()).into(),
        size: 32.0,
        ..Default::default()
    };
    let preset = |name: &str, tip: &photocraft_paint::GrayTile| photocraft_paint::BrushPreset {
        name: name.into(),
        brush: brush(tip),
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    let presets = std::sync::Arc::make_mut(&mut *h.state_mut().session.tools.presets);
    presets.extend([preset("Leaf Stamp 32 1", &stamp), preset("My variant", &stamp), preset("Sampled Brush 3", &import), preset("Grass 2 30", &grass)]);

    open_for(&mut h, Some(&brush(&stamp)));
    assert_eq!(name_field(&h), "Leaf Stamp 32 2", "the first preset with the tip, without its size and number");
    cancel(&mut h);
    open_for(&mut h, Some(&brush(&import)));
    assert_eq!(name_field(&h), "Sampled Brush 32 1", "an import's made-up number is not part of the tip's name");
    cancel(&mut h);
    open_for(&mut h, Some(&brush(&grass)));
    assert_eq!(name_field(&h), "Grass 2 30 32 1", "numbers that aren't the preset's size and number stay");
}

#[test]
fn a_stored_tip_that_is_not_loaded_is_told_apart_by_its_content() {
    use photocraft_paint::{BrushPreset, BrushSettings, GrayTile, TipShape, tile::StoredTile};
    // Two tips that differ in one faint sample, which their previews lose.
    let leaf = GrayTile::from_fn(192, 192, |x, _| if x < 96 { 1.0 } else { 0.0 });
    let mut twin = leaf.clone();
    let mut samples = twin.data.to_vec();
    samples[191] = 1;
    twin.data = samples.into();
    let stored = |t: &GrayTile| {
        TipShape::Stored(StoredTile {
            key: photocraft_engine::preset_store::tip_hash(t),
            width: t.width,
            height: t.height,
            preview: std::sync::Arc::new(t.preview(photocraft_paint::tile::PREVIEW_SIDE)),
            full: None,
        })
    };
    assert_ne!(leaf, twin);
    assert_eq!(leaf.preview(photocraft_paint::tile::PREVIEW_SIDE), twin.preview(photocraft_paint::tile::PREVIEW_SIDE), "the previews can't tell them apart");
    let brush = |tip: TipShape| BrushSettings { tip: tip.into(), size: 192.0, ..Default::default() };
    let preset = |name: &str, tip: TipShape| BrushPreset {
        name: name.into(),
        brush: brush(tip),
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    let library = [preset("Twin", stored(&twin)), preset("Leaf", stored(&leaf))];
    for tip in [TipShape::Sampled(leaf.clone()), stored(&leaf)] {
        assert_eq!(brush_preset_dialog::suggested_name(&library, &brush(tip)), "Leaf 192 1");
    }
}
