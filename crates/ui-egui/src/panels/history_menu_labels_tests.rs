//! The History panel menu's labels (#30347): Delete and New Document are named as the menu names them, and a
//! separator stands between Clear History and New Document.

use super::*;

/// The label a row shows, when the row has its own label.
fn label_of(row: &PanelRow) -> Option<&str> {
    match row {
        PanelRow::Labelled(label, _) => Some(label.as_str()),
        _ => None,
    }
}

#[test]
fn panel_menu_names_delete_and_new_document_with_a_separator() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let rows = panel_rows(&app);
    let position = |id: &str| {
        rows.iter()
            .position(|row| matches!(row, PanelRow::Command(c) | PanelRow::Labelled(_, c) if c.id == id))
            .unwrap_or_else(|| panic!("{id} is a row of the menu"))
    };

    let delete = position("history.deleteState");
    assert_eq!(label_of(&rows[delete]), Some("Delete"), "the Delete row is named as the menu names it");

    let new_document = position("history.newDocument");
    assert_eq!(label_of(&rows[new_document]), Some("New Document"), "the New Document row is named as the menu names it");

    assert!(matches!(&rows[new_document - 1], PanelRow::Separator), "a separator stands before New Document");
    assert!(
        matches!(&rows[new_document - 2], PanelRow::Command(c) if c.id == "history.clear"),
        "the separator follows Clear History"
    );
}
