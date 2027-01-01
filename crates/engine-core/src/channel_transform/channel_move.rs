//! Integer movement of stored channel samples. The canvas uses the same edit for its preview.

use super::{bad, check_capture, planes_in, retry_capture, source_budget, validate_area};
use crate::channel_cmds::{Target, color_count, color_move_destination, move_color_channels_wrapping, read_target_surface, target_of};
use crate::color_channels::{self, ColorChannels};
use crate::layer_multi_cmds::{bounded_move_selection, wrap_surface, wrapped_delta, wrapped_selection};
use crate::{EngineError, Result, Session, transform_cmds};
use photocraft_color::PixelFormat;
use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::PlainData)]
pub enum MoveTarget {
    Color(LayerId, ColorChannels),
    Mask(LayerId),
    Alpha(usize),
    QuickMask,
}

impl MoveTarget {
    /// Resolve editor targeting once. Without a selection, raster masks keep their link behavior.
    pub fn resolve(session: &Session, params: &Value) -> Result<Option<Self>> {
        let st = session.active().ok_or(EngineError::NoDocument)?;
        let resolved = super::command_params(session, "layer.translate", params)?;
        let layer = || crate::commands::explicit_layer(session, &resolved)?.or(st.active_layer).ok_or_else(|| bad("no active layer"));
        if let Some(colors) = color_channels::explicit(&resolved, color_count(&st.doc))? {
            return Ok(Some(Self::Color(layer()?, colors)));
        }
        Ok(match target_of(&resolved) {
            Target::Alpha(i) => Some(Self::Alpha(i)),
            Target::QuickMask => Some(Self::QuickMask),
            Target::Mask if st.doc.selection.is_some() => Some(Self::Mask(layer()?)),
            _ => None,
        })
    }

    pub fn layer(self) -> Option<LayerId> {
        match self {
            Self::Color(id, _) | Self::Mask(id) => Some(id),
            Self::Alpha(_) | Self::QuickMask => None,
        }
    }

    pub fn params(self) -> Value {
        match self {
            Self::Color(id, colors) => json!({"layer": id.0, "target": colors.params()}),
            Self::Mask(id) => json!({"layer": id.0, "target": "mask"}),
            Self::Alpha(i) => json!({"target": {"channel": i}}),
            Self::QuickMask => json!({"target": "quickMask"}),
        }
    }

    pub fn bounds(self, doc: &Document) -> Option<Rect> {
        if let Some(selection) = &doc.selection {
            return Some(super::selection_bounds(selection, doc.bounds()));
        }
        let params = self.params();
        read_target_surface(doc, self.layer(), &params).ok().map(photocraft_compose::bounds::content_bounds)
    }

    /// The region to read for a selected move, shared by immediate edits and
    /// floats. Keep the resulting native extent within the transform budget
    /// even though only the strip between source and destination is rewritten.
    pub(crate) fn selected_region(self, doc: &Document, bounds: Rect, delta: (i32, i32), copy: bool) -> Result<Rect> {
        let destination = color_move_destination(bounds, delta.0, delta.1)?;
        let region = bounds.union(&destination);
        // A float returned to its origin has no write region. Still validate
        // the coverage itself, but do not expand the layer to an off-canvas copy.
        if delta != (0, 0)
            && let Self::Color(id, _) = self
        {
            let native = super::native_area(doc, Some(id))?;
            // A cut fills the original coverage even if it is outside the layer.
            validate_area(native.union(&if copy { destination } else { region }))?;
        }
        Ok(region)
    }

    pub fn lock_reason(self, doc: &Document) -> Option<&'static str> {
        let id = self.layer()?;
        let locks = doc.effective_locks(id);
        let selected_background = doc.selection.is_some() && doc.is_background(id);
        if (locks.position && !selected_background) || locks.all {
            Some("the target layer is position-locked")
        } else if matches!(self, Self::Color(..)) && locks.pixels {
            Some("the target layer is pixel-locked")
        } else if matches!(self, Self::Color(..)) {
            super::colour_edit_refusal(doc, id)
        } else {
            None
        }
    }

    /// Apply to a detached preview or to a document inside an edit transaction.
    pub fn apply(self, doc: &mut Document, delta: (i32, i32), background: [f32; 4], wrap: Option<Rect>, copy: bool) -> Result<()> {
        if let Some(reason) = self.lock_reason(doc) {
            return Err(EngineError::Other(reason.into()));
        }
        if let Self::Color(id, colors) = self
            && doc.selection.is_none()
        {
            if copy {
                return Err(bad("select the colour samples to copy first"));
            }
            return move_color_channels_wrapping(doc, id, colors, delta.0, delta.1, background, wrap);
        }
        let generation = photocraft_raster::spill::read_error_generation();
        retry_capture(doc)?;
        let result = self.apply_checked(doc, delta, background, wrap, copy);
        check_capture(doc, generation)?;
        result
    }

    fn apply_checked(self, doc: &mut Document, delta: (i32, i32), background: [f32; 4], wrap: Option<Rect>, copy: bool) -> Result<()> {
        if let Some(tile) = wrap {
            if tile.is_empty() {
                return Err(bad("a wrapping channel move requires a nonempty canvas"));
            }
            color_move_destination(tile, 0, 0)?;
        }
        let (dx, dy) = wrap.map_or(delta, |tile| wrapped_delta(delta.0, delta.1, tile));
        if (dx, dy) == (0, 0) {
            return Ok(());
        }
        let layer = self.layer();
        let params = self.params();
        let selected = doc.selection.as_ref();
        if let Self::Color(id, colors) = self
            && selected.is_some_and(super::has_implicit_coverage)
        {
            source_budget(doc, Some(id), colors)?;
        }
        let shift = |s: &Surface, bounds: Rect| -> Result<Surface> {
            if let Some(tile) = wrap {
                Ok(wrap_surface(s, dx, dy, tile))
            } else {
                color_move_destination(bounds, dx, dy)?;
                Ok(s.translated(dx, dy, bounds))
            }
        };
        let coverage = match selected {
            Some(sel) => bounded_move_selection(sel, doc.bounds())?,
            None => {
                let plane = read_target_surface(doc, layer, &params)?;
                let bounds = photocraft_compose::bounds::content_bounds(plane);
                if !copy {
                    let moved = shift(plane, bounds)?;
                    return super::write_plane(doc, layer, &params, moved);
                }
                let full = Surface::with_default(PixelFormat::GRAY8, &[1.0]);
                bounded_move_selection(&full, bounds)?
            }
        };
        let bounds = coverage.content_bounds();
        validate_area(bounds)?;
        if bounds.is_empty() {
            return Ok(());
        }
        let region = if wrap.is_none() {
            Some(self.selected_region(doc, bounds, (dx, dy), copy)?)
        } else {
            // A wrapped offset may land on the opposite edge of the canvas.
            None
        };
        let selection = selected
            .is_some()
            .then(|| match wrap {
                Some(tile) => wrapped_selection(&coverage, dx, dy, tile),
                None => shift(&coverage, bounds),
            })
            .transpose()?;
        // Wrapping moves in-canvas samples only, including the coverage that cuts them.
        let clipped = wrap.map(|tile| clip_coverage(&coverage, bounds.intersect(&tile))).transpose()?;
        let lifted = clipped.as_ref().unwrap_or(&coverage);
        let planes = planes_in(doc, layer, &params, background, region, &Interrupt::NONE)?.ok_or_else(|| bad("no channel to move"))?;
        for plane in planes {
            let fill = (!copy).then(|| match self {
                // The raster-mask Move cut has always used the current background swatch.
                Self::Mask(_) => {
                    photocraft_raster::from_rgba(&plane.surface.format(), [background[0], background[1], background[2], 1.0]).first().copied().unwrap_or(0.0)
                }
                _ => plane.cut_fill,
            });
            let moved = transform_cmds::place_gray_selection(
                &plane.surface,
                lifted,
                &shift,
                &|_| Err(bad("channel movement requires a single scalar plane")),
                fill,
                &Interrupt::NONE,
            )?;
            plane.write(doc, layer, moved, &Interrupt::NONE)?;
        }
        doc.selection = selection;
        Ok(())
    }
}

fn clip_coverage(selection: &Surface, bounds: Rect) -> Result<Surface> {
    let mut inside = Surface::new(selection.format());
    for coord in bounds.tiles() {
        let r = coord.rect().intersect(&bounds);
        let bytes = selection.try_to_interleaved(r)?;
        inside.try_tile_mut(coord)?;
        inside.write_interleaved(r, &bytes);
    }
    Ok(inside)
}
