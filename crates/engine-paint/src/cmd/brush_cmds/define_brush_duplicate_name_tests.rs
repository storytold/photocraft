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

/// #20690: delete, update, setCurrent and the step keys reach each preset of a shared name.
#[test]
fn commands_with_an_occurrence_act_on_that_duplicate() {
    let mut s = session(8);
    let made = |s: &Session| s.tools.presets.iter().filter(|p| p.name == "Duplicate").map(|p| p.brush.spacing).collect::<Vec<_>>();
    for _ in 0..3 {
        s.execute("edit.defineBrushPreset", json!({"name": "Duplicate"})).unwrap();
    }
    for (occurrence, spacing) in [(0, 0.5), (1, 0.25), (2, 0.75)] {
        s.execute("brush.presets.update", json!({"name": "Duplicate", "occurrence": occurrence, "brush": {"spacing": spacing}})).unwrap();
    }
    assert_eq!(made(&s), [0.5, 0.25, 0.75]);
    assert!(s.execute("brush.presets.update", json!({"occurrence": 0, "brush": {"spacing": 0.9}})).is_err(), "an occurrence of no name");
    assert_eq!(made(&s), [0.5, 0.25, 0.75], "a refused update changes nothing");

    s.execute("tools.lastBrush", json!({})).unwrap();
    let mut stepped = vec![s.tools.brush.spacing];
    for _ in 0..2 {
        s.execute("tools.previousBrush", json!({})).unwrap();
        stepped.push(s.tools.brush.spacing);
    }
    assert_eq!(stepped, [0.75, 0.25, 0.5], "Previous Brush stops at every duplicate");

    s.execute("brush.presets.setCurrent", json!({"name": "Duplicate", "occurrence": 2})).unwrap();
    s.execute("brush.presets.delete", json!({"name": "Duplicate", "occurrence": 1})).unwrap();
    assert_eq!(made(&s), [0.5, 0.75], "only the addressed one goes");
    assert_eq!(s.tools.current_preset_occurrence, 1, "the current preset is still the last one");
    let listed = s.execute("brush.presets.list", json!({})).unwrap();
    let listed: Vec<_> = listed["presets"].as_array().unwrap().iter().filter(|p| p["name"] == "Duplicate").map(|p| p["occurrence"].clone()).collect();
    assert_eq!(listed, [json!(0), json!(1)], "the list gives the occurrence to address each by");
    s.execute("brush.presets.delete", json!({"name": "Duplicate"})).unwrap();
    assert_eq!(made(&s), [0.75], "without an occurrence the first goes");
    for command in ["brush.presets.delete", "brush.presets.update", "brush.presets.setCurrent"] {
        assert!(s.execute(command, json!({"name": "Duplicate", "occurrence": 1})).is_err(), "{command}: there is no second one left");
    }
}

/// An imported preset's name may end with a space: the commands act on the preset with that very name, not on its
/// unpadded namesake. A padded name no preset has is still trimmed.
#[test]
fn preset_commands_find_a_name_with_a_space_at_its_end() {
    let mut s = crate::session();
    for name in ["Pad", "Pad "] {
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(photocraft_paint::BrushPreset {
            name: name.into(),
            brush: Default::default(),
            builtin: false,
            group: String::new(),
            folder: Vec::new(),
            captures: Default::default(),
        });
    }
    let spacing = |s: &crate::Session, name: &str| s.tools.presets.iter().find(|p| p.name == name).map(|p| p.brush.spacing);
    let unpadded = spacing(&s, "Pad");
    s.execute("brush.presets.setCurrent", json!({"name": "Pad "})).unwrap();
    assert_eq!(s.tools.current_preset.as_deref(), Some("Pad "));
    s.execute("brush.presets.update", json!({"name": "Pad ", "brush": {"spacing": 0.42}})).unwrap();
    assert_eq!(spacing(&s, "Pad"), unpadded, "the namesake is not overwritten");
    assert_ne!(spacing(&s, "Pad "), unpadded);
    s.execute("brush.presets.delete", json!({"name": "Pad "})).unwrap();
    assert_eq!((spacing(&s, "Pad"), spacing(&s, "Pad ")), (unpadded, None));
    s.execute("brush.presets.delete", json!({"name": " Pad "})).unwrap();
    assert_eq!(spacing(&s, "Pad"), None, "no preset is called ` Pad `, so it is trimmed");
}
