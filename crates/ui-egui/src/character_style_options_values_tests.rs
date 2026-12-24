//! The alerts of values typed into Character Style Options (#28054). The ranges, rounding and steps of the fields are
//! tested with them in craft-libs (`crates/text/tests/it/style_options.rs`).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::character_style_options_basic_tests::{close_alert, opened, pending, type_number};

#[test]
fn a_refused_entry_shows_one_alert_titled_as_the_options() {
    let (mut h, _) = opened(json!({"size_pt": 21}));
    for (typed, kept, end) in [("2000", 1296.0, "Closest value inserted."), ("abc", 1296.0, "Restored last valid value."), ("50", 50.0, "")] {
        type_number(&mut h, "Font size", typed);
        assert_eq!(pending(&h), json!({"size_pt": kept}), "{typed}");
        let titles: Vec<_> = h.query_all_by_role(Role::AlertDialog).filter_map(|n| n.accesskit_node().label()).collect();
        let open = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = open.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        if end.is_empty() {
            assert!(titles.is_empty() && messages.is_empty(), "{typed}: {messages:?}");
        } else {
            assert_eq!(titles, ["Character Style Options"], "{typed}");
            assert!(messages.len() == 1 && messages[0].replace([',', '\u{a0}'], "").contains("1296") && messages[0].ends_with(end), "{typed}: {messages:?}");
        }
        close_alert(&mut h);
    }
}
