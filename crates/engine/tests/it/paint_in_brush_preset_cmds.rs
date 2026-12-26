//! Tests that run paint commands, moved from the engine-core `brush_preset_cmds` tests: 1 test(s).

use photocraft_engine::Session;
use photocraft_paint::BrushPreset;
use serde_json::json;

fn with_groups() -> Session {
    let mut s = Session::new();
    for (n, g) in [("A1", "Alpha"), ("A2", "Alpha"), ("A3", "Alpha"), ("B1", "Beta"), ("B2", "Beta")] {
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(BrushPreset {
            name: n.into(),
            brush: Default::default(),
            builtin: false,
            group: g.into(),
            folder: Vec::new(),
            captures: Default::default(),
        });
    }
    s
}

/// The presets other tools' brushes were picked from (#9014) follow the library like the current
/// one: a rename (Brushes panel or Preset Manager) renames them, a delete (one preset, a group, or
/// the Preset Manager) drops them, so a tool never comes back marking an old name or a later
/// preset that reuses a deleted one's name.
#[test]
fn other_tools_presets_follow_renames_and_deletes() {
    let mut s = with_groups();
    let refs = |s: &Session| s.tools.tool_presets.iter().map(|(t, n, _)| format!("{t}:{n}")).collect::<Vec<_>>();
    s.tools.tool_presets = [("Eraser", "A1"), ("Pencil", "A2"), ("Smudge", "B1"), ("Blur", "B2")].map(|(t, n)| (t.into(), n.into(), 0)).to_vec();
    s.execute("brush.presets.rename", json!({"name": "a1", "newName": "Eraser tip"})).unwrap();
    s.execute("edit.presets.presetManager", json!({"action": "rename", "kind": "brushes", "name": "A2", "newName": "Pencil tip"})).unwrap();
    assert_eq!(refs(&s), ["Eraser:Eraser tip", "Pencil:Pencil tip", "Smudge:B1", "Blur:B2"]);
    s.execute("brush.presets.delete", json!({"name": "Eraser tip"})).unwrap();
    s.execute("edit.presets.presetManager", json!({"action": "delete", "kind": "brushes", "name": "Pencil tip"})).unwrap();
    assert_eq!(refs(&s), ["Smudge:B1", "Blur:B2"]);
    s.execute("brush.presets.deleteGroup", json!({"group": "Beta"})).unwrap();
    assert!(refs(&s).is_empty());
}
