//! Standard preset-picker footer controls, independent of the shell's viewport sizing.

use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::Show;
use egui::vec2;

use crate::pickers::state::PresetUi;

/// Optional standard-picker footer controls, configured by the shell's consumer.
pub(crate) struct FooterOptions<'a> {
    pub(crate) new_tip: &'a str,
    pub(crate) new_item_enabled: bool,
    pub(crate) size_slider: bool,
    pub(crate) new_group: bool,
    pub(crate) new_item: bool,
    pub(crate) delete: bool,
}

impl<'a> FooterOptions<'a> {
    /// Enable the standard new-item, new-group, and delete controls for a picker footer.
    pub(crate) fn standard(new_tip: &'a str) -> Self {
        Self { new_tip, new_item_enabled: true, size_slider: false, new_group: true, new_item: true, delete: true }
    }
}

/// User intent produced by the shared footer, before the shell translates it into browser events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FooterAction {
    DeleteItem { group: String, group_path: Vec<String>, key: String },
    DeleteSelection,
    New,
    NewGroup,
}

fn delete_action(st: &PresetUi, panel: &str) -> Option<FooterAction> {
    if panel == "gradients" {
        return st.browser_selection.get(panel).filter(|selection| !selection.is_empty()).map(|_| FooterAction::DeleteSelection);
    }
    if let Some(selection) = st.browser_selection.get(panel) {
        return (!selection.is_empty()).then_some(FooterAction::DeleteSelection);
    }
    let key = st.selected.get(panel)?.clone();
    let group = st.selected_group.get(panel)?.clone();
    let group_path = st.selected_group_path.get(panel)?.clone();
    Some(FooterAction::DeleteItem { group, group_path, key })
}

/// Draw the standard footer controls and return requested actions without dispatching them.
pub(crate) fn draw(ui: &mut egui::Ui, st: &mut PresetUi, panel: &str, footer: FooterOptions<'_>) -> Vec<FooterAction> {
    let mut actions = Vec::new();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if footer.size_slider {
            let size = *st.sizes.get(panel).unwrap_or(&40.0);
            let mut next = size;
            ui.add_sized(vec2(90.0, 18.0), egui::Slider::new(&mut next, crate::pickers::browser::asset_browser::MIN_THUMB..=96.0).show_value(false))
                .on_hover_text(tl!("Thumbnail size (smallest: list)"));
            if (next - size).abs() > 0.01 {
                st.sizes.insert(panel.to_string(), next);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if footer.delete {
                let delete = delete_action(st, panel);
                let response = ui
                    .add_enabled_ui(delete.is_some(), |ui| IconButton::new(IconId::new("trash")).show(ui).response.clone().on_hover_text(tl!("Delete")))
                    .inner;
                if response.clicked()
                    && let Some(action) = delete
                {
                    actions.push(action);
                }
            }
            if footer.new_item {
                let new_item = ui
                    .add_enabled_ui(footer.new_item_enabled, |ui| IconButton::new(IconId::new("plus")).show(ui).response.clone().on_hover_text(footer.new_tip))
                    .inner;
                if new_item.clicked() {
                    actions.push(FooterAction::New);
                }
            }
            if footer.new_group && IconButton::new(IconId::new("folder")).show(ui).response.clone().on_hover_text(tl!("Create new group")).clicked() {
                actions.push(FooterAction::NewGroup);
            }
        });
    });
    actions
}

#[cfg(all(test, feature = "picker-tests-legacy"))]
mod tests {
    use super::{FooterAction, FooterOptions, delete_action};
    use crate::pickers::browser::path_identity_model::PickerId;
    use crate::pickers::state::PresetUi;
    use egui::vec2;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    #[test]
    fn pattern_new_is_disabled_shapes_new_is_absent_and_styles_new_is_present() {
        let mut patterns = Harness::builder().with_size(vec2(320.0, 100.0)).build_ui_state(
            |ui, state: &mut PresetUi| {
                super::draw(
                    ui,
                    state,
                    "patterns",
                    FooterOptions { new_item_enabled: false, ..FooterOptions::standard("Create new pattern from the selection") },
                );
            },
            PresetUi::default(),
        );
        crate::PhotocraftApp::setup_context(&patterns.ctx, crate::theme::AppTheme::pro_medium());
        patterns.run_steps(2);
        assert!(patterns.get_by_label("Create new pattern from the selection").accesskit_node().is_disabled());

        let mut styles = Harness::builder().with_size(vec2(320.0, 100.0)).build_ui_state(
            |ui, state: &mut PresetUi| {
                super::draw(ui, state, "styles", FooterOptions::standard("Create new style from the selected layer"));
            },
            PresetUi::default(),
        );
        crate::PhotocraftApp::setup_context(&styles.ctx, crate::theme::AppTheme::pro_medium());
        styles.run_steps(2);
        assert!(styles.query_by_label("Create new style from the selected layer").is_some());

        let mut shapes = Harness::builder().with_size(vec2(320.0, 100.0)).build_ui_state(
            |ui, state: &mut PresetUi| {
                super::draw(ui, state, "shapes", FooterOptions { new_item: false, ..FooterOptions::standard("Create new shape") });
            },
            PresetUi::default(),
        );
        crate::PhotocraftApp::setup_context(&shapes.ctx, crate::theme::AppTheme::pro_medium());
        shapes.run_steps(2);
        assert!(shapes.query_by_label("Create new shape").is_none());
        assert!(shapes.query_by_label("Create new group").is_some(), "Shapes retains its footer controls");
    }

    #[test]
    fn footer_delete_prefers_the_complete_browser_selection() {
        let mut state = PresetUi::default();
        state.set_selected_item("panel", "A", &[], "active");
        state.select_browser_node("panel", PickerId::group("A"), false);
        state.select_browser_node("panel", PickerId::item("B", "other"), true);

        assert!(matches!(delete_action(&state, "panel"), Some(FooterAction::DeleteSelection)));
    }

    #[test]
    fn footer_delete_falls_back_to_the_active_item_without_a_browser_selection() {
        let mut state = PresetUi::default();
        state.set_selected_item("panel", "A", &["Folder".into()], "active");

        assert!(matches!(
            delete_action(&state, "panel"),
            Some(FooterAction::DeleteItem { group, group_path, key })
                if group == "A" && group_path == ["Folder"] && key == "active"
        ));
    }

    #[test]
    fn footer_delete_is_disabled_after_the_browser_selection_is_cleared() {
        let mut state = PresetUi::default();
        state.set_selected_item("gradients", "A", &[], "active");
        state.browser_selection.insert("gradients".into(), Default::default());

        assert_eq!(delete_action(&state, "gradients"), None);
    }

    #[test]
    fn gradient_footer_delete_requires_a_browser_selection_even_if_an_active_preset_exists() {
        let mut state = PresetUi::default();
        state.set_selected_item("gradients", "A", &[], "active");

        assert_eq!(delete_action(&state, "gradients"), None);
    }
}
