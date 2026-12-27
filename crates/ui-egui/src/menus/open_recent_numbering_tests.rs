//! File > Open Recent labels each entry with its 0-based position (#25912).

use super::*;

#[test]
fn open_recent_entries_are_numbered_from_zero() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    *app.ui.recent_files = vec!["/tmp/fh1.psd".to_string(), "/tmp/con1.psd".to_string(), "/tmp/ses1.psd".to_string()];
    let rows = menu_rows(&app);
    let got: Vec<_> = rows.iter().filter(|r| r.command.id.starts_with("file.openRecent.")).map(|r| (r.command.id.as_str(), r.label.as_str())).collect();
    assert_eq!(got, [("file.openRecent.0", "0 fh1.psd"), ("file.openRecent.1", "1 con1.psd"), ("file.openRecent.2", "2 ses1.psd")]);
}
