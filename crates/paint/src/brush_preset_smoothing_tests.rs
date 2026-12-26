//! #28235: a preset made with Include Tool Settings brings back its Smoothing amount.

use super::{BrushPreset, BrushSettings, PresetCaptures, SectionLocks, Smoothing};

#[test]
fn only_a_preset_with_tool_settings_restores_its_smoothing_amount() {
    let brush = BrushSettings { smoothing: Smoothing { amount: 0.3, ..Default::default() }, ..Default::default() };
    let pick = |tool_settings, locked| {
        // The other Smoothing options differ from the preset's and stay the tool's.
        let current = BrushSettings {
            smoothing: Smoothing { amount: 0.05, pulled_string: true, catch_up: false, ..Default::default() },
            locks: SectionLocks { smoothing: locked, ..Default::default() },
            ..Default::default()
        };
        let captures = PresetCaptures { tool_settings, ..Default::default() };
        let preset = BrushPreset { name: "Saved".into(), brush: brush.clone(), builtin: false, group: String::new(), folder: Vec::new(), captures };
        (preset.picked_over(&current).smoothing, current.smoothing)
    };
    let (picked, current) = pick(true, false);
    assert_eq!(picked, Smoothing { amount: 0.3, ..current });
    let (picked, current) = pick(false, false);
    assert_eq!(picked, current, "without Include Tool Settings");
    let (picked, current) = pick(true, true);
    assert_eq!(picked, current, "a locked Smoothing section");
}
