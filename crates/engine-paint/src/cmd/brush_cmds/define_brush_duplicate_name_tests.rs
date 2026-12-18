use super::*;

fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": "transparent"})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    set_source(&mut s, Rect::new(1, 1, 3, 4), 0.0);
    s
}

fn set_source(s: &mut Session, rect: Rect, gray: f32) {
    s.edit("setup brush source", |doc, active| {
        let bounds = doc.bounds();
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(bounds, &[0.0; 4]);
        surface.fill_rect(rect, &[gray, gray, gray, 1.0]);
        Ok(())
    })
    .unwrap();
}

fn check_duplicate_names(command: &str) {
    for depth in [8, 16, 32] {
        for name in ["Duplicate", "dUPLICATE"] {
            let mut s = session(depth);
            s.execute(command, json!({"name": "Duplicate"})).unwrap();
            s.execute("brush.presets.update", json!({"name": "Duplicate", "brush": {"spacing": 0.6, "angle": 31, "roundness": 0.625}})).unwrap();
            s.execute("brush.presets.save", json!({"name": "Tail"})).unwrap();
            let before = s.tools.presets.clone();
            let old_tip = before.iter().find(|p| p.name == "Duplicate").unwrap().brush.tip.clone();
            let revision = s.tools.presets_rev;

            set_source(&mut s, Rect::new(2, 1, 6, 3), 0.5);
            s.execute(command, json!({"name": name})).unwrap();

            assert_eq!(s.tools.presets.len(), before.len() + 1, "{command}, depth {depth}, name {name}");
            assert_eq!(&s.tools.presets[..before.len()], before.as_slice(), "existing tips, settings and order survive");
            let added = s.tools.presets.last().unwrap();
            assert_eq!(added.name, name);
            assert!(!added.builtin && added.group.is_empty() && added.folder.is_empty(), "append at the root");
            assert_ne!(added.brush.tip, old_tip);
            // The current brush keeps its Smoothing and locked sections (picked_over); the tip is the new one.
            assert_eq!(s.tools.brush.tip, added.brush.tip, "the new tip becomes current immediately");
            assert_eq!(s.tools.current_preset.as_deref(), Some(name));
            assert!(s.tools.presets_rev > revision, "the store is notified of the added preset");
            assert!(matches!(&*added.brush.tip, TipShape::Sampled(tip) if tip.width == 4 && tip.height == 2));
            let listed = s.execute("brush.presets.list", json!({})).unwrap();
            assert_eq!(listed["presets"].as_array().unwrap().len(), before.len() + 1);
            assert_eq!(listed["presets"].as_array().unwrap().last().unwrap()["name"], name);

            // Which duplicate to pick by name is unmeasured: retain today's first match.
            s.execute("tools.setBrush", json!({"preset": name})).unwrap();
            assert_eq!(s.tools.brush.tip, old_tip);
        }
    }
}

#[test]
fn edit_define_brush_preset_appends_duplicate_names() {
    check_duplicate_names("edit.defineBrushPreset");
}

#[test]
fn define_from_selection_appends_duplicate_names() {
    check_duplicate_names("brush.defineFromSelection");
}

#[test]
fn defining_identical_pixels_twice_keeps_both_presets() {
    for command in ["edit.defineBrushPreset", "brush.defineFromSelection"] {
        let mut s = session(8);
        s.execute(command, json!({"name": "Identical"})).unwrap();
        let first = s.tools.presets.last().unwrap().clone();
        let count = s.tools.presets.len();
        s.execute(command, json!({"name": "Identical"})).unwrap();
        assert_eq!(s.tools.presets.len(), count + 1);
        assert_eq!(s.tools.presets[count - 1], first);
        assert_eq!(s.tools.presets[count], first, "identical names and pixels are not deduplicated");
    }
}

#[test]
fn save_still_replaces_the_first_case_insensitive_name_match() {
    let mut s = session(8);
    s.execute("edit.defineBrushPreset", json!({"name": "Duplicate"})).unwrap();
    let first_index = s.tools.presets.len() - 1;
    set_source(&mut s, Rect::new(2, 1, 6, 3), 0.5);
    s.execute("edit.defineBrushPreset", json!({"name": "DUPLICATE"})).unwrap();
    let second = s.tools.presets.last().unwrap().clone();
    let count = s.tools.presets.len();
    s.execute("tools.setBrush", json!({"size": 17, "angle": 45})).unwrap();
    let saved = s.tools.brush.clone();

    s.execute("brush.presets.save", json!({"name": "duplicate"})).unwrap();

    assert_eq!(s.tools.presets.len(), count, "save replaces instead of appending");
    assert_eq!(s.tools.presets[first_index].name, "duplicate");
    assert_eq!(&s.tools.presets[first_index].brush, &*saved);
    assert_eq!(s.tools.presets.last().unwrap(), &second, "later duplicates are untouched");
}

#[test]
fn set_brush_keeps_name_only_first_match_and_accepts_an_explicit_occurrence() {
    let mut s = session(8);
    s.execute("edit.defineBrushPreset", json!({"name": "Duplicate"})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"size": 37}})).unwrap();
    set_source(&mut s, Rect::new(2, 1, 6, 3), 0.5);
    s.execute("edit.defineBrushPreset", json!({"name": "DUPLICATE"})).unwrap();
    let second_tip = s.tools.brush.tip.clone();

    s.execute("tools.setBrush", json!({"preset": "duplicate"})).unwrap();
    assert_ne!(s.tools.brush.tip, second_tip, "name-only scripts retain first-match behavior");
    assert_eq!(s.tools.current_preset_occurrence, 0);

    s.execute("tools.setBrush", json!({"preset": "duplicate", "presetOccurrence": 1})).unwrap();
    assert_eq!(s.tools.brush.tip, second_tip, "the picker can select the distinct later tip");
    assert_eq!(s.tools.current_preset_occurrence, 1);
}

/// Two presets whose names differ only in case, with distinct tips.
fn duplicate_pair() -> Session {
    let mut s = session(8);
    s.execute("edit.defineBrushPreset", json!({"name": "Duplicate"})).unwrap();
    set_source(&mut s, Rect::new(2, 1, 6, 3), 0.5);
    s.execute("edit.defineBrushPreset", json!({"name": "DUPLICATE"})).unwrap();
    s
}

#[test]
fn set_current_accepts_an_explicit_occurrence() {
    let mut s = duplicate_pair();
    s.execute("brush.presets.setCurrent", json!({"name": "duplicate"})).unwrap();
    assert_eq!(s.tools.current_preset_occurrence, 0);
    s.execute("brush.presets.setCurrent", json!({"name": "duplicate", "occurrence": 1})).unwrap();
    assert_eq!(s.tools.current_preset_occurrence, 1);
    assert!(s.execute("brush.presets.setCurrent", json!({"name": "duplicate", "occurrence": 2})).is_err());
    assert_eq!(s.tools.current_preset_occurrence, 1, "a refused pick leaves the selection");
}

#[test]
fn rename_and_move_target_the_given_occurrence() {
    let mut s = duplicate_pair();
    s.execute("brush.presets.rename", json!({"name": "duplicate", "occurrence": 1, "newName": "Second"})).unwrap();
    let names: Vec<&str> = s.tools.presets.iter().map(|p| p.name.as_str()).filter(|n| matches!(*n, "Duplicate" | "Second")).collect();
    assert_eq!(names, ["Duplicate", "Second"], "only the second duplicate is renamed");

    let mut s = duplicate_pair();
    s.execute("brush.presets.move", json!({"name": "duplicate", "occurrence": 1, "group": "Moved"})).unwrap();
    let moved: Vec<&str> = s.tools.presets.iter().filter(|p| p.group == "Moved").map(|p| p.name.as_str()).collect();
    assert_eq!(moved, ["DUPLICATE"], "only the second duplicate is moved");
    assert!(s.tools.presets.iter().any(|p| p.name == "Duplicate" && p.group.is_empty()));
    assert!(s.execute("brush.presets.rename", json!({"name": "duplicate", "occurrence": 5, "newName": "X"})).is_err());
}

#[test]
fn delete_removes_one_occurrence_or_every_match_without_one() {
    let mut s = duplicate_pair();
    let tip = s.tools.presets.iter().find(|p| p.name == "Duplicate").unwrap().brush.tip.clone();
    s.execute("brush.presets.setCurrent", json!({"name": "duplicate", "occurrence": 1})).unwrap();
    s.execute("brush.presets.delete", json!({"name": "duplicate", "occurrence": 1})).unwrap();
    let left: Vec<_> = s.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case("duplicate")).collect();
    assert_eq!(left.len(), 1, "the other duplicate stays");
    assert_eq!(left[0].name, "Duplicate");
    assert_eq!(left[0].brush.tip, tip);
    assert_eq!(s.tools.current_preset, None, "the deleted current preset is forgotten");

    let mut s = duplicate_pair();
    s.execute("brush.presets.delete", json!({"name": "duplicate"})).unwrap();
    assert!(!s.tools.presets.iter().any(|p| p.name.eq_ignore_ascii_case("duplicate")), "without an occurrence every match goes");
    assert!(s.execute("brush.presets.delete", json!({"name": "duplicate", "occurrence": 0})).is_err());
}

#[test]
fn unnamed_update_targets_the_newest_duplicate() {
    let mut s = session(8);
    s.execute("edit.defineBrushPreset", json!({"name": "Duplicate"})).unwrap();
    s.execute("tools.setBrush", json!({"spacing": 0.42})).unwrap();
    s.execute("edit.defineBrushPreset", json!({"name": "DUPLICATE"})).unwrap();
    s.execute("tools.setBrush", json!({"spacing": 0.77})).unwrap();
    s.execute("brush.presets.update", json!({})).unwrap();
    let presets = s.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case("duplicate")).collect::<Vec<_>>();
    assert_eq!(presets.len(), 2);
    assert!((presets[0].brush.spacing - 0.77).abs() >= f32::EPSILON);
    assert!((presets[1].brush.spacing - 0.77).abs() < f32::EPSILON);

    s.execute("tools.setBrush", json!({"preset": "duplicate"})).unwrap();
    s.execute("brush.presets.update", json!({"brush": {"spacing": 0.25}})).unwrap();
    let mut matches = s.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case("duplicate"));
    assert!((matches.next().unwrap().brush.spacing - 0.25).abs() < f32::EPSILON);
    assert!((matches.next().unwrap().brush.spacing - 0.77).abs() < f32::EPSILON);

    s.execute("brush.presets.move", json!({"name": "Duplicate", "group": "Moved"})).unwrap();
    s.execute("brush.presets.update", json!({"brush": {"spacing": 0.3}})).unwrap();
    let moved = s.tools.presets.iter().find(|p| p.group == "Moved").unwrap();
    assert!((moved.brush.spacing - 0.3).abs() < f32::EPSILON);
}
