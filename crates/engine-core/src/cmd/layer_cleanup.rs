//! Layer Cleanup command (`layer.cleanup`): deletes empty layers and groups in the whole document
//! or among the selected layers, leaving locked layers, locked groups and their contents untouched.

use std::collections::{HashMap, HashSet};

use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const ID: &str = "layer.cleanup";
const HISTORY_LABEL: &str = "Layer Cleanup";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Document,
    Selected,
}

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: ID.into(), msg: message.into() }
}

fn enabled(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// Whether `layer` is protected from cleanup and also shields everything inside it:
/// any lock (All, Transparency, Pixels, Position, Artboard), or an artboard, frame, video or generative layer.
fn is_protected(layer: &Layer) -> bool {
    layer.locks.any() || layer.frame.is_some() || layer.video.is_some() || layer.artboard().is_some() || is_generative(layer)
}

/// Whether `layer` keeps a prompt and variations beside the pixels it shows, which may be clear while another
/// variation is painted. A `pcGn` block still among the PSD blocks is one a later version wrote and this one can't read.
fn is_generative(layer: &Layer) -> bool {
    layer.generative.is_some() || layer.psd_blocks.iter().any(|(key, _)| key == b"pcGn")
}

/// Whether `layer` (and its entire subtree, for a group) is empty and unlocked.
fn is_empty_subtree(doc: &Document, layer: &Layer) -> bool {
    if doc.is_background(layer.id) || is_protected(layer) {
        return false;
    }
    match &layer.content {
        // Compares the stored tiles: pixel bounds can't hold the last column or row of the coordinate range.
        LayerContent::Raster(surface) => surface.default_is_clear() && surface.same_pixels(&Surface::new(surface.format())),
        LayerContent::Text(text) => text.text.trim().is_empty(),
        LayerContent::Group(group) => group.children.iter().all(|child| is_empty_subtree(doc, child)),
        LayerContent::Adjustment(_) | LayerContent::Fill(_) | LayerContent::Shape(_) | LayerContent::Smart(_) | LayerContent::Filter(_) => false,
    }
}

/// Collect deletable layer ids across the whole document, never entering protected groups.
fn collect_document(doc: &Document, layers: &[Layer], out: &mut Vec<LayerId>) {
    for layer in layers {
        if is_protected(layer) {
            continue;
        }
        if is_empty_subtree(doc, layer) {
            out.push(layer.id);
        }
        if let LayerContent::Group(group) = &layer.content {
            collect_document(doc, &group.children, out);
        }
    }
}

/// Collect deletable layer ids among `selected`, never entering protected groups.
fn collect_selected(doc: &Document, layers: &[Layer], selected: &HashSet<LayerId>, out: &mut Vec<LayerId>) {
    for layer in layers {
        if is_protected(layer) {
            continue;
        }
        if selected.contains(&layer.id) && is_empty_subtree(doc, layer) {
            out.push(layer.id);
        }
        if let LayerContent::Group(group) = &layer.content {
            collect_selected(doc, &group.children, selected, out);
        }
    }
}

/// When `doomed` covers every top-level layer, spare the topmost one so the document keeps at least
/// one layer without failing (#30025).
fn spare_last(doc: &Document, doomed: &mut Vec<LayerId>) {
    if !doc.layers.is_empty()
        && doc.layers.iter().all(|l| doomed.contains(&l.id))
        && let Some(top) = doc.top_layer()
    {
        doomed.retain(|id| *id != top);
    }
}

/// Total number of layers that will be removed (a doomed group counts itself and every descendant).
fn count_removed(layers: &[Layer], doomed: &HashSet<LayerId>) -> usize {
    fn whole(layer: &Layer) -> usize {
        1 + layer.children().map_or(0, |ch| ch.iter().map(whole).sum())
    }
    layers.iter().map(|l| if doomed.contains(&l.id) { whole(l) } else { l.children().map_or(0, |ch| count_removed(ch, doomed)) }).sum()
}

/// Link groups belonging to any layer that is about to be removed.
fn removed_link_groups(layers: &[Layer], doomed: &HashSet<LayerId>, out: &mut HashSet<u64>) {
    fn collect_all(layer: &Layer, out: &mut HashSet<u64>) {
        if let Some(group) = layer.link_group {
            out.insert(group);
        }
        if let Some(children) = layer.children() {
            for child in children {
                collect_all(child, out);
            }
        }
    }
    for layer in layers {
        if doomed.contains(&layer.id) {
            collect_all(layer, out);
        } else if let Some(children) = layer.children() {
            removed_link_groups(children, doomed, out);
        }
    }
}

/// `layer` and every layer inside it.
fn ids_within(layer: &Layer) -> Vec<LayerId> {
    let inside = layer.children().into_iter().flatten().flat_map(ids_within);
    std::iter::once(layer.id).chain(inside).collect()
}

/// The layer that becomes active when the active one is removed: the nearest visible remaining row below it in the
/// Layers panel, then above it (#30027), whether or not that row or another surviving layer is selected.
fn active_after_delete(st: &crate::DocState, gone: &[LayerId]) -> Option<LayerId> {
    let active = st.active_layer?;
    let removed: HashSet<LayerId> = gone.iter().filter_map(|id| st.doc.layer(*id)).flat_map(ids_within).collect();
    let open = st.doc.path_of(active)?;
    let is_open =
        |group: &[usize]| open.starts_with(group) || st.doc.layer_at(group).is_some_and(|l| matches!(&l.content, LayerContent::Group(g) if g.expanded));
    let shown = |id: &LayerId| st.doc.path_of(*id).is_some_and(|path| (1..path.len()).filter_map(|depth| path.get(..depth)).all(is_open));
    crate::layer_multi_cmds::deletion_neighbours(&st.doc, active).into_iter().find(|id| !removed.contains(id) && shown(id))
}

fn remove_doomed(layers: &mut Vec<Layer>, doomed: &HashSet<LayerId>) {
    layers.retain(|l| !doomed.contains(&l.id));
    for layer in layers.iter_mut() {
        if let Some(children) = layer.children_mut() {
            remove_doomed(children, doomed);
        }
    }
}

fn parse_params(p: &Value) -> Result<(bool, Scope)> {
    // Null params mean "no params", and a null option means the option is left out.
    let empty = serde_json::Map::new();
    let obj = match p {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => return Err(bad("expected an object")),
    };
    let delete_empty = match obj.get("deleteEmpty") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(bad("`deleteEmpty` must be a boolean")),
    };
    let scope = match obj.get("scope") {
        None | Some(Value::Null) => Scope::Document,
        Some(Value::String(s)) => match s.as_str() {
            "document" => Scope::Document,
            "selected" => Scope::Selected,
            _ => return Err(bad("`scope` must be \"document\" or \"selected\"")),
        },
        Some(_) => return Err(bad("`scope` must be \"document\" or \"selected\"")),
    };
    Ok((delete_empty, scope))
}

fn run_cleanup(s: &mut Session, p: &Value) -> Result<Value> {
    let (delete_empty, scope) = parse_params(p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if !delete_empty {
        return Ok(json!({"deleted": 0, "changed": false}));
    }

    // A tile that can't be read back reads as clear: refuse rather than call its layer empty.
    let guard = crate::artboard_cmds::ScratchGuard::new(&st.doc)?;
    let mut doomed = Vec::new();
    match scope {
        Scope::Document => collect_document(&st.doc, &st.doc.layers, &mut doomed),
        Scope::Selected => {
            let selected: HashSet<LayerId> = st.selected_layers().iter().copied().collect();
            collect_selected(&st.doc, &st.doc.layers, &selected, &mut doomed);
        }
    }
    guard.check()?;
    spare_last(&st.doc, &mut doomed);

    let doomed_set: HashSet<LayerId> = doomed.iter().copied().collect();
    if count_removed(&st.doc.layers, &doomed_set) == 0 {
        return Ok(json!({"deleted": 0, "changed": false}));
    }

    let next = active_after_delete(st, &doomed);
    let deleted = s.edit(HISTORY_LABEL, |doc, active| {
        let backup = doc.layers.clone();
        let before = crate::clip_group::Before::deleting(doc, &doomed_set);
        let bound = crate::variables_cmds::bound_layers(doc);
        let mut affected_links = HashSet::new();
        removed_link_groups(&doc.layers, &doomed_set, &mut affected_links);

        let n = count_removed(&doc.layers, &doomed_set);
        remove_doomed(&mut doc.layers, &doomed_set);
        if doc.layers.is_empty() {
            doc.layers = backup;
            return Err(EngineError::Other("a document must keep at least one layer".into()));
        }

        crate::clip_group::settle(doc, &[], &before, false);
        crate::variables_cmds::drop_unbound(doc, &bound);

        // A link group left with a single member is no longer a link.
        if !affected_links.is_empty() {
            let mut counts = HashMap::<u64, usize>::new();
            for (_, _, l) in doc.walk() {
                if let Some(g) = l.link_group
                    && affected_links.contains(&g)
                {
                    *counts.entry(g).or_default() += 1;
                }
            }
            let lonely: Vec<LayerId> =
                doc.walk().iter().filter(|(_, _, l)| l.link_group.is_some_and(|g| counts.get(&g).is_some_and(|&c| c < 2))).map(|(_, _, l)| l.id).collect();
            for id in lonely {
                if let Some(l) = doc.layer_mut(id) {
                    l.link_group = None;
                }
            }
        }

        // With no active layer (Deselect Layers) none becomes active; only a deleted active layer is replaced.
        if active.is_some_and(|id| doc.layer(id).is_none()) {
            *active = next.filter(|id| doc.layer(*id).is_some()).or_else(|| doc.top_layer());
        }
        Ok(n)
    })?;

    Ok(json!({"deleted": deleted, "changed": deleted > 0}))
}

/// Register the Layer Cleanup command.
pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: ID,
        label: HISTORY_LABEL,
        menu: &[],
        shortcut: None,
        params: r#"{"deleteEmpty":bool?,"scope":"document|selected"?}"#,
        enabled,
        run: run_cleanup,
        journal: true,
    }]
}
