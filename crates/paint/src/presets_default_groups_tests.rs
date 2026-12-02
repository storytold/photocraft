//! #17654: fresh settings name the four default groups General / Dry Media / Wet Media / Special
//! Effects Brushes, and General Brushes holds Soft/Hard round pairs first.

use super::*;

#[test]
fn the_four_default_groups_are_named_and_ordered() {
    assert_eq!(
        GROUPS,
        ["General Brushes", "Dry Media Brushes", "Wet Media Brushes", "Special Effects Brushes"]
    );
    let v = builtin();
    let order: Vec<&str> = v.iter().map(|p| p.group.as_str()).collect();
    let mut seen = Vec::new();
    for g in &order {
        if seen.last() != Some(g) {
            seen.push(*g);
        }
    }
    assert_eq!(seen, GROUPS);
}

#[test]
fn general_brushes_starts_with_the_eight_soft_hard_pairs() {
    let v = builtin();
    let general: Vec<&str> = v.iter().filter(|p| p.group == "General Brushes").map(|p| p.name.as_str()).collect();
    assert_eq!(
        &general[..8],
        [
            "Soft Round",
            "Hard Round",
            "Soft Round Pressure Size",
            "Hard Round Pressure Size",
            "Soft Round Pressure Opacity",
            "Hard Round Pressure Opacity",
            "Soft Round Pressure Opacity and Flow",
            "Hard Round Pressure Opacity and Flow",
        ]
    );
    assert!(general.len() > 8, "our other General presets stay after the pairs");
    assert!(find(&v, "Soft Round Pressure Opacity and Flow").is_some());
}
