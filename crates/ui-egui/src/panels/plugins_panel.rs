//! The Plugins panel (#30805): the installed plug-ins by name. Choosing one does what its Filter › Plug-ins entry does.
//! Plugins › Plugins Panel opens and closes it, and its panel menu has Manage Plugins… (#30806).

use craft::behavior::IconId;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::layout_components::Stack;
use craft::ui::menu::PanelRow;
use craft::ui::notices::{Notice, NoticeIcon, NoticeLayout};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::commands::CommandRef;

use crate::PhotocraftApp;
use crate::plugin_ui;

/// The panel's id in the dock.
pub(crate) const PANEL: &str = "plugins";

/// The panel's icon: a building block.
pub(crate) const ICON: &str = "cube";

/// The panel menu's own row; the dock adds Tab Group before it, and Close and Close Tab Group after it.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    vec![PanelRow::Command(CommandRef::new(plugin_ui::MANAGE))]
}

/// The panel body: a button per plug-in, or a line saying what the panel is for.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let plugins = plugin_ui::by_name();
    if plugins.is_empty() {
        let _ = Notice::new(Tone::Neutral, tl!("Plug-ins you install are listed here, ready to run."))
            .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new(ICON))))
            .layout(NoticeLayout::Centred)
            .show(ui);
        return;
    }
    let mut chosen = None;
    Stack::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
        for plugin in &plugins {
            let command = plugin_ui::command_id(&plugin.id);
            let enabled = crate::menus::can_run(app, &command);
            let dots = if plugin.asks && !plugin.name.ends_with('…') { "…" } else { "" };
            let mut button = Button::new(format!("{}{dots}", plugin.name)).enabled(enabled).sizing(Sizing::FillWidth).id_salt(plugin.id.as_str());
            if !enabled {
                button = button.tooltip(crate::shortcut_dispatch::disabled_reason(app, &command));
            }
            if button.show(ui).clicked() {
                chosen = Some(command);
            }
        }
    });
    if let Some(command) = chosen {
        let ctx = ui.ctx().clone();
        crate::shortcut_dispatch::dispatch(app, &ctx, &command);
    }
}
