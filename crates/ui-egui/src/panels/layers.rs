use craft::theme::variant::Tone;
use craft::ui::contract::Show as _;
use craft::ui::menu::MenuRow;
use craft::ui::notices::{Notice, NoticeLayout};

use super::{BlendMode, LayerId, PhotocraftApp};

// ----------------------------------------------------------------------------- layers

/// The Layers panel's blend modes: Photoshop's, plus the layer's own Paint.NET mode when it has one
/// (an imported `.pdn`), so the menu matches Photoshop's for every other layer.
pub(crate) fn blend_options(groups: bool, current: BlendMode) -> Vec<(BlendMode, &'static str)> {
    let own = Some(current).filter(|m| !m.has_psd_equivalent());
    std::iter::once(BlendMode::PassThrough).filter(|_| groups).chain(BlendMode::LAYER_MODES).chain(own).map(|m| (m, m.label())).collect()
}

pub(super) fn layers(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    use craft::layers::ui::panel::LayersPanel;
    use craft::layers::ui::thumbs::LayerThumb;
    use craft::ui::contract::Bind;
    use craft::ui::primitives::textures::{ThumbnailOptions, Thumbnails};

    use super::layers_tree::{self, PhotoThumbs};

    // A Move-way pick of a layer opens its groups only when the Move option says so (#11381).
    let reveal = app.pending_reveal;
    let ctx = ui.ctx().clone();
    // Thumbnail Contents is the clip preference alone, so the panel reads it each pass.
    app.ui.layers_settings.options.thumbnail_contents = crate::layers_panel_ui::thumbnail_contents(app);
    let Some(st) = app.session.active_tracked() else {
        layers_tree::no_model(app);
        let _ = Notice::new(Tone::Neutral, tl!("No document")).layout(NoticeLayout::Centred).show(ui);
        return;
    };
    // While the drag shows another document, its rows take no drop.
    let foreign = crate::layer_transfer::source(app, &ctx).is_some_and(|source| source != st.doc.id);
    let settings = &app.ui.layers_settings;
    // The tree borrows the app for the pass, so the filter is bound through a copy and stored back after it.
    let mut filter = app.ui.layer_filter.clone();
    let before = filter.clone();
    let picked = crate::smart_ui::selected(&app.smart_filter_picks, &st.doc, st.active_layer);
    let model = layers_tree::model(app, st, &filter, foreign, picked);
    let Some(tree) = &*model else { return };
    let thumbs = Thumbnails::<LayerThumb<LayerId>>::in_context(&ctx, "photocraft-layer-thumbs", ThumbnailOptions::new());
    let source = PhotoThumbs::new(app, &st.doc);
    let mut panel = LayersPanel::new(tree)
        .settings(settings)
        .thumbnails(&thumbs, &source)
        .filter(Bind::bound(&mut filter))
        .row_menu(|target| layers_tree::row_menu(app, tree, target).into_iter().map(MenuRow::from).collect())
        .document(st.doc.id);
    if let Some((id, groups)) = reveal {
        panel = panel.reveal(id, groups);
    }
    if let Some(key) = crate::shortcuts::chord(app, "layer.hideLayers") {
        panel = panel.visibility_key(key);
    }
    if app.find_layers_focus {
        panel = panel.focus_filter_name();
    }
    if let Some(id) = app.layers_rename {
        panel = panel.start_rename(id);
    }
    let out = panel.show(ui);
    // A press in the panel marks the key focus it gives the rows as a click's; the mark lasts while the rows keep the
    // focus, and goes once they lose it with the pointer at rest (Tab elsewhere, a click on another panel).
    let panel = ui.max_rect();
    let (pressed_here, pointer_busy) = ctx.input(|i| {
        let here = i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|at| panel.contains(at));
        (here, i.pointer.any_down() || i.pointer.any_released())
    });
    // A measuring run or a replay reports no focus: only the real run's says where the keys go.
    if out.requests_taken {
        app.layers_rows_clicked = pressed_here || (app.layers_rows_clicked && (out.focused || pointer_busy));
        app.layers_rows_focused = out.focused;
    }
    if out.requests_taken {
        crate::layer_reveal::take(app);
        app.find_layers_focus = false;
        app.layers_rename = None;
    }
    if filter != before {
        app.ui.layer_filter = filter;
    }
    if out.hovered.is_some() {
        app.hover_layer = out.hovered;
    }
    // Preview on Canvas When Reordering Layers: the move the release would make.
    match out.drop_preview.as_ref().filter(|_| app.ui.layers_settings.options.preview_on_canvas_when_reordering) {
        Some(mv) => crate::layers_panel_ui::preview_reorder(app, &super::layers_events::move_params(mv)),
        None => app.reorder_preview = None,
    }
    super::layers_events::apply_layers_events(app, &ctx, out.events);
}

/// The arrow keys of rows a click focused go to the tool, as they do with the canvas focused: the Move tool nudges the
/// selected layers, a selection tool moves the outline (`move_mods::arrow_key`). A click on a row does not take the
/// arrows from the canvas in the reference application. A key the tool does not use stays for the rows, and rows
/// reached with Tab keep their arrows. Runs on the frame's raw input, before the rows' key focus takes the keys.
pub(crate) fn arrows_to_tool(app: &mut PhotocraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    if !(app.layers_rows_clicked && app.layers_rows_focused) || ctx.text_edit_focused() {
        return;
    }
    let platform = craft::keymap::Platform::current();
    let time = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    let outline_open = app.canvas_tools.selection.outline_open();
    raw.events.retain(|event| {
        let egui::Event::Key { key, pressed: true, modifiers, .. } = event else { return true };
        let direction = match key {
            egui::Key::ArrowLeft => egui::vec2(-1.0, 0.0),
            egui::Key::ArrowRight => egui::vec2(1.0, 0.0),
            egui::Key::ArrowUp => egui::vec2(0.0, -1.0),
            egui::Key::ArrowDown => egui::vec2(0.0, 1.0),
            _ => return true,
        };
        let mods = craft::keymap::Mods::from_egui(modifiers, platform);
        !crate::move_mods::arrow_key(app, direction, mods, time, outline_open)
    });
}
