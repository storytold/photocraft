//! #28228: the number in the New Brush dialog's suggested name is one above the highest in use for
//! the same tip and size. Gaps are not filled.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_paint::{BrushPreset, BrushSettings, GrayTile, PresetCaptures, TipShape};
use serde_json::json;

use super::brush_preset_dialog::{capped_define_name, open, suggested_name};
use crate::PhotocraftApp;
use crate::state::Tool;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(6);
    h
}

/// Open the dialog for a hard round 40 px brush, read the name it suggests and cancel.
fn suggestion(h: &mut Harness<'static, Box<PhotocraftApp>>) -> String {
    h.state_mut().run("tools.setBrush", json!({"reset": true, "size": 40})).unwrap();
    open(h.state_mut(), None);
    h.run_steps(6);
    let name = h.get_by_role_and_label(Role::TextInput, "Name").accesskit_node().value().expect("a name is suggested").to_string();
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    name
}

fn presets(names: &[&str]) -> Vec<BrushPreset> {
    let preset = |name: &&str| BrushPreset {
        name: (*name).to_string(),
        brush: BrushSettings::default(),
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: PresetCaptures::default(),
    };
    names.iter().map(preset).collect()
}

fn hard_round_40() -> BrushSettings {
    BrushSettings { size: 40.0, hardness: 1.0, ..Default::default() }
}

#[test]
fn the_dialog_counts_on_from_the_highest_number_in_the_list() {
    let mut h = harness();
    let save = |h: &mut Harness<'static, Box<PhotocraftApp>>, n: u32| {
        h.state_mut().run("brush.presets.save", json!({"name": format!("Hard Round 40 {n}")})).unwrap();
    };
    let delete = |h: &mut Harness<'static, Box<PhotocraftApp>>, n: u32| {
        h.state_mut().run("brush.presets.delete", json!({"name": format!("Hard Round 40 {n}")})).unwrap();
    };
    assert_eq!(suggestion(&mut h), "Hard Round 40 1", "none in the list");
    save(&mut h, 1);
    save(&mut h, 2);
    assert_eq!(suggestion(&mut h), "Hard Round 40 3", "1 and 2");
    delete(&mut h, 1);
    assert_eq!(suggestion(&mut h), "Hard Round 40 3", "only 2: the gap stays");
    save(&mut h, 9);
    assert_eq!(suggestion(&mut h), "Hard Round 40 10", "2 and 9");
    delete(&mut h, 9);
    assert_eq!(suggestion(&mut h), "Hard Round 40 3", "read from the list each time");
    delete(&mut h, 2);
    assert_eq!(suggestion(&mut h), "Hard Round 40 1", "none left");
}

#[test]
fn only_presets_of_the_same_tip_and_size_count() {
    let others = presets(&["Hard Round 400 7", "Soft Round 40 7", "My Hard Round 40 7", "Hard Round 40", "Hard Round 40 07", "Hard Round 40 x"]);
    assert_eq!(suggested_name(&others, &hard_round_40()), "Hard Round 40 1");
    // Presets compare names without regard to case, so the number does too.
    assert_eq!(suggested_name(&presets(&["hard round 40 4"]), &hard_round_40()), "Hard Round 40 5");
}

#[test]
fn the_suggestion_is_free_when_no_higher_number_exists() {
    let library = presets(&[&format!("Hard Round 40 {}", u64::MAX), "Hard Round 40 1"]);
    let name = suggested_name(&library, &hard_round_40());
    assert!(name.starts_with("Hard Round 40 ") && !library.iter().any(|p| p.name == name), "{name}");
}

#[test]
fn a_tip_name_cut_to_the_limit_counts_on_too() {
    let tip = GrayTile::from_fn(8, 8, |x, _| if x < 4 { 1.0 } else { 0.0 });
    let brush = BrushSettings { tip_name: Some("A".repeat(300)), tip: TipShape::Sampled(tip).into(), size: 40.0, ..Default::default() };
    let first = suggested_name(&[], &brush);
    let cut = first.strip_suffix('1').expect("the first number");
    let library = presets(&[&format!("{cut}9")]);
    let next = suggested_name(&library, &brush);
    assert!(next.ends_with(" 10"), "{next}");
    assert_eq!(next.encode_utf16().count(), first.encode_utf16().count(), "within the same limit");
}

#[test]
fn define_brush_preset_still_takes_the_first_free_number() {
    let long = "B".repeat(300);
    let first = capped_define_name(&[], long.clone());
    let second = capped_define_name(&presets(&[&first]), long.clone());
    let base = second.strip_suffix('2').expect("the second number");
    assert_eq!(capped_define_name(&presets(&[&first, &format!("{base}3")]), long), second);
}
