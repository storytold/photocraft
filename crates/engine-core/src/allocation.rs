//! Fallible buffers used by memory-intensive document operations.

use crate::{EngineError, Result};

#[cfg(any(test, feature = "failpoints"))]
thread_local! {
    static FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Reserve and initialize a buffer without invoking the allocator's abort-on-OOM path.
pub fn filled<T: Clone>(len: usize, value: T, purpose: &str) -> Result<Vec<T>> {
    let mut out = capacity(len, purpose)?;
    out.resize(len, value);
    Ok(out)
}

/// Reads a regular file of at most `max` bytes. The opened handle must be a regular file (a
/// device such as `/dev/zero` never ends) and reading stops one byte past `max`, so neither a
/// special file nor one that grows after a size check can fill memory.
pub(crate) fn read_file_within(path: impl AsRef<std::path::Path>, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    let mut out = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(Error::new(ErrorKind::InvalidData, format!("file is larger than {max} bytes")));
    }
    Ok(out)
}

/// Reserve a vector for a known number of operation results. Refuses, before allocating, a buffer
/// larger than Memory Usage (`active_budget`); [`filled`] and [`read_region`] go through the same
/// check, so dense staging over a sparse surface's content bounds is held to it too. A buffer
/// below [`ADMIT_FROM_BYTES`] is never refused for it: Memory Usage set that low moves tiles to
/// the scratch disk, it does not stop small working buffers (#18233).
pub fn capacity<T>(len: usize, purpose: &str) -> Result<Vec<T>> {
    let bytes = len.checked_mul(std::mem::size_of::<T>()).ok_or_else(|| error(purpose, "requested size overflowed"))?;
    // Staging covers a surface's content bounds, which two distant tiles can make enormous:
    // hold it to Memory Usage, as a transform's result is, rather than trying the allocator.
    let budget = crate::transform_cmds::active_budget();
    if bytes >= ADMIT_FROM_BYTES && bytes as u64 > budget {
        return Err(over_budget(purpose, bytes as u64, budget));
    }
    #[cfg(any(test, feature = "failpoints"))]
    if failpoint_hits() {
        return Err(error(purpose, "not enough memory"));
    }
    // On Linux the system grants nearly any request and the out-of-memory killer ends the
    // process once the pages are used, so asking alone protects nothing: a large buffer first
    // makes room against PhotoCraft's own memory limit, moving image tiles to the scratch disk,
    // and is refused only when that can't free enough.
    if bytes >= ADMIT_FROM_BYTES {
        photocraft_raster::memory::make_room(bytes as u64).map_err(|why| error(purpose, &why))?;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| error(purpose, &format!("not enough memory for {bytes} bytes")))?;
    Ok(out)
}

/// Buffers from this size up make room under the memory limit before they are allocated.
const ADMIT_FROM_BYTES: usize = 16 << 20;

/// `Vec::push` that reports an allocation failure instead of aborting; each call is one
/// attempt for the test failpoints.
pub(crate) fn try_push<T>(out: &mut Vec<T>, value: T, purpose: &str) -> Result<()> {
    #[cfg(any(test, feature = "failpoints"))]
    if failpoint_hits() {
        return Err(error(purpose, "not enough memory"));
    }
    out.try_reserve(1).map_err(|_| error(purpose, "the buffer could not grow"))?;
    out.push(value);
    Ok(())
}

/// Check an operation boundary where downstream encoders/decoders allocate internally.
/// The test-only failpoint lets command tests prove their transaction boundary.
pub fn checkpoint(purpose: &str) -> Result<()> {
    #[cfg(any(test, feature = "failpoints"))]
    if failpoint_hits() {
        return Err(error(purpose, "not enough memory"));
    }
    let _ = purpose;
    Ok(())
}

/// Copy a region into an explicitly reserved buffer.
pub fn read_region(surface: &photocraft_raster::Surface, area: photocraft_geom::Rect, purpose: &str) -> Result<Vec<f32>> {
    let len = (area.width() as usize)
        .checked_mul(area.height() as usize)
        .and_then(|n| n.checked_mul(surface.channels()))
        .ok_or_else(|| error(purpose, "requested size overflowed"))?;
    let mut out = filled(len, 0.0, purpose)?;
    surface.read_region_into(area, &mut out);
    Ok(out)
}

/// Most bytes of dense working buffers one command may hold while it expands sparse content (or
/// the canvas) into flat arrays: the allowance Image Size resamples within. A document stores
/// only the tiles it holds, so two distant tiles, or a huge empty canvas, make a small file whose
/// content bounds would need far more than any machine has.
pub const MAX_DENSE_BYTES: u64 = crate::image_cmds::MAX_RESAMPLE_BYTES;

/// Most bytes of one new layer a command may fill over its whole area (a flatten, stamp or merge
/// result, rendered in bands into tiles): one more layer the size of the document's largest,
/// which the machine holding that document can hold too. Far above [`MAX_DENSE_BYTES`] on 64-bit
/// targets, so a large 16- or 32-bit document still flattens; the largest canvas's (300000 px a
/// side, hundreds of gigabytes) is refused.
pub const MAX_LAYER_BYTES: u64 = if cfg!(target_pointer_width = "64") { 32 << 30 } else { 2 << 30 };

/// Refuses, before anything is allocated, an operation that would hold `bytes_per_px` bytes of
/// dense buffers for every pixel of `area` at once.
pub fn check_dense(area: photocraft_geom::Rect, bytes_per_px: u64, purpose: &str) -> Result<()> {
    check_budget(area, bytes_per_px, MAX_DENSE_BYTES, purpose)
}

/// Refuses, before anything is rendered, a new layer of `bytes_per_px` bytes a pixel filling
/// `area` past [`MAX_LAYER_BYTES`].
pub fn check_layer(area: photocraft_geom::Rect, bytes_per_px: u64, purpose: &str) -> Result<()> {
    check_budget(area, bytes_per_px, MAX_LAYER_BYTES, purpose)
}

/// Refuses, before anything is rendered, a layer whose whole tiles over `area` would take past
/// [`MAX_LAYER_BYTES`]: a render writes every tile the area crosses before it prunes, and a thin
/// area (one row across a wide reach) crosses far more tile storage than its own pixels.
pub fn check_layer_tiles(area: photocraft_geom::Rect, format: &photocraft_color::PixelFormat, purpose: &str) -> Result<()> {
    let bytes = photocraft_raster::tile_storage_bytes(area, format);
    if bytes <= MAX_LAYER_BYTES {
        return Ok(());
    }
    Err(EngineError::Other(format!(
        "{purpose} would need {} MB of tiles for a {} x {} px area (limit {} MB); the document was not changed",
        bytes >> 20,
        area.width(),
        area.height(),
        MAX_LAYER_BYTES >> 20
    )))
}

/// [`check_dense`] with `extra` bytes held beside the area's (such as converted layers).
pub fn check_dense_with(area: photocraft_geom::Rect, bytes_per_px: u64, extra: u64, purpose: &str) -> Result<()> {
    check_budget_with(area, bytes_per_px, extra, MAX_DENSE_BYTES, purpose)
}

/// [`check_dense`] against a `limit` in bytes, for an operation whose one buffer must stay below
/// what the allocator can be expected to give, not only below the budget of the whole command.
pub fn check_dense_within(area: photocraft_geom::Rect, bytes_per_px: u64, limit: u64, purpose: &str) -> Result<()> {
    check_budget(area, bytes_per_px, limit, purpose)
}

fn check_budget(area: photocraft_geom::Rect, bytes_per_px: u64, limit: u64, purpose: &str) -> Result<()> {
    check_budget_with(area, bytes_per_px, 0, limit, purpose)
}

fn check_budget_with(area: photocraft_geom::Rect, bytes_per_px: u64, extra: u64, limit: u64, purpose: &str) -> Result<()> {
    let px = u64::from(area.width()).saturating_mul(u64::from(area.height()));
    let bytes = px.saturating_mul(bytes_per_px).saturating_add(extra);
    if bytes <= limit {
        return Ok(());
    }
    Err(EngineError::Other(format!(
        "{purpose} would need {} MB of working memory for a {} x {} px area (limit {} MB); the document was not changed",
        bytes >> 20,
        area.width(),
        area.height(),
        limit >> 20
    )))
}

/// The refusal for `bytes` of working memory past the Memory Usage `budget`: nothing was allocated.
pub(crate) fn over_budget(purpose: &str, bytes: u64, budget: u64) -> EngineError {
    error(purpose, &format!("{} MB needed, more than the {} MB Memory Usage allows (Preferences › Performance)", bytes.div_ceil(1 << 20), budget >> 20))
}

/// Whether `e` is one of this module's refusals (not enough memory, or over Memory Usage).
pub(crate) fn is_memory_refusal(e: &EngineError) -> bool {
    matches!(e, EngineError::Other(m) if m.starts_with("not enough memory for "))
}

/// Whether `e` refuses work for lack of memory or for Memory Usage: one of this module's refusals
/// ([`is_memory_refusal`]) or a transform or placement larger than Memory Usage allows
/// (`transform_cmds::check_budget`), which words it as "too large to transform". Such a refusal
/// can pass once the setting is raised; one for a placement's reach past the farthest a transform
/// places pixels cannot, so it is not matched.
pub(crate) fn is_memory_usage_refusal(e: &EngineError) -> bool {
    is_memory_refusal(e) || matches!(e, EngineError::Other(m) if m.starts_with("too large to transform: ") && m.contains(" Memory Usage allows "))
}

pub fn error(purpose: &str, detail: &str) -> EngineError {
    EngineError::Other(format!("not enough memory for {purpose} ({detail}); the document was not changed"))
}

/// Fail the next fallible allocation or checkpoint on this thread, then stop.
#[cfg(any(test, feature = "failpoints"))]
pub fn fail_next_for_test() {
    FAIL_NEXT.with(|flag| flag.set(true));
}

/// Fail the fallible allocation or checkpoint after `skip` clean attempts, then stop.
/// `fail_after_for_test(0)` is equivalent to [`fail_next_for_test`].
#[cfg(any(test, feature = "failpoints"))]
pub fn fail_after_for_test(skip: usize) {
    FAIL_AFTER.with(|flag| flag.set(Some(skip)));
}

/// Whether a test failpoint trips here: the single-shot flag, or the counted flag
/// once its `skip` attempts have passed cleanly earlier. The shot does not advance the
/// counted flag: a one-shot failure is not itself a clean attempt.
#[cfg(any(test, feature = "failpoints"))]
fn failpoint_hits() -> bool {
    if FAIL_NEXT.with(|flag| flag.replace(false)) {
        return true;
    }
    FAIL_AFTER.with(|flag| match flag.get() {
        Some(0) => {
            flag.set(None);
            true
        }
        Some(rest) => {
            flag.set(Some(rest - 1));
            false
        }
        None => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_area_past_the_budget_is_refused() {
        use photocraft_geom::Rect;
        assert!(check_dense(Rect::from_xywh(0, 0, 4096, 4096), 16, "test").is_ok());
        // Two tiles a million pixels apart: content bounds of a trillion pixels.
        let far = Rect::new(0, 0, 1 << 20, 1 << 20);
        assert!(check_dense(far, 16, "test").is_err_and(|e| e.to_string().contains("working memory")));
        // Overflowing sizes saturate instead of wrapping into a small number.
        assert!(check_dense(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX), u64::MAX, "test").is_err());
        // The largest canvas's composite doesn't fit, even as a layer.
        assert!(check_layer(Rect::from_xywh(0, 0, 300_000, 300_000), 4, "test").is_err());
    }

    #[test]
    fn staging_past_the_memory_budget_is_refused_before_allocating() {
        let budget = crate::transform_cmds::active_budget();
        let floats = usize::try_from(budget / 4).unwrap();
        assert!(capacity::<f32>(floats, "staging").is_ok(), "a buffer of exactly the budget is allowed");
        let refused = filled::<f32>(floats + 1, 0.0, "staging");
        assert!(refused.is_err_and(|e| e.to_string().contains("Memory Usage") && e.to_string().contains("the document was not changed")));
        // read_region stages through the same check: two pixels far apart span a huge rectangle.
        let mut s = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        s.fill_rect(photocraft_geom::Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
        s.fill_rect(photocraft_geom::Rect::from_xywh(4000, 4000, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
        assert!(read_region(&s, s.content_bounds(), "staging").is_err_and(|e| e.to_string().contains("Memory Usage")));
    }

    #[test]
    fn allocation_failure_is_reported_without_panicking() {
        fail_next_for_test();
        let result = filled::<u8>(16, 0, "test image");
        assert!(result.as_ref().is_err_and(|e| e.to_string().contains("not enough memory for test image")));
    }

    #[test]
    fn fail_after_trips_only_on_the_counted_attempt() {
        fail_after_for_test(2);
        assert!(filled::<u8>(4, 0, "one").is_ok(), "the counted failpoint lets the first attempts pass cleanly");
        assert!(filled::<u8>(4, 0, "two").is_ok());
        assert!(filled::<u8>(4, 0, "three").is_err_and(|e| e.to_string().contains("not enough memory for three")));
        // The flag is consumed by the trip: later attempts are clean again.
        assert!(filled::<u8>(4, 0, "four").is_ok());
    }

    #[test]
    fn the_one_shot_does_not_spend_the_counted_failpoint() {
        // One-shot and counted flags both armed: the shot trips the first attempt, and that
        // failure is not a clean attempt, so the counter still has one to go past (review note
        // on #7353). Afterwards the counted attempt trips as usual.
        fail_after_for_test(1);
        fail_next_for_test();
        assert!(filled::<u8>(4, 0, "shot").is_err_and(|e| e.to_string().contains("not enough memory for shot")));
        assert!(filled::<u8>(4, 0, "skipped").is_ok(), "the counted attempt has not run out of clean attempts");
        assert!(filled::<u8>(4, 0, "counted").is_err_and(|e| e.to_string().contains("not enough memory for counted")));
        assert!(filled::<u8>(4, 0, "done").is_ok());
    }

    #[test]
    fn read_file_within_bounds_the_bytes_and_refuses_special_files() {
        let path = std::env::temp_dir().join(format!("pc-read-within-{}", std::process::id()));
        std::fs::write(&path, [7u8; 10]).unwrap();
        let p = path.to_str().unwrap();
        assert_eq!(read_file_within(p, 10).unwrap(), vec![7u8; 10]);
        assert!(read_file_within(p, 9).is_err_and(|e| e.kind() == std::io::ErrorKind::InvalidData));
        std::fs::remove_file(&path).unwrap();
        // A directory (and on unix a device that never ends) is not a regular file.
        assert!(read_file_within(std::env::temp_dir().to_str().unwrap(), 10).is_err());
        #[cfg(unix)]
        assert!(read_file_within("/dev/zero", 1 << 30).is_err_and(|e| e.kind() == std::io::ErrorKind::InvalidInput));
    }

    #[cfg(unix)]
    #[test]
    fn read_file_within_reads_a_path_that_is_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("pc-read-within-nonutf8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(std::ffi::OsStr::from_bytes(b"frame-\xff.png"));
        std::fs::write(&path, [3u8; 4]).unwrap();
        assert_eq!(read_file_within(&path, 10).unwrap(), vec![3u8; 4]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
