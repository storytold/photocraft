//! #25067: `edit.menus` documents all twelve colours in the dialog's order, and gives a colour
//! only to an id the Menus tab lists; "none" clears any id, so entries stored before stay clearable.

use serde_json::json;

use super::MENU_COLORS;

#[test]
fn the_params_name_every_colour_in_the_dialogs_order() {
    let _ = crate::session();
    let params = crate::registry::find("edit.menus").expect("edit.menus is registered").params;
    assert!(params.contains(&MENU_COLORS.join("|")), "{params}");
}

#[test]
fn a_colour_for_an_id_that_is_no_menu_row_is_refused_and_nothing_is_stored() {
    // An unknown id, and a shell command the menus never list (it runs from the canvas).
    for id in ["no.such.id", "layer.selectUnderCursor", "file.openRecent."] {
        let mut s = crate::session();
        let err = s.execute("edit.menus", json!({"color": {id: "red"}})).unwrap_err().to_string();
        assert!(err.contains(&format!("`{id}`")), "{id}: {err}");
        assert!(s.prefs().menus.colors.is_empty(), "{id}: nothing stored");
    }
}

#[test]
fn a_numbered_row_with_no_number_is_refused() {
    // Recent files and open documents are numbered by position; any other suffix names no row.
    for id in ["file.openRecent.not-a-number", "file.openRecent.+1", "window.document.first", "view.pixelAspectRatio.saved."] {
        let mut s = crate::session();
        assert!(s.execute("edit.menus", json!({"color": {id: "red"}})).is_err(), "{id}");
        assert!(s.prefs().menus.colors.is_empty(), "{id}: nothing stored");
    }
}

#[test]
fn a_refused_id_leaves_the_rest_of_the_call_undone() {
    let mut s = crate::session();
    let call = json!({"color": {"file.new": "red", "no.such.id": "blue"}, "hide": ["file.open"]});
    assert!(s.execute("edit.menus", call).is_err());
    assert!(s.prefs().menus.colors.is_empty() && s.prefs().menus.hidden.is_empty());
}

#[test]
fn none_clears_a_stored_colour_of_any_id() {
    let mut s = crate::session();
    s.edit_prefs(|p| p.menus.colors.insert("no.such.id".into(), "red".into()));
    s.execute("edit.menus", json!({"color": {"no.such.id": "none"}})).unwrap();
    assert!(!s.prefs().menus.colors.contains_key("no.such.id"));
}

#[test]
fn menu_rows_still_take_a_colour() {
    let rows = [
        "file.new",
        // A catalog row with no command yet: listed, greyed, colourable.
        "layer.newAdjustmentLayer.clarityDehaze",
        "Edit > Paste Special",
        "panel:info/info.colorSamplers",
        // Rows the menus make from the user's files and workspaces.
        "file.openRecent.0",
        "window.document.12",
        "window.workspace.mine",
        "view.pixelAspectRatio.saved.My Ratio",
        "plugin.filter.org.example.invert",
    ];
    let mut s = crate::session();
    for id in rows {
        s.execute("edit.menus", json!({"color": {id: "seafoam"}})).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(s.prefs().menus.colors.get(id).map(String::as_str), Some("seafoam"), "{id}");
    }
}
