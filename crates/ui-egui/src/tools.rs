pub mod adjustment_brush;
pub(super) mod align_bar;
#[cfg(test)]
mod align_panel_tests;
pub mod analysis;
pub mod artboard_tool;
pub mod bg_eraser_popup;
pub(crate) mod brush_cursor;
pub mod brush_feedback;
pub mod brush_picker;
pub mod brush_refusal;
pub mod brush_resize;
pub(super) mod cam_transform;
pub mod cas_transform;
pub(crate) mod compare_task_bar;
pub mod crop_presets;
pub mod crop_task_bar;
pub mod crop_ui;
pub mod cutout_task_bar;
pub mod direct_select;
pub mod eraser_ui;
pub mod eyedropper_ui;
pub mod frame_tool;
pub mod gradient_task_bar;
pub mod gradient_ui;
pub mod magnetic_lasso_ui;
pub mod mask_task_bar;
pub mod move_box;
pub mod move_distance;
pub mod move_hover;
pub mod move_lock;
pub mod move_mods;
pub mod object_finder;
pub mod option_cells;
pub(super) mod paint_picker;
pub mod path_components;
pub mod perspective_crop_ui;
pub mod perspective_ui;
pub mod place_action_bar;
pub mod puppet_ui;
pub(crate) mod quick_selection_preview;
#[cfg(test)]
mod remove_size_field_tests;
pub mod retouch_ui;
pub mod selection_brush_preview;
pub mod selection_task_bar;
pub mod shape_controls;
pub(super) mod shape_gradient_ui;
pub(crate) mod shape_options;
pub(super) mod shape_paint_ui;
pub mod shape_stroke_ui;
pub mod shape_task_bar;
pub mod slice_ui;
pub mod stroke_constraint;
pub mod stroke_trace;
pub mod stroke_trail;
pub mod symmetry_ui;
pub(super) mod tool_reset;
pub mod transform_fx;
pub mod transform_task_bar;
pub mod transform_tool;
pub(super) mod type_box_preview;
pub(super) mod type_font_preview;
pub mod type_path_placement;
pub mod type_tool;
pub(super) mod type_transform;
pub mod vector_ui;

#[cfg(test)]
mod ellipse_default_stroke_tests;

#[cfg(test)]
mod art_history_angle_degree_sign_tests;
#[cfg(test)]
mod art_history_angle_scrub_icon_tests;

#[cfg(test)]
mod art_history_fields_tests;

#[cfg(test)]
mod art_history_mode_list_colour_mode_tests;

#[cfg(test)]
mod art_history_default_style_tests;
#[cfg(test)]
mod count_group_defaults_tests;
#[cfg(test)]
mod gradient_mode_greyed_tests;
#[cfg(test)]
mod shape_pixel_snap_outward_tests;

#[cfg(test)]
mod count_show_extras_tests;
#[cfg(test)]
mod crop_fill_enabled_tests;
#[cfg(test)]
mod crop_fill_label_tests;
#[cfg(test)]
mod crop_fill_layer_switch_tests;
#[cfg(test)]
mod crop_layers_panel_commit_tests;
#[cfg(test)]
mod crop_mode_tests;
#[cfg(test)]
mod crop_ratio_field_range_tests;
#[cfg(test)]
mod crop_selection_frame_tests;
#[cfg(test)]
mod crop_size_field_range_tests;
#[cfg(test)]
mod crop_size_limits_resolution_tests;
#[cfg(test)]
mod crop_ui_fill_multi_layer_tests;
#[cfg(test)]
mod freeform_shift_tests;
#[cfg(test)]
mod gradient_enter_picker_tests;
#[cfg(test)]
mod gradient_enter_second_press_tests;
#[cfg(test)]
mod gradient_options_bar_mode_tests;
#[cfg(test)]
mod gradient_picker_gear_menu_tests;
#[cfg(test)]
mod gradient_preset_picker_tests;
#[cfg(test)]
mod line_tool_defaults_tests;
#[cfg(test)]
mod magnetic_lasso_alt_segment_cursor_tests;
#[cfg(test)]
mod magnetic_lasso_caps_lock_centre_tests;
#[cfg(test)]
mod magnetic_lasso_close_cursor_tests;
#[cfg(test)]
mod magnetic_lasso_cursor_inside_selection_tests;
#[cfg(test)]
mod magnetic_lasso_straight_segment_tests;
#[cfg(test)]
mod note_import_show_tests;
#[cfg(test)]
mod object_finder_overlay_tests;
#[cfg(test)]
mod object_selection_gear_heading_tests;
#[cfg(test)]
mod object_selection_gear_tests;
#[cfg(test)]
mod object_selection_mode_tests;
#[cfg(test)]
mod object_selection_show_all_tests;
#[cfg(test)]
mod path_options_color_tests;
#[cfg(test)]
mod path_selection_bar_order_tests;
#[cfg(test)]
mod path_selection_ctrl_direct_tests;
#[cfg(test)]
mod path_selection_locked_shape_tests;
#[cfg(test)]
mod path_selection_options_checkboxes_tests;
#[cfg(test)]
mod path_selection_select_mode_tests;
#[cfg(test)]
mod path_selection_shape_over_saved_path_tests;
#[cfg(test)]
mod pen_ctrl_alt_path_selection_tests;
#[cfg(test)]
mod pen_ctrl_cursor_tests;
#[cfg(test)]
mod symmetry_unsupported_alert_tests;

#[cfg(test)]
mod quick_selection_angle_tests;

#[cfg(test)]
mod art_history_reset_tip_tests;

#[cfg(test)]
mod object_selection_not_found_tests;

#[cfg(test)]
mod options_bar_field_labels_tests;
#[cfg(test)]
mod remove_overlay_options_tests;
#[cfg(test)]
mod retouch_angle_scrub_icon_tests;
