//! Importing a brush set into a group name that is already in the list numbers the new group
//! "<Name> 2", "<Name> 3", as the reference application does (#25337).

use craft_psd::abr::{AbrSample, LegacyBrush, LegacyTip, write_v12};
use serde_json::json;

fn abr() -> Vec<u8> {
    let tip = AbrSample { id: String::new(), width: 6, height: 4, depth: 8, data: vec![255; 24] };
    let brush = LegacyBrush { name: "Hard Round".into(), spacing: 25, anti_alias: true, tip: LegacyTip::Sampled(tip) };
    write_v12(2, &[brush], true).unwrap()
}

#[test]
fn a_repeated_abr_import_numbers_the_group_without_parentheses() {
    let mut s = crate::session();
    let data = photocraft_paint::tile::b64_encode(&abr());
    let current = s.tools.current_preset.clone();
    let groups = ["Legacy Brushes", "Legacy Brushes 2", "Legacy Brushes 3"];
    for expected in groups {
        let out = s.execute("brush.presets.importAbr", json!({"data": data, "group": "Legacy Brushes"})).unwrap();
        assert_eq!(out["group"], expected);
        assert_eq!(s.tools.presets.iter().filter(|p| p.group == expected).count(), 1, "{expected}");
        assert_eq!(s.tools.current_preset, current, "the current brush is unchanged");
    }
    // The new groups come last in the list.
    let mut order: Vec<&str> = Vec::new();
    for p in s.tools.presets.iter().filter(|p| !p.builtin) {
        if order.last() != Some(&p.group.as_str()) {
            order.push(&p.group);
        }
    }
    assert_eq!(order, groups);
}
