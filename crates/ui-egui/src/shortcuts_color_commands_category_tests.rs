//! #27761: Edit › Keyboard Shortcuts lists the default colours and switch colours commands under Tools.

use craft::behavior::IconId;
use craft::ui::primitives::has_icon;

use super::{TOOL_AREA, category_of, toolbar_rank};
use crate::PhotocraftApp;

#[test]
fn the_two_colour_commands_are_tools_rows_with_icons_default_first() {
    crate::icons::register();
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let rows = crate::shortcut_dispatch::command_rows(&app);
    let row = |id: &str| rows.iter().find(|row| row.command.id == id).unwrap_or_else(|| panic!("{id} is a row"));
    let (default, swap) = (row("tools.defaultColors"), row("tools.swapColors"));
    for def in [default, swap] {
        assert_eq!(category_of(def), TOOL_AREA, "{}", def.command.id);
        let icon = def.icon.clone().unwrap_or_else(|| panic!("{} has an icon", def.command.id));
        assert!(has_icon(&IconId::from(icon)), "{}", def.command.id);
        assert!(!def.defaults.is_empty(), "{} keeps its key", def.command.id);
    }
    let (first, second) = (toolbar_rank(default), toolbar_rank(swap));
    assert!(first.is_some() && first < second, "default colours come first");
    let last_tool = rows.iter().filter(|r| crate::tool_shortcuts::tool(&r.command.id).is_some()).filter_map(toolbar_rank).max();
    assert!(last_tool < first, "after the tools");
}
