//! Window › Layer Comps: capture, apply and manage layer comps (`layerComp.*`), plus
//! File › Export › Layer Comps to Files.
//!
//! A comp records every layer's visibility, position and appearance; its three options choose
//! which of them applying restores (see [`photocraft_doc::comps`]). Comps live in the document,
//! so every change here is one undoable history step. Commands that act on "the" comp take
//! `"comp": id | name` and default to the comp with the apply marker: the one applied, created or
//! duplicated last.

use photocraft_doc::comps::{
    capture_states, comp_matches, group_visibility, hidden_when_uncaptured, layer_position, next_comp_id, records_what, stands_in_for,
};
use photocraft_doc::{ColorMode, CompAppearance, CompLayerState, Document, LayerComp, LayerId};
use photocraft_engine_core::artboard_cmds;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::file_cmds::{join, native_doc, sanitize, save_doc, stem, str_param};
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn has_comps(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.layer_comps.is_empty() { Err("the document has no layer comps".into()) } else { Ok(()) }
}

fn has_last_state(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.last_document_state.is_some() { Ok(()) } else { Err("no comp has been applied over the document state".into()) }
}

fn export_comps(s: &Session) -> std::result::Result<(), String> {
    native_doc(s)?;
    has_comps(s)
}

/// The comp a command acts on: `"comp"` as an id or a name, else the marked comp, else the first.
fn comp_param(doc: &Document, p: &Value, cmd: &str) -> Result<u32> {
    match p.get("comp") {
        Some(v @ Value::Number(_)) => {
            let id = crate::commands::u32_id(cmd, "comp", v)?;
            doc.comp(id).map(|c| c.id).ok_or_else(|| bad(cmd, format!("no layer comp with id {id}")))
        }
        Some(Value::String(name)) => {
            doc.layer_comps.iter().find(|c| c.name == *name).map(|c| c.id).ok_or_else(|| bad(cmd, format!("no layer comp named \"{name}\"")))
        }
        Some(_) => Err(bad(cmd, "\"comp\" must be a comp id or name")),
        None => doc
            .last_applied_comp
            .filter(|id| doc.comp(*id).is_some())
            .or_else(|| doc.layer_comps.first().map(|c| c.id))
            .ok_or_else(|| bad(cmd, "the document has no layer comps")),
    }
}

fn index_of(doc: &Document, id: u32) -> usize {
    doc.layer_comps.iter().position(|c| c.id == id).unwrap_or(0)
}

fn flag(p: &Value, key: &str, default: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// Restores `comp`'s recorded state (only what its options select; `all` forces everything).
/// Applying any comp hides layers added since capture, not groups and artboards (#32322). Restoring
/// the last document state only updates recorded layers. Layers deleted since capture are skipped.
/// Position-locked layers still move because the comp is not a user drag.
pub fn apply_comp(doc: &mut Document, comp: &LayerComp, all: bool) {
    let (vis, pos, app) = if all { (true, true, true) } else { (comp.apply_visibility, comp.apply_position, comp.apply_appearance) };
    // Walk order (parents before children): a moved artboard carries its children, which are
    // then placed absolutely, so the result does not depend on how far the parent moved.
    let order: Vec<LayerId> = doc.walk().into_iter().map(|(_, _, l)| l.id).collect();
    for id in order {
        let Some(st) = comp.state(id) else {
            if !all && let Some(layer) = doc.layer_mut(id).filter(|l| hidden_when_uncaptured(l)) {
                layer.visible = false;
            }
            continue;
        };
        if pos
            && let Some((x, y)) = st.position
            && let Some((cx, cy)) = doc.layer(id).and_then(layer_position)
            && (x, y) != (cx, cy)
            // Recorded positions can come from files; a move that does not fit an `i32` is
            // skipped rather than wrapped onto some other position (#1017).
            && let (Some(dx), Some(dy)) = (x.checked_sub(cx), y.checked_sub(cy))
        {
            let snapshot = doc.clone();
            if let Some(l) = doc.layer_mut(id) {
                crate::commands::translate_layer(&snapshot, l, dx, dy);
                crate::vector_cmds::translate_vectors(&snapshot, l, f64::from(dx), f64::from(dy));
            }
        }
        let Some(l) = doc.layer_mut(id) else { continue };
        if vis && let Some(v) = st.visible {
            l.visible = v;
        }
        if app && let Some(a) = &st.appearance {
            l.blend = a.blend;
            l.opacity = a.opacity;
            l.fill_opacity = a.fill_opacity;
            l.effects = a.effects.clone();
        }
    }
}

fn new_comp(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let name = p.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| {
        let names: Vec<&str> = d.doc.layer_comps.iter().map(|c| c.name.as_str()).collect();
        // `names.len() + 1` candidates always include a free one.
        (1..=names.len() + 1).map(|n| format!("Layer Comp {n}")).find(|n| !names.contains(&n.as_str())).unwrap_or_else(|| "Layer Comp".into())
    });
    let comment = p.get("comment").and_then(Value::as_str).unwrap_or_default().to_string();
    let (v, pos, a) = (flag(p, "visibility", true), flag(p, "position", true), flag(p, "appearance", true));
    let id = s.edit("New Layer Comp", |doc, _| {
        let id = next_comp_id(doc);
        let comp = LayerComp { id, name, comment, apply_visibility: v, apply_position: pos, apply_appearance: a, states: capture_states(doc) };
        doc.layer_comps.push(comp);
        doc.last_applied_comp = Some(id);
        doc.layout_comp = None;
        Ok(id)
    })?;
    highlight_applied(s);
    Ok(json!({"comp": id}))
}

/// The panel highlights the comp just made or applied, also when none was highlighted.
fn highlight_applied(s: &mut Session) {
    if let Some(d) = s.active_mut() {
        d.no_comp_selected = false;
    }
}

/// Refresh the requested comp property without capturing the properties it will retain.
fn update_comp(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layerComp.update";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let what = p.get("what").and_then(Value::as_str).unwrap_or("all");
    if !matches!(what, "all" | "visibility" | "position" | "appearance") {
        return Err(bad(cmd, format!("unknown \"what\" `{what}` (all|visibility|position|appearance)")));
    }
    let every = p.get("comp").and_then(Value::as_str) == Some("*");
    let ids: Vec<u32> = if every { d.doc.layer_comps.iter().map(|c| c.id).collect() } else { vec![comp_param(&d.doc, p, cmd)?] };
    let label = match what {
        "visibility" => "Update Layer Comp Visibility",
        "position" => "Update Layer Comp Position",
        "appearance" => "Update Layer Comp Appearance",
        _ => "Update Layer Comp",
    };
    s.edit(label, |doc, _| {
        let now = if what == "all" {
            capture_states(doc)
        } else {
            doc.walk()
                .into_iter()
                .map(|(_, _, l)| CompLayerState {
                    layer: l.id,
                    visible: (what == "visibility").then_some(l.visible),
                    position: if what == "position" { layer_position(l) } else { None },
                    appearance: (what == "appearance").then(|| CompAppearance {
                        blend: l.blend,
                        opacity: l.opacity,
                        fill_opacity: l.fill_opacity,
                        effects: l.effects.clone(),
                    }),
                })
                .collect()
        };
        // A group or artboard the comp has no state for is recorded as it is: applying the comp leaves it alone.
        let groups: std::collections::HashMap<LayerId, bool> =
            doc.walk().into_iter().filter(|(_, _, l)| !hidden_when_uncaptured(l)).map(|(_, _, l)| (l.id, l.visible)).collect();
        for id in &ids {
            let Some(c) = doc.layer_comps.iter_mut().find(|c| c.id == *id) else { continue };
            if what == "all" {
                c.states = now.clone();
                continue;
            }
            // One property: refresh it on every live layer, keep the others as recorded. A layer the comp
            // has no state for is recorded hidden only when the comp records visibility, as applying it hides
            // such a layer; otherwise the comp leaves its visibility alone (the PSD writer emits `enab` from it).
            let visible_when_new = |layer: LayerId| c.apply_visibility.then(|| groups.get(&layer).copied().unwrap_or(false));
            let mut states: Vec<CompLayerState> = Vec::with_capacity(now.len());
            for n in &now {
                let mut st = c.state(n.layer).cloned().unwrap_or(CompLayerState {
                    layer: n.layer,
                    visible: visible_when_new(n.layer),
                    position: None,
                    appearance: None,
                });
                match what {
                    "visibility" => st.visible = n.visible,
                    "position" => st.position = n.position,
                    _ => st.appearance = n.appearance.clone(),
                }
                states.push(st);
            }
            c.states = states;
        }
        // When no comp the layers came from remains (the document's own state, or a deleted comp),
        // the marked comp stands for the live layout once it matches it and restores and records all
        // of it: what has to be tracked is unknown, so a comp that leaves any property out does not.
        // A source that still exists stays, so a delete of the copy gives the marker back to it, and
        // an apply lets the marked comp stand in for it only where it records everything the source
        // does (`matches_last_comp`).
        if let Some(source) = doc.layout_comp
            && source_comp(doc, source).is_none()
        {
            let now = capture_states(doc);
            let marked = doc.last_applied_comp.filter(|id| ids.contains(id)).and_then(|id| doc.comp(id));
            if marked.is_some_and(|c| comp_matches(c, &now) && records_what(c, [true; 3], &now)) {
                doc.layout_comp = None;
            }
        }
        Ok(())
    })?;
    Ok(json!({"updated": ids}))
}

/// Whether the live layout still matches the properties the comp it came from restores. That is
/// the marked comp, unless a duplicate took the marker without being applied.
/// Compare only on comp application: ordinary edits must not scan pixel bounds each frame.
fn matches_last_comp(doc: &Document, now: &[CompLayerState]) -> bool {
    let marked = doc.last_applied_comp.and_then(|id| doc.comp(id));
    let Some(source) = doc.layout_comp else { return marked.is_some_and(|comp| matches_comp(doc, comp, now)) };
    // The marked copy may stand in for the comp the layers came from, once it was updated to the
    // live layout, but only if it records every property the source restores: else a change to one
    // of those would go unseen.
    source_comp(doc, source).is_some_and(|src| matches_comp(doc, src, now) || stands_in_for(marked, src, now))
}

/// The comp `layout_comp` names, unless it is 0 (the document's own state) or no longer exists.
fn source_comp(doc: &Document, id: u32) -> Option<&LayerComp> {
    doc.comp(id).filter(|_| id != 0)
}

/// Whether the live layout `now` still matches what `comp` restores.
fn matches_comp(doc: &Document, comp: &LayerComp, now: &[CompLayerState]) -> bool {
    let saved: std::collections::HashMap<_, _> = comp.states.iter().map(|st| (st.layer, st)).collect();
    let mut backup_layers = None;
    // A layer the comp recorded and the document no longer has is an edit the backup does not know.
    let still_live = now.iter().filter(|live| saved.contains_key(&live.layer)).count();
    still_live == saved.len()
        && now.iter().all(|live| {
            if let Some(saved) = saved.get(&live.layer) {
                return (!comp.apply_visibility || saved.visible.is_none() || saved.visible == live.visible)
                    && (!comp.apply_position || saved.position.is_none() || saved.position == live.position)
                    && (!comp.apply_appearance || saved.appearance.is_none() || saved.appearance == live.appearance);
            }
            // An earlier application can already have hidden this layer; a group or artboard keeps its
            // visibility. Keep the backup that knows the original visibility while the properties the comp
            // restores still match it (a PSD's backup has no appearance). A layer missing from the backup, or moved or
            // restyled since, is a new edit.
            let hidden = doc.layer(live.layer).is_none_or(hidden_when_uncaptured);
            let as_left = if hidden { live.visible == Some(false) } else { group_as_left(doc, live) };
            as_left
                && doc.last_document_state.as_ref().is_some_and(|backup| {
                    let backups: &std::collections::HashMap<_, _> =
                        backup_layers.get_or_insert_with(|| backup.states.iter().map(|st| (st.layer, st)).collect());
                    backups.get(&live.layer).is_some_and(|kept| {
                        (!comp.apply_position || carried_position(doc, &saved, backups, live.layer, kept.position) == live.position)
                            && (!comp.apply_appearance || kept.appearance.is_none() || kept.appearance == live.appearance)
                    })
                })
        })
}

/// Where applying the comp leaves a layer it has no state for, from its backup position: `apply_comp` places the
/// nearest ancestor with a recorded position there, and the layer moves with it (an artboard carries its children).
fn carried_position(
    doc: &Document,
    saved: &std::collections::HashMap<LayerId, &CompLayerState>,
    backup: &std::collections::HashMap<LayerId, &CompLayerState>,
    layer: LayerId,
    kept: Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    let (x, y) = kept?;
    let index = doc.layers.index();
    let mut up = index.parent(layer);
    while let Some(parent) = up {
        let to = saved.get(&parent).and_then(|st| st.position);
        let from = backup.get(&parent).and_then(|st| st.position);
        if let (Some((tx, ty)), Some((fx, fy))) = (to, from) {
            return Some((x.checked_add(tx.checked_sub(fx)?)?, y.checked_add(ty.checked_sub(fy)?)?));
        }
        up = index.parent(parent);
    }
    Some((x, y))
}

/// The history label of a comp application, and those of Next and Previous (#30497).
const APPLY_LABEL: &str = "Apply Layer Comp";
const NEXT_LABEL: &str = "Next Layer Comp";
const PREVIOUS_LABEL: &str = "Previous Layer Comp";

fn applies_a_comp(label: &str) -> bool {
    [APPLY_LABEL, NEXT_LABEL, PREVIOUS_LABEL].contains(&label)
}

/// Whether every step since the last Apply Layer Comp left the layers' visibility, position and appearance alone
/// (a selection or a view step, say), so the document still holds what that application produced.
fn layers_as_last_applied(d: &photocraft_engine_core::DocState) -> bool {
    let labels = d.history.entries();
    let Some(current) = labels.len().checked_sub(1) else { return false };
    if applies_a_comp(&labels[current]) {
        return true;
    }
    let now = capture_states(&d.doc);
    for at in (0..current).rev() {
        let Some(earlier) = d.history.state(at) else { return false };
        if capture_states(&earlier) != now {
            return false;
        }
        if applies_a_comp(&labels[at]) {
            return true;
        }
    }
    false
}

/// Whether the layers' visibility is still what applying the last applied comp left: a layer it has a visibility for
/// has it when the comp restores visibility, and a layer it has no state for is hidden. A visibility change made
/// with History Options › Make Layer Visibility Changes Undoable off leaves no history step, so neither the
/// label nor the stored states show it; the live layers do. A group or artboard without a state still has the
/// visibility the application left it.
fn visibility_as_applied(doc: &Document, now: &[CompLayerState]) -> bool {
    // A duplicate holds the marker without having been applied: the comp the layers came from counts.
    let comp = match doc.layout_comp {
        None => doc.last_applied_comp.and_then(|id| doc.comp(id)),
        Some(source) => match source_comp(doc, source) {
            Some(comp) => Some(comp),
            None => return false,
        },
    };
    let Some(comp) = comp else { return true };
    now.iter().all(|live| match comp.state(live.layer) {
        Some(st) => !comp.apply_visibility || st.visible.is_none() || st.visible == live.visible,
        None if doc.layer(live.layer).is_some_and(|l| !hidden_when_uncaptured(l)) => group_as_left(doc, live),
        None => live.visible == Some(false),
    })
}

/// Whether a group or artboard has the visibility the last applied comp left it.
fn group_as_left(doc: &Document, live: &CompLayerState) -> bool {
    doc.comp_group_visibility.0.iter().any(|(group, visible)| *group == live.layer && live.visible == Some(*visible))
}

fn apply(s: &mut Session, id: u32, label: &str) -> Result<Value> {
    // The layers are as the last application left them: nothing was edited since, so the backup still holds
    // the layout before the comps. The layout alone cannot always tell: a layer the last comp has no state for
    // stays where an earlier comp put it, which the backup does not predict.
    let just_applied = s.active().is_some_and(layers_as_last_applied);
    s.edit(label, |doc, _| {
        let comp = doc.comp(id).cloned().ok_or_else(|| EngineError::Other(format!("no layer comp with id {id}")))?;
        // Ordinary edits can leave last_applied_comp pointing at an outdated layout (#919).
        // Preserve the edited layout, but keep the original backup while cycling unedited comps.
        let states = capture_states(doc);
        let kept = just_applied && doc.last_document_state.is_some() && visibility_as_applied(doc, &states);
        if !kept && !matches_last_comp(doc, &states) {
            doc.last_document_state = Some(LayerComp {
                id: 0,
                name: "Last Document State".into(),
                comment: String::new(),
                apply_visibility: true,
                apply_position: true,
                apply_appearance: true,
                states,
            });
        }
        apply_comp(doc, &comp, false);
        doc.comp_group_visibility = group_visibility(doc);
        doc.last_applied_comp = Some(id);
        doc.layout_comp = None;
        Ok(())
    })?;
    highlight_applied(s);
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let missing = d.doc.comp(id).map(|c| c.missing_layers(&d.doc).len()).unwrap_or(0);
    Ok(json!({"comp": id, "missingLayers": missing}))
}

/// Resolve recorded comp forms without confusing panel indexes with persisted ids.
fn recorded_comp(doc: &Document, selector: &Value) -> Result<Option<u32>> {
    const CMD: &str = "layerComp.apply";
    let fields = selector.as_object().filter(|fields| fields.len() == 1).ok_or_else(|| bad(CMD, "comp reference needs one index, id or ordinal"))?;
    if let Some(index) = fields.get("index") {
        if let Some(index) = index.as_u64() {
            let index = u32::try_from(index).map_err(|_| bad(CMD, "comp index must be a 32-bit integer"))?;
            return Ok(index.checked_sub(1).and_then(|index| usize::try_from(index).ok()).and_then(|index| doc.layer_comps.get(index)).map(|comp| comp.id));
        }
        if index.as_i64().is_some_and(|index| index < 0 && i32::try_from(index).is_ok()) {
            return Ok(None);
        }
        return Err(bad(CMD, "comp index must be a 32-bit integer"));
    }
    if let Some(id) = fields.get("id") {
        let id = crate::commands::u32_id(CMD, "comp id", id)?;
        return doc.comp(id).map(|comp| Some(comp.id)).ok_or_else(|| bad(CMD, format!("no layer comp with id {id}")));
    }
    let ordinal = fields.get("ordinal").and_then(Value::as_str).ok_or_else(|| bad(CMD, "comp reference needs an index, id or ordinal"))?;
    match ordinal {
        "Trgt" | "Nxt" | "Prvs" => Ok(doc.last_applied_comp.filter(|id| doc.comp(*id).is_some()).or_else(|| doc.layer_comps.first().map(|comp| comp.id))),
        "Frst" | "Lst" | "Al" => Ok(doc.layer_comps.first().map(|comp| comp.id)),
        _ => Err(bad(CMD, format!("unsupported comp ordinal {ordinal}"))),
    }
}

/// Apply the selected comp; a 32-bit index outside the comp list is a no-op.
fn apply_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if let Some(selector @ Value::Object(_)) = p.get("comp") {
        let Some(id) = recorded_comp(&d.doc, selector)? else { return Ok(json!({"comp": null, "unchanged": true})) };
        return apply(s, id, APPLY_LABEL);
    }
    let id = comp_param(&d.doc, p, "layerComp.apply")?;
    apply(s, id, APPLY_LABEL)
}

/// How an action records Apply Layer Comp: by the comp's name, as Photoshop does. Comp ids are
/// local to a document, so a recorded id would apply whichever comp of another document has it
/// (#7181); by name the step finds that document's comp of the name, or stops with an error.
/// The comp is the one just applied, so `{}` and `null` (the marked comp) record its name too.
pub(crate) fn recorded_apply(s: &Session, mut p: Value) -> Value {
    if p.get("comp").is_some_and(Value::is_object) {
        return p;
    }
    let Some(d) = s.active() else { return p };
    let Some(comp) = d.doc.last_applied_comp.and_then(|id| d.doc.comp(id)) else { return p };
    // `null` params run as `{}` (the marked comp), so they are recorded by name too.
    if p.is_null() {
        p = json!({});
    }
    if let Value::Object(m) = &mut p {
        m.insert("comp".into(), json!(comp.name));
    }
    p
}

/// The panel's current selection belongs to this run. The action keeps `selectedOnly` and any
/// explicit `comps` supplied by a script.
pub(crate) fn recorded_export(p: &Value) -> Option<Value> {
    let mut fields = p.as_object()?.clone();
    fields.remove("_panelComp")?;
    Some(Value::Object(fields))
}

/// Next (`delta` 1) and Previous (-1). With one comp `selected` that is not the applied one, both apply it. With several, the
/// applied one among them, they step through these. Else they step through all comps.
fn step(s: &mut Session, p: &Value, delta: i64) -> Result<Value> {
    let (cmd, label) = if delta > 0 { ("layerComp.next", NEXT_LABEL) } else { ("layerComp.previous", PREVIOUS_LABEL) };
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let selected = selected_comps(doc, p, cmd)?;
    let applied = doc.last_applied_comp;
    let ids: Vec<u32> = match selected.as_slice() {
        [one] if applied != Some(*one) => selected,
        [_, _, ..] if applied.is_some_and(|id| selected.contains(&id)) => selected,
        _ => doc.layer_comps.iter().map(|comp| comp.id).collect(),
    };
    let next = match applied.and_then(|applied| ids.iter().position(|id| *id == applied)) {
        Some(i) => (i as i64 + delta).rem_euclid(ids.len() as i64) as usize,
        None if delta > 0 => 0,
        None => ids.len().saturating_sub(1),
    };
    let id = *ids.get(next).ok_or_else(|| bad(cmd, "the document has no layer comps"))?;
    apply(s, id, label)
}

/// The comps `"selected"` lists by id, name or `{"name", "occurrence"}`, in the order of the panel.
fn selected_comps(doc: &Document, p: &Value, cmd: &str) -> Result<Vec<u32>> {
    let Some(selected) = p.get("selected").filter(|selected| !selected.is_null()) else { return Ok(Vec::new()) };
    let list = selected.as_array().ok_or_else(|| bad(cmd, SELECTED_SHAPE))?;
    let ids = list.iter().map(|entry| selected_entry(doc, entry, cmd)).collect::<Result<Vec<u32>>>()?;
    Ok(doc.layer_comps.iter().map(|comp| comp.id).filter(|id| ids.contains(id)).collect())
}

const SELECTED_SHAPE: &str = "\"selected\" must be a list of comp ids, names or {\"name\", \"occurrence\"} objects";

/// One entry of `"selected"`. Every refusal names `selected`, the key the caller sent.
fn selected_entry(doc: &Document, entry: &Value, cmd: &str) -> Result<u32> {
    match entry {
        Value::Number(_) => {
            let id = entry.as_u64().and_then(|id| u32::try_from(id).ok()).ok_or_else(|| bad(cmd, SELECTED_SHAPE))?;
            doc.comp(id).map(|comp| comp.id).ok_or_else(|| bad(cmd, format!("\"selected\" has no layer comp with id {id}")))
        }
        Value::String(name) => doc
            .layer_comps
            .iter()
            .find(|comp| comp.name == *name)
            .map(|comp| comp.id)
            .ok_or_else(|| bad(cmd, format!("\"selected\" has no layer comp named \"{name}\""))),
        // The comp of that name, counted in panel order from 1: how an action tells comps of one name apart.
        Value::Object(fields) if fields.len() == 2 => {
            let name = fields.get("name").and_then(Value::as_str).ok_or_else(|| bad(cmd, SELECTED_SHAPE))?;
            let occurrence = fields.get("occurrence").and_then(Value::as_u64).filter(|n| *n >= 1).ok_or_else(|| bad(cmd, SELECTED_SHAPE))?;
            let nth = usize::try_from(occurrence - 1).ok().and_then(|n| doc.layer_comps.iter().filter(|comp| comp.name == name).nth(n));
            nth.map(|comp| comp.id).ok_or_else(|| bad(cmd, format!("\"selected\" has no layer comp number {occurrence} named \"{name}\"")))
        }
        _ => Err(bad(cmd, SELECTED_SHAPE)),
    }
}

/// The `check_params` hook: a `selected` of Next or Previous that cannot be resolved is refused before a floating
/// selection drops, so a refused call changes nothing and adds no History step. The commands check it again when they run.
pub(crate) fn check_params(s: &Session, id: &str, p: &Value) -> Result<()> {
    match (id, s.active()) {
        ("layerComp.next" | "layerComp.previous", Some(d)) => selected_comps(&d.doc, p, id).map(|_| ()),
        _ => Ok(()),
    }
}

/// How an action records Next and Previous: with the selected comps by name, as [`recorded_apply`] does.
/// A name that several comps share is recorded with the comp's place among them, so that playback
/// finds the same comp and not the first of the name.
pub(crate) fn recorded_step(s: &Session, p: &Value) -> Value {
    let mut p = p.clone();
    let doc = s.active().map(|d| &d.doc);
    for comp in p.get_mut("selected").and_then(Value::as_array_mut).into_iter().flatten() {
        let id = comp.as_u64().and_then(|id| u32::try_from(id).ok());
        let Some((doc, known)) = doc.zip(id).and_then(|(doc, id)| doc.comp(id).map(|known| (doc, known))) else { continue };
        let same = || doc.layer_comps.iter().filter(|other| other.name == known.name);
        *comp = if same().count() > 1 {
            let occurrence = same().position(|other| other.id == known.id).map_or(1, |n| n + 1);
            json!({"name": known.name, "occurrence": occurrence})
        } else {
            json!(known.name)
        };
    }
    p
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = comp_param(&d.doc, p, "layerComp.delete")?;
    s.edit("Delete Layer Comp", |doc, _| {
        if doc.layout_comp == Some(id) {
            // An unchanged copy that has the marker still holds the deleted comp's layout. Else no
            // comp does, and 0 also keeps a later comp that reuses the id from standing in for it.
            let marked = doc.last_applied_comp.and_then(|id| doc.comp(id));
            // Equal for what they restore: a property neither applies does not tell them apart.
            let same = doc
                .comp(id)
                .zip(marked)
                .is_some_and(|(a, b)| a.captured_info() == b.captured_info() && comp_matches(a, &b.states) && comp_matches(b, &a.states));
            doc.layout_comp = if same { None } else { Some(0) };
        }
        doc.layer_comps.retain(|c| c.id != id);
        if doc.last_applied_comp == Some(id) {
            // A copy takes the marker without being applied: deleting it gives the marker back to the
            // comp the layers came from, so Restore Last Document State stays available in the panel.
            doc.last_applied_comp = doc.layout_comp.take().filter(|source| *source != 0 && doc.comp(*source).is_some());
        }
        Ok(())
    })?;
    Ok(json!({"deleted": id}))
}

fn reorder(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layerComp.reorder";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let id = comp_param(doc, p, CMD)?;
    let index = p
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|i| *i < doc.layer_comps.len())
        .ok_or_else(|| bad(CMD, "index must name a position in the comp list"))?;
    let from = index_of(doc, id);
    if from != index {
        s.edit("Reorder Layer Comp", |doc, _| {
            let comp = doc.layer_comps.remove(from);
            doc.layer_comps.insert(index, comp);
            Ok(())
        })?;
    }
    Ok(json!({"comp": id, "index": index}))
}

fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = comp_param(&d.doc, p, "layerComp.duplicate")?;
    let new = s.edit("Duplicate Layer Comp", |doc, _| {
        let i = index_of(doc, id);
        let mut c = doc.layer_comps[i].clone();
        c.id = next_comp_id(doc);
        // Preserve the existing suffix rule when the numbered name is already taken.
        let numbered = format!("{} 2", c.name);
        if c.name.ends_with(" copy") && !doc.layer_comps.iter().any(|other| other.name == numbered) {
            c.name = numbered;
        } else {
            c.name.push_str(" copy");
        }
        let nid = c.id;
        // The copy takes the marker but is not applied: keep which comp the live layout came from, so
        // the next apply does not take that layout for an edited one and replace the backup.
        doc.layout_comp = Some(doc.layout_comp.or(doc.last_applied_comp).filter(|id| doc.comp(*id).is_some()).unwrap_or(0));
        doc.layer_comps.insert(i + 1, c);
        doc.last_applied_comp = Some(nid);
        Ok(nid)
    })?;
    Ok(json!({"comp": new}))
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layerComp.rename";
    let name = str_param(p, "name", cmd)?.chars().take(64).collect();
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = comp_param(&d.doc, p, cmd)?;
    s.edit("Layer Comp Options", |doc, _| {
        let i = index_of(doc, id);
        doc.layer_comps[i].name = name;
        Ok(())
    })?;
    Ok(json!({"comp": id}))
}

fn set_comment(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layerComp.setComment";
    let comment = p.get("comment").and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing \"comment\""))?.to_string();
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = comp_param(&d.doc, p, cmd)?;
    s.edit("Layer Comp Options", |doc, _| {
        let i = index_of(doc, id);
        doc.layer_comps[i].comment = comment;
        Ok(())
    })?;
    Ok(json!({"comp": id}))
}

fn set_options(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layerComp.setOptions";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = comp_param(&d.doc, p, cmd)?;
    let get = |k: &str| p.get(k).and_then(Value::as_bool);
    let (v, pos, a, name) = (get("visibility"), get("position"), get("appearance"), p.get("name").and_then(Value::as_str).map(str::to_string));
    if v.is_none() && pos.is_none() && a.is_none() && name.is_none() && p.get("comment").is_none() {
        return Err(bad(cmd, "give \"visibility\", \"position\", \"appearance\", \"name\" or \"comment\""));
    }
    let comment = p.get("comment").and_then(Value::as_str).map(str::to_string);
    s.edit("Layer Comp Options", |doc, _| {
        let i = index_of(doc, id);
        let c = &mut doc.layer_comps[i];
        if let Some(v) = v {
            c.apply_visibility = v;
        }
        if let Some(v) = pos {
            c.apply_position = v;
        }
        if let Some(v) = a {
            c.apply_appearance = v;
        }
        if let Some(n) = name {
            c.name = n;
        }
        if let Some(n) = comment {
            c.comment = n;
        }
        Ok(())
    })?;
    Ok(json!({"comp": id}))
}

fn restore_last(s: &mut Session) -> Result<Value> {
    s.edit("Restore Last Document State", |doc, _| {
        let last = doc.last_document_state.clone().ok_or_else(|| EngineError::Other("no Last Document State".into()))?;
        apply_comp(doc, &last, true);
        doc.last_applied_comp = None;
        doc.layout_comp = None;
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Comps that refer to deleted layers (Photoshop's warning triangle). `"clear": true` drops
/// those stale states as one history step: from `"comp"` only when given (Clear Layer Comp
/// Warning), else from every comp (Clear All Layer Comp Warnings). `"comp"` also limits the
/// report to that comp; an unknown comp is an error and changes nothing.
fn update_warnings(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "layerComp.updateWarnings";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let only = match p.get("comp") {
        None | Some(Value::Null) => None,
        Some(_) => Some(comp_param(&d.doc, p, cmd)?),
    };
    let warnings: Vec<Value> = d
        .doc
        .layer_comps
        .iter()
        .filter(|c| only.is_none_or(|id| c.id == id))
        .filter_map(|c| {
            let missing = c.missing_layers(&d.doc);
            (!missing.is_empty()).then(|| json!({"comp": c.id, "name": c.name, "missingLayers": missing.iter().map(|l| l.0).collect::<Vec<_>>()}))
        })
        .collect();
    let n = warnings.len();
    if flag(p, "clear", false) && n > 0 {
        let label = if only.is_some() { "Clear Layer Comp Warning" } else { "Clear All Layer Comp Warnings" };
        s.edit(label, |doc, _| {
            let live: std::collections::HashSet<LayerId> = doc.walk().into_iter().map(|(_, _, l)| l.id).collect();
            for c in doc.layer_comps.iter_mut().filter(|c| only.is_none_or(|id| c.id == id)) {
                c.states.retain(|st| live.contains(&st.layer));
            }
            Ok(())
        })?;
    }
    Ok(json!({"warnings": warnings, "count": n}))
}

fn list(s: &mut Session) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let comps: Vec<Value> = d
        .doc
        .layer_comps
        .iter()
        .map(|c| {
            json!({
                "id": c.id, "name": c.name, "comment": c.comment,
                "visibility": c.apply_visibility, "position": c.apply_position, "appearance": c.apply_appearance,
                "layers": c.states.len(), "missingLayers": c.missing_layers(&d.doc).len(),
            })
        })
        .collect();
    Ok(json!({"comps": comps, "lastApplied": d.doc.last_applied_comp, "hasLastDocumentState": d.doc.last_document_state.is_some()}))
}

/// File › Export › Layer Comps to Files: one file per comp, named
/// `<prefix>_<index>_<comp name>[_<comp comment>].<ext>`, as the reference application names them (#13940). The
/// comment is added only when it is not blank. Spaces in the comp name and comment become `-` for PNG and stay for the
/// other formats; both go through [`sanitize`]. TIFF is written as `.tif` and JPEG as `.jpg`.
fn comps_to_files(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.layerCompsToFiles";
    let dir = destination(p)?;
    let format = p.get("format").and_then(Value::as_str).unwrap_or("png").trim_start_matches('.').to_ascii_lowercase();
    // The dialog's File Type list (#13947): `png8` and `png24` are PNG files written as indexed or truecolour.
    let (ext, png_kind) = match format.as_str() {
        "tiff" => ("tif", PngKind::Plain),
        "jpeg" => ("jpg", PngKind::Plain),
        "targa" => ("tga", PngKind::Plain),
        "png8" | "png-8" => ("png", PngKind::Indexed),
        "png24" | "png-24" => ("png", PngKind::Truecolour),
        other if !other.is_empty() && other.bytes().all(|b| b.is_ascii_alphanumeric()) => (other, PngKind::Plain),
        other => return Err(bad(cmd, format!("unknown file type `{other}`"))),
    };
    // PNG file names use dashes for spaces (measured); the other formats keep them.
    let part = |text: &str| if ext == "png" { sanitize(text).replace(' ', "-") } else { sanitize(text) };
    // The per-type options of the dialog (#13949), shared with Artboards to Files' Export Options: without any, the files
    // are written as before. `quality` keeps this command's clamping instead of the shared range check: a number outside
    // 0..12 is clamped by the encoder (99 writes 12). Anything else is an error that writes nothing.
    let mut checked = p.clone();
    if let Some(params) = checked.as_object_mut() {
        params.remove("quality");
    }
    let (mut save, options) = artboard_cmds::export_options::parse(s, &checked, cmd)?;
    save.quality = match p.get("quality") {
        None | Some(Value::Null) => None,
        Some(q) => Some(q.as_f64().filter(|q| q.is_finite()).ok_or_else(|| bad(cmd, format!("`quality` must be a number from 0 to 12, got {q}")))?),
    };
    let pdf_jpeg = match p.get("encoding") {
        None | Some(Value::Null) => None,
        Some(Value::String(e)) if e == "jpeg" => Some(true),
        Some(Value::String(e)) if e == "zip" => Some(false),
        Some(v) => return Err(bad(cmd, format!("`encoding` must be \"jpeg\" or \"zip\", got {v}"))),
    };
    // A TIFF keeps the layers and layer comps, as the PSD does, unless the caller passes `"tiffLayers": false` (#13948).
    if p.get("tiffLayers").is_none() {
        save.tiff_layers = true;
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let prefix = p.get("prefix").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| stem(&d.doc.name));
    let doc = d.doc.clone();
    let chosen: Vec<u32> = match p.get("comps") {
        Some(Value::Array(a)) => a.iter().map(|v| crate::commands::u32_id(cmd, "comps", v)).collect::<Result<Vec<_>>>()?,
        _ if flag(p, "selectedOnly", false) => vec![match p.get("_panelComp") {
            Some(id) => crate::commands::u32_id(cmd, "_panelComp", id)?,
            None => comp_param(&doc, &json!({}), cmd)?,
        }],
        _ => doc.layer_comps.iter().map(|c| c.id).collect(),
    };
    let matching: Vec<(usize, &LayerComp)> = doc.layer_comps.iter().enumerate().filter(|(_, c)| chosen.contains(&c.id)).collect();
    if matching.is_empty() {
        return Err(bad(cmd, "no matching layer comps"));
    }
    // Index off: two comps can end up with one name, and the second file would replace the first, so the run is refused
    // before anything is written.
    let with_index = flag(p, "index", true);
    let names: Vec<String> = matching
        .iter()
        .map(|(i, c)| {
            let comment = if c.comment.trim().is_empty() { String::new() } else { part(&c.comment) };
            comp_file_name(&sanitize(&prefix), with_index.then_some(*i), &part(&c.name), &comment, ext)
        })
        .collect();
    if !with_index {
        let mut seen = std::collections::HashSet::new();
        if let Some(name) = names.iter().find(|name| !seen.insert(name.to_lowercase())) {
            return Err(bad(cmd, format!("more than one layer comp would be written to `{name}`: turn the index on, or rename a comp")));
        }
    }
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    for ((_, c), name) in matching.iter().copied().zip(&names) {
        let mut one = (*doc).clone();
        apply_comp(&mut one, c, false);
        one.last_applied_comp = Some(c.id);
        one.layout_comp = None;
        options.apply(&mut one, ext);
        let path = join(&dir, name);
        let warned = match png_kind {
            // PDF with JPEG encoding: one 8-bit RGB JPEG page, flattened over white. ZIP encoding, or none given, is the PDF
            // writer's lossless page, as before, and so is a comp the JPEG page would change ([`kept_by_the_pdf_writer`]).
            // The JPEG page holds no spot plates: a document with some is told so.
            PngKind::Plain if ext == "pdf" && pdf_jpeg == Some(true) => match kept_by_the_pdf_writer(&one) {
                Some(kept) => {
                    let mut warned = save_doc(&one, &path, save.clone())?;
                    warned.push(format!("written with ZIP encoding, not JPEG, to keep {kept}"));
                    warned
                }
                None => {
                    let mut warned = artboard_cmds::write_jpeg_pdf(&one, &path, save.quality.unwrap_or(PDF_JPEG_QUALITY), save.embed_icc == Some(true), cmd)?;
                    // The modes the PDF writer does not take. Duotone's warning comes from the page writer.
                    if !matches!(one.mode, ColorMode::Rgb | ColorMode::Duotone) {
                        warned.push(format!("{:?} written as RGB", one.mode));
                    }
                    if one.has_artboards() {
                        warned.push("artboards written as one page: a PDF with JPEG encoding holds one page".to_owned());
                    }
                    if one.channels.iter().any(|ch| ch.spot.is_some()) {
                        warned.push("spot channels not written: a PDF with JPEG encoding holds no spot plates".to_owned());
                    }
                    warned
                }
            },
            PngKind::Plain => save_doc(&one, &path, save.clone())?,
            // The PNG-8 writer does not interlace; say so, as Artboards to Files does.
            PngKind::Indexed => {
                artboard_cmds::write_png8(&one, &path, save.embed_icc == Some(true), cmd)?;
                let mut warned = Vec::new();
                if save.png_interlaced == Some(true) {
                    warned.push("written without interlacing: the PNG-8 exporter does not interlace".to_owned());
                }
                warned
            }
            PngKind::Truecolour => artboard_cmds::write_png24(&one, &path, save.clone())?,
        };
        warnings.extend(warned.into_iter().map(|w| format!("{name}: {w}")));
        files.push(path);
    }
    // Like the reference application, leave the document on the last exported comp, one "Apply Layer Comp" state each.
    // A run that fails while writing returns before this point and leaves the document and its history as they were.
    let ids: Vec<u32> = matching.iter().map(|(_, c)| c.id).collect();
    for id in ids {
        apply(s, id, APPLY_LABEL)?;
    }
    Ok(json!({"files": files, "warnings": warnings}))
}

/// The JPEG quality of a Layer Comps to Files PDF with JPEG encoding when the params give none: the dialog's default.
const PDF_JPEG_QUALITY: f64 = 8.0;

/// What of `doc` a PDF's JPEG page (one 8-bit RGB page) would change and the PDF writer keeps; `None` when there is
/// nothing, or the PDF writer does not take the document's mode.
fn kept_by_the_pdf_writer(doc: &Document) -> Option<&'static str> {
    match doc.mode {
        ColorMode::Cmyk => Some("the CMYK colours"),
        ColorMode::Grayscale => Some("the grayscale page"),
        ColorMode::Multichannel => Some("the channels"),
        ColorMode::Rgb if doc.has_artboards() => Some("a page for each artboard"),
        _ => None,
    }
}

/// The folder Layer Comps to Files writes to (#13953): `dir` (or `output`), which must be given and exist. The folder is
/// not created, and the checks come before anything is written.
fn destination(p: &Value) -> Result<String> {
    let nonblank = |key| p.get(key).and_then(Value::as_str).filter(|path| !path.trim().is_empty());
    let dir = nonblank("dir").or_else(|| nonblank("output")).ok_or_else(|| EngineError::Other("Please specify destination.".into()))?;
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(std::path::Path::new(dir).try_exists(), Ok(false)) {
        return Err(EngineError::Other(format!("Destination does not exist: {dir}")));
    }
    Ok(dir.to_string())
}

/// How a PNG file of Layer Comps to Files is written.
#[derive(Clone, Copy)]
enum PngKind {
    /// Not a PNG-8 or PNG-24 type: the format's own encoder.
    Plain,
    /// PNG-8: an indexed (palette) PNG, transparent areas kept as alpha 0.
    Indexed,
    /// PNG-24: a truecolour PNG.
    Truecolour,
}

/// The longest file name most file systems take: 255 bytes (and a name of at most 255 UTF-8 bytes
/// is at most 255 UTF-16 units, Windows' limit).
const MAX_FILE_NAME_BYTES: usize = 255;

/// `<prefix>_<index>_<name>[_<comment>].<ext>`, at most [`MAX_FILE_NAME_BYTES`] long. A name that
/// doesn't fit loses the end of its comment first (the whole comment, with its `_`, when none of it
/// fits), then of the comp name, then of the prefix, and a part that is cut leaves out the parts
/// after it; the index and extension always stay. Each cut falls between characters.
/// Without an `index` (the dialog's index checkbox off, #13941) the name is `<prefix>_<name>[_<comment>].<ext>`.
fn comp_file_name(prefix: &str, index: Option<usize>, name: &str, comment: &str, ext: &str) -> String {
    let index = index.map_or_else(|| "_".to_owned(), |index| format!("_{index:04}_"));
    let room = MAX_FILE_NAME_BYTES.saturating_sub(index.len() + 1 + ext.len());
    // Once a part is cut, the parts after it are left out, even where a few bytes are still free.
    let kept_prefix = clip_bytes(prefix, room);
    let room = if kept_prefix.len() < prefix.len() { 0 } else { room - kept_prefix.len() };
    let kept_name = clip_bytes(name, room);
    let room = if kept_name.len() < name.len() { 0 } else { room - kept_name.len() };
    let (prefix, name, comment) = (kept_prefix, kept_name, clip_bytes(comment, room.saturating_sub(1)));
    let comment = if comment.is_empty() { String::new() } else { format!("_{comment}") };
    format!("{prefix}{index}{name}{comment}.{ext}")
}

/// `text` when it fits in `max` bytes, else its longest start that does without splitting a
/// character, with any spaces the cut leaves at its end trimmed.
fn clip_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let end = text.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&end| end <= max).last().unwrap_or(0);
    text.get(..end).unwrap_or_default().trim_end()
}

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    vec![
        spec!(
            "layerComp.new",
            "New Layer Comp…",
            &[],
            r##"{"name":str="Layer Comp N","comment":str="","visibility":bool=true,"position":bool=true,"appearance":bool=true} → {comp}"##,
            has_doc,
            new_comp
        ),
        spec!(
            "layerComp.update",
            "Update Layer Comp",
            &[],
            r##"{"comp":id|name|"*"? (default: the marked comp, i.e. last applied, created or duplicated; "*" = all),"what":"all|visibility|position|appearance"="all"}"##,
            has_comps,
            update_comp
        ),
        spec!(
            "layerComp.apply",
            "Apply Layer Comp",
            &[],
            r##"{"comp":id|name|{"index":int}|{"id":uint}|{"ordinal":"Trgt|Nxt|Prvs|Frst|Lst|Al"}? (default: the marked comp, i.e. last applied, created or duplicated; typed index is one-based panel order, invalid indexes do nothing)} → {comp, missingLayers}"##,
            has_comps,
            apply_cmd
        ),
        spec!(
            "layerComp.previous",
            "Apply Previous Layer Comp",
            &[],
            r##"{"selected":[id|name|{"name":str,"occurrence":uint}]? (the comps selected in the panel; an occurrence counts the comps of that name from 1 in panel order, as an action records comps that share a name: a single one that is not applied is applied; several, the applied one among them, are cycled; else all comps are)} → {comp, missingLayers}"##,
            has_comps,
            |s, p| step(s, p, -1)
        ),
        spec!(
            "layerComp.next",
            "Apply Next Layer Comp",
            &[],
            r##"{"selected":[id|name|{"name":str,"occurrence":uint}]? (the comps selected in the panel; an occurrence counts the comps of that name from 1 in panel order, as an action records comps that share a name: a single one that is not applied is applied; several, the applied one among them, are cycled; else all comps are)} → {comp, missingLayers}"##,
            has_comps,
            |s, p| step(s, p, 1)
        ),
        spec!("layerComp.delete", "Delete Layer Comp", &[], r##"{"comp":id|name?}"##, has_comps, delete),
        spec!("layerComp.reorder", "Reorder Layer Comp", &[], r##"{"comp":id|name?,"index":integer (zero-based final position)}"##, has_comps, reorder),
        spec!("layerComp.duplicate", "Duplicate Layer Comp", &[], r##"{"comp":id|name?} → {comp}"##, has_comps, duplicate),
        spec!("layerComp.rename", "Rename Layer Comp", &[], r##"{"comp":id|name?,"name":str}"##, has_comps, rename),
        spec!("layerComp.setComment", "Layer Comp Comment", &[], r##"{"comp":id|name?,"comment":str}"##, has_comps, set_comment),
        spec!(
            "layerComp.setOptions",
            "Layer Comp Options…",
            &[],
            r##"{"comp":id|name?,"visibility":bool?,"position":bool?,"appearance":bool?,"name":str?,"comment":str?}"##,
            has_comps,
            set_options
        ),
        spec!("layerComp.restoreLastDocumentState", "Restore Last Document State", &[], "{}", has_last_state, |s, _| restore_last(s)),
        spec!(
            "layerComp.updateWarnings",
            "Layer Comp Warnings",
            &[],
            r##"{"comp":id|name? (default: every comp; limits the report and the clear to that comp),"clear":bool=false (drop states of deleted layers)} → {warnings:[{comp,name,missingLayers}],count}"##,
            has_doc,
            update_warnings
        ),
        CommandSpec {
            journal: false,
            ..spec!(
                "layerComp.list",
                "List Layer Comps",
                &[],
                "{} → {comps:[{id,name,comment,visibility,position,appearance,layers,missingLayers}],lastApplied,hasLastDocumentState} (lastApplied: the id of the marked comp, i.e. last applied, created or duplicated, or null; a duplicate is marked without being applied)",
                has_doc,
                |s, _| list(s)
            )
        },
        spec!(
            "file.export.layerCompsToFiles",
            "Layer Comps to Files…",
            &["File", "Export"],
            r##"{"dir":folder (must be given and exist, or the run fails and writes nothing; no folder is created),"format":"bmp|jpg|pdf|psd|tga|tiff|png8|png24"="png" (the dialog's File Type list: PDF one file per comp, png8 an indexed PNG that keeps transparency, png24 a truecolour PNG; targa, jpeg, png-8 and png-24 are accepted too, as are other extensions the encoder writes; an unknown type is an error and writes nothing; the dialog starts at psd, scripts at png),"prefix":str=document name,"index":bool=true (the running number after the prefix; off, \"<prefix>_<comp name>…\" names, and two comps with one resulting name are an error that writes nothing),"selectedOnly":bool=false (the current Layer Comps panel selection for the dialog or an action played in the app; scripts use the marked comp (last applied, created or duplicated), or the first comp if none is marked),"comps":[id]? (these comps, whatever selectedOnly says),"quality":0..12? (JPEG, and PDF with JPEG encoding (default 8); a number outside 0..12 is clamped, anything else is an error that writes nothing),"iccProfile":bool? (Include ICC Profile; true embeds the document's profile, or the working profile of an untagged RGB or Gray document, in every type that holds one, PSD, PNG-8 and PDF included; false embeds none; unset, as before: flat files embed one, a PSD and a PDF only when tagged, PNG-8 and a PDF with JPEG encoding none),"bmpBits":24|32? (BMP depth: 24 composites transparent areas over white, 32 keeps alpha; 16 is not supported and is an error; unset, 32 with transparency, else 24),"tgaBits":24|32? (Targa depth, as bmpBits),"tiffCompression":"none|lzw|zip"? ("jpeg" is not supported yet and is an error; unset, none),"transparency":bool=true (PNG-8, PNG-24 and PNG: false composites over white, no alpha),"pngInterlaced":bool=false (PNG-24 and PNG: Adam7 interlacing, except for a PNG too big to hold whole, which is written without it with a warning; PNG-8 is written without it, with a warning),"maximizeCompatibility":bool? (PSD: write the merged image; unset, the File Handling preference),"encoding":"jpeg|zip"? (PDF: jpeg writes one JPEG page flattened over white at the document's resolution, without spot plates (a warning when the document has spot channels); a CMYK, Grayscale or Multichannel comp, or an RGB one with artboards, is written as with zip instead, with a warning; a Lab, Indexed or Bitmap one is written as RGB, with a warning; zip, or unset, the lossless page as before),"tiffLayers":bool=true (TIFF: keep the layers and layer comps, with the first page the comp's flattened image; false writes a flat TIFF)} → {files, warnings} (warnings: what a file could not hold, each "<file name>: <warning>") (one "<prefix>_<index>_<comp name>[_<comment>].<ext>" per comp, the index 4 digits from 0000 in panel order and the comment only when not blank: spaces in the name and comment become "-" in PNG and stay in other formats, characters a file name can't hold become "_", and TIFF and JPEG are written as .tif and .jpg; a name past 255 bytes is cut from the end of the comment first, then of the comp name, then of the prefix, keeping the index and extension)"##,
            export_comps,
            comps_to_files
        ),
    ]
}

#[cfg(test)]
#[path = "comps_cmds/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_to_files_history_tests.rs"]
mod layer_comps_to_files_history_tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_to_files_names_tests.rs"]
mod layer_comps_to_files_names_tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_to_files_tiff_tests.rs"]
mod layer_comps_to_files_tiff_tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_to_files_types_tests.rs"]
mod layer_comps_to_files_types_tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_to_files_destination_tests.rs"]
mod layer_comps_to_files_destination_tests;

#[cfg(test)]
mod layer_comps_duplicate_tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_to_files_index_tests.rs"]
mod layer_comps_to_files_index_tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_to_files_options_tests.rs"]
mod layer_comps_to_files_options_tests;

#[cfg(test)]
mod layer_comps_rename_limit_tests;

#[cfg(test)]
#[path = "comps_cmds/layer_comps_step_selection_tests.rs"]
mod layer_comps_step_selection_tests;
