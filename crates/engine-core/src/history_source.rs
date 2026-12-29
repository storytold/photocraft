//! The document that painting from history reads: the source set in the History panel, or the state or snapshot a
//! command names, checked against the document it paints on.

use std::sync::Arc;

use photocraft_doc::Document;
use serde_json::Value;

use crate::{DocState, EngineError, Result, history_source_cmds};

/// The document the History Brush and Fill › History paint from: the `state` (History panel row)
/// or `snapshot` passed, else the source set in the History panel. A source of another canvas
/// size is refused rather than painting shifted pixels (after Crop, Canvas Size or Image Size).
pub fn paint_source(st: &DocState, p: &Value, cmd: &str) -> Result<Arc<Document>> {
    checked_source(st, p, cmd)?.map_err(|why| {
        EngineError::Other(match why {
            SourceRefusal::NoSource => "the History Brush source was deleted: set a new source in the History panel".into(),
            SourceRefusal::CanvasSize { source } => format!(
                "the current canvas size ({}×{}) does not match that of the History Brush source ({}×{}): set a source of this size in the History panel",
                st.doc.size.width, st.doc.size.height, source.width, source.height
            ),
        })
    })
}

/// Why [`checked_source`] found no source to paint from, so each tool can word it (#12638).
#[derive(Debug)]
pub enum SourceRefusal {
    /// No `state` or `snapshot` passed, and the History panel's source was deleted.
    NoSource,
    /// The source has another canvas size than the document.
    CanvasSize { source: photocraft_geom::Size },
}

/// [`paint_source`] with the refusal left to the caller: bad params and a `state` or `snapshot`
/// that is gone are errors, the two refusals the tools word themselves are the inner `Err`.
pub fn checked_source(st: &DocState, p: &Value, cmd: &str) -> Result<std::result::Result<Arc<Document>, SourceRefusal>> {
    // Resolved already for a command that paints in several steps (`DocState::pinned_source`).
    if let Some(doc) = &st.pinned_source {
        return Ok(Ok(doc.clone()));
    }
    let doc = match history_source_cmds::parse(st, p, cmd)? {
        Some(src) => history_source_cmds::source_of(st, src).ok_or_else(|| EngineError::Other("that history state or snapshot is gone".into()))?,
        None => match history_source_cmds::source(st).and_then(|src| history_source_cmds::source_of(st, src)) {
            Some(doc) => doc,
            None => return Ok(Err(SourceRefusal::NoSource)),
        },
    };
    if doc.size != st.doc.size {
        return Ok(Err(SourceRefusal::CanvasSize { source: doc.size }));
    }
    Ok(Ok(doc))
}

/// Whether Fill › History has a source to paint from: the History panel's source, set, of this canvas size and of
/// the document's colour mode and bit depth, with a targeted channel of the same kind (spot or not) as now. The Fill dialog greys History in Contents when not
/// (#17464); asking the checks the commands run ([`checked_source`], [`same_mode_and_depth`]) keeps the dropdown and
/// the command from disagreeing.
pub fn fill_source_usable(st: &DocState) -> bool {
    matches!(checked_source(st, &Value::Null, "edit.fill"), Ok(Ok(source)) if same_mode_and_depth(st, &source) && same_channel_kind(st, &source))
}

/// Whether the targeted channel, if any, is there in `source` and stores its samples the same way round: a spot channel
/// stores ink, any other the grey it shows, and Channel Options can turn one into the other.
fn same_channel_kind(st: &DocState, source: &Document) -> bool {
    let crate::channel_cmds::ChannelTarget::Alpha(i) = st.channel_view.target else { return true };
    let spot = |doc: &Document| doc.channels.get(i).map(|c| c.spot.is_some());
    spot(source) == spot(&st.doc)
}

/// [`fill_source_usable`] for Fill Path, which also needs the active layer to have pixels in the source: a fill layer
/// rasterized since has none there. A layer the source lacks fills as empty. A Multichannel document whose image is
/// only in its ink channels has no layer to fill.
pub fn fill_path_source_usable(st: &DocState) -> bool {
    if st.doc.is_multichannel_inks_only() {
        return false;
    }
    let Ok(Ok(source)) = checked_source(st, &Value::Null, "path.fill") else { return false };
    let layer = st.active_layer.and_then(|id| source.layer(id));
    same_mode_and_depth(st, &source) && layer.is_none_or(|layer| layer.surface().is_some())
}

/// Fill › History's rule beyond the canvas size: the source must have the document's colour mode
/// and bit depth, whatever happened in between (8 to 16 to 8 bit fills again). Document modes are
/// compared, so an Indexed document refuses its RGB source. The History Brush has its own, looser rule.
pub fn same_mode_and_depth(st: &DocState, source: &Document) -> bool {
    source.mode == st.doc.mode && source.depth == st.doc.depth
}
