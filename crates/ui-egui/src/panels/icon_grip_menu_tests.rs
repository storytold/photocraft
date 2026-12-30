//! #27822: a right click on the dotted grip above any group of a column of icons opens the menu of the column's header.

use super::*;

#[test]
fn every_icon_group_s_grip_opens_the_column_menu() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let iconic = |h: &AppHarness| {
        let layout = h.state().ui.docking.layout();
        let place = layout.place(&"navigator".to_owned()).expect("Navigator is in the layout");
        layout.column(&place).expect("Navigator is in a column").iconic
    };
    assert!(iconic(&h));
    // The grips over the column's icons; an expanded column has none at this x.
    let icon = centre_of(&h, Role::Button, "Navigator");
    let grips: Vec<Pos2> = h
        .query_all_by_role(Role::Button)
        .filter(|node| node.accesskit_node().label().as_deref() == Some("Move tab group"))
        .map(|node| node.rect().center())
        .filter(|at| (at.x - icon.x).abs() < 8.0)
        .collect();
    assert!(grips.len() > 1, "the column of icons has more than one group: {grips:?}");
    for (at, grip) in grips.iter().enumerate() {
        if at > 0 {
            close_menus(&mut h);
        }
        press(&mut h, *grip, PointerButton::Secondary);
        assert_eq!(labels(&menu_rows(&h, INTERFACE_OPTIONS)), ["Expand Panels", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS]);
    }
    pick(&mut h, "Expand Panels");
    assert!(!iconic(&h), "the grip of another group expands the whole column");
}
