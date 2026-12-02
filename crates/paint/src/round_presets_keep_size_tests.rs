use super::{builtin_shared, find};
use crate::brush::{BrushPreset, BrushSettings};

#[test]
fn general_round_presets_keep_the_current_diameter() -> Result<(), String> {
    let presets = builtin_shared();
    for name in [
        "Hard Round",
        "Soft Round",
        "Hard Round Fine",
        "Soft Round Large",
        "Hard Round Pressure Size",
        "Soft Round Pressure Size",
        "Hard Round Pressure Opacity",
        "Soft Round Pressure Opacity",
        "Hard Round Pressure Opacity and Flow",
    ] {
        let preset = find(&presets, name).ok_or_else(|| format!("missing built-in {name}"))?;
        for size in [8.0, 50.0] {
            let current = BrushSettings { size, hardness: 0.5, spacing: 0.5, ..Default::default() };
            let picked = preset.picked_over(&current);
            assert_eq!(picked.size, size, "{name}");
            assert_eq!(picked.hardness, preset.brush.hardness, "{name}");
            assert_eq!(picked.spacing, preset.brush.spacing, "{name}");
            assert_eq!(picked.shape_dynamics, preset.brush.shape_dynamics, "{name}");
            assert_eq!(picked.transfer, preset.brush.transfer, "{name}");
        }
    }
    Ok(())
}

#[test]
fn sampled_and_user_presets_keep_restoring_their_stored_diameter() -> Result<(), String> {
    let presets = builtin_shared();
    let sampled = find(&presets, "Chalk").ok_or("missing built-in Chalk")?;
    let user = BrushPreset {
        name: "Hard Round".into(),
        brush: BrushSettings { size: 57.0, ..Default::default() },
        builtin: false,
        group: "General".into(),
        folder: Vec::new(),
        captures: Default::default(),
    };

    for preset in [sampled, &user] {
        let current = BrushSettings { size: 8.0, ..Default::default() };
        let mut picked = preset.picked_over(&current);
        assert_eq!(picked.size, preset.brush.size, "{}", preset.name);
        picked.resize_with_dual_brush(50.0);
        assert_eq!(preset.picked_over(&picked).size, preset.brush.size, "{}", preset.name);
    }
    Ok(())
}
