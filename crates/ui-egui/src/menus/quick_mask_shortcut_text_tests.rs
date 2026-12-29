use crate::panels::QUICK_MASK;
use crate::{PhotocraftApp, Services};

#[test]
fn quick_mask_command_has_no_generic_menu_icon() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let rows = crate::input::shortcut_dispatch::command_rows(&app);
    let row = rows.iter().find(|row| row.command.id == QUICK_MASK).expect("Quick Mask stays in the command catalog");
    assert!(row.icon.is_none(), "Quick Mask must not reserve an icon column in the Select menu");
}
