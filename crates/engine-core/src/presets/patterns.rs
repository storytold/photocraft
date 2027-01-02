//! Window › Patterns: folders over the pattern library (`pattern.*` owns the patterns
//! themselves), the selected pattern, and Pattern Fill layers made from it.
//!
//! Groups hold pattern **ids**. Library patterns that are in no group (newly defined or imported)
//! are shown in a trailing "Patterns" group; ids whose pattern was deleted are dropped.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_color::BlendMode;
use photocraft_doc::{Document, Effect, Fill, FxCommon, LayerContent, LayerId, Pattern};
use serde_json::{Value, json};

use super::{Group, always, bad, edit_groups, group_index, req_str, str_param};
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const UNGROUPED: &str = "Patterns";

/// Built-in folders for the built-in procedural patterns.
pub fn builtin_groups() -> Vec<Group<String>> {
    let lib = crate::pattern_cmds::builtin();
    let ids = |names: &[&str]| -> Vec<String> { names.iter().filter_map(|n| lib.iter().find(|p| p.name == *n).map(|p| p.id.clone())).collect() };
    vec![Group::new("Geometric", ids(&["Checkerboard", "Diagonal Lines", "Dots", "Grid"])), Group::new("Textures", ids(&["Bricks", "Weave", "Paper Noise"]))]
}

/// Bring the groups in line with the library (see the module docs). Groups already in line are left unwritten: a
/// write moves the presets' revision, which the menus and the preset views rebuild on, and the Patterns panel syncs
/// in every pass it shows.
pub fn sync(s: &mut Session) {
    let lib = &s.patterns.items;
    let in_lib = |id: &String| lib.iter().any(|p| &p.id == id);
    let groups = &s.presets().pattern_groups;
    let stale = groups.iter().any(|g| !g.items.iter().all(in_lib));
    let loose: Vec<String> = lib.iter().map(|p| &p.id).filter(|id| !groups.iter().any(|g| g.items.contains(id))).cloned().collect();
    if !stale && loose.is_empty() {
        return;
    }
    // The library's ids apart from the session, which the presets borrow while they change.
    let ids: Vec<String> = lib.iter().map(|p| p.id.clone()).collect();
    let groups = &mut s.presets_mut().pattern_groups;
    for g in groups.iter_mut() {
        g.items.retain(|id| ids.contains(id));
    }
    if !loose.is_empty() {
        let gi = group_index(groups, Some(UNGROUPED));
        if let Some(group) = groups.get_mut(gi) {
            group.items.extend(loose);
        }
    }
}

/// The selected pattern, if it is still in the library.
pub fn current(s: &Session) -> Option<&photocraft_doc::Pattern> {
    let id = s.presets().pattern.as_deref()?;
    s.patterns.items.iter().find(|p| p.id == id)
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    sync(s);
    let groups: Vec<Value> = s
        .presets()
        .pattern_groups
        .iter()
        .map(|g| {
            let pats: Vec<Value> = g
                .items
                .iter()
                .filter_map(|id| s.patterns.items.iter().find(|p| &p.id == id))
                .map(|p| json!({"id": p.id, "name": p.display_name(), "width": p.width, "height": p.height}))
                .collect();
            json!({"name": g.name, "patterns": pats})
        })
        .collect();
    Ok(json!({"groups": groups, "current": current(s).map(|p| p.id.clone())}))
}

fn pattern_key(s: &Session, p: &Value, cmd: &str) -> Result<photocraft_doc::Pattern> {
    let key = str_param(p, "pattern").unwrap_or("");
    crate::pattern_cmds::resolve(s, key).ok_or_else(|| bad(cmd, format!("no pattern \"{key}\" (see pattern.presets.list)")))
}

fn active_pattern_fill(s: &Session) -> Option<photocraft_doc::LayerId> {
    let d = s.active()?;
    let id = d.active_layer?;
    matches!(d.doc.layer(id)?.content, LayerContent::Fill(Fill::Pattern { .. })).then_some(id)
}

/// What a click on a pattern does to the active layer (#31571, measured), `None` where this makes no edit: on the
/// Background and a fully locked layer, and where the click was not measured (a frame, an artboard, another fill layer,
/// other colour modes). Then the click only selects the pattern, except on a Pattern Fill layer, which `select` still
/// gives the pattern ([`fallback_fill`]).
fn click_effect(s: &Session) -> Option<(LayerId, Drop)> {
    use photocraft_doc::ColorMode;
    let st = s.active()?;
    let (doc, id) = (&st.doc, st.active_layer?);
    let layer = doc.layer(id)?;
    let measured =
        matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Grayscale | ColorMode::Lab) && crate::frame_cmds::frame_of(doc, id).is_none();
    if !measured || doc.is_background(id) {
        return None;
    }
    let effect = match &layer.content {
        LayerContent::Group(group) if group.artboard.is_some() => None,
        LayerContent::Raster(_) | LayerContent::Smart(_) | LayerContent::Group(_) | LayerContent::Adjustment(_) => {
            (!doc.effective_locks(id).all).then_some(Drop::NewFill { clipped: true })
        }
        _ => drop_effect(doc, id),
    };
    effect.map(|effect| (id, effect))
}

const SELECT: &str = "pattern.presets.select";

/// Whether `p` asks for the pattern to be applied to the active layer: true when `applyToLayer` is left out, else it
/// must be a boolean. Anything else, a JSON null included, is refused rather than taken for true.
fn applies(p: &Value) -> Result<bool> {
    match p.get("applyToLayer") {
        None => Ok(true),
        Some(Value::Bool(apply)) => Ok(*apply),
        Some(_) => Err(bad(SELECT, "\"applyToLayer\" must be true or false")),
    }
}

/// The pattern `pattern.presets.select` with `p` names: the library pattern with that id, which is what the panel sends,
/// whatever the document calls its own patterns; else one found by id or name as everywhere.
fn clicked(s: &Session, p: &Value) -> Result<Pattern> {
    let key = str_param(p, "pattern").ok_or_else(|| bad(SELECT, "\"pattern\" must be the id or name of a pattern"))?;
    match s.patterns.items.iter().find(|pattern| pattern.id == key) {
        Some(saved) => crate::pattern_cmds::full(s, saved).map_err(|e| bad(SELECT, e)),
        None => pattern_key(s, p, SELECT),
    }
}

/// The edit `pattern.presets.select` with `p` makes, with the pattern it uses, once nothing speaks against it: a pattern too
/// large to paint is refused, as for a drop, and the session's authorization hook is asked for the command that makes the
/// same edit. A Pattern Fill layer takes any pattern, as before. A pattern whose id another one of the document has is copied
/// in under an id of its own. `clicked` is the pattern the caller resolved once with [`clicked`], so that a saved library
/// pattern is read from the preset store once per call.
fn click(s: &Session, p: &Value, clicked: &Pattern) -> Result<Option<(LayerId, Drop, Pattern)>> {
    let Some((id, effect)) = click_effect(s).filter(|_| matches!(applies(p), Ok(true))) else { return Ok(None) };
    let pat = crate::pattern_cmds::own_id(s, clicked.clone()).map_err(|e| bad(SELECT, e))?;
    let pat = if matches!(effect, Drop::Replace) { pat } else { crate::pattern_cmds::paintable(SELECT, pat)? };
    if let Some(gate) = s.authorize {
        gate(effect.command(), &json!({"pattern": pat.id, "layer": id.0}))?;
    }
    Ok(Some((id, effect, pat)))
}

/// The Pattern Fill layer a click with `pat` changes where `click` makes no edit (a locked fill layer, or a colour mode
/// that was not measured), with the pattern it takes: one whose id another pattern of the document has is copied in under
/// an id of its own, and the error is the one `select` gives when even that is taken.
fn fallback_fill(s: &Session, apply: bool, pat: &Pattern) -> Result<Option<(LayerId, Pattern)>> {
    let Some(id) = active_pattern_fill(s).filter(|_| apply) else { return Ok(None) };
    let painted = crate::pattern_cmds::own_id(s, pat.clone()).map_err(|e| bad(SELECT, e))?;
    Ok(Some((id, painted)))
}

/// Refuses a click before a floating selection is placed for it, so that the piece stays floating and no History step is
/// added: a request `select` would refuse (an `applyToLayer` that is no boolean, a pattern that is missing, blank, not
/// text or not found), or the authorization hook's refusal, or a pattern the layer cannot take. `select` asks again once
/// the piece is placed.
pub(crate) fn authorize_click(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != SELECT {
        return Ok(());
    }
    let apply = applies(p)?;
    let pat = clicked(s, p)?;
    if click(s, p, &pat)?.is_none() {
        fallback_fill(s, apply, &pat)?;
    }
    Ok(())
}

/// Whether `pattern.presets.select` with `p` changes no layer and only selects the pattern: a floating selection stays then.
pub(crate) fn only_selects(s: &Session, id: &str, p: &Value) -> bool {
    id == SELECT && (!matches!(applies(p), Ok(true)) || click_effect(s).is_none() && active_pattern_fill(s).is_none())
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let pat = clicked(s, p)?;
    let apply = applies(p)?;
    let mut out = json!({"pattern": pat.id, "name": pat.display_name()});
    // The pattern is the selected one only once the layer has it.
    if let Some((id, effect, painted)) = click(s, p, &pat)? {
        out["layer"] = json!(drop_on(s, id, &effect, &painted, &json!({}))?.0);
    } else if let Some((id, painted)) = fallback_fill(s, apply, &pat)? {
        // A locked fill layer, or a colour mode, that was not measured.
        s.edit("Change Pattern Fill", |doc, _| replace_pattern(doc, id, &painted))?;
        out["layer"] = json!(id.0);
    }
    s.presets_mut().pattern = Some(pat.id);
    Ok(out)
}

/// Opens or closes the effects list of layer `id`, which just got its first effect, as the Layers panel's Expand New
/// Effects says and the Layer Style commands do.
fn show_first_effect(s: &mut Session, id: LayerId) {
    let expand = crate::commands::layer_panel_option(s, "expandNewEffects", true);
    let Some(st) = s.active_mut() else { return };
    st.fx_collapsed.retain(|layer| *layer != id);
    if !expand {
        st.fx_collapsed.push(id);
    }
}

/// Gives the Pattern Fill layer `id` the pattern `pat`, placed as the old one.
fn replace_pattern(doc: &mut Document, id: LayerId, pat: &Pattern) -> Result<()> {
    crate::pattern_cmds::ensure_in_doc(doc, pat);
    if let Some(l) = doc.layer_mut(id)
        && let LayerContent::Fill(Fill::Pattern { name, id: pid, .. }) = &mut l.content
    {
        *name = pat.name.clone();
        *pid = pat.id.clone();
    }
    Ok(())
}

const APPLY: &str = "pattern.presets.apply";

/// What a pattern dropped on the canvas does to the layer under the pointer (#31572, measured), or a click in the Patterns
/// panel to the active one (#31571).
enum Drop {
    /// A new Pattern Fill layer directly above it, clipped to it or, above the Background and a fully locked layer, not.
    NewFill { clipped: bool },
    /// The Pattern Fill layer takes the pattern.
    Replace,
    /// The shape is filled with the pattern.
    ShapeFill,
    /// The type layer gets a Pattern Overlay.
    Overlay,
}

impl Drop {
    /// The command that makes the same edit on its own.
    fn command(&self) -> &'static str {
        match self {
            Self::NewFill { .. } => crate::pattern_fill_cmds::CREATE,
            Self::Replace => crate::pattern_fill_cmds::SET,
            Self::ShapeFill => "shape.edit",
            Self::Overlay => "layer.layerStyle.patternOverlay",
        }
    }
}

/// What a drop on layer `id` does, `None` where that was not measured: any other kind of layer, and a locked shape, type
/// or fill layer. The command then works on the active layer, as without a drop point.
fn drop_effect(doc: &Document, id: LayerId) -> Option<Drop> {
    let locks = doc.effective_locks(id);
    let locked = locks.all || locks.pixels;
    match &doc.layer(id)?.content {
        LayerContent::Raster(_) => Some(Drop::NewFill { clipped: !doc.is_background(id) && !locks.all }),
        LayerContent::Fill(Fill::Pattern { .. }) if !locked => Some(Drop::Replace),
        LayerContent::Shape(_) if !locked => Some(Drop::ShapeFill),
        LayerContent::Text(_) if !locked => Some(Drop::Overlay),
        _ => None,
    }
}

/// The document pixel `at` names.
fn drop_point(at: &Value) -> Result<(i32, i32)> {
    let pixel = |coord: &Value| coord.as_i64().and_then(|n| i32::try_from(n).ok());
    match at.as_array().map(Vec::as_slice) {
        Some([x, y]) => pixel(x).zip(pixel(y)),
        _ => None,
    }
    .ok_or_else(|| bad(APPLY, "`at` must be [x, y] in whole document pixels"))
}

/// Whether `pattern.presets.apply` with `p` leaves the document alone: a drop outside the canvas, or a point it refuses.
/// A floating selection then stays floating.
pub(crate) fn drop_does_nothing(s: &Session, id: &str, p: &Value) -> bool {
    let Some(at) = p.get("at").filter(|at| id == APPLY && !at.is_null()) else { return false };
    s.active().is_some_and(|st| drop_point(at).map_or(true, |(x, y)| !st.doc.bounds().contains(x, y)))
}

/// The layer a drop at the canvas pixel `(x, y)` goes to and what it does there, `None` where the command works on the
/// active layer.
fn drop_at(doc: &Document, x: i32, y: i32) -> Option<(LayerId, Drop)> {
    let id = super::gradients::drop_target(doc, x, y)?;
    Some((id, drop_effect(doc, id)?))
}

/// Asks the session's authorization hook for the command that makes the edit `pattern.presets.apply` with `p` would make
/// on a drop inside the canvas, before a floating selection is placed: a refused drop then leaves the piece floating and
/// adds no History step. The layer is the one the drop finds with the piece placed, as `apply` finds it, not the one in the
/// document under the piece. `apply` asks again once the piece is placed.
pub(crate) fn authorize_drop(s: &Session, id: &str, p: &Value) -> Result<()> {
    let Some(gate) = s.authorize.filter(|_| id == APPLY) else { return Ok(()) };
    let Some(at) = p.get("at").filter(|at| !at.is_null()) else { return Ok(()) };
    let (Some(st), Ok((x, y)), Ok(pat)) = (s.active(), drop_point(at), pattern_key(s, p, APPLY)) else { return Ok(()) };
    if !st.doc.bounds().contains(x, y) {
        return Ok(());
    }
    let mut q = p.clone();
    q["pattern"] = json!(pat.id);
    let placed = crate::float_cmds::displayed(st, (0, 0));
    match drop_at(placed.as_ref().unwrap_or(&st.doc), x, y) {
        Some((layer, effect)) => {
            q["layer"] = json!(layer.0);
            gate(effect.command(), &q)
        }
        None => gate(crate::pattern_fill_cmds::CREATE, &q),
    }
}

/// Applies `pat` to layer `id` as `effect` says, in one History step with the measured name. A type layer that gets its
/// first effect opens or closes its effects list as the Layers panel's Expand New Effects says, as the Layer Style commands do.
fn drop_on(s: &mut Session, id: LayerId, effect: &Drop, pat: &Pattern, p: &Value) -> Result<LayerId> {
    let first_effect = matches!(effect, Drop::Overlay) && s.active().and_then(|st| st.doc.layer(id)).is_some_and(|l| l.effects.items.is_empty());
    let layer = place(s, id, effect, pat, p)?;
    if first_effect {
        show_first_effect(s, id);
    }
    Ok(layer)
}

fn place(s: &mut Session, id: LayerId, effect: &Drop, pat: &Pattern, p: &Value) -> Result<LayerId> {
    let (scale, angle, link, phase) = crate::pattern_cmds::placement(APPLY, p)?;
    match *effect {
        Drop::NewFill { clipped } => {
            let default_mask = crate::commands::layer_panel_option(s, "useDefaultMasksOnFillLayers", true);
            s.edit("New Pattern Fill Layer", |doc, active| {
                let mut layer = crate::pattern_cmds::build_fill_layer(doc, pat, p, default_mask)?;
                layer.clipped = clipped;
                let anchor = if clipped { id } else { super::gradients::unclipped_drop_anchor(doc, id, &layer) };
                let new = crate::layer_place::insert_new(doc, Some(anchor), layer, crate::layer_place::Place::Above);
                if let Some(layer) = doc.layer_mut(new) {
                    layer.clipped = clipped;
                }
                *active = Some(new);
                Ok(new)
            })
        }
        Drop::Replace => s.edit("Modify Pattern Fill Layer", |doc, _| replace_pattern(doc, id, pat)).map(|()| id),
        Drop::ShapeFill => s.edit("Set Shape Layer Fill", |doc, _| {
            crate::pattern_cmds::ensure_in_doc(doc, pat);
            let Some(LayerContent::Shape(mut shape)) = doc.layer(id).map(|l| l.content.clone()) else { return Err(EngineError::NoLayer(id)) };
            let mut fill = Fill::Pattern { name: pat.name.clone(), id: pat.id.clone(), scale, angle, link, phase };
            // A shape filled with a pattern keeps how that one is placed.
            if let (Some(Fill::Pattern { scale, angle, link, phase, .. }), Fill::Pattern { scale: s, angle: a, link: l, phase: p, .. }) =
                (&shape.fill, &mut fill)
            {
                (*s, *a, *l, *p) = (*scale, *angle, *link, *phase);
            }
            shape.fill = Some(fill);
            crate::vector_cmds::refresh_shape(doc, &mut shape);
            doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.content = LayerContent::Shape(shape);
            Ok(id)
        }),
        Drop::Overlay => s.edit("Pattern Overlay", |doc, _| {
            crate::pattern_cmds::ensure_in_doc(doc, pat);
            let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            let (name, pattern) = (pat.name.clone(), pat.id.clone());
            let overlay = Effect::PatternOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), name, id: pattern, scale, angle, link, phase };
            layer.effects.enabled = true;
            layer.effects.psd_raw = None;
            let items = &mut layer.effects.items;
            match items.iter_mut().find(|effect| matches!(effect, Effect::PatternOverlay { .. })) {
                Some(existing) => *existing = overlay,
                None => items.push(overlay),
            }
            photocraft_doc::sort_effects_canonical(items);
            Ok(id)
        }),
    }
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let pat = pattern_key(s, p, APPLY)?;
    let mut q = p.clone();
    q["pattern"] = json!(pat.id);
    if let Some(at) = p.get("at").filter(|at| !at.is_null()) {
        let (x, y) = drop_point(at)?;
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        if !doc.bounds().contains(x, y) {
            return Ok(json!({"layer": null}));
        }
        if let Some((id, effect)) = drop_at(doc, x, y) {
            let pat = crate::pattern_cmds::resolve_param(s, APPLY, &q)?;
            // The drop answers to the session's authorization hook like the command that makes the same edit.
            if let Some(gate) = s.authorize {
                q["layer"] = json!(id.0);
                gate(effect.command(), &q)?;
            }
            return Ok(json!({"layer": drop_on(s, id, &effect, &pat, &q)?.0, "pattern": pat.id}));
        }
    }
    super::call(s, "layer.newFillLayer.pattern", q)
}

/// Put `id` right after `after` in `after`'s group (the Patterns panel's New with a pattern selected, #31578). False,
/// changing nothing, when `id` is `after` or no group holds `after`.
fn insert_after(groups: &mut [Group<String>], id: &str, after: &str) -> bool {
    if id.is_empty() || id == after || !groups.iter().any(|g| g.items.iter().any(|x| x == after)) {
        return false;
    }
    for g in groups.iter_mut() {
        g.items.retain(|x| x != id);
    }
    for g in groups.iter_mut() {
        if let Some(i) = g.items.iter().position(|x| x == after) {
            g.items.insert(i + 1, id.to_string());
            return true;
        }
    }
    false
}

fn new_preset(s: &mut Session, p: &Value) -> Result<Value> {
    // `after` is a row of the library (a document's own pattern is none), looked up before Define Pattern adds a
    // pattern that could take its name.
    let after = str_param(p, "after").and_then(|key| photocraft_doc::pattern::find(&s.patterns.items, key, key).map(|q| q.id.clone()));
    // With the ids the library has now: Define Pattern gives back one of them for a capture it already holds.
    let after = after.map(|after| {
        // A library pattern not yet in a group shows in the trailing one: put it there, so it can be followed.
        sync(s);
        (after, s.patterns.items.iter().map(|q| q.id.clone()).collect::<Vec<_>>())
    });
    let r = super::call(s, "edit.definePattern", p.clone())?;
    let id = r.get("pattern").and_then(Value::as_str).unwrap_or_default().to_string();
    // Placed before the sync, which would otherwise make a trailing group for it. An `after` that names no library
    // pattern places it as if it were left out. One that does wins over `group`: a new pattern goes after it, and one
    // the library already had keeps its place.
    let placed = after.is_some_and(|(after, had)| had.contains(&id) || insert_after(&mut s.presets_mut().pattern_groups, &id, &after));
    sync(s);
    if !placed && let Some(g) = str_param(p, "group") {
        for gr in &mut s.presets_mut().pattern_groups {
            gr.items.retain(|x| *x != id);
        }
        let gi = group_index(&mut s.presets_mut().pattern_groups, Some(g));
        s.presets_mut().pattern_groups[gi].items.push(id.clone());
    }
    presets_changed(s);
    Ok(json!({"pattern": id}))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.presets.edit";
    sync(s);
    let action = req_str(p, "action", CMD)?.to_string();
    // Rename/delete act on the library pattern (by id or name).
    let r = match action.as_str() {
        "rename" => super::call(s, "pattern.rename", json!({"pattern": req_str(p, "preset", CMD)?, "name": req_str(p, "name", CMD)?}))?,
        "delete" => {
            let keys: Vec<String> = match p.get("preset") {
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(CMD, "`preset` must contain only pattern ids or names")))
                    .collect::<Result<_>>()?,
                _ => vec![req_str(p, "preset", CMD)?.to_string()],
            };
            if keys.is_empty() {
                return Err(bad(CMD, "missing `preset`"));
            }
            // Resolve every reference first. Deleting as we go left the library partly
            // removed when a later name was missing, and Undo cannot put a preset back (#4103).
            let mut ids = Vec::new();
            for k in &keys {
                // Only library patterns can be deleted here; a document-only pattern must
                // fail the whole batch up front rather than midway through it.
                let id = photocraft_doc::pattern::find(&s.patterns.items, k, k)
                    .map(|q| q.id.clone())
                    .ok_or_else(|| bad(CMD, format!("no library pattern \"{k}\"")))?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            for id in &ids {
                super::call(s, "pattern.delete", json!({"pattern": id}))?;
            }
            json!({"deleted": ids.len()})
        }
        "deleteGroup" => {
            // Deleting a folder deletes its patterns, as in Photoshop.
            let g = req_str(p, "group", CMD)?;
            let i = s.presets().pattern_groups.iter().position(|x| x.name == g).ok_or_else(|| bad(CMD, format!("no group \"{g}\"")))?;
            let gone = s.presets_mut().pattern_groups.remove(i);
            s.patterns.items.retain(|q| !gone.items.contains(&q.id));
            json!({"group": g, "deleted": gone.items.len()})
        }
        "move" => {
            let key = req_str(p, "preset", CMD)?;
            let id = crate::pattern_cmds::resolve_id(s, key).ok_or_else(|| bad(CMD, format!("no pattern \"{key}\"")))?;
            let mut q = p.clone();
            q["preset"] = json!(id);
            edit_groups(&mut s.presets_mut().pattern_groups, "move", &q, CMD)?
        }
        a => edit_groups(&mut s.presets_mut().pattern_groups, a, p, CMD)?,
    };
    sync(s);
    presets_changed(s);
    Ok(r)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "pattern.presets.list",
            label: "Pattern Presets",
            menu: &[],
            shortcut: None,
            params: "{} → {groups:[{name,patterns:[{id,name,width,height}]}],current}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "pattern.presets.select",
            label: "Select Pattern",
            menu: &[],
            shortcut: None,
            params: r##"{"pattern":id|name,"applyToLayer":bool=true when left out (anything but true or false is refused; true also applies it to the active layer, as a click in the Patterns panel: a pixel layer, smart object, group or adjustment layer gets a clipped Pattern Fill layer above it, a Pattern Fill layer and a shape take the pattern, a type layer gets a Pattern Overlay; in the other cases the pattern is only selected: the Background, a fully locked layer, a shape or type layer with its pixels locked, an artboard, a layer in a frame, a Solid Color or Gradient fill layer, and any layer in Indexed Color, Bitmap, Duotone or Multichannel. A Pattern Fill layer still takes the pattern in all of these, locked or not)} → {pattern,name,layer?} (pattern.presets.apply and Fill default to the selected pattern; layer.newFillLayer.pattern without a pattern starts from the library's first)"##,
            enabled: always,
            run: select,
            journal: true,
        },
        CommandSpec {
            id: "pattern.presets.apply",
            label: "New Pattern Fill Layer from Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"pattern":id|name?=selected,"scale":1..1000=100,"angle":deg=0,"at":[x,y]? (a drop on the canvas, in document pixels: the topmost visible layer with content there takes the pattern: a pixel layer a new fill layer above it, a shape its fill, a Pattern Fill layer or a shape already filled with a pattern the pattern alone, a type layer a Pattern Overlay; outside the canvas nothing changes. A new fill layer above the active layer without `at`, and also with it where nothing visible or another kind of layer is there, or a locked shape, type or fill layer)} → {layer}"##,
            // The gate of the command it runs, so a refusal comes before a floating selection drops.
            enabled: crate::pattern_cmds::new_fill_layer_enabled,
            run: apply,
            journal: true,
        },
        CommandSpec {
            id: "pattern.presets.new",
            label: "New Pattern Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str?,"group":name?,"after":id|name?,"rect":[x0,y0,x1,y1]?} (Define Pattern from the selection/canvas into a group; after: a new pattern goes right after that library pattern in its group (the Patterns panel passes its selection) and one the library already has stays where it is, both whatever group says; one naming no library pattern is ignored)"##,
            enabled: super::has_doc,
            run: new_preset,
            journal: true,
        },
        CommandSpec {
            id: "pattern.presets.edit",
            label: "Edit Pattern Presets",
            menu: &[],
            shortcut: None,
            params: super::GROUP_EDIT_PARAMS,
            enabled: always,
            run: edit,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "pattern_insert_position_tests.rs"]
mod pattern_insert_position_tests;
#[cfg(test)]
#[path = "pattern_panel_click_tests.rs"]
mod pattern_panel_click_tests;
