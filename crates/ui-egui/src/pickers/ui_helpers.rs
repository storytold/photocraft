//! Small UI helpers shared by the migrated picker surfaces.

/// Paint a framework catalog icon inside a fixed rectangle.
pub(crate) fn paint_icon(ui: &mut egui::Ui, rect: egui::Rect, name: &'static str, tint: egui::Color32) {
    use craft::ui::contract::Show as _;
    let mut icon_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)));
    icon_ui.set_min_size(rect.size());
    icon_ui.set_max_size(rect.size());
    let spec = craft::ui::primitives::IconSpec::svg(craft::behavior::IconId::new(name)).color(craft::ui::style::StyleColor(tint));
    craft::ui::display::Icon::new(spec).show(&mut icon_ui);
}
