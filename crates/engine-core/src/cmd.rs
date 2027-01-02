//! The engine's commands and the helpers they share. Ids follow Photoshop's menu structure (see
//! the parity checklist).

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Adjustment, Document, Fill, Layer, LayerContent, LayerId, LayerMask, Size};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::{EngineError, Result, Session, inspect, pixels};

/// A journaled [`CommandSpec`] from its id, label, menu path, shortcut, params, `enabled` and
/// `run`: the form the engine crates' command tables use, as `cmd!`.
#[macro_export]
macro_rules! command_spec {
    ($id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        $crate::registry::CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run, journal: true }
    };
}

macro_rules! cmd {
    ($($spec:tt)*) => { $crate::command_spec!($($spec)*) };
}

pub mod actions_cmds;
pub mod actions_edit_cmds;
pub mod adjust_cmds;
mod adjust_params;
#[cfg(test)]
mod adjustment_modify_history_tests;
#[cfg(test)]
mod adjustment_vibrance_history_merge_tests;
pub mod analysis_cmds;
#[cfg(test)]
mod arrange_history_names_tests;
pub mod artboard_cmds;
pub mod asset_library_cmds;
#[cfg(test)]
mod assign_profile_32bit_linear_tests;
pub mod atn_cmds;
#[cfg(test)]
mod auto_color_enabled_tests;
#[cfg(test)]
mod auto_color_midtones_tests;
pub mod automate_cmds;
pub mod background_cmds;
pub mod before_image_cmds;
#[cfg(test)]
mod bitmap_to_gray_ratio_tests;
#[cfg(test)]
mod black_white_refusals_tests;
#[cfg(test)]
mod brightness_contrast_refusals_tests;
pub mod brush_preset_cmds;
pub mod channel_cmds;
#[cfg(test)]
mod channel_mixer_refusals_tests;
#[cfg(test)]
mod clip_refused_tests;
pub mod color_cmds;
#[cfg(test)]
mod color_lookup_refusals_tests;
pub mod color_to_alpha_cmds;
pub mod contour_lib_cmds;
#[cfg(test)]
mod count_delete_group_tests;
#[cfg(test)]
mod count_history_names_tests;
#[cfg(test)]
mod count_record_label_tests;
#[cfg(test)]
mod count_resize_tests;
#[cfg(test)]
mod create_layer_bevel_tests;
#[cfg(test)]
mod curves_layer_lab_params_tests;
pub mod cutout_cmds;
pub mod distort_cmds;
pub mod document_preset_cmds;
pub mod edit_cmds;
pub mod edit_menu_cmds;
mod enabled;
pub mod export_preset_cmds;
#[cfg(test)]
mod exposure_mode_refusal_tests;
pub mod exr_cmds;
pub mod extra_cmds;
pub mod file_cmds;
#[cfg(test)]
mod fill_path_empty_tests;
#[cfg(test)]
mod fill_path_several_layers_tests;
#[cfg(test)]
mod flame_arrangement_tests;
#[cfg(test)]
mod flame_history_tests;
#[cfg(test)]
mod flame_path_length_tests;
pub mod float_cmds;
pub mod font_library_cmds;
pub mod frame_cmds;
pub mod fx_view_cmds;
pub mod fx_visibility_cmds;
pub mod gallery_cmds;
pub mod generative_cmds;
pub mod gradient_fill_cmds;
#[cfg(test)]
mod gradient_fill_convert_empty_tests;
#[cfg(test)]
mod gradient_fill_default_name_tests;
pub mod group_view_cmds;
#[cfg(test)]
mod grow_group_active_tests;
#[cfg(test)]
mod grow_transparent_tests;
#[cfg(test)]
mod history_brush_default_source_tests;
#[cfg(test)]
mod history_brush_future_source_tests;
pub mod history_cmds;
pub mod history_menu_cmds;
pub mod history_options_cmds;
#[cfg(test)]
mod history_select_channel_view_tests;
pub mod history_select_cmds;
pub mod history_source_cmds;
#[cfg(test)]
mod hue_saturation_enabled_tests;
#[cfg(test)]
mod hue_saturation_layer_enabled_tests;
pub mod image_cmds;
pub mod layer_cleanup;
#[cfg(test)]
mod layer_cleanup_delete_tests;
pub mod layer_copy_cmds;
#[cfg(test)]
mod layer_duplicate_artboard_canvas_tests;
#[cfg(test)]
mod layer_duplicate_artboard_overlap_tests;
#[cfg(test)]
mod layer_duplicate_artboard_tests;
#[cfg(test)]
mod layer_duplicate_centre_rounding_tests;
#[cfg(test)]
mod layer_duplicate_keeps_source_active_tests;
#[cfg(test)]
mod layer_duplicate_multi_history_tests;
#[cfg(test)]
mod layer_duplicate_new_document_history_tests;
#[cfg(test)]
mod layer_duplicate_new_document_name_tests;
#[cfg(test)]
mod layer_duplicate_out_of_artboard_tests;
#[cfg(test)]
mod layer_from_background_name_tests;
pub mod layer_label_cmds;
pub mod layer_list_cmds;
#[cfg(test)]
mod layer_mask_delete_no_mask_tests;
#[cfg(test)]
mod layer_mask_overlay_per_document_tests;
pub mod layer_mask_props_cmds;
#[cfg(test)]
mod layer_mask_toggle_history_tests;
pub mod layer_menu_cmds;
#[cfg(test)]
mod layer_merge_clipping_mask_tests;
pub mod layer_multi_cmds;
pub mod layer_nav_cmds;
mod layer_params;
mod layer_references;
#[cfg(test)]
mod layer_style_background_enabled_tests;
pub mod lens_cmds;
#[cfg(test)]
mod lock_layers_group_and_layer_tests;
#[cfg(test)]
mod lock_layers_toggle_tests;
pub mod magnetic_cmds;
#[cfg(test)]
mod mask_view_backslash_from_gray_tests;
pub mod mask_view_cmds;
pub mod migrate_cmds;
pub mod mode_cmds;
#[cfg(test)]
mod mode_indexed_preserve_exact_tests;
pub mod multichannel_cmds;
#[cfg(test)]
mod new_document_gray_fill_tests;
#[cfg(test)]
mod new_document_history_name_tests;
#[cfg(test)]
mod new_document_unsaved_tests;
mod ops;
mod params;
pub mod pattern_cmds;
pub mod pattern_fill_cmds;
#[cfg(test)]
mod pattern_fill_name_counter_tests;
pub mod perspective_crop_cmds;
#[cfg(test)]
mod perspective_crop_refuse_tests;
#[cfg(test)]
mod perspective_crop_vector_layers_tests;
pub mod photo_cmds;
#[cfg(test)]
mod picture_frame_history_tests;
#[cfg(test)]
mod picture_frame_ranges_tests;
#[cfg(test)]
mod picture_frame_small_area_tests;
pub mod plugin_cmds;
pub mod preset_import_cmds;
pub mod print_cmds;
#[cfg(test)]
mod rasterize_fill_content_shape_tests;
#[cfg(test)]
mod remove_background_locked_layer_tests;
#[cfg(test)]
mod remove_background_mask_target_tests;
pub mod render_cmds;
#[cfg(test)]
mod rotate_canvas_bitmap_tests;
#[cfg(test)]
mod solid_fill_behind_tests;
#[cfg(test)]
mod solid_fill_lock_pixels_tests;
#[cfg(test)]
mod solid_fill_name_counter_tests;

#[cfg(test)]
mod solid_fill_edit_history_name_tests;
#[cfg(test)]
mod tree_history_tests;
#[cfg(test)]
mod vibrance_use_legacy_tests;

#[cfg(test)]
mod rotate_canvas_guides_tests;
pub mod sample_cmds;

pub mod select_extra_cmds;
pub mod selection_cmds;
#[cfg(test)]
mod selective_color_refusals_tests;
#[cfg(test)]
mod set_colors_range_tests;
pub mod slice_cmds;
pub mod smart_cmds;
pub mod smartselect_cmds;
pub mod solid_fill_cmds;
pub mod style_asl_cmds;
#[cfg(test)]
mod style_import_again_tests;
pub mod swatch_cmds;
pub mod symmetry_cmds;
#[cfg(test)]
mod symmetry_path_delete_tests;
#[cfg(test)]
mod symmetry_paths_tests;
pub mod table;
pub mod timeline_cmds;
pub mod transform_cmds;
#[cfg(test)]
mod transform_preset_history_name_tests;
#[cfg(test)]
mod transform_preset_refusal_tests;
#[cfg(test)]
mod transform_presets_background_tests;
#[cfg(test)]
mod tree_selection_tests;
pub mod type_cmds;
#[cfg(test)]
mod type_create_special_modes_refused_tests;
pub mod type_dynamic_cmds;
pub mod type_edit_steps;
pub mod type_extra_cmds;
#[cfg(test)]
mod type_indexed_mode_tests;
pub mod type_match_font_cmds;
#[cfg(test)]
mod type_match_font_dialog_tests;
pub mod type_restyle;
#[cfg(test)]
mod type_size_step_tests;
pub mod type_spell_cmds;
#[cfg(test)]
mod type_variable_weight_tests;
pub mod variables_cmds;
mod vector_clipboard;
pub mod vector_cmds;
#[cfg(test)]
mod vibrance_white_balance_tests;
pub mod video_cmds;
pub mod vp_cmds;
pub mod warp_cmds;
pub mod web_cmds;
pub mod wia_cmds;

pub(crate) use adjust_params::inject_kind;
use adjust_params::{adjust_mode, destructive_adjust, doc_mode, new_adjustment};
pub use adjust_params::{adjustment_from_params, adjustment_kind};
pub use enabled::GROUP_LOCKED;
pub use enabled::always;
pub use enabled::check_all_unlocked;
pub use enabled::check_pixels_unlocked;
pub(crate) use enabled::fill_several_layers_refusal;
pub use enabled::has_pixel_or_channel;
pub use enabled::is_mask_target;
pub use enabled::needs_selection;
pub(crate) use enabled::needs_selection_refusal;
pub use enabled::paint_surface;
use enabled::{can_redo, can_undo, has_doc, has_layer, has_selection};
pub(crate) use enabled::{check_layer_style_target, layer_style_allowed_with, layer_style_background_refusal, layer_style_rejects_background};
pub use layer_params::explicit_layer;
pub use layer_params::layer_param;
pub use layer_params::mask_at_depth;
pub use layer_params::selection_mask;
pub(crate) use layer_params::{NEW_LAYER_PATH, layer_listing, layer_panel_option, mask_new_layer};
pub(crate) use layer_references::{recorded_drop, recorded_layer, recorded_layer_in};
pub use ops::translate_layer;
use ops::{arrange, merge_down, merge_group, move_mask, set_mask, set_mask_and_deselect};
pub(crate) use ops::{layer_copy, translate_layer_wrapped};
pub use params::cmyk_param;
pub use params::color_param;
pub use params::parse_hex;
pub use params::u32_id;
pub use params::u32_id_param;
use params::{bad, set_clipped};
pub(crate) use params::{check_f32_values, int, int_i32};
pub use photocraft_color::blend::parse_blend;
pub use table::model::layer_menu::delete_refusal;

pub use crate::registry::{CommandSpec, list_entry, list_entry_matches, search_keywords};
pub use crate::registry::{command_specs, find};

#[cfg(test)]
mod set_props_tests {
    use super::*;

    #[test]
    fn opacity_and_fill_outside_zero_to_one_are_refused_not_clamped() {
        // #5242: `55` (a percentage, as the Layer Style commands take) used to become 100 %.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.setProps", json!({"opacity": 0.55, "fill": 0.4})).unwrap();
        let layer = |s: &Session| {
            let d = s.active().unwrap();
            let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
            (l.opacity, l.fill_opacity)
        };
        assert_eq!(layer(&s), (0.55, 0.4));
        for bad in [json!({"opacity": 55}), json!({"opacity": -0.1}), json!({"fill": 1.5}), json!({"opacity": "50%"}), json!({"opacity": 0.5, "fill": 40})] {
            let e = s.execute("layer.setProps", bad.clone()).unwrap_err().to_string();
            assert!(e.contains("0..1"), "{bad}: {e}");
            assert_eq!(layer(&s), (0.55, 0.4), "{bad} left the layer alone");
        }
        s.execute("layer.setProps", json!({"opacity": 0, "fill": 1})).unwrap();
        assert_eq!(layer(&s), (0.0, 1.0));
    }
}

#[cfg(test)]
mod parse_hex_tests {
    use super::parse_hex;

    #[test]
    fn signs_and_other_non_hex_characters_are_rejected() {
        for bad in ["#+f+f+f", "+f+f+f+f", "#-f0000", "#gg0000", "#0f0f+f"] {
            assert_eq!(parse_hex(bad), None, "{bad:?} is not hex digits");
        }
        let g = 15.0 / 255.0;
        assert_eq!(parse_hex("#0f0f0f"), Some([g, g, g, 1.0]));
        assert_eq!(parse_hex("#0f0f0fff"), Some([g, g, g, 1.0]));
    }
}

#[cfg(test)]
mod color_balance_identity_tests;

#[cfg(test)]
mod fill_path_mask_tests;

#[cfg(test)]
mod fill_path_locked_transparency_tests;

#[cfg(test)]
mod fill_path_preserve_tests;

#[cfg(test)]
mod fill_path_contents_tests;

#[cfg(test)]
mod fill_path_bitmap_tests;
