use super::limit::admit_channel;
use super::planes::{channel_format, color_count, edit_mode, next_alpha_name, plane_surface, read_plane};
use super::refs::{ChanRef, alpha_index, bad, doc_index, gray_plane, parse_ref};
use super::selection::{selects_nothing, unselected_surface};
use super::targeting::{invert_region, target};
use super::view::{
    ChannelTarget, QuickMaskOptions, RedoView, color_names, composite_name, fix_view, keep_view_for_undo, keep_view_for_undo_and_redo, touch, view_before_step,
};
use super::{
    AlphaChannel, Color, ColorIndicates, ColorMode, DocState, Document, EngineError, LAST_CHANNEL, Layer, PixelFormat, Result, Session, Surface, Value,
    is_last_channel, json, list, sel,
};
use crate::mask_view_cmds::{LayerMaskView, MaskViewMode};

// ---------------------------------------------------------------------------------------------
// Channel management

pub(super) fn indicates_param(v: Option<&Value>) -> Option<ColorIndicates> {
    match v?.as_str()? {
        "masked" | "maskedAreas" => Some(ColorIndicates::MaskedAreas),
        "selected" | "selectedAreas" => Some(ColorIndicates::SelectedAreas),
        _ => None,
    }
}

pub(super) fn color_value(cmd: &str, p: &Value, key: &str) -> Result<Option<Color>> {
    if p.get(key).is_none() {
        return Ok(None);
    }
    let c = crate::commands::color_param(cmd, p, key, [1.0, 0.0, 0.0, 1.0])?;
    Ok(Some(Color::rgb(c[0], c[1], c[2])))
}

/// `opacity` (percent) as a fraction.
pub(super) fn opacity_param(p: &Value) -> Option<f32> {
    p.get("opacity").and_then(Value::as_f64).map(|v| (v as f32 / 100.0).clamp(0.0, 1.0))
}

/// A new channel is black outside the canvas. For a zero-default selection, only the stored
/// tiles can contribute. Complete 8-bit tiles already have the channel's encoding.
fn channel_from_selection(doc: &Document) -> Surface {
    let fmt = channel_format(doc);
    let Some(selection) = &doc.selection else { return Surface::new(fmt) };
    let canvas = doc.bounds();
    if selection.format() != PixelFormat::GRAY8 || selection.default_bytes() != [0] {
        return plane_surface(&sel::mask_from_surface(Some(selection), canvas), canvas, fmt);
    }
    let mut channel = Surface::new(fmt);
    let mut samples = Vec::new();
    for (coord, tile) in selection.tiles() {
        let tile_area = coord.rect();
        let area = canvas.intersect(&tile_area);
        if area.is_empty() {
            continue;
        }
        if area == tile_area && fmt == PixelFormat::GRAY8 {
            channel.put_tiles([(*coord, tile.clone())]);
        } else {
            selection.read_region_into(area, &mut samples);
            channel.write_region(area, &samples);
        }
    }
    channel.prune();
    channel
}

pub(super) fn new_channel(s: &mut Session, p: &Value) -> Result<Value> {
    // No `fill`: an empty channel, nothing selected.
    let fill = p.get("fill").and_then(Value::as_str).unwrap_or("empty").to_string();
    let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
    let indicates = indicates_param(p.get("indicates"));
    let color = color_value("channel.new", p, "color")?;
    let opacity = opacity_param(p);
    let before = view_before_step(s);
    let (i, id) = s.edit("New Channel", |doc, _| {
        let area = doc.bounds();
        let fmt = channel_format(doc);
        let surface = match fill.as_str() {
            "white" => plane_surface(&vec![1.0; area.width() as usize * area.height() as usize], area, fmt),
            "selection" => channel_from_selection(doc),
            _ => Surface::new(fmt),
        };
        let mut ch = AlphaChannel::new(name.clone().unwrap_or_else(|| next_alpha_name(doc, "Alpha")), surface);
        if let Some(v) = indicates {
            ch.indicates = v;
        }
        // The plane stores the gray it shows: under Selected Areas an unfilled channel (nothing
        // selected) is white and a saved selection is black where selected (#17641).
        if ch.indicates == ColorIndicates::SelectedAreas && !matches!(fill.as_str(), "black" | "white") {
            invert_region(&mut ch.surface, area)?;
        }
        if let Some(c) = color {
            ch.color = c;
        }
        if let Some(o) = opacity {
            ch.opacity = o;
        }
        let id = ch.id.clone();
        doc.channels.push(ch);
        Ok((doc.channels.len() - 1, id))
    })?;
    // The reference application targets and shows a new channel on its own; undo targets what was before,
    // redo the new channel again.
    keep_view_for_undo_and_redo(s, before, RedoView::TargetAlpha(id));
    target(s, ChannelTarget::Alpha(i));
    Ok(json!({ "channel": i }))
}

pub(super) fn new_spot(s: &mut Session, p: &Value) -> Result<Value> {
    let color = color_value("channel.newSpot", p, "color")?.unwrap_or(Color::rgb(1.0, 0.0, 0.0));
    let solidity = p.get("solidity").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 100.0) as f32 / 100.0;
    let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
    let from_sel = p.get("fromSelection").and_then(Value::as_bool).unwrap_or(true);
    let before = view_before_step(s);
    let (i, id) = s.edit("New Spot Channel", |doc, _| {
        let surface = if from_sel { channel_from_selection(doc) } else { Surface::new(channel_format(doc)) };
        let name = name.clone().unwrap_or_else(|| next_alpha_name(doc, "Spot Color"));
        // After the spot channels at the top of the list, before every alpha channel (#27562).
        let i = doc.channels.iter().position(|c| c.spot.is_none()).unwrap_or(doc.channels.len());
        let channel = AlphaChannel { spot: Some((color, solidity)), ..AlphaChannel::new(name, surface) };
        let id = channel.id.clone();
        doc.channels.insert(i, channel);
        Ok((i, id))
    })?;
    keep_view_for_undo_and_redo(s, before, RedoView::Show(id));
    let mut activates = false;
    if let Some(st) = s.active_mut() {
        // In Quick Mask the target stays as it is: that case was not measured.
        activates = st.doc.quick_mask.is_none();
        let v = &mut st.channel_view;
        v.set_alpha_visible(i, true);
        if activates {
            // Unlike `target`, which shows a channel alone: the colour channels show and no other eye changes.
            (v.target, v.all_inks, v.adjustment_icon) = (ChannelTarget::Alpha(i), false, None);
            v.color_hidden.clear();
            // A layer mask shown alone would hide them; one shown as a tint over the picture stays.
            if v.layer_mask.is_some_and(|shown| shown.mode == crate::mask_view_cmds::MaskViewMode::Gray) {
                v.layer_mask = None;
            }
        }
        refresh_view(st, false);
    }
    if activates {
        s.set_tools_mask_target(false);
    }
    Ok(json!({ "channel": i }))
}

pub(super) fn duplicate_channel(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.duplicate";
    let src = s.active().ok_or(EngineError::NoDocument)?;
    let area = src.doc.bounds();
    let r = p.get("channel").and_then(|v| parse_ref(v, &src.doc)).ok_or_else(|| bad(cmd, "missing or unknown `channel`"))?;
    let mut ch = match r {
        ChanRef::Alpha(i) => src.doc.channels.get(i).cloned().ok_or_else(|| bad(cmd, format!("no alpha channel {i}")))?,
        ChanRef::QuickMask => src.doc.quick_mask.clone().ok_or_else(|| bad(cmd, "not in Quick Mask mode"))?,
        other => {
            let plane = gray_plane(&src.doc, None, src.active_layer, other)?;
            AlphaChannel::new(String::new(), plane_surface(&plane, area, channel_format(&src.doc)))
        }
    };
    // The Quick Mask stores selection strength; a saved Selected Areas channel the gray it shows (#17641).
    if r == ChanRef::QuickMask && ch.indicates == ColorIndicates::SelectedAreas {
        invert_region(&mut ch.surface, area)?;
    }
    // The destination, resolved: a new document, or the open document `doc_index` names (the active one when
    // `document` is missing or null). A copy is "in the same document" when that is the source document.
    let to_new = matches!(p.get("document"), Some(Value::String(x)) if x == "new");
    let dest = if to_new { None } else { Some(doc_index(s, p, "document")?) };
    let same_document = dest.is_some() && dest == s.active_index();
    let base = match r {
        ChanRef::Alpha(_) | ChanRef::QuickMask => ch.name.clone(),
        ChanRef::Color(k) => color_names(edit_mode(&src.doc))[k].to_string(),
        // In the same document the reference names a layer mask's copy after its layer: "Top Mask copy" (#29522).
        // In another or a new document it keeps the composite's name.
        ChanRef::LayerMask if same_document => src
            .active_layer
            .and_then(|id| src.doc.layer(id))
            .map_or_else(|| composite_name(edit_mode(&src.doc)).to_string(), |layer| format!("{} Mask", layer.name)),
        _ => composite_name(edit_mode(&src.doc)).to_string(),
    };
    let given = p.get("name").and_then(Value::as_str).map(str::to_string);
    // A copy in the same document without a name, or with an empty one, is numbered against the channels there
    // (#29522): "Alpha 1 copy", then the lowest free "Alpha 1 copy 2", "Alpha 1 copy 3", …
    let numbered = same_document.then(|| copy_channel_name(&src.doc, &base));
    ch.name = match (given, numbered) {
        (Some(name), _) if !name.is_empty() => name,
        (Some(name), None) => name,
        (_, Some(numbered)) => numbered,
        (None, None) => format!("{base} copy"),
    };
    ch.id = Default::default();
    if p.get("invert").and_then(Value::as_bool).unwrap_or(false) {
        let v: Vec<f32> = read_plane(&ch.surface, area).into_iter().map(|v| 1.0 - v).collect();
        ch.surface = plane_surface(&v, area, ch.surface.format());
    }
    match dest {
        None => {
            // Photoshop makes a multichannel document; ours is grayscale with the channel as pixels.
            let doc = gray_document(&ch.name, &src.doc, &read_plane(&ch.surface, area));
            let i = s.add_document(doc, None);
            if let Some(st) = s.active_mut() {
                st.history.set_current_label("Duplicate Channel");
                // The copy has never been saved; closing it must ask before discarding it.
                st.saved_revision = 0;
            }
            Ok(json!({ "document": i }))
        }
        Some(di) => {
            if s.documents()[di].doc.size != src.doc.size {
                return Err(bad(cmd, "the destination document must have the same size"));
            }
            let prev = s.active_index();
            // A copy made inside the document becomes its active channel; copying the Quick Mask leaves the target as it is
            // (#27478).
            let activates = prev == Some(di) && r != ChanRef::QuickMask;
            let used = s.use_order();
            s.set_active(di);
            let before = if activates { view_before_step(s) } else { None };
            let r = s.edit("Duplicate Channel", |doc, _| {
                admit_channel(doc)?;
                let fmt = channel_format(doc);
                if ch.surface.format() != fmt {
                    ch.surface = ch.surface.convert(fmt);
                }
                doc.channels.push(ch);
                Ok(doc.channels.len() - 1)
            });
            if let (true, Ok(copy)) = (activates, &r) {
                keep_view_for_undo(s, before);
                if let Some(st) = s.active_mut() {
                    // Unlike `target`, which shows a channel alone: no eye changes, so the copy's stays off.
                    let v = &mut st.channel_view;
                    (v.target, v.all_inks, v.adjustment_icon) = (ChannelTarget::Alpha(*copy), false, None);
                    // Even an all-hidden view left by a transform is intentional here.
                    fix_view(st);
                    touch(st);
                }
                s.set_tools_mask_target(false);
            }
            if let Some(i) = prev {
                s.set_active(i);
            }
            s.restore_use_order(used);
            Ok(json!({ "channel": r?, "document": di }))
        }
    }
}

/// The default name of a copy of the channel named `base` in `doc`: `<root> copy`, or the lowest free `<root> copy N`
/// from 2, where `<root>` is `base` without a trailing " copy" or " copy N", as layer copies are named (#29522).
fn copy_channel_name(doc: &Document, base: &str) -> String {
    let root = match base.rsplit_once(" copy") {
        Some((root, rest)) if rest.is_empty() || rest.strip_prefix(' ').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => root,
        _ => base,
    };
    let names: std::collections::HashSet<&str> = doc.channels.iter().map(|c| c.name.as_str()).collect();
    let first = format!("{root} copy");
    if !names.contains(first.as_str()) {
        return first;
    }
    (2..=names.len() + 2).map(|n| format!("{root} copy {n}")).find(|n| !names.contains(n.as_str())).unwrap_or(first)
}

/// A one-layer grayscale document whose pixels are `plane` (Split Channels, Duplicate Channel
/// to a new document).
pub(super) fn gray_document(name: &str, like: &Document, plane: &[f32]) -> Document {
    let mut d = Document::new(name, like.size, ColorMode::Grayscale, like.depth);
    d.resolution_dpi = like.resolution_dpi;
    let fmt = d.pixel_format();
    let mut bg = Layer::raster("Background", fmt);
    bg.locks.transparency = true;
    bg.locks.position = true;
    if let Some(s) = bg.surface_mut() {
        let data: Vec<f32> = plane.iter().flat_map(|v| [v.clamp(0.0, 1.0), 1.0]).collect();
        s.write_region(like.bounds(), &data);
        s.prune();
    }
    d.layers.push(bg);
    d
}

/// The document Calculations with Result New Document makes, as the reference application does
/// (#14515): Multichannel, with no layers and one channel "Alpha 1" holding `plane`, at the size,
/// resolution and depth of `like`. Like the channels Image › Mode › Multichannel makes from a Lab
/// image, it prints in black and stores ink (`1 - value`), so it shows and reads back as `plane`.
pub(super) fn multichannel_document(name: &str, like: &Document, plane: &[f32]) -> Document {
    let mut d = Document::new(name, like.size, ColorMode::Multichannel, like.depth);
    d.resolution_dpi = like.resolution_dpi;
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, like.depth, false));
    let ink: Vec<f32> = plane.iter().map(|v| 1.0 - v.clamp(0.0, 1.0)).collect();
    surface.write_region(like.bounds(), &ink);
    surface.prune();
    d.channels.push(AlphaChannel { spot: Some((Color::BLACK, 0.0)), ..AlphaChannel::new("Alpha 1", surface) });
    d
}

pub(super) fn delete_channel(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.delete";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let i = match p.get("channel") {
        Some(_) => alpha_index(doc, p, "channel", cmd)?,
        None => {
            let view = &s.active().ok_or(EngineError::NoDocument)?.channel_view;
            // With one channel left, every ink is that channel: the last-channel refusal below is the reason.
            if !is_last_channel(doc) {
                view.refuse_all_inks(cmd)?;
            }
            match view.target {
                ChannelTarget::Alpha(i) => i,
                _ => return Err(bad(cmd, "missing `channel`")),
            }
        }
    };
    if is_last_channel(doc) {
        return Err(bad(cmd, LAST_CHANNEL));
    }
    // `edit` fits the view to the shorter channel list before the deletion's own changes to it are made.
    // Keep the view as it was, with the channels its indices count, so a surviving final channel is not discarded.
    let mut view = s.active().ok_or(EngineError::NoDocument)?.channel_view.clone();
    let deleted = doc.channels[i].id.clone();
    let before = view_before_step(s);
    s.edit("Delete Channel", |doc, _| {
        doc.channels.remove(i);
        Ok(())
    })?;
    if let Some(st) = s.active_mut() {
        view.remove_alpha(i, &st.doc);
        st.channel_view = view;
        let doc = st.doc.clone();
        st.channel_view.show_lone_ink(&doc, false);
    }
    fix_view_now(s);
    keep_view_for_undo_and_redo(s, before, RedoView::DeleteAlpha(deleted));
    Ok(Value::Null)
}

pub(super) fn fix_view_now(s: &mut Session) {
    // Native commits release the interactive guard and retain their lock on the running job.
    let transform_locked = crate::channel_transform::locked(s);
    let Some(st) = s.active_mut() else { return };
    refresh_view(st, transform_locked);
}

fn refresh_view(st: &mut DocState, transform_locked: bool) {
    fix_view(st);
    st.channel_view.suppress_mask_fallback = transform_locked;
    // Recover an empty view only for ordinary eye/target operations. Document edits and
    // undo/redo preserve valid visibility exactly, including all eyes hidden by a transform.
    let n = st.doc.channels.len();
    let colors = color_count(&st.doc);
    let quick = st.doc.quick_mask.is_some();
    let shown = {
        let doc = &st.doc;
        let v = &st.channel_view;
        (0..n).any(|i| v.alpha_shown(i))
            || (quick && !v.quick_mask_hidden)
            || v.shown_layer_mask(doc).is_some()
            || v.fallback_layer_mask(doc, st.active_layer).is_some()
    };
    if st.channel_view.visible_colors(colors) == 0 && !shown && !transform_locked {
        st.channel_view.color_hidden.clear();
    }
    touch(st);
}

pub(super) fn rename_channel(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.rename";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let i = alpha_index(doc, p, "channel", cmd)?;
    let name = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing `name`"))?.to_string();
    s.edit("Channel Options", |doc, _| {
        doc.channels[i].name = name;
        Ok(())
    })?;
    Ok(Value::Null)
}

pub(super) fn move_channel(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.move";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let n = doc.channels.len();
    let i = alpha_index(doc, p, "channel", cmd)?;
    let to = p.get("to").and_then(Value::as_u64).map(|v| (v as usize).min(n - 1)).ok_or_else(|| bad(cmd, "missing `to`"))?;
    if to == i {
        return Ok(json!({ "channel": i }));
    }
    let before = view_before_step(s);
    s.edit("Rearrange Channels", |doc, _| {
        let c = doc.channels.remove(i);
        doc.channels.insert(to, c);
        Ok(())
    })?;
    if let Some(st) = s.active_mut() {
        touch(st);
    }
    keep_view_for_undo(s, before);
    Ok(json!({ "channel": to }))
}

pub(super) fn set_visible(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.setVisible";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let r = p.get("channel").and_then(|v| parse_ref(v, doc)).ok_or_else(|| bad(cmd, "missing or unknown `channel`"))?;
    let colors = color_count(doc);
    let n = doc.channels.len();
    // Keep a Multichannel document's only channel showing in normal use (#28414).
    // Quick Mask and an open transform let the user turn its eye off.
    let only_channel = doc.mode == ColorMode::Multichannel && n == 1 && doc.quick_mask.is_none();
    let transform_locked = crate::channel_transform::locked(s);
    match r {
        ChanRef::Composite => {}
        ChanRef::QuickMask if doc.quick_mask.is_some() => {}
        ChanRef::Color(k) if k < colors => {}
        ChanRef::Alpha(i) if i < n => {}
        _ => return Err(bad(cmd, "that channel has no visibility")),
    }
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let v = &mut st.channel_view;
    let gray_mask = v.layer_mask.is_some_and(|m| m.mode == crate::mask_view_cmds::MaskViewMode::Gray);
    let visible = |cur: bool| p.get("visible").and_then(Value::as_bool).unwrap_or(!cur);
    // Grayscale mask view suppresses the other channels. Showing one of their eyes leaves
    // that view without changing the edit target; the mask remains visible as an overlay.
    let showing = visible(
        !gray_mask
            && match r {
                ChanRef::Composite => v.visible_colors(colors) == colors,
                ChanRef::Color(k) => v.color_visible(k),
                ChanRef::Alpha(i) => v.alpha_shown(i),
                ChanRef::QuickMask => !v.quick_mask_hidden,
                _ => false,
            },
    );
    if gray_mask && showing {
        v.color_hidden = vec![true; colors];
        if let Some(mask) = v.layer_mask.as_mut() {
            mask.mode = crate::mask_view_cmds::MaskViewMode::Overlay;
        }
    }
    match r {
        ChanRef::Composite => {
            v.color_hidden = vec![!showing; colors];
        }
        ChanRef::Color(k) if k < colors => {
            v.set_color_visible(k, showing);
        }
        ChanRef::Alpha(i) if i < n => {
            v.set_alpha_visible_by_user(i, showing || (only_channel && !transform_locked));
            v.mark_alpha_eye_set(i);
        }
        ChanRef::QuickMask => {
            v.quick_mask_hidden = !showing;
            // A manual eye change takes precedence when leaving the alpha channel.
            v.quick_mask_hidden_by_alpha = false;
        }
        _ => return Err(bad(cmd, "that channel has no visibility")),
    }
    fix_view_now(s);
    Ok(list(s))
}

/// The key left of 1 (#29289): shows every colour channel, or hides them all when they are all shown and an alpha
/// channel, the Quick Mask or a layer mask is shown with them. With nothing else shown they stay; a spot channel that
/// is shown but not the target is part of the normal picture and is no such channel. The target doesn't change. A layer mask shown by itself switches between its overlay and its gray view, which draws no colour channel.
pub(super) fn toggle_colors(s: &mut Session, _: &Value) -> Result<Value> {
    let transform_locked = crate::channel_transform::locked(s);
    // Decide through `active()`: `active_mut()` moves the document's revision, and a press that changes nothing must not.
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let colors = color_count(&st.doc);
    let mask = crate::mask_view_cmds::current(st);
    let gray = mask.is_some_and(|m| m.mode == MaskViewMode::Gray);
    let v = &st.channel_view;
    let all = !gray && v.visible_colors(colors) == colors;
    // A spot ink is drawn as part of the normal picture (New Spot Channel turns its eye on), so a shown one counts only
    // when it is the target; otherwise it would hide the colours it is printed over.
    let other_shown = (0..st.doc.channels.len()).any(|i| v.alpha_shown(i) && (st.doc.channels[i].spot.is_none() || v.target == ChannelTarget::Alpha(i)))
        || (st.doc.quick_mask.is_some() && !v.quick_mask_hidden);
    let nothing_else = all && !other_shown;
    if nothing_else && mask.is_none() {
        return Ok(list(s));
    }
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    // A view change moves the revision a floating piece is valid for; the piece stays floating through it.
    let floating = crate::float_cmds::floating(st).is_some();
    let v = &mut st.channel_view;
    if !nothing_else {
        v.color_hidden = vec![all; colors];
    }
    if nothing_else || gray {
        let mode = if gray { MaskViewMode::Overlay } else { MaskViewMode::Gray };
        v.layer_mask = mask.map(|m| LayerMaskView { mode, ..m });
    }
    refresh_view(st, transform_locked);
    if floating && let Some(f) = st.floating.as_mut() {
        f.revision = st.revision;
    }
    Ok(list(s))
}

pub(super) fn options(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.options";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let r = p.get("channel").and_then(|v| parse_ref(v, doc)).ok_or_else(|| bad(cmd, "missing or unknown `channel`"))?;
    let alpha = matches!(r, ChanRef::Alpha(i) if doc.channels.get(i).is_some_and(|ch| ch.spot.is_none()));
    let name = match p.get("name").and_then(Value::as_str) {
        Some("") if alpha => Some(next_alpha_name(doc, "Alpha")),
        typed => typed.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string),
    };
    let color = color_value(cmd, p, "color")?;
    let opacity = p.get("opacity").and_then(Value::as_f64).map(|v| (v as f32 / 100.0).clamp(0.0, 1.0));
    let solidity = p.get("solidity").and_then(Value::as_f64).map(|v| (v as f32 / 100.0).clamp(0.0, 1.0));
    let kind = p.get("indicates").and_then(Value::as_str).map(str::to_string);
    let display_only = name.is_none() && kind.is_none() && solidity.is_none();
    let apply = move |ch: &mut AlphaChannel| -> Result<()> {
        if let Some(n) = &name {
            ch.name = n.clone();
        }
        match kind.as_deref() {
            Some("spot") => {
                let (c, sol) = ch.spot.unwrap_or((ch.color, 0.0));
                ch.spot = Some((color.unwrap_or(c), solidity.unwrap_or(sol)));
                return Ok(());
            }
            Some(k) => {
                ch.indicates = indicates_param(Some(&json!(k))).ok_or_else(|| bad(cmd, format!("unknown `indicates` {k}")))?;
                ch.spot = None;
            }
            None => {}
        }
        match &mut ch.spot {
            Some((c, sol)) => {
                *c = color.unwrap_or(*c);
                *sol = solidity.or(opacity).unwrap_or(*sol);
            }
            None => {
                ch.color = color.unwrap_or(ch.color);
                ch.opacity = opacity.unwrap_or(ch.opacity);
            }
        }
        Ok(())
    };
    match r {
        ChanRef::Alpha(i) => {
            let current = doc.channels.get(i).ok_or_else(|| bad(cmd, "unknown channel"))?;
            let mut updated = current.clone();
            apply(&mut updated)?;
            // Alpha options and conversions always record a step. Only a spot-to-spot edit can be a no-op.
            let label = if current.spot.is_some() && updated.spot.is_some() {
                if current.name == updated.name && current.spot == updated.spot {
                    return Ok(list(s));
                }
                "Spot Channel Options"
            } else {
                "Channel Options"
            };
            let before = (current.spot.is_none(), current.indicates);
            s.edit(label, |doc, _| {
                let area = doc.bounds();
                let ch = doc.channels.get_mut(i).ok_or_else(|| bad(cmd, "unknown channel"))?;
                *ch = updated;
                // The plane stores the gray it shows, so switching which areas it marks inverts
                // it and the saved selection stays (#17641).
                // A spot channel stores ink density and its thumbnail and ink read it the other way
                // round, so turning a channel into one (or back) inverts the plane to keep the gray
                // it shows, and the ink lands on the black pixels (#23040).
                let spot_switched = before.0 != ch.spot.is_none();
                if spot_switched || (before.0 && ch.spot.is_none() && ch.indicates != before.1) {
                    invert_region(&mut ch.surface, area)?;
                }
                Ok(())
            })?;
        }
        ChanRef::QuickMask => {
            // Quick Mask Options persist for the session, and the live Quick Mask takes the same change. After an undo,
            // or in another document, the two differ, so what `p` leaves out stays as each of them has it (#27469).
            let change = |from: QuickMaskOptions| -> Result<QuickMaskOptions> {
                let mut probe = AlphaChannel {
                    color: from.color,
                    opacity: from.opacity,
                    indicates: from.indicates,
                    ..AlphaChannel::new("Quick Mask", Surface::new(PixelFormat::GRAY8))
                };
                apply(&mut probe)?;
                if probe.spot.is_some() {
                    return Err(bad(cmd, "Quick Mask can't be a spot channel"));
                }
                Ok(QuickMaskOptions { color: probe.color, opacity: probe.opacity, indicates: probe.indicates })
            };
            // The live mask's indication before the change, and its options after it.
            let live = doc
                .quick_mask
                .as_ref()
                .map(|q| change(QuickMaskOptions { color: q.color, opacity: q.opacity, indicates: q.indicates }).map(|o| (q.indicates, o)))
                .transpose()?;
            let session = change(s.quick_mask_options)?;
            if let Some((was, o)) = live {
                let label = if p["indicates"].is_string() && was != o.indicates { "Invert Quick Mask" } else { "Quick Mask Options" };
                s.edit(label, |doc, _| {
                    let area = doc.bounds();
                    let fmt = channel_format(doc);
                    let unselected = doc.quick_mask_unselected;
                    if let Some(q) = &mut doc.quick_mask {
                        // A mask entered in Selected Areas starts black internally. Use a white plane
                        // when switching to Masked Areas so an untouched mask stays colourless.
                        // Switching to Selected Areas keeps the white selection plane, colouring the canvas.
                        if unselected
                            && q.indicates == ColorIndicates::SelectedAreas
                            && o.indicates == ColorIndicates::MaskedAreas
                            && selects_nothing(&read_plane(&q.surface, area))
                        {
                            q.surface = unselected_surface(area, fmt, o.indicates);
                        }
                        q.color = o.color;
                        q.opacity = o.opacity;
                        q.indicates = o.indicates;
                    }
                    Ok(())
                })?;
            }
            // Last: an edit that fails leaves the session's options alone too.
            s.quick_mask_options = session;
        }
        ChanRef::LayerMask => {
            // Layer Mask Display Options: only the rubylith's colour and opacity, for every mask
            // of the active document.
            if !display_only {
                return Err(bad(cmd, "a layer mask's options are only `color` and `opacity`"));
            }
            // The document's own, not an undo step; also the value a new document starts with,
            // kept across restarts.
            if color.is_some() || opacity.is_some() {
                // The value last confirmed changes, so every open document keeps the one it has.
                s.own_mask_overlays();
                let st = s.active_mut().ok_or(EngineError::NoDocument)?;
                let o = &mut st.mask_overlay;
                if let Some(c) = color {
                    o.color = c;
                }
                if let Some(a) = opacity {
                    o.opacity = (a * 100.0).round() / 100.0;
                }
                let confirmed = crate::prefs::LayerMaskOverlay::of(*o);
                s.edit_prefs(|prefs| prefs.layer_mask_overlay = confirmed);
                s.sync_mask_overlays();
            }
            let current = s.active().map(|st| crate::prefs::LayerMaskOverlay::of(st.mask_overlay));
            let o = serde_json::to_value(current).unwrap_or(Value::Null);
            let mut out = list(s);
            if let Some(m) = out.as_object_mut() {
                m.insert("layerMaskOverlay".into(), o);
            }
            return Ok(out);
        }
        _ => return Err(bad(cmd, "`channel` must be an alpha/spot channel, \"quickMask\" or \"mask\"")),
    }
    Ok(list(s))
}
