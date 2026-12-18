use super::planes::{channel_format, color_count, edit_mode, next_alpha_name, plane_surface, read_plane};
use super::refs::{ChanRef, alpha_index, bad, doc_index, gray_plane, parse_ref};
use super::selection::{uniform, unselected_surface};
use super::targeting::{invert_region, target};
use super::view::{
    ChannelTarget, QuickMaskOptions, color_names, composite_name, fix_view, keep_view_for_undo, keep_view_for_undo_and_redo, touch, view_before_step,
};
use super::{AlphaChannel, Color, ColorIndicates, ColorMode, Document, EngineError, Layer, PixelFormat, Result, Session, Surface, Value, json, list, sel};

// ---------------------------------------------------------------------------------------------
// Channel management

fn indicates_param(v: Option<&Value>) -> Option<ColorIndicates> {
    match v?.as_str()? {
        "masked" | "maskedAreas" => Some(ColorIndicates::MaskedAreas),
        "selected" | "selectedAreas" => Some(ColorIndicates::SelectedAreas),
        _ => None,
    }
}

fn color_value(cmd: &str, p: &Value, key: &str) -> Result<Option<Color>> {
    if p.get(key).is_none() {
        return Ok(None);
    }
    let c = crate::commands::color_param(cmd, p, key, [1.0, 0.0, 0.0, 1.0])?;
    Ok(Some(Color::rgb(c[0], c[1], c[2])))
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
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    let indicates = indicates_param(p.get("indicates"));
    let color = color_value("channel.new", p, "color")?;
    let opacity = p.get("opacity").and_then(Value::as_f64).map(|v| (v as f32 / 100.0).clamp(0.0, 1.0));
    let before = view_before_step(s);
    let i = s.edit("New Channel", |doc, _| {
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
        doc.channels.push(ch);
        Ok(doc.channels.len() - 1)
    })?;
    // Photoshop targets and shows a new channel on its own; undo targets what was before.
    keep_view_for_undo(s, before);
    target(s, ChannelTarget::Alpha(i));
    Ok(json!({ "channel": i }))
}

pub(super) fn new_spot(s: &mut Session, p: &Value) -> Result<Value> {
    let color = color_value("channel.newSpot", p, "color")?.unwrap_or(Color::rgb(1.0, 0.0, 0.0));
    let solidity = p.get("solidity").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 100.0) as f32 / 100.0;
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    let from_sel = p.get("fromSelection").and_then(Value::as_bool).unwrap_or(true);
    let i = s.edit("New Spot Channel", |doc, _| {
        let surface = if from_sel { channel_from_selection(doc) } else { Surface::new(channel_format(doc)) };
        let name = name.clone().unwrap_or_else(|| next_alpha_name(doc, "Spot Color"));
        doc.channels.push(AlphaChannel { spot: Some((color, solidity)), ..AlphaChannel::new(name, surface) });
        Ok(doc.channels.len() - 1)
    })?;
    if let Some(st) = s.active_mut() {
        st.channel_view.set_alpha_visible(i, true);
        touch(st);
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
    let base = match r {
        ChanRef::Alpha(_) | ChanRef::QuickMask => ch.name.clone(),
        ChanRef::Color(k) => color_names(edit_mode(&src.doc))[k].to_string(),
        _ => composite_name(edit_mode(&src.doc)).to_string(),
    };
    ch.name = p.get("name").and_then(Value::as_str).map_or_else(|| format!("{base} copy"), str::to_string);
    if p.get("invert").and_then(Value::as_bool).unwrap_or(false) {
        let v: Vec<f32> = read_plane(&ch.surface, area).into_iter().map(|v| 1.0 - v).collect();
        ch.surface = plane_surface(&v, area, ch.surface.format());
    }
    match p.get("document") {
        Some(Value::String(x)) if x == "new" => {
            // Photoshop makes a multichannel document; ours is grayscale with the channel as pixels.
            let doc = gray_document(&ch.name, &src.doc, &read_plane(&ch.surface, area));
            let i = s.add_document(doc, None);
            Ok(json!({ "document": i }))
        }
        _ => {
            let di = doc_index(s, p, "document")?;
            if s.documents()[di].doc.size != src.doc.size {
                return Err(bad(cmd, "the destination document must have the same size"));
            }
            let prev = s.active_index();
            s.set_active(di);
            let r = s.edit("Duplicate Channel", |doc, _| {
                let fmt = channel_format(doc);
                if ch.surface.format() != fmt {
                    ch.surface = ch.surface.convert(fmt);
                }
                doc.channels.push(ch);
                Ok(doc.channels.len() - 1)
            });
            if let Some(i) = prev {
                s.set_active(i);
            }
            Ok(json!({ "channel": r?, "document": di }))
        }
    }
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
            view.refuse_all_inks(cmd)?;
            match view.target {
                ChannelTarget::Alpha(i) => i,
                _ => return Err(bad(cmd, "missing `channel`")),
            }
        }
    };
    // `edit` validates the view against the shorter channel list before we can remap it.
    // Keep the original indices and eyes so a surviving final channel is not discarded.
    let view = s.active().ok_or(EngineError::NoDocument)?.channel_view.clone();
    let before = view_before_step(s);
    s.edit("Delete Channel", |doc, _| {
        doc.channels.remove(i);
        Ok(())
    })?;
    if let Some(st) = s.active_mut() {
        st.channel_view = view;
        let v = &mut st.channel_view;
        if i < v.alpha_visible.len() {
            v.alpha_visible.remove(i);
        }
        v.target = match v.target {
            ChannelTarget::Alpha(t) if t == i => {
                v.color_hidden.clear();
                ChannelTarget::Composite
            }
            ChannelTarget::Alpha(t) if t > i => ChannelTarget::Alpha(t - 1),
            t => t,
        };
        v.before_quick_mask = match v.before_quick_mask {
            Some(ChannelTarget::Alpha(t)) if t == i => None,
            Some(ChannelTarget::Alpha(t)) if t > i => Some(ChannelTarget::Alpha(t - 1)),
            t => t,
        };
    }
    fix_view_now(s);
    keep_view_for_undo_and_redo(s, before);
    Ok(Value::Null)
}

pub(super) fn fix_view_now(s: &mut Session) {
    // Native commits release the interactive guard and retain their lock on the running job.
    let transform_locked = crate::channel_transform::locked(s);
    let Some(st) = s.active_mut() else { return };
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
    s.edit("Rename Channel", |doc, _| {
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
    s.edit("Channel Order", |doc, _| {
        let c = doc.channels.remove(i);
        doc.channels.insert(to, c);
        Ok(())
    })?;
    if let Some(st) = s.active_mut() {
        let v = &mut st.channel_view;
        v.alpha_visible.resize(n, false);
        let vis = v.alpha_visible.remove(i);
        v.alpha_visible.insert(to, vis);
        let remap = |t: usize| {
            if t == i {
                to
            } else if i < t && t <= to {
                t - 1
            } else if to <= t && t < i {
                t + 1
            } else {
                t
            }
        };
        if let ChannelTarget::Alpha(t) = v.target {
            v.target = ChannelTarget::Alpha(remap(t));
        }
        if let Some(ChannelTarget::Alpha(t)) = v.before_quick_mask {
            v.before_quick_mask = Some(ChannelTarget::Alpha(remap(t)));
        }
        touch(st);
    }
    keep_view_for_undo_and_redo(s, before);
    Ok(json!({ "channel": to }))
}

pub(super) fn set_visible(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.setVisible";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let r = p.get("channel").and_then(|v| parse_ref(v, doc)).ok_or_else(|| bad(cmd, "missing or unknown `channel`"))?;
    let colors = color_count(doc);
    let n = doc.channels.len();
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
            v.set_alpha_visible(i, showing);
        }
        ChanRef::QuickMask => v.quick_mask_hidden = !showing,
        _ => return Err(bad(cmd, "that channel has no visibility")),
    }
    fix_view_now(s);
    Ok(list(s))
}

pub(super) fn options(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "channel.options";
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let r = p.get("channel").and_then(|v| parse_ref(v, doc)).ok_or_else(|| bad(cmd, "missing or unknown `channel`"))?;
    let name = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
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
        ChanRef::Alpha(i) if i < doc.channels.len() => {
            s.edit("Channel Options", |doc, _| {
                let area = doc.bounds();
                let ch = &mut doc.channels[i];
                let before = (ch.spot.is_none(), ch.indicates);
                apply(ch)?;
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
            // Quick Mask Options persist for the session; the live Quick Mask follows them.
            let mut probe = AlphaChannel {
                color: s.quick_mask_options.color,
                opacity: s.quick_mask_options.opacity,
                indicates: s.quick_mask_options.indicates,
                ..AlphaChannel::new("Quick Mask", Surface::new(PixelFormat::GRAY8))
            };
            apply(&mut probe)?;
            if probe.spot.is_some() {
                return Err(bad(cmd, "Quick Mask can't be a spot channel"));
            }
            s.quick_mask_options = QuickMaskOptions { color: probe.color, opacity: probe.opacity, indicates: probe.indicates };
            if let Some(mask) = s.active().and_then(|d| d.doc.quick_mask.as_ref()) {
                let o = s.quick_mask_options;
                let label = if p["indicates"].is_string() && mask.indicates != o.indicates { "Invert Quick Mask" } else { "Quick Mask Options" };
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
                            && uniform(&read_plane(&q.surface, area), 0.0)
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
