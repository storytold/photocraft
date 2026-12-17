use photocraft_engine_core::{PresetEntryIdentity, RememberedToolPreset};
use serde_json::json;

#[test]
fn updating_a_builtin_keeps_parked_tools_on_their_exact_rows() {
    let mut s = crate::session();
    let builtin = s.tools.presets.iter().find(|p| p.builtin && p.name == "Hard Round").unwrap().clone();
    let group = builtin.group.clone();
    let mut duplicate = builtin.clone();
    duplicate.builtin = false;
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(duplicate);
    s.tools.tool_presets = vec![("brush".into(), builtin.name.clone()), ("eraser".into(), builtin.name.clone())];
    s.tools.tool_preset_entries = vec![
        RememberedToolPreset { tool: "brush".into(), entry: Some(PresetEntryIdentity { group: None, occurrence: 0 }) },
        RememberedToolPreset { tool: "eraser".into(), entry: Some(PresetEntryIdentity { group: Some(group.clone()), occurrence: 0 }) },
    ];
    s.execute("brush.presets.update", json!({"name": builtin.name})).unwrap();
    assert_eq!(s.tools.tool_preset_entries[0].entry, Some(PresetEntryIdentity { group: Some(group.clone()), occurrence: 0 }));
    assert_eq!(s.tools.tool_preset_entries[1].entry, Some(PresetEntryIdentity { group: Some(group), occurrence: 1 }));
    let entry = s.tools.tool_preset_entries[0].entry.as_ref().unwrap();
    s.tools.current_preset = Some(builtin.name);
    s.tools.pending_preset_entry = Some((entry.group.clone(), entry.occurrence));
    s.tools.resolve_pending_preset();
    assert!(s.tools.current_preset.is_some());
    s.execute("brush.presets.update", json!({})).unwrap();
}
