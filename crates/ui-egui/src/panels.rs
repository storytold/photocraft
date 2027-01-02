//! Chrome around the canvas: title bar, options bar, toolbar, status bar, dock cards, Properties.

use craft::ui::patterns::blend_keys::{BlendKeyEntry, BlendShortcut};
#[cfg(test)]
mod arrow_after_row_click_tests;
#[cfg(test)]
use egui::{Rect, vec2};
use photocraft_color::BlendMode;
use photocraft_doc::LayerId;
use photocraft_engine::history_source_cmds::HistorySource;
use serde_json::{Value, json};

use crate::state::Tool;
#[cfg(test)]
use crate::theme;
use crate::{PhotocraftApp, icons};

pub mod actions;
pub mod adjust_ui;
pub(crate) mod adjustment_bottom_row;
#[cfg(test)]
mod adjustment_bottom_row_tests;
#[cfg(test)]
mod adjustments_panel_alt_click_tests;
#[cfg(test)]
mod adjustments_panel_disabled_tests;
pub mod apply_color;
pub mod apply_data_set_ui;
pub(crate) mod blend_preview;
#[cfg(test)]
mod blend_rows_tests;
pub(super) mod brand;
pub mod brush_panel;
pub mod brush_preview;
pub mod brush_sections;
mod brush_settings;
mod brush_settings_events;
#[cfg(test)]
mod brush_settings_preview_without_pen_tests;
#[cfg(test)]
mod brush_settings_tooltips_tests;
#[cfg(test)]
mod canvas_preview_keys_tests;
pub mod channels_panel;
pub mod chrome_ui;
pub mod clip_line_ui;
pub(crate) mod color;
pub mod color_hud;
pub mod color_panel_ui;
pub mod comps_ui;
pub(crate) mod content_credentials;
#[cfg(test)]
mod content_credentials_disable_tests;
#[cfg(test)]
mod content_credentials_menu_links_tests;
#[cfg(test)]
mod content_credentials_panel_tests;
pub mod doc_props_ui;
#[cfg(test)]
mod histogram_menu_shortcut_tests;
pub mod histogram_panel;
pub(crate) mod history;
pub mod history_menu_ui;
pub(crate) mod info;
pub mod layer_filter_ui;
pub mod layer_menu_ui;
pub mod layer_props_ui;
pub(super) mod layer_reveal;
pub mod layer_row_ui;
pub(super) mod layer_transfer;
mod layers;
#[cfg(test)]
mod stale_panel_keys_tests;
pub(crate) use layers::{HeldArrows as LayersHeldArrows, arrows_to_tool as layers_arrows_to_tool};
#[cfg(test)]
mod inactive_tab_menu_tests;
pub(crate) mod layers_events;
#[cfg(test)]
mod layers_eye_menu_tests;
#[cfg(test)]
mod layers_field_click_caret_tests;
#[cfg(test)]
mod layers_field_focus_release_tests;
#[cfg(test)]
mod layers_greyed_fields_focus_tests;
#[cfg(test)]
mod layers_group_ctrl_click_tests;
#[cfg(test)]
mod layers_label_color_circles_tests;
#[cfg(test)]
mod layers_mask_view_greyed_tests;
#[cfg(test)]
mod layers_opacity_fill_tab_cycle_tests;
#[cfg(test)]
mod layers_opacity_typing_commit_tests;
pub mod layers_panel_ui;
#[cfg(test)]
mod layers_pixels_after_mask_tests;
#[cfg(test)]
mod layers_row_click_channel_tests;
pub(crate) mod layers_tree;
#[cfg(test)]
mod libraries_add_menu_tests;
#[cfg(test)]
mod libraries_apply_tests;
pub(crate) mod libraries_panel;
#[cfg(test)]
mod libraries_panel_tests;
pub(super) mod mask_props_ui;
pub mod mask_thumbs_ui;
#[cfg(test)]
mod narrow_options_bar_icons_tests;
mod navigator;
pub(crate) mod options_bar;
pub(super) mod panel_docking;
pub(crate) mod plugins_panel;
#[cfg(test)]
mod plugins_panel_tests;
pub(crate) mod preset_browser;
pub mod preset_panels;
mod properties;
pub(crate) mod region_versions;
pub(crate) mod registry;
pub mod smart_ui;
pub(crate) mod status_bar;
#[cfg(test)]
mod status_bar_item_per_document_tests;
#[cfg(test)]
mod status_bar_profile_lab_bitmap_tests;
#[cfg(test)]
mod styles_panel_none_thumbnail_tests;
#[cfg(test)]
mod swatches_menu_shortcut_tests;
pub mod swatches_ui;
pub(super) mod timeline_ui;
pub(crate) mod title_bar;
pub(crate) mod tool_commands;
pub(crate) mod toolbar;
pub mod type_panels_ui;
pub(super) mod variables_ui;

#[cfg(test)]
pub(crate) use history::select_snapshot;
pub(crate) use history::selected_snapshot;
pub(crate) use info::{SamplerReadouts, sampler_readouts};
pub(crate) use layers::blend_options;
pub(crate) use layers_tree::listed_filter;
pub use options_bar::options_bar;
pub(crate) use properties::{frame_end as properties_frame_end, frame_start as properties_frame_start, shown as properties_shown};
pub(crate) use status_bar::document_window_status;
pub use status_bar::status_bar;
pub use title_bar::{title_bar, window_title};
#[cfg(test)]
use toolbar::color_chips;
pub use toolbar::toolbar;
pub(crate) use toolbar::{QUICK_MASK, run_quick_mask};

/// Photoshop's Shift+Alt letter position of blend mode `m`; `None` for the modes without a letter (Darker Color,
/// Lighter Color, Subtract, Divide) and for PhotoCraft's own extra modes.
pub(crate) fn blend_shortcut(m: BlendMode) -> Option<BlendShortcut> {
    Some(match m {
        BlendMode::Normal => BlendShortcut::Normal,
        BlendMode::Dissolve => BlendShortcut::Dissolve,
        BlendMode::PassThrough => BlendShortcut::PassThrough,
        BlendMode::Darken => BlendShortcut::Darken,
        BlendMode::Multiply => BlendShortcut::Multiply,
        BlendMode::ColorBurn => BlendShortcut::ColorBurn,
        BlendMode::LinearBurn => BlendShortcut::LinearBurn,
        BlendMode::Lighten => BlendShortcut::Lighten,
        BlendMode::Screen => BlendShortcut::Screen,
        BlendMode::ColorDodge => BlendShortcut::ColorDodge,
        BlendMode::LinearDodge => BlendShortcut::LinearDodge,
        BlendMode::Overlay => BlendShortcut::Overlay,
        BlendMode::SoftLight => BlendShortcut::SoftLight,
        BlendMode::HardLight => BlendShortcut::HardLight,
        BlendMode::VividLight => BlendShortcut::VividLight,
        BlendMode::LinearLight => BlendShortcut::LinearLight,
        BlendMode::PinLight => BlendShortcut::PinLight,
        BlendMode::HardMix => BlendShortcut::HardMix,
        BlendMode::Difference => BlendShortcut::Difference,
        BlendMode::Exclusion => BlendShortcut::Exclusion,
        BlendMode::Hue => BlendShortcut::Hue,
        BlendMode::Saturation => BlendShortcut::Saturation,
        BlendMode::Color => BlendShortcut::Color,
        BlendMode::Luminosity => BlendShortcut::Luminosity,
        _ => return None,
    })
}

/// The entry of blend mode `m` under the app's `key`, for every blend list the framework builds, with the glyph of
/// its group before the label (#18374). A mode without a PSD equivalent is a layer's own extra mode, which every list
/// puts after Luminosity: it heads a group of its own, so the modes between two separators keep sharing one glyph.
pub(crate) fn blend_entry<K>(key: K, m: BlendMode) -> BlendKeyEntry<K> {
    let entry = match blend_shortcut(m) {
        Some(s) => BlendKeyEntry::new(key, s),
        None => BlendKeyEntry::unlettered(key),
    };
    let entry = entry.icon(blend_glyph(m));
    if m.has_psd_equivalent() { entry } else { entry.heads_group() }
}

/// The painting modes Behind and Clear, which sit in the Normal group of a tool's or Fill's list: its glyph (#18374).
pub(crate) fn painting_mode_entry<K>(key: K, behind: bool) -> BlendKeyEntry<K> {
    let entry = if behind { BlendKeyEntry::behind(key) } else { BlendKeyEntry::clear(key) };
    entry.icon(blend_glyph(BlendMode::Normal))
}

/// The groups the blend lists separate, one glyph each (#18374): the glyph shows before every mode in the lists and
/// before a blended layer's mode on its Layers row, so a mode's kind reads at a glance. Six glyphs stay apart at row
/// size where one per mode would not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BlendGroup {
    Normal,
    Darken,
    Lighten,
    Contrast,
    Inversion,
    Component,
}

impl BlendGroup {
    /// The group of mode `m`: the separator-bounded group of the layer menu, and for the modes without a PSD
    /// equivalent the group whose effect they share (the burn variant darkens; the dodge variant, Reflect and Glow
    /// lighten; Negation and Xor invert).
    pub(crate) fn of(m: BlendMode) -> Self {
        use BlendMode as M;
        match m {
            M::PassThrough | M::Normal | M::Dissolve => Self::Normal,
            M::Darken | M::Multiply | M::ColorBurn | M::LinearBurn | M::DarkerColor | M::PaintNetColorBurn => Self::Darken,
            M::Lighten | M::Screen | M::ColorDodge | M::LinearDodge | M::LighterColor | M::PaintNetColorDodge | M::Reflect | M::Glow => Self::Lighten,
            M::Overlay | M::SoftLight | M::HardLight | M::VividLight | M::LinearLight | M::PinLight | M::HardMix => Self::Contrast,
            M::Difference | M::Exclusion | M::Subtract | M::Divide | M::Negation | M::Xor => Self::Inversion,
            M::Hue | M::Saturation | M::Color | M::Luminosity => Self::Component,
        }
    }

    /// The group's glyph, from the app's icon set.
    pub(crate) fn icon(self) -> craft::behavior::IconId {
        craft::behavior::IconId::new(match self {
            Self::Normal => "blend-normal",
            Self::Darken => "blend-darken",
            Self::Lighten => "blend-lighten",
            Self::Contrast => "blend-contrast",
            Self::Inversion => "blend-inversion",
            Self::Component => "blend-component",
        })
    }

    /// The glyph's name for a screen reader and its tooltip, translated.
    pub(crate) fn name(self) -> String {
        match self {
            Self::Normal => tl!("Normal modes"),
            Self::Darken => tl!("Darken modes"),
            Self::Lighten => tl!("Lighten modes"),
            Self::Contrast => tl!("Contrast modes"),
            Self::Inversion => tl!("Inversion modes"),
            Self::Component => tl!("Component modes"),
        }
        .to_string()
    }
}

/// The glyph of blend mode `m`'s group.
pub(crate) fn blend_glyph(m: BlendMode) -> craft::behavior::IconId {
    BlendGroup::of(m).icon()
}

#[cfg(test)]
mod color_tests;

#[cfg(test)]
mod fx_drag_tests;

#[cfg(test)]
mod mask_alt_drag_trash_tests;

#[cfg(test)]
mod unsupported_marker_tests;

#[cfg(test)]
mod adjustment_row_glyph_tests;
#[cfg(test)]
mod layers_footer_new_layer_tests;
#[cfg(test)]
mod layers_footer_refused_tests;
#[cfg(test)]
mod layers_new_adjustment_button_ellipsis_tests;
#[cfg(test)]
mod layers_new_adjustment_button_order_tests;

#[cfg(test)]
mod blend_group_glyph_tests;

#[cfg(test)]
mod swatch_type_tests {
    use super::*;
    use egui_kittest::Harness;

    /// The Color panel only acts on an edit. A colour's round trip through the panel's models isn't
    /// exact for every colour (#D8452E isn't), and writing it back every frame would recolour
    /// selected type the moment it was selected.
    #[test]
    fn idle_color_panel_leaves_the_foreground_and_selected_type_alone() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
        let id = app.run("type.create", json!({"text": "Hello world", "size": 40, "x": 20, "y": 100, "color": "#ffffff"})).unwrap()["layer"].as_u64().unwrap();
        app.run("tools.setColors", json!({"foreground": "#d8452e"})).unwrap();
        let fg = app.session.tools.foreground;
        app.ui.tool = Tool::Type;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer: id,
            document: None,
            caret: 0,
            anchor: 5,
            session: "s".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
        });
        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(vec2(300.0, 300.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::color::panel(app, ui), app);
        h.run_steps(4);
        assert_eq!(h.state().session.tools.foreground, fg);
        let st = h.state().session.active().unwrap();
        let Some(photocraft_doc::LayerContent::Text(t)) = st.doc.layer(photocraft_doc::LayerId(id)).map(|l| &l.content) else { panic!("type layer") };
        assert_eq!(t.char_runs().len(), 1, "still one white run");
    }
}

#[cfg(test)]
mod type_flyout_tests;

#[cfg(test)]
mod clipping_indicator_tests;

#[cfg(test)]
mod curves_points_mode_tests;

#[cfg(test)]
mod mask_entry_alert_tests;
#[cfg(test)]
mod mask_field_tooltip_tests;
#[cfg(test)]
mod mask_properties_tests;

#[cfg(test)]
mod color_lookup_layer_props_tests;

#[cfg(test)]
mod color_lookup_layer_order_captions_tests;

#[cfg(test)]
mod properties_transform_field_focus_in_box_tests;
#[cfg(test)]
mod properties_transform_session_edit_tests;

#[cfg(test)]
mod history_panel_select_tests;

#[cfg(test)]
mod history_buttons_disabled_tests;

#[cfg(test)]
mod histogram_compact_source_tests;
#[cfg(test)]
mod histogram_float_levels_tests;
#[cfg(test)]
mod histogram_readout_clear_tests;
#[cfg(test)]
mod histogram_source_fallback_tests;

#[cfg(test)]
mod layers_alt_drag_only_layer_tests;
#[cfg(test)]
mod layers_drop_above_background_tests;
#[cfg(test)]
mod layers_empty_group_drop_tests;
#[cfg(test)]
mod layers_replace_mask_tests;
#[cfg(test)]
mod layers_vector_mask_drop_tests;

#[cfg(test)]
mod toolbar_reset_columns_tests;
