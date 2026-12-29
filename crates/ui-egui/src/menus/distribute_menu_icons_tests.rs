//! #30490: each Layer › Distribute entry shows the icon its command has in the Move tool's options bar.

use craft::ui::bars::AlignAction;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, resolve};
use egui::vec2;
use egui_kittest::Harness;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

#[test]
fn distribute_entries_show_the_options_bar_icons() {
    let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default())
    });
    h.run_steps(4);
    // The menu rows and the bar's buttons both draw the icon their command resolves with.
    let icon = |id: &str| resolve(&h.ctx, CommandRef::new(id)).icon.clone();
    for action in AlignAction::DISTRIBUTE {
        let entry = crate::tools::align_bar::command_id(action).expect("an engine command");
        let shown = icon(entry);
        assert!(shown.is_some(), "{entry} shows an icon");
        assert_eq!(shown, icon(action.id()), "{entry}");
    }
}
