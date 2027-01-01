//! The painting commands, one module per tool family, and their command-table fragments.

macro_rules! cmd {
    ($($spec:tt)*) => { photocraft_engine_core::command_spec!($($spec)*) };
}

#[cfg(test)]
mod adjustment_brush_choose_object_tests;
#[cfg(test)]
mod adjustment_brush_choose_rect_tests;
#[cfg(test)]
mod adjustment_brush_clarity_grain_entries_tests;
pub mod adjustment_brush_cmds;
#[cfg(test)]
mod adjustment_brush_cmds_tests;
#[cfg(test)]
mod adjustment_brush_gradient_map_start_tests;
#[cfg(test)]
mod adjustment_brush_light_entry_tests;
#[cfg(test)]
mod adjustment_brush_new_kinds_tests;
pub mod brush_cmds;
pub mod brush_key_cmds;
pub mod eraser_cmds;
pub mod face_cmds;
pub mod fill_cmds;
pub mod fill_key_cmds;
#[cfg(test)]
mod gradient_alpha_method_tests;
#[cfg(test)]
mod gradient_behind_mode_tests;
#[cfg(test)]
mod gradient_mask_history_name_tests;
#[cfg(test)]
mod gradient_mask_opacity_half_tests;
#[cfg(test)]
mod paint_bucket_indexed_palette_tests;
pub mod paint_cmds;
pub mod pick_cmds;
pub mod redeye_cmds;
pub mod retouch_cmds;
pub mod sampler_cmds;
#[cfg(test)]
mod selection_brush_closed_fill_tests;
pub mod selection_brush_cmds;
#[cfg(test)]
mod selection_brush_cmds_tests;
pub mod stamp_cmds;
pub mod table;

/// [`has_paintable`], or an 8-bit Multichannel document whose image lives in its ink channels: the
/// Eraser writes the background colour's grey into every ink there (#17684). The stroke commands
/// refuse every other stroke on such a document themselves, with [`has_paintable`]'s words.
pub(crate) fn has_paintable_or_ink_erase(s: &crate::Session) -> std::result::Result<(), String> {
    has_paintable(s).or_else(|why| {
        if s.active().is_some_and(|st| st.doc.depth == photocraft_color::SampleType::U8 && st.doc.is_multichannel_inks_only()) { Ok(()) } else { Err(why) }
    })
}

/// [`has_paintable_or_ink_erase`], or a stroke layer, which the Brush adds strokes to (#6821).
pub(crate) fn has_brush_target(s: &crate::Session) -> std::result::Result<(), String> {
    has_paintable_or_ink_erase(s).or_else(|why| {
        let stroke_layer = s.active().and_then(|st| st.active_layer.map(|id| crate::stroke_layer::is_stroke_layer(&st.doc, id)));
        if stroke_layer == Some(true) { Ok(()) } else { Err(why) }
    })
}

/// A layer that can be painted: pixels, or any layer with a mask (paint with `"target":"mask"`).
pub(crate) fn has_paintable(s: &crate::Session) -> std::result::Result<(), String> {
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    if let Some(why) = crate::ink_background_refusal(s) {
        return Err(why.into());
    }
    let l = crate::active_layer_of(s)?;
    if matches!(l.content, photocraft_doc::LayerContent::Raster(_)) || l.mask.is_some() {
        Ok(())
    } else {
        Err(format!("active layer is {} {} layer without a mask", l.content.article(), l.content.kind_name()))
    }
}
