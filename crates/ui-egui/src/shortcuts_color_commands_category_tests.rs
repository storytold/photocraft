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
    // Neither row is ranked: they sit among the unranked extra rows in catalog order, after every ranked tool, and
    // default colours comes before switch colours.
    assert_eq!((toolbar_rank(default), toolbar_rank(swap)), (None, None), "the colour rows are not ranked");
    let at = |id: &str| rows.iter().position(|row| row.command.id == id).unwrap_or_else(|| panic!("{id} is a row"));
    assert!(at("tools.defaultColors") < at("tools.swapColors"), "default colours come first");
    assert!(at("tools.smoothing.1") < at("tools.defaultColors"), "the colour rows keep their catalog place after the extra rows");
}
