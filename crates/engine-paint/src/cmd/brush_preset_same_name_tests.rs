use super::*;

/// #28233: `newPreset` adds a second preset under a name in use and selects it. Without it, saving still replaces.
#[test]
fn new_preset_adds_beside_the_name_in_use_and_plain_save_still_replaces() {
    let mut s = crate::session();
    s.execute("brush.presets.save", json!({"name": "Mine", "brush": {"size": 20}})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Tail"})).unwrap();
    let before = s.tools.presets.clone();

    assert!(s.execute("brush.presets.save", json!({"name": "Mine", "newPreset": "yes"})).is_err(), "a wrong type must not replace");
    assert_eq!(s.tools.presets, before);

    s.execute("brush.presets.save", json!({"name": "mine", "brush": {"size": 50}, "newPreset": true})).unwrap();
    assert_eq!(&s.tools.presets[..before.len()], before.as_slice(), "the first one is unchanged");
    assert_eq!(s.tools.presets.len(), before.len() + 1);
    assert_eq!(s.tools.current_preset_index(), Some(before.len()), "the new one is selected");

    s.execute("brush.presets.save", json!({"name": "Mine", "brush": {"size": 70}})).unwrap();
    let sizes: Vec<f32> = s.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case("mine")).map(|p| p.brush.size).collect();
    assert_eq!(sizes, [70.0, 50.0], "a plain save replaces the first of the name and adds nothing");
}
