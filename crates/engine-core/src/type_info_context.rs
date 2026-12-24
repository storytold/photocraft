//! A live tool's hidden Type worker is a query target, never an edit target.
use std::sync::{Arc, Mutex, PoisonError};

use photocraft_doc::{DocId, LayerContent, LayerId};

use crate::{Result, Session};

#[derive(Clone, Copy)]
pub(crate) struct Target {
    document: DocId,
    layer: LayerId,
    active_layer: Option<LayerId>,
    active_generation: u64,
    layer_changes: u64,
}

pub(crate) type State = Arc<Mutex<Option<Target>>>;

// Like DocumentScope, restore the previous typed value on Result, nested scope or unwind.
// The holder belongs to one Session, rather than the thread/global command environment.
struct Scope {
    state: State,
    previous: Option<Target>,
}

impl Drop for Scope {
    fn drop(&mut self) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = self.previous;
    }
}

impl Session {
    /// Run synchronous commands with `layer` as the default `type.info` target while its
    /// originating document and layer selection remain current. The UI supplies only a validated
    /// live Type Mask worker. Explicit selectors and every mutation keep normal engine targeting.
    ///
    /// The scope is not journaled, serialized, or propagated to a job/scratch session. Invalid or
    /// stale workers retain ordinary query behavior. Storage is allocated only on first valid use.
    pub fn with_type_info_target<R>(&mut self, layer: LayerId, run: impl FnOnce(&mut Self) -> Result<R>) -> Result<R> {
        let target = self.active().and_then(|state| {
            state.doc.layer(layer).filter(|layer| !layer.visible && matches!(&layer.content, LayerContent::Text(_)))?;
            Some(Target {
                document: state.doc.id,
                layer,
                active_layer: state.active_layer,
                active_generation: self.active_generation,
                layer_changes: self.active_layer_changes(),
            })
        });
        if target.is_none() && self.type_info_context.is_none() {
            return run(self);
        }
        let state = self.type_info_context.get_or_insert_with(|| Arc::new(Mutex::new(None))).clone();
        let previous = std::mem::replace(&mut *state.lock().unwrap_or_else(PoisonError::into_inner), target);
        let _scope = Scope { state, previous };
        run(self)
    }

    pub(crate) fn type_info_default_layer(&self) -> Option<LayerId> {
        let target = (*self.type_info_context.as_ref()?.lock().unwrap_or_else(PoisonError::into_inner))?;
        let state = self.active()?;
        if state.doc.id != target.document
            || state.active_layer != target.active_layer
            || self.active_generation != target.active_generation
            || self.active_layer_changes() != target.layer_changes
        {
            return None;
        }
        state.doc.layer(target.layer).filter(|layer| !layer.visible && matches!(&layer.content, LayerContent::Text(_))).map(|layer| layer.id)
    }
}

#[cfg(test)]
#[path = "type_info_context_tests.rs"]
mod tests;
