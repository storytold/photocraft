//! The alerts of values typed into Paragraph Style Options (#29178). The ranges, rounding and steps of the fields are
//! tested with them in craft-libs (`crates/text/tests/it/style_options.rs`).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::character_style_options_basic_tests::{close_alert, type_number};
use crate::character_style_options_dialog_tests::{SETTLE, fields, set, state, window};
use crate::panels::type_panels_ui::color_picker::Kind;
use crate::panels::type_panels_ui::options_dialog;

#[test]
fn a_refused_entry_shows_one_alert_titled_as_the_options() {
    let (mut h, layer, style) = window(true);
    options_dialog::open_kind(h.state_mut(), Kind::Paragraph, style).unwrap();
    h.run_steps(SETTLE);
    set(&mut h, "page", json!("indents")).unwrap();
    let before = state(&h, layer);
    for (typed, kept, end) in [("2000", 1296.0, "Closest value inserted."), ("abc", 1296.0, "Restored last valid value."), ("50", 50.0, "")] {
        type_number(&mut h, "Indent left margin", typed);
        assert_eq!(fields(&h)["attrs"]["start_indent_pt"], json!(kept), "{typed}: {}", fields(&h));
        let titles: Vec<_> = h.query_all_by_role(Role::AlertDialog).filter_map(|n| n.accesskit_node().label()).collect();
        let open = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = open.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        if end.is_empty() {
            assert!(titles.is_empty() && messages.is_empty(), "{typed}: {messages:?}");
        } else {
            assert_eq!(titles, ["Paragraph Style Options"], "{typed}");
            assert!(messages.len() == 1 && messages[0].replace([',', '\u{a0}'], "").contains("1296") && messages[0].ends_with(end), "{typed}: {messages:?}");
        }
        close_alert(&mut h);
    }
    assert_eq!(state(&h, layer), before, "no entry adds a history state before OK");
}
