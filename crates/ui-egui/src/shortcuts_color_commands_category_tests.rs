//! #27761: Edit › Keyboard Shortcuts lists the default colours and switch colours commands under Tools.

use craft::behavior::IconId;
use craft::keymap::Binding;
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
    for (def, icon_name, key) in [(default, "fg-bg-colors", "D"), (swap, "colors-swap", "X")] {
        let id = &def.command.id;
        assert_eq!(category_of(def), TOOL_AREA, "{id}");
        assert_eq!(def.icon.as_deref(), Some(icon_name), "{id} has its toolbar button's icon");
        assert!(has_icon(&IconId::from(std::borrow::Cow::Borrowed(icon_name))), "{id}: {icon_name} is registered");
        let key = Binding::parse(key).unwrap_or_else(|_| panic!("{key} is a key"));
        assert_eq!(def.defaults.first(), Some(&key), "{id} keeps its default key");
    }
    let (first, second) = (toolbar_rank(default), toolbar_rank(swap));
    assert!(first.is_some() && first < second, "default colours come first");
    let last_tool = rows.iter().filter(|r| crate::tool_shortcuts::tool(&r.command.id).is_some()).filter_map(toolbar_rank).max();
    assert!(last_tool < first, "after the tools");
}
