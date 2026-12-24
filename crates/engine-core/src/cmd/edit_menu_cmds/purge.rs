use super::{Result, Session, Value, json};

// ------------------------------------------------------------------ Purge

fn history_bytes(s: &Session, all: bool) -> usize {
    let docs: Vec<&crate::DocState> = if all { s.documents().iter().map(|st| &**st).collect() } else { s.active().into_iter().collect() };
    // Purge keeps the snapshots, so the tiles they share with the states aren't freed.
    docs.iter()
        .map(|d| {
            let snaps: Vec<&photocraft_doc::Document> = d.snapshots().iter().map(|s| &*s.doc).collect();
            d.history.unique_bytes_besides(&d.doc, &snaps)
        })
        .sum()
}

fn clip_bytes(s: &Session) -> usize {
    let pixels: usize = s.clipboard.as_ref().map_or(0, |c| c.surface.tiles().map(|(_, t)| t.len()).sum());
    // The copied path components: their knots.
    let knots: usize = s.path_clipboard.as_ref().map_or(0, |(path, _)| path.subpaths.iter().map(|sp| sp.knots.len()).sum());
    pixels.saturating_add(knots.saturating_mul(std::mem::size_of::<photocraft_doc::Knot>()))
}

/// A purge ends the run of edits that share a coalesce key: the next one is a state of its own
/// (a typed Opacity after a typed Opacity). An open type edit keeps its key while its state is
/// still there, since taking its changes back and cancelling it look for that key.
fn end_run(s: &mut Session) {
    if let Some(st) = s.active_mut()
        && !st.coalesce.as_deref().is_some_and(crate::type_edit_steps::is_session_key)
    {
        st.coalesce = None;
    }
}

/// Edit › Purge › Video Cache: there are no video layers, so nothing is freed.
pub(super) fn purge_video_cache(s: &mut Session) -> Result<Value> {
    end_run(s);
    Ok(json!({"purged": [], "bytes": 0, "message": "nothing to purge (no video layers)"}))
}

/// Apply the requested irreversible purge and record its boundary so action finalization cannot resurrect undo states.
pub(super) fn purge(s: &mut Session, what: &str) -> Result<Value> {
    let mut freed = 0usize;
    let mut items: Vec<&str> = Vec::new();
    if matches!(what, "undo" | "all") && s.active().is_some_and(|d| d.history.can_undo()) {
        // An open type edit's steps go back past what Undo can still reach: they go too.
        let held = s.active().map_or(0, |d| d.memory_bytes());
        if let Some(st) = s.active_mut() {
            st.type_steps = Default::default();
        }
        freed += held.saturating_sub(s.active().map_or(0, |d| d.memory_bytes()));
        let before = history_bytes(s, false);
        if let Some(st) = s.active_mut() {
            st.history.purge_undo();
            // The state the key names is part of the one before it now, for a type edit too.
            st.coalesce = None;
        }
        freed += before.saturating_sub(history_bytes(s, false));
        items.push("undo");
    }
    if matches!(what, "clipboard" | "all") && (s.clipboard.is_some() || s.style_clipboard.is_some() || s.path_clipboard.is_some()) {
        freed += clip_bytes(s);
        *s.clipboard = None;
        *s.style_clipboard = None;
        s.path_clipboard = None;
        items.push("clipboard");
    }
    if matches!(what, "histories" | "all") {
        // The states and an open type edit's steps go: the tiles only they hold are freed.
        let held = |s: &Session| s.documents().iter().map(|d| d.memory_bytes()).sum::<usize>();
        let b = held(s);
        if s.documents().iter().any(|d| has_history(d)) {
            for st in &mut s.docs {
                st.history.clear();
                // The state source went back to the default with the states (#2966), so the
                // engine's record of that choice goes with it (#12845).
                st.source_state_id = None;
                st.coalesce = None;
                st.type_steps = Default::default();
            }
            freed += b.saturating_sub(held(s));
            items.push("histories");
        }
    }
    if what == "all" {
        let fx = photocraft_compose::purge_effect_cache();
        if fx > 0 {
            freed += fx;
            items.push("effect cache");
        }
        let masks = photocraft_compose::masks::purge_cache();
        if masks > 0 {
            freed = freed.saturating_add(masks);
            items.push("mask cache");
        }
        let stages = crate::smart_cmds::purge_stack_cache();
        if stages > 0 {
            freed = freed.saturating_add(stages);
            items.push("smart filter cache");
        }
        let sources = crate::smart_cmds::purge_source_cache();
        if sources > 0 {
            freed = freed.saturating_add(sources);
            items.push("smart object source cache");
        }
        let mips = photocraft_paint::purge_mip_cache();
        if mips > 0 {
            freed = freed.saturating_add(mips);
            items.push("brush mip cache");
        }
        let strokes = photocraft_compose::shape_split::purge_cache();
        if strokes > 0 {
            freed = freed.saturating_add(strokes);
            items.push("shape stroke cache");
        }
        let luts = photocraft_compose::lut_rows::purge_cache();
        if luts > 0 {
            freed = freed.saturating_add(luts);
            items.push("adjustment table cache");
        }
    }
    end_run(s);
    s.edit_state.fade = None;
    let msg = if items.is_empty() { "nothing to purge".to_string() } else { format!("purged {}", items.join(", ")) };
    Ok(json!({"purged": items, "bytes": freed, "message": msg}))
}

/// Whether a document has states to undo or redo, or an open type edit's steps.
fn has_history(d: &crate::DocState) -> bool {
    d.history.can_undo() || d.history.can_redo() || !d.type_steps.is_empty()
}

pub(super) fn can_purge_undo(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.history.can_undo()).map(|_| ()).ok_or_else(|| "nothing to purge".into())
}

pub(super) fn can_purge_clipboard(s: &Session) -> std::result::Result<(), String> {
    if s.clipboard.is_some() || s.style_clipboard.is_some() || s.path_clipboard.is_some() { Ok(()) } else { Err("the clipboard is empty".into()) }
}

pub(super) fn can_purge_histories(s: &Session) -> std::result::Result<(), String> {
    if s.documents().iter().any(|d| has_history(d)) { Ok(()) } else { Err("no history to purge".into()) }
}

pub(super) fn can_purge_all(s: &Session) -> std::result::Result<(), String> {
    can_purge_histories(s).or_else(|_| can_purge_clipboard(s)).or_else(|_| {
        if photocraft_compose::effect_cache_bytes() > 0
            || photocraft_compose::masks::cache_bytes() > 0
            || crate::smart_cmds::stack_cache_bytes() > 0
            || crate::smart_cmds::source_cache_bytes() > 0
            || photocraft_paint::mip_cache_bytes() > 0
            || photocraft_compose::lut_rows::cache_bytes() > 0
        {
            Ok(())
        } else {
            Err("nothing to purge".into())
        }
    })
}
