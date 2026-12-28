//! Ripple's limits in the alert are plain numbers even though the field shows a percent sign (#31807).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn ripple_names_the_filter_and_clamps_to_the_nearest_limit() {
    for (smart, text, limit) in [(false, "1500", 999.0), (true, "-1500", -999.0)] {
        let h = crate::ripple_percent_sign_tests::edit_amount(smart, text);
        h.get_by_role_and_label(Role::AlertDialog, "Ripple");
        let dialogs = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        assert_eq!(messages, ["A value between -999 and 999 is required. Closest value inserted."]);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Amount").accesskit_node().numeric_value(), Some(limit));
    }
}
