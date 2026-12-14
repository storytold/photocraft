//! Immutable inputs for the dialog's background-only white point preparation.
use super::{Document, HdrPreview, Session};
use crate::{Result, jobs::JobCtx};
use serde_json::Value;
use std::sync::Arc;

/// Captured source handles and parameters for one background preview; no dense pixels are prepared here.
pub struct Prepared {
    documents: Vec<Arc<Document>>,
    params: Value,
    authorize: Option<fn(&str, &Value) -> Result<()>>,
}

/// Snapshot handles and settings only. No decoding, flattening, alignment or dense pixels on the UI thread.
pub fn prepare(session: &Session, params: &Value) -> Result<Prepared> {
    let mut documents = crate::allocation::capacity(session.documents().len(), "HDR preview inputs")?;
    if params.get("useOpenDocuments").and_then(Value::as_bool) == Some(true) {
        documents.extend(session.documents().iter().map(|state| state.doc.clone()));
    }
    Ok(Prepared { documents, params: params.clone(), authorize: session.authorize })
}

pub(super) fn checkpoint(cancel: Option<&JobCtx>) -> Result<()> {
    if cancel.is_some_and(JobCtx::cancelled) {
        return Err(crate::EngineError::Other("HDR preview canceled".into()));
    }
    Ok(())
}

impl Prepared {
    /// Decoders/importers and one layer flatten are noninterruptible. Cancellation is checked
    /// before/after each, and on the source-conversion, alignment and display-proxy row loops.
    pub fn run(self, cancel: &JobCtx) -> Result<HdrPreview> {
        checkpoint(Some(cancel))?;
        let _authorization = crate::jobs::render_authorization_scope(self.authorize);
        let mut session = Session::new();
        session.authorize = self.authorize;
        for document in self.documents {
            checkpoint(Some(cancel))?;
            session.add_document(document.as_ref().clone(), None);
        }
        super::hdr_white_point_preview_with_cancel(&session, &self.params, Some(cancel))
    }
}

/// Match the command's clamped-edge translation while stopping between source rows.
pub(super) fn shift(pixels: &[[f32; 4]], width: usize, height: usize, offset: (i32, i32), job: &JobCtx) -> Result<Vec<[f32; 4]>> {
    checkpoint(Some(job))?;
    let length = width.checked_mul(height).ok_or_else(|| crate::allocation::error("HDR preview", "source size overflowed"))?;
    let mut out = crate::allocation::filled(length, [0.0; 4], "HDR preview alignment")?;
    if width == 0 || height == 0 {
        return Ok(out);
    }
    let max_x = i64::try_from(width - 1).map_err(|_| crate::allocation::error("HDR preview", "source width overflowed"))?;
    let max_y = i64::try_from(height - 1).map_err(|_| crate::allocation::error("HDR preview", "source height overflowed"))?;
    for (y, row) in out.chunks_mut(width).enumerate() {
        checkpoint(Some(job))?;
        for (x, value) in row.iter_mut().enumerate() {
            let sx = (x as i64 - i64::from(offset.0)).clamp(0, max_x) as usize;
            let sy = (y as i64 - i64::from(offset.1)).clamp(0, max_y) as usize;
            *value = *pixels.get(sy * width + sx).ok_or_else(|| crate::EngineError::Other("HDR preview source pixels are incomplete".into()))?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canceled_preparation_never_loads_a_source_or_changes_the_session() {
        let session = crate::session();
        let task = prepare(&session, &json!({"paths":["missing-first.png","missing-second.png"]})).unwrap();
        let job = JobCtx::new();
        job.cancel();
        assert!(task.run(&job).is_err_and(|error| error.to_string().contains("HDR preview canceled")));
        assert!(session.documents().is_empty());
    }

    #[test]
    fn immutable_open_inputs_and_uncanceled_preview_match_the_existing_api() {
        let mut session = crate::session();
        for grey in [0.15, 0.65] {
            session.execute("file.new", json!({"width":8,"height":6,"background":"backgroundColor","backgroundColor":[grey,grey,grey]})).unwrap();
        }
        let params = json!({"useOpenDocuments":true,"align":false,"exposures":[0,2]});
        let expected = super::super::hdr_white_point_preview(&session, &params).unwrap();
        let task = prepare(&session, &params).unwrap();
        session.execute("file.close", json!({})).unwrap();
        let actual = task.run(&JobCtx::new()).unwrap();
        assert_eq!(actual.pixels, expected.pixels);
        assert_eq!(actual.histogram, expected.histogram);
        assert_eq!((actual.width, actual.height, actual.white), (expected.width, expected.height, expected.white));
        assert_eq!(session.documents().len(), 1, "the worker neither creates nor reopens caller documents");
    }

    #[test]
    fn cancellable_alignment_matches_the_existing_clamped_shift() {
        let pixels: Vec<_> = (0..12).map(|i| [i as f32, 0.0, 0.0, 1.0]).collect();
        for offset in [(0, 0), (1, -1), (-5, 4)] {
            assert_eq!(shift(&pixels, 4, 3, offset, &JobCtx::new()).unwrap(), super::super::shift_rgba(&pixels, 4, 3, offset.0, offset.1));
        }
        let job = JobCtx::new();
        job.cancel();
        assert!(shift(&pixels, 4, 3, (1, 1), &job).is_err());
    }
}
