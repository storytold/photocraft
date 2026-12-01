//! Rebuild self-contained Smart Object pixels after the native document decoder.

use photocraft_doc::{Document, LayerContent, SmartObject, SmartSource};
use photocraft_formats::Format;
use photocraft_io::memory::NativeCacheBudget;

use crate::Result;
use crate::jobs::JobCtx;

/// An affine or perspective placement is bounded by its mapped corners. Mesh warp can extend beyond them.
fn embedded_png(smart: &SmartObject) -> Option<(&str, &[u8])> {
    let SmartSource::Embedded { file_name, bytes } = &smart.source else { return None };
    (smart.cache.is_none()
        && smart.stack_mode.is_none()
        && smart.vector_preview.is_none()
        && smart.warp.as_ref().is_none_or(|warp| warp.is_identity())
        && (!smart.filters_enabled || !smart.smart_filters.iter().any(|filter| filter.visible))
        && photocraft_formats::detect("", bytes) == Some(Format::Png))
    .then_some((file_name, bytes))
}

fn missing_recoverable_cache(smart: &SmartObject) -> bool {
    smart.cache.is_none() && (smart.raw_render_recipe.is_some() || embedded_png(smart).is_some())
}

/// An embedded RAW or PNG layer still missing pixels after recovery. Flattening or rendering over
/// an existing cache without it would drop the layer's content.
pub(super) fn unrestored_embedded_layer(doc: &Document) -> Option<&str> {
    doc.walk().into_iter().find_map(|(_, _, layer)| match &layer.content {
        LayerContent::Smart(smart)
            if smart.cache.is_none()
                && matches!(
                    &smart.source,
                    SmartSource::Embedded { file_name, bytes }
                        if smart.raw_render_recipe.is_some()
                            || matches!(photocraft_formats::detect(file_name, bytes), Some(Format::Png | Format::Raw))
                            || photocraft_io::raw::is_raw(bytes)
                ) =>
        {
            Some(layer.name.as_str())
        }
        _ => None,
    })
}

/// Rebuild caches and refresh warnings only when the decoder identified a native document.
pub fn recover_decoded_native_caches(decoded: &mut photocraft_io::DecodedOpen, ctx: &JobCtx) -> Result<()> {
    if decoded.native_pcraft && recover_native_embedded_caches(&mut decoded.imported.document, ctx)? {
        decoded.imported.warnings = photocraft_io::open_warnings(&decoded.imported.document);
    }
    Ok(())
}

/// Recover missing Smart Object caches on a freshly decoded native document.
/// Callers pass the document before it is admitted to a session and recompute its import warnings
/// when caches were restored. Recovery uses self-contained PNGs and recorded RAW recipes.
pub fn recover_native_embedded_caches(doc: &mut Document, ctx: &JobCtx) -> Result<bool> {
    ctx.check()?;
    let Some(mut recovery) = NativeCacheRecovery::new(doc) else { return Ok(false) };
    while !recovery.step(doc, ctx)? {}
    Ok(recovery.restored)
}

/// Recovery owns the remaining paths and their shared memory allowance across Place polls.
pub(super) struct NativeCacheRecovery {
    candidates: std::vec::IntoIter<photocraft_doc::LayerPath>,
    budget: NativeCacheBudget,
    pub(super) restored: bool,
}

impl NativeCacheRecovery {
    pub(super) fn new(doc: &Document) -> Option<Self> {
        let candidates: Vec<_> = doc
            .walk()
            .into_iter()
            .filter_map(|(path, _, layer)| {
                let LayerContent::Smart(smart) = &layer.content else { return None };
                missing_recoverable_cache(smart).then_some(path)
            })
            .collect();
        (!candidates.is_empty()).then(|| Self { candidates: candidates.into_iter(), budget: NativeCacheBudget::current(), restored: false })
    }

    /// Attempts one layer. Returns true when there are no more candidates or the budget is exhausted.
    pub(super) fn step(&mut self, doc: &mut Document, ctx: &JobCtx) -> Result<bool> {
        ctx.check()?;
        let Some(path) = self.candidates.next() else { return Ok(true) };
        let last = self.candidates.len() == 0;
        let Some(LayerContent::Smart(smart)) = doc.layer_at(&path).map(|layer| &layer.content) else { return Ok(last) };
        let cancel = || ctx.cancelled();
        let ctl = photocraft_raster::Interrupt::new(&cancel, &|_| {});
        let scratch_generation = photocraft_raster::spill::read_error_generation();
        let surface = match embedded_png(smart) {
            Some((name, bytes)) => crate::smart_cmds::recover_raster_placement(doc, smart, name, bytes, self.budget.remaining(), ctx).ok().flatten(),
            None => photocraft_io::raw::render_smart_object_recipe(doc, smart, self.budget.remaining(), &ctl).ok().flatten(),
        };
        ctx.check()?;
        let Some(surface) = surface else { return Ok(last) };
        // Infallible tile reads can substitute pixels on scratch failure. Do not retain them.
        if photocraft_raster::spill::check_since(scratch_generation).is_ok()
            && let Some(LayerContent::Smart(smart)) = doc.layer_at_mut(&path).map(|layer| &mut layer.content)
        {
            if !self.budget.retain(&surface) {
                return Ok(true);
            }
            smart.cache = Some(surface);
            self.restored = true;
        }
        Ok(last)
    }
}

#[cfg(test)]
#[path = "native_cache_budget_tests.rs"]
mod budget_tests;
