//! What the Layers panel's events do: each `LayersEvent` becomes the `(command, params)` PhotoCraft's
//! own commands take, run through one tail (a type session commits before a select, the target
//! switches, `Value::Null` params run as the menu item does).

use craft::behavior::{EditEvent, Mixed, SelectionChange};
use craft::keymap::Mods;
use craft::layers::ui::panel::{
    ActivateOn, LayerColumn, LayerDrop, LayerMove, LayerPosition, LayerSelect, LayerToggle, LayersEvent, LayersFooterAction, LayersFooterButton, MenuTarget,
};
use craft::layers::ui::rows::LayerPropertyEdit;
use craft::layers::ui::tree::{LayerPart, LayerRowKey, LockKind, SubRowGroup};
use photocraft_doc::{Fill, Layer, LayerContent, LayerId, VideoSource};
use serde_json::{Value, json};

use super::layers_tree::{self, PhotoLayers};
use crate::PhotocraftApp;
use crate::mask_thumbs_ui::MaskKind;

type Action = (String, Value);
const COMMIT_FILTERED_PROPERTIES: &str = "ui.commitFilteredLayerProperties";
const UPDATE_FILTERED_PROPERTIES: &str = "ui.updateFilteredLayerProperties";
const COMMIT_TYPE_BEFORE_LOCK_ALL: &str = "ui.commitTypeBeforeLockAll";

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod frame_drop_filled_tests;

#[cfg(test)]
#[path = "layers_opacity_history_merge_tests.rs"]
mod layers_opacity_history_merge_tests;

fn egui_mods(m: Mods) -> egui::Modifiers {
    egui::Modifiers { alt: m.alt, ctrl: m.ctrl, shift: m.shift, mac_cmd: false, command: m.cmd || m.ctrl }
}

/// The panel's own step after a row click on an artboard with the Move tool: the Artboard tool once the select landed.
const ARTBOARD_TOOL_AFTER_ROW_CLICK: &str = "ui.artboardToolAfterRowClick";

/// The panel's own step after a plain click on a masked artboard's name (#28376): the board's mask is targeted once the
/// select landed on the board. A select that never landed (a refused `layer.select` over automation) leaves the layer
/// that stays active as the click on a layer that was not active left it: its mask untargeted.
const ARTBOARD_MASK_TARGET_AFTER_ROW_CLICK: &str = "ui.artboardMaskTargetAfterRowClick";

/// The Move tool is the tool shown and the one chosen: a spring-loaded Move over another tool, or another tool
/// spring-loaded over Move, is not.
fn move_is_current(app: &PhotocraftApp) -> bool {
    app.ui.tool == crate::state::Tool::Move && crate::tool_memory::selected(app) == crate::state::Tool::Move
}

/// A plain click on a layer's own row: no key, right-click or filter bar select, no modifier, no sub-row and no mask
/// thumbnail.
fn plain_row_click(select: &LayerSelect<LayerId>) -> bool {
    select.click && select.row.is_none() && select.mods == Mods::default() && matches!(select.part, None | Some(LayerPart::Pixels))
}

/// A plain click on an artboard's row with the Move tool makes the Artboard tool current, as in the reference
/// application (#19671); any other select, row or tool, and `layer.select` over automation, keep the tool. The switch
/// runs once the select landed.
fn artboard_tool_on_row_click(app: &PhotocraftApp, l: &Layer, plain_click: bool, actions: &mut Vec<Action>) {
    if plain_click && l.artboard().is_some() && move_is_current(app) {
        actions.push((ARTBOARD_TOOL_AFTER_ROW_CLICK.into(), json!({"layer": l.id.0})));
    }
}

fn mask_kind(part: LayerPart) -> Option<MaskKind> {
    match part {
        LayerPart::LayerMask => Some(MaskKind::Pixel),
        LayerPart::VectorMask => Some(MaskKind::Vector),
        _ => None,
    }
}

fn targets_param(ids: &[LayerId]) -> Value {
    match ids {
        [one] => json!({"layer": one.0}),
        many => json!({"layers": many.iter().map(|id| id.0).collect::<Vec<_>>()}),
    }
}

/// The `layer.moveTo` params of a layer move.
pub(crate) fn move_params(mv: &LayerMove<LayerId>) -> Value {
    let position = match mv.position {
        LayerPosition::Before => "above",
        LayerPosition::After => "below",
        _ => "into",
    };
    let mut p = match mv.layers.as_slice() {
        [one] => json!({"layer": one.0}),
        many => json!({"layers": many.iter().map(|id| id.0).collect::<Vec<_>>()}),
    };
    p["target"] = json!(mv.target.0);
    p["position"] = json!(position);
    if mv.copy {
        p["copy"] = json!(true);
    }
    p
}

/// The value an edit lands on: a `Set` or a gesture's `Commit`.
fn landed<T>(edit: EditEvent<T>) -> Option<T> {
    match edit {
        EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => Some(after),
        _ => None,
    }
}

/// Applies the panel's events of this pass.
pub(crate) fn apply_layers_events(app: &mut PhotocraftApp, ctx: &egui::Context, events: Vec<LayersEvent<LayerId>>) {
    let mut actions: Vec<Action> = Vec::new();
    for event in events {
        map_event(app, ctx, event, &mut actions);
    }
    run_actions(app, ctx, actions);
}

/// The panel's lock indicator reports only an unlock: the Background becomes a normal layer, any other layer loses
/// every lock.
fn unlock_action(doc: &photocraft_doc::Document, id: LayerId) -> Action {
    if doc.is_background(id) {
        ("layer.new.layerFromBackground".into(), json!({}))
    } else {
        ("layer.setProps".into(), json!({"layer": id.0, "locks": {"transparency": false, "pixels": false, "position": false, "artboard": false, "all": false}}))
    }
}

/// The commands a click or sweep down a column of the panel makes.
fn toggle_actions(doc: &photocraft_doc::Document, toggle: LayerToggle<LayerId>, actions: &mut Vec<Action>) {
    let layer = |id: &LayerId| doc.layer(*id);
    let filter_index = |id: &LayerId, row: usize| layers_tree::filter_index(doc, id, row);
    // One sweep down the eye column is one gesture, so its steps share a key and are one undo step,
    // the layers' eyes and those of their effects and smart filters alike.
    let coalesce = crate::history_keys::coalesce("layer-eye-sweep", &toggle.edit);
    let value = match toggle.edit {
        EditEvent::Set { after, .. } | EditEvent::Update { value: after, .. } | EditEvent::Commit { after, .. } => Some(after),
        EditEvent::Cancel { before: Some(Mixed::Same(v)), .. } => Some(v),
        _ => None,
    };
    let Some(on) = value else { return };
    for row in &toggle.rows {
        match (toggle.column, row) {
            (LayerColumn::Visibility, LayerRowKey::Layer(id)) => {
                if doc.mode == photocraft_color::ColorMode::Indexed
                    && doc.color_table.as_ref().is_some_and(|table| table.transparent.is_some())
                    && doc.is_background(*id)
                {
                    continue;
                }
                if layer(id).is_some_and(|l| l.visible != on) {
                    let mut p = json!({"layer": id.0, "visible": on});
                    if let Some(key) = &coalesce {
                        p["coalesce"] = json!(key);
                    }
                    actions.push(("layer.setProps".into(), p));
                }
            }
            (LayerColumn::Visibility, LayerRowKey::Effects(id, index)) => {
                let mut p = json!({"layer": id.0, "visible": on});
                if let Some(i) = index {
                    p["index"] = json!(i);
                }
                if let Some(key) = &coalesce {
                    p["coalesce"] = json!(key);
                }
                actions.push(("layer.setEffectsVisible".into(), p));
            }
            (LayerColumn::Visibility, LayerRowKey::Filters(id, row)) => {
                let Some(LayerContent::Smart(sm)) = layer(id).map(|l| &l.content) else { continue };
                let (cmd, mut p) = match row.and_then(|r| filter_index(id, r)) {
                    None if row.is_none() && sm.filters_enabled != on => ("layer.smartFilter.disableSmartFilters", json!({"layer": id.0})),
                    Some(i) if sm.smart_filters.get(i).is_some_and(|f| f.visible != on) => ("layer.smartFilter.setVisible", json!({"layer": id.0, "index": i})),
                    _ => continue,
                };
                if let Some(key) = &coalesce {
                    p["coalesce"] = json!(key);
                }
                actions.push((cmd.into(), p));
            }
            (LayerColumn::Lock, LayerRowKey::Layer(id)) if layer(id).is_some() => actions.push(unlock_action(doc, *id)),
            _ => {}
        }
    }
}

const LOAD_BLANK_VIDEO_SELECTION: &str = "ui.loadBlankVideoSelection";

/// The commands a click on a layer's thumbnail makes.
fn thumb_click_actions(st: &photocraft_engine::DocState, id: LayerId, part: LayerPart, mods: Mods, actions: &mut Vec<Action>) {
    let doc = &st.doc;
    let Some(l) = doc.layer(id) else { return };
    let m = egui_mods(mods);
    if mods.cmd || mods.ctrl {
        // An artboard has no pixels of its own to load: Ctrl+click on its tile toggles it in the selected layers, as a
        // Ctrl+click on its name does (#20363). With Shift or Alt it keeps loading nothing (not measured).
        if part == LayerPart::Pixels && l.artboard().is_some() {
            if !mods.shift && !mods.alt {
                target_composite(st, &SelectionChange::Toggle(id), actions);
                actions.push(("layer.select".into(), json!({"layer": id.0, "mode": "toggle"})));
            }
            return;
        }
        let params = match part {
            LayerPart::LayerMask | LayerPart::VectorMask => mask_kind(part).map(|k| crate::mask_thumbs_ui::load_params(l, k, mods)),
            LayerPart::FrameShape if l.frame.is_some() => Some(crate::mask_thumbs_ui::load_params(l, MaskKind::Vector, mods)),
            // A group's folder icon has no pixels of its own to load (#16785); its masks load above.
            LayerPart::Pixels | LayerPart::FrameShape if !doc.is_background(id) && !l.is_group() => {
                Some(json!({"channel": "transparency", "layer": id.0, "operation": craft::behavior::geometry::SelectionOperation::from_mods(mods).name()}))
            }
            _ => None,
        };
        if let Some(p) = params {
            let blank_video =
                part == LayerPart::Pixels && !mods.shift && !mods.alt && l.video.as_ref().is_some_and(|video| matches!(video.source, VideoSource::Blank));
            let action = if blank_video { LOAD_BLANK_VIDEO_SELECTION } else { "select.loadSelection" };
            actions.push((action.into(), p));
        }
        return;
    }
    if part == LayerPart::FilterMask {
        actions.extend(crate::smart_ui::filter_mask_click(l, m));
        return;
    }
    if let Some(cmd) = mask_kind(part).and_then(|k| crate::mask_thumbs_ui::click_command(l, k, m)) {
        actions.push(cmd);
    } else if part == LayerPart::Pixels && m.alt && !m.shift {
        // Alt-click the layer thumbnail: fit the layer on screen, as Photoshop does.
        target_composite(st, &SelectionChange::Set(vec![id]), actions);
        actions.push(("layer.select".into(), json!({"layer": id.0, "mode": "replace"})));
        actions.push(("view.fitLayersOnScreen".into(), Value::Null));
    }
}

fn add_frame_content_selection(st: &photocraft_engine::DocState, frame: Option<&Layer>, selection: &[LayerId], actions: &mut Vec<Action>) {
    if let Some(frame) = frame.filter(|layer| layer.frame.is_some())
        && let Some(child) = frame.children().and_then(|children| children.first())
    {
        let mut selected = selection.to_vec();
        selected.extend([frame.id, child.id].into_iter().filter(|candidate| !selection.contains(candidate)));
        if selected.len() != selection.len() {
            let change = SelectionChange::Set(selected);
            target_composite(st, &change, actions);
            selection_actions(change, selection, actions);
        }
    }
}

fn map_event(app: &mut PhotocraftApp, ctx: &egui::Context, event: LayersEvent<LayerId>, actions: &mut Vec<Action>) {
    let Some(st) = app.session.active() else { return };
    let doc = st.doc.clone();
    let active = st.active_layer;
    let selection = st.selected_layers();
    let picked = crate::smart_ui::selected(&app.smart_filter_picks, &doc, active);
    let (targets, picked) = {
        let tree = PhotoLayers::new(app, st, crate::layer_filter_ui::listing(&app.ui), false, picked);
        (tree.targets(), tree.selected_filter())
    };
    let layer = |id: &LayerId| doc.layer(*id);
    let filter_index = |id: &LayerId, row: usize| layers_tree::filter_index(&doc, id, row);
    match event {
        LayersEvent::Select(select) => {
            // Before the select, so a click on a mask thumbnail targets its mask from the composite.
            target_composite_on_click(st, &select, actions);
            match &select.row {
                Some(LayerRowKey::Filters(id, row)) => {
                    let index = row.and_then(|r| filter_index(id, r));
                    crate::smart_ui::pick(&mut app.smart_filter_picks, doc.id, (id.0, index));
                }
                _ => crate::smart_ui::deselect(&mut app.smart_filter_picks, doc.id),
            }
            let single = match &select.change {
                SelectionChange::Set(ids) if ids.len() == 1 => ids.first().copied(),
                _ => None,
            };
            if select.part == Some(LayerPart::FrameContent)
                && select.mods == Mods::default()
                && let Some(frame) = single.and_then(|id| layer(&id))
                && frame.frame.is_some()
                && frame.children().is_some_and(|children| !children.is_empty())
            {
                // The frame tool selects the child here. A queued row selection would target the frame again.
                target_on_click(app, frame, active == Some(frame.id), select.part, false, actions);
                return;
            }
            let plain_click = plain_row_click(&select);
            selection_actions(select.change, selection, actions);
            let Some(id) = single else { return };
            let Some(l) = layer(&id) else { return };
            target_on_click(app, l, active == Some(id), select.part, plain_click, actions);
            artboard_tool_on_row_click(app, l, plain_click, actions);
        }
        LayersEvent::Toggle(toggle) => toggle_actions(&doc, toggle, actions),
        LayersEvent::ShowOnly(row) | LayersEvent::UndoShowOnly(row) => {
            actions.push(("layer.showOnly".into(), json!({"layer": row.layer().0})));
        }
        LayersEvent::LabelColor { rows, color, .. } => {
            let color = layers_tree::doc_label(color).id();
            if rows.len() > 1 || (rows.len() == 1 && selection.len() > 1 && rows.iter().all(|r| selection.contains(r))) {
                actions.push(("layer.setLabelColor".into(), json!({"color": color})));
            } else if let Some(id) = rows.first() {
                actions.push(("layer.setLabelColor".into(), json!({"layer": id.0, "color": color})));
            }
        }
        LayersEvent::Open(change) => {
            actions.push(("layer.setExpanded".into(), json!({"layer": change.key.0, "expanded": change.open, "all": change.all})));
        }
        LayersEvent::FxOpen { layer, open, all, .. } => {
            actions.push(("layer.setEffectsExpanded".into(), json!({"layer": layer.0, "expanded": open, "all": all})));
        }
        LayersEvent::ThumbClick { layer: id, part: LayerPart::FrameContent, mods, .. } if (mods.cmd || mods.ctrl) && !mods.shift && !mods.alt => {
            add_frame_content_selection(st, layer(&id), selection, actions);
        }
        LayersEvent::Rename { row: LayerRowKey::Layer(layer), text, .. } => {
            actions.push(("layer.renameLayer".into(), json!({"layer": layer.0, "name": text})));
        }
        LayersEvent::Activate { row, on, .. } => activate(app, ctx, &doc, row, on, actions),
        // A vector mask has no mask view: Alt and Alt+Shift on its thumbnail click it plainly (#19600). With several
        // rows selected it keeps doing nothing.
        LayersEvent::ThumbClick { layer: id, part: LayerPart::VectorMask, mods, .. } if mods.alt && !(mods.cmd || mods.ctrl) => {
            if selection.len() <= 1 {
                map_event(app, ctx, LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![id]), Some(LayerPart::VectorMask)).by_click()), actions);
            }
        }
        LayersEvent::ThumbClick { layer: id, part, mods, .. } => thumb_click_actions(st, id, part, mods, actions),
        LayersEvent::MaskLink { layer: id, part, linked, .. } => {
            let prefix = if part == LayerPart::VectorMask { "layer.vectorMask" } else { "layer.layerMask" };
            actions.push((format!("{prefix}.linked"), json!({"layer": id.0, "linked": linked})));
        }
        LayersEvent::Properties(edit) => actions.extend(properties(app, &targets, edit)),
        LayersEvent::Drop(edit) => {
            let Some(drop) = landed(edit) else { return };
            app.reorder_preview = None;
            match drop {
                LayerDrop::Layers(mv) => {
                    if mv.position == LayerPosition::Into
                        && let Some(frame) = layer(&mv.target).filter(|l| l.frame.is_some())
                        && let [content] = mv.layers.as_slice()
                    {
                        // A pixel layer dropped onto a frame that has content leaves both as they were
                        // (#17321). The kinds not measured there (a smart object) replace it, as before.
                        let filled = frame.children().is_some_and(|c| !c.is_empty());
                        let pixels = layer(content).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)));
                        if !(filled && pixels) {
                            let p = json!({"layer": mv.target.0, "content": content.0, "copy": mv.copy, "replace": filled});
                            actions.push(("layer.frame.setContent".into(), p));
                        }
                    } else {
                        actions.push(("layer.moveTo".into(), move_params(&mv)));
                    }
                }
                LayerDrop::SubRows(mv) if mv.group == SubRowGroup::SmartFilters => {
                    let (Some(from), Some(to)) = (filter_index(&mv.layer, mv.from), filter_index(&mv.layer, mv.to)) else { return };
                    crate::smart_ui::pick(&mut app.smart_filter_picks, doc.id, (mv.layer.0, Some(to)));
                    actions.push(("layer.smartFilter.move".into(), json!({"layer": mv.layer.0, "index": from, "to": to})));
                    if active != Some(mv.layer) {
                        actions.push(("layer.select".into(), json!({"layer": mv.layer.0})));
                    }
                }
                LayerDrop::Transfer(t) => {
                    for row in &t.rows {
                        match row {
                            LayerRowKey::Effects(from, effect) => {
                                let mut p = json!({"from": from.0, "to": t.to.0, "copy": t.copy});
                                if let Some(i) = effect {
                                    p["effect"] = json!(i);
                                }
                                actions.push(("layer.layerStyle.transferEffects".into(), p));
                            }
                            LayerRowKey::Filters(from, r) => {
                                let index = r.and_then(|r| filter_index(from, r));
                                actions.push(crate::smart_ui::drop_action(from.0, index, t.to, t.copy));
                            }
                            _ => {}
                        }
                    }
                }
                LayerDrop::Mask(mv) if mv.part == LayerPart::VectorMask => {
                    use crate::dialogs::replace_vector_mask_prompt as replace;
                    use photocraft_engine::vector_cmds::vector_mask_drop_target;

                    if let Some(target) = vector_mask_drop_target(&doc, mv.layer, mv.to) {
                        actions.extend(replace::action_or_prompt(app, mv.layer, mv.to, mv.copy, target));
                    }
                }
                LayerDrop::Mask(mv) if mv.part == LayerPart::LayerMask => {
                    use crate::dialogs::replace_layer_mask_prompt as replace;
                    let target = doc.layer(mv.to);
                    if target.is_some_and(replace::asks_before_replacing) {
                        // Asks "Replace Layer Mask?" first, unless "Don't show again" was ticked (#16787).
                        actions.extend(replace::ask(app, mv.layer, mv.to, mv.copy));
                    } else if target.is_some_and(|l| l.mask.is_none()) {
                        actions.push(replace::move_action(mv.layer, mv.to, mv.copy, false));
                    }
                }
                _ => {}
            }
        }
        // A mask thumbnail let go over a row with no drop (its own row, or a row that refuses it) selects the mask's
        // layer and targets its composite, as in the reference application (#20875). Nothing moved: no history step.
        LayersEvent::MaskReleased { layer: id, .. } => {
            let Some(l) = layer(&id) else { return };
            crate::smart_ui::deselect(&mut app.smart_filter_picks, doc.id);
            selection_actions(SelectionChange::Set(vec![id]), selection, actions);
            target_composite_on_release(app, l, active == Some(id), actions);
        }
        LayersEvent::Footer(action) => footer(app, picked, action, actions),
        LayersEvent::FooterDrop { button, rows, mods, .. } => {
            let layers: Vec<LayerId> = rows.iter().filter_map(|r| if let LayerRowKey::Layer(id) = r { Some(*id) } else { None }).collect();
            let layer_params = || if layers.len() == 1 && !selection.contains(&layers[0]) { json!({"layer": layers[0].0}) } else { json!({}) };
            match button {
                LayersFooterButton::Delete => {
                    if !layers.is_empty() {
                        actions.push(("layer.delete".into(), layer_params()));
                    }
                    for row in &rows {
                        match row {
                            LayerRowKey::Effects(id, effect) => {
                                let mut p = json!({"layer": id.0});
                                if let Some(i) = effect {
                                    p["effect"] = json!(i);
                                }
                                actions.push(("layer.layerStyle.clear".into(), p));
                            }
                            LayerRowKey::Filters(id, r) => actions.push(crate::smart_ui::trash_action((id.0, r.and_then(|r| filter_index(id, r))))),
                            LayerRowKey::Mask(id, part) => {
                                if let Some(kind) = mask_kind(*part) {
                                    actions.push(crate::mask_trash_prompt::drop_action(id.0, kind, mods.alt));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                LayersFooterButton::NewLayer if !layers.is_empty() => new_layer_drop(&layers, selection, mods.alt, actions),
                LayersFooterButton::NewGroup if !layers.is_empty() => actions.push(("layer.groupLayers".into(), layer_params())),
                _ => {}
            }
        }
        LayersEvent::ClipLine { upper, release, .. } => {
            let line = crate::clip_line_ui::ClipLine { upper, release };
            actions.extend(line.commands(&doc, &format!("clip-line:{}", ctx.cumulative_pass_nr())));
        }
        LayersEvent::Menu { target, command, .. } => menu_pick(app, ctx, &target, &command, actions),
        _ => {}
    }
}

/// Rows dropped on New Layer duplicate at once; with ⌥ they ask with the Duplicate Layer dialog, as Layer ›
/// Duplicate Layer… does (#14614). A row outside the selection goes alone: with ⌥ it is selected first, so the dialog
/// is for it, except outside a multi-selection, which is not measured and still duplicates at once.
fn new_layer_drop(layers: &[LayerId], selection: &[LayerId], alt: bool, actions: &mut Vec<Action>) {
    let alone = match layers {
        [id] if !selection.contains(id) => Some(*id),
        _ => None,
    };
    if !alt || (alone.is_some() && selection.len() > 1) {
        let params = alone.map_or_else(|| json!({}), |id| json!({"layer": id.0}));
        actions.push(("layer.duplicate".into(), params));
        return;
    }
    if let Some(id) = alone {
        actions.push(("layer.select".into(), json!({"layer": id.0})));
    }
    actions.push(("layer.duplicate".into(), Value::Null));
}

/// A mask released with no drop targets its layer's composite (#20875).
fn target_composite_on_release(app: &mut PhotocraftApp, l: &Layer, was_active: bool, actions: &mut Vec<Action>) {
    target_on_click(app, l, was_active, Some(LayerPart::Pixels), false, actions);
    if l.frame.is_some() {
        // A frame row selects through the frame tool, which leaves the engine's channel target alone: a mask targeted
        // there would be targeted again by the next sync, and so would a mask shown in mask view. A layer or vector
        // mask the engine targets goes back to the composite.
        end_mask_view(app, l, actions);
        let mask_channel = app.session.active().is_some_and(|st| {
            use photocraft_engine::channel_cmds::ChannelTarget;
            matches!(st.channel_view.target, ChannelTarget::LayerMask | ChannelTarget::VectorMask)
        });
        if mask_channel {
            actions.push(("channel.target".into(), json!({"channel": "composite"})));
        }
        actions.push(("ui.maskTarget".into(), json!(false)));
    }
}

/// Leaves the mask view of `l` when it is shown: a live view keeps its mask targeted.
fn end_mask_view(app: &PhotocraftApp, l: &Layer, actions: &mut Vec<Action>) {
    if let Some(v) = app.session.active().and_then(photocraft_engine::mask_view_cmds::current).filter(|v| v.layer == l.id) {
        let mask = if v.filter { "filter" } else { "layer" };
        actions.push((photocraft_engine::mask_view_cmds::ID.into(), json!({"layer": l.id.0, "mode": "off", "mask": mask})));
    }
}

/// [`target_composite`] for a row's select event: a primary-button click only. Keys, a right-click, a marquee and the
/// filter bar keep the channel (not measured).
fn target_composite_on_click(st: &photocraft_engine::DocState, select: &LayerSelect<LayerId>, actions: &mut Vec<Action>) {
    if !select.click {
        return;
    }
    // A plain click on a frame's content names the frame, but selects its child.
    let child = match &select.change {
        SelectionChange::Set(ids) if ids.len() == 1 && select.part == Some(LayerPart::FrameContent) && select.mods == Mods::default() => {
            st.doc.layer(ids[0]).filter(|l| l.frame.is_some()).and_then(|l| l.children()).and_then(|children| children.first())
        }
        _ => None,
    };
    match child {
        Some(child) => target_composite(st, &SelectionChange::Set(vec![child.id]), actions),
        None => target_composite(st, &select.change, actions),
    }
}

/// Targets the composite when a click that makes this selection leaves the active channel ([`click_targets_composite`]).
fn target_composite(st: &photocraft_engine::DocState, change: &SelectionChange<LayerId>, actions: &mut Vec<Action>) {
    if click_targets_composite(st, change) {
        actions.push(("channel.target".into(), json!({"channel": "composite"})));
    }
}

/// Whether a click that makes this selection takes the target off a single colour or alpha channel, so the next edit
/// reaches the whole layer (#29031). The same selection again leaves an alpha channel, but keeps a colour channel.
/// Quick Mask and Multichannel documents, and clearing the selection, keep the channel (not measured).
fn click_targets_composite(st: &photocraft_engine::DocState, change: &SelectionChange<LayerId>) -> bool {
    use photocraft_engine::channel_cmds::ChannelTarget;
    if st.doc.quick_mask.is_some() || st.doc.mode == photocraft_color::ColorMode::Multichannel {
        return false;
    }
    let alpha = match st.channel_view.target {
        ChannelTarget::Alpha(_) => true,
        ChannelTarget::Color(_) => false,
        _ => return false,
    };
    let selected = st.selected_layers();
    match change {
        // The panel lists a range from its anchor to its lead, not in document order: compare the members.
        SelectionChange::Set(ids) if !ids.is_empty() => alpha || ids.len() != selected.len() || !ids.iter().all(|id| selected.contains(id)),
        // Ctrl+click on the only selected layer leaves it selected.
        SelectionChange::Toggle(id) => alpha || selected != [*id],
        _ => false,
    }
}

/// A click that selected `l` alone: the thumbnail it landed on becomes the target, as the old
/// thumbnail clicks did; a frame's click picks the frame tool target. `plain_click`: see [`plain_row_click`].
fn target_on_click(app: &mut PhotocraftApp, l: &Layer, was_active: bool, part: Option<LayerPart>, plain_click: bool, actions: &mut Vec<Action>) {
    if l.frame.is_some() {
        let target = match part {
            Some(LayerPart::FrameShape) => crate::frame_tool::Target::Frame,
            Some(LayerPart::FrameContent) => crate::frame_tool::Target::Content,
            Some(_) => crate::frame_tool::Target::Both,
            None if l.children().is_some_and(|c| !c.is_empty()) => crate::frame_tool::Target::Both,
            None => crate::frame_tool::Target::Frame,
        };
        crate::frame_tool::select(app, l.id, target);
        return;
    }
    // A Solid Color name targets the fill like its content thumbnail. A shape keeps its row behavior.
    let part = part.or_else(|| (matches!(l.content, LayerContent::Fill(Fill::Solid(_))) && l.vector_mask.is_none()).then_some(LayerPart::Pixels));
    match part {
        // A second click on the targeted vector mask un-targets it: the pixels take the target and
        // Paths drops the mask's path (#16783). The layer mask stays targeted instead.
        Some(LayerPart::VectorMask) if was_active && app.ui.vector_mask_target => {
            if app.ui.selected_path.as_deref() == Some("layer") {
                app.ui.selected_path = None;
            }
            actions.push(("ui.vectorMaskTarget".into(), json!(false)));
        }
        Some(LayerPart::VectorMask) => {
            app.ui.selected_path = Some("layer".into());
            app.ui.selected_path_saved = false;
            actions.push(("ui.vectorMaskTarget".into(), json!(true)));
        }
        Some(LayerPart::LayerMask) => {
            // The mask thumbnail also switches Properties to the mask (#3369).
            app.ui.properties_layer = None;
            actions.push(("ui.maskTarget".into(), json!(true)));
        }
        Some(LayerPart::FilterMask) => actions.push(("ui.filterMaskTarget".into(), json!(l.id.0))),
        Some(_) => {
            // Clicking the layer content leaves mask view (#196).
            end_mask_view(app, l, actions);
            actions.push(("ui.maskTarget".into(), json!(false)));
        }
        // Other fill and adjustment rows keep selecting their mask.
        None if matches!(l.content, LayerContent::Adjustment(_) | LayerContent::Fill(_)) && l.mask.is_some() => {
            actions.push(("ui.maskTarget".into(), json!(true)))
        }
        // So does a plain click on a masked artboard's name (#28376). Keys, right-clicks, modified clicks and sub-rows
        // are not measured and keep the rule below.
        None if plain_click && l.artboard().is_some() && l.mask.is_some() => {
            actions.push((ARTBOARD_MASK_TARGET_AFTER_ROW_CLICK.into(), json!({"layer": l.id.0, "was_active": was_active})))
        }
        None if !was_active => actions.push(("ui.maskTarget".into(), json!(false))),
        None => {}
    }
}

pub(crate) const CONTENT_OPTIONS: &str = "layer.layerContentOptions";

/// Whether a double-click on the active layer's thumbnail and its Edit Adjustment… can open its content: always but
/// during a crop. The menu entry for the same command is greyed for more layers (#27151, #27154, #27155).
pub(crate) fn opens_content(app: &PhotocraftApp) -> bool {
    app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(|l| !matches!(l.content, LayerContent::Raster(_) | LayerContent::Group(_)))
        && !crate::perspective_crop_ui::blocks_menu(app, CONTENT_OPTIONS)
        && !crate::crop_ui::blocks(app, CONTENT_OPTIONS)
}

/// Whether Edit Adjustment… in a row's menu is live: as [`opens_content`], but an open transform box greys it with the
/// Layer menu (#27896). The double-click applies the box first.
pub(crate) fn edits_adjustment(app: &PhotocraftApp) -> bool {
    app.ui.transform.is_none() && opens_content(app)
}

/// A double click or Enter that isn't a rename.
fn activate(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    doc: &photocraft_doc::Document,
    row: LayerRowKey<LayerId>,
    on: ActivateOn,
    actions: &mut Vec<Action>,
) {
    let active = app.session.active().and_then(|st| st.active_layer);
    match row {
        LayerRowKey::Layer(id) => {
            let Some(l) = doc.layer(id) else { return };
            if doc.is_background(id) {
                if doc.mode == photocraft_color::ColorMode::Indexed && doc.color_table.as_ref().is_some_and(|table| table.transparent.is_some()) {
                    return;
                }
                // A plain double-click asks with the New Layer dialog, as the menu entry does (null params); ⌥ converts
                // at once with the defaults (#14819). The event carries no modifiers, so they are read here.
                let at_once = ctx.input(|i| i.modifiers.alt);
                actions.push(("layer.new.layerFromBackground".into(), if at_once { json!({}) } else { Value::Null }));
                return;
            }
            // A filter layer's thumbnail reopens its filter's dialog on the layer's parameters (#11408).
            if on == ActivateOn::Thumbnail(LayerPart::Pixels) && l.frame.is_none() && matches!(l.content, LayerContent::Filter(_)) {
                if active != Some(id) && !actions.is_empty() {
                    run_actions(app, ctx, std::mem::take(actions));
                }
                if let Err(e) = crate::filter_layer_dialog::open(app, id) {
                    crate::notices::error(app, e);
                }
                return;
            }
            let command = match on {
                ActivateOn::Thumbnail(LayerPart::LayerMask | LayerPart::VectorMask) => {
                    let kind = if on == ActivateOn::Thumbnail(LayerPart::VectorMask) { MaskKind::Vector } else { MaskKind::Pixel };
                    // A plain double click's first click has already targeted the vector mask, or un-targeted the
                    // targeted one, which this leaves as it is (#16783).
                    if kind == MaskKind::Pixel || !ctx.input(|i| i.modifiers.is_none()) {
                        actions.push((if kind == MaskKind::Vector { "ui.vectorMaskTarget" } else { "ui.maskTarget" }.into(), json!(true)));
                    }
                    if kind == MaskKind::Pixel {
                        actions.push(("ui.pixelMaskDoubleClick".into(), json!(id.0)));
                    } else {
                        actions.push(("ui.properties".into(), json!(true)));
                    }
                    return;
                }
                ActivateOn::Thumbnail(LayerPart::FrameContent) => {
                    if let Some(child) = l.children().and_then(|c| c.first()).filter(|c| matches!(c.content, LayerContent::Smart(_))) {
                        actions.push(("layer.smartObjects.editContents".into(), json!({"layer": child.id.0})));
                    }
                    return;
                }
                ActivateOn::Thumbnail(LayerPart::Pixels) if l.frame.is_none() => match &l.content {
                    LayerContent::Adjustment(_) | LayerContent::Fill(_) | LayerContent::Shape(_) => CONTENT_OPTIONS,
                    LayerContent::Smart(_) => "layer.smartObjects.editContents",
                    LayerContent::Text(_) => "type.editText",
                    _ => "layer.layerStyle.blendingOptions",
                },
                _ => "layer.layerStyle.blendingOptions",
            };
            // A double click whose selecting click came in the same pass still has that selection queued: run it first,
            // so the enable check sees the clicked layer (the Background greys Layer Style), not the one active before.
            if active != Some(id) && !actions.is_empty() {
                run_actions(app, ctx, std::mem::take(actions));
            }
            // An open transform box greys the Layer menu, but the double-click applies it first (#4821).
            if crate::menus::is_enabled_after_transform(app, command) {
                // Null params: run like the menu item, dialog included.
                actions.push((command.into(), Value::Null));
            } else if command == CONTENT_OPTIONS && opens_content(app) {
                // Its menu entry is greyed for more layers than this double-click (#27151, #27154, #27155).
                actions.push((CONTENT_OPTIONS.into(), Value::Null));
            }
        }
        LayerRowKey::Effects(id, index) => {
            let kind = index
                .and_then(|i| doc.layer(id)?.effects.items.get(i).map(|e| e.label()))
                .and_then(|label| crate::layer_style::KINDS.iter().find(|k| k.1 == label).map(|k| k.0));
            if active != Some(id) && app.run("layer.select", json!({"layer": id.0})).is_err() {
                return;
            }
            crate::layer_style::open_for_layer(app, id, kind);
        }
        LayerRowKey::Filters(id, Some(row)) => {
            let Some(LayerContent::Smart(sm)) = doc.layer(id).map(|l| &l.content) else { return };
            let Some(index) = sm.smart_filters.len().checked_sub(1).and_then(|last| last.checked_sub(row)) else { return };
            if active != Some(id) && app.run("layer.select", json!({"layer": id.0})).is_err() {
                return;
            }
            if on == ActivateOn::Options {
                if let Err(e) = crate::smart_filter_dialog::open(app, id, index) {
                    crate::notices::error(app, e);
                }
            } else {
                crate::smart_ui::open_editor(app, ctx, id.0, sm, index);
            }
        }
        _ => {}
    }
}

fn properties(app: &mut PhotocraftApp, targets: &[LayerId], edit: LayerPropertyEdit) -> Option<Action> {
    if targets.is_empty() {
        return None;
    }
    let p = targets_param(targets);
    let filtered = crate::layer_filter_ui::listing(&app.ui).active();
    let is_opacity = matches!(edit, LayerPropertyEdit::Opacity(_));
    match edit {
        LayerPropertyEdit::Blend(e) => {
            match e {
                EditEvent::Update { value, .. } => crate::blend_preview::hover(app, targets, layers_tree::blend_of(&value)),
                EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => {
                    crate::blend_preview::hover(app, targets, None);
                    let m = layers_tree::blend_of(&after)?;
                    let mut p = p;
                    p["blend"] = json!(m.label());
                    let id = if filtered { COMMIT_FILTERED_PROPERTIES } else { "layer.setProps" };
                    return Some((id.into(), p));
                }
                EditEvent::Cancel { .. } => crate::blend_preview::hover(app, targets, None),
                _ => {}
            }
            None
        }
        LayerPropertyEdit::Opacity(e) | LayerPropertyEdit::Fill(e) => {
            let key = if is_opacity { "opacity" } else { "fill" };
            let coalesce = match (&e, targets) {
                // Resolve this prefix once earlier panel actions have run.
                (EditEvent::Set { .. }, [target]) => Some(format!("layer-field:{key}:{}:", target.0)),
                // Scrubs and slider drags keep their own gesture boundaries.
                _ => crate::history_keys::coalesce(&format!("layer-{key}-slider"), &e),
            };
            let value = *e.landed()?;
            let (mut id, p) = super::options_bar::pct_action(&p, key, value as f32, coalesce);
            if filtered {
                id = match e {
                    EditEvent::Set { .. } | EditEvent::Commit { .. } => COMMIT_FILTERED_PROPERTIES.into(),
                    _ => UPDATE_FILTERED_PROPERTIES.into(),
                };
            }
            Some((id, p))
        }
        LayerPropertyEdit::Lock { kind, on, .. } => {
            let key = match kind {
                LockKind::Transparency => "transparency",
                LockKind::Pixels => "pixels",
                LockKind::Position => "position",
                LockKind::Artboard => "artboard",
                _ => "all",
            };
            let mut p = p;
            p["locks"] = json!({ key: on });
            // Locking an artboard from the panel makes the Artboard tool current, as in the reference application
            // (#18158). A lock set by a command or an action step keeps the tool.
            let board = app.session.active().is_some_and(|st| targets.iter().any(|id| st.doc.layer(*id).is_some_and(|l| l.artboard().is_some())));
            if on && board {
                crate::tool_memory::select(app, crate::state::Tool::Artboard);
            }
            let command = if kind == LockKind::All && on { COMMIT_TYPE_BEFORE_LOCK_ALL } else { "layer.setProps" };
            Some((command.into(), p))
        }
        _ => None,
    }
}

/// A pick in the footer.
fn footer(app: &mut PhotocraftApp, picked: Option<crate::smart_ui::FilterDrag>, action: LayersFooterAction, actions: &mut Vec<Action>) {
    let Some(st) = app.session.active() else { return };
    let doc = st.doc.clone();
    let active = st.active_layer.and_then(|id| doc.layer(id));
    match action {
        LayersFooterAction::Link => actions.push(("layer.linkLayers".into(), json!({}))),
        LayersFooterAction::NewLayer { ask, below, .. } => {
            let params = if ask {
                // Ctrl+Alt still opens the dialog; the engine keeps that unmeasured case's placement (#20886).
                let mut p = json!({(photocraft_engine::new_layer::FOOTER_ORIGIN): true});
                if below {
                    p[photocraft_engine::new_layer::FOOTER_CTRL] = json!(true);
                }
                p
            } else if below {
                json!({"position": "below"})
            } else {
                json!({})
            };
            actions.push(("layer.new.layer".into(), params));
        }
        LayersFooterAction::NewGroup { from_selection, ask, below, .. } => {
            let groups = from_selection && active.is_some();
            if ask {
                // Null params go through the menu path, which opens the dialog. Like Photoshop,
                // ⌥-click asks for New Group from Layers also with one non-Background layer
                // active, and OK puts that layer in the group (#14717). An artboard can't go into
                // a group, so a lone artboard keeps New Group.
                let one = active.is_some_and(|l| !doc.is_background(l.id) && l.artboard().is_none());
                let cmd = if groups || one { crate::new_group_ui::FROM_LAYERS } else { crate::new_group_ui::NEW_GROUP };
                actions.push((cmd.into(), Value::Null));
            } else if below {
                actions.push(("layer.new.group".into(), json!({"position": "below"})));
            } else if groups {
                actions.push(("layer.groupLayers".into(), json!({(photocraft_engine::new_layer::FOOTER_ORIGIN): true})));
            } else {
                actions.push(("layer.new.group".into(), json!({})));
            }
        }
        LayersFooterAction::Delete { confirm, .. } => {
            // A selected Smart Filter row is what Delete removes, as in Photoshop (#4751).
            if let Some(picked) = picked {
                actions.push(crate::smart_ui::trash_action(picked));
                crate::smart_ui::deselect(&mut app.smart_filter_picks, doc.id);
                return;
            }
            let delete = if app.ui.vector_mask_target && active.is_some_and(|l| l.vector_mask.is_some()) {
                "layer.vectorMask.delete"
            } else if app.ui.mask_target && active.is_some_and(|l| l.mask.is_some()) {
                "layer.layerMask.delete"
            } else {
                "layer.delete"
            };
            let params = if confirm && delete == "layer.delete" { json!({"__trash": true}) } else { json!({}) };
            actions.push((delete.into(), params));
        }
        LayersFooterAction::AddMask { invert, .. } => {
            let Some(cmd) = crate::layer_menu_ui::mask_button_command(active, doc.selection.is_some(), invert) else { return };
            // A path selected in the Paths panel becomes the vector mask, as in Photoshop (#4728).
            match crate::vector_ui::selected_document_path(app).filter(|_| cmd.starts_with("layer.vectorMask.")) {
                Some(name) => actions.push(("layer.vectorMask.currentPath".into(), json!({"name": name, "hide": invert}))),
                None => actions.push((cmd.into(), json!({}))),
            }
        }
        LayersFooterAction::Adjustment(id) => actions.push((id, json!({}))),
        LayersFooterAction::Style(kind) => {
            crate::layer_style::open(app, (!kind.is_empty()).then_some(kind.as_str()));
        }
        _ => {}
    }
}

/// A pick in a row menu.
fn menu_pick(app: &mut PhotocraftApp, ctx: &egui::Context, target: &MenuTarget<LayerId>, command: &str, actions: &mut Vec<Action>) {
    let layer = target.row.as_ref().map(|r| *r.layer());
    // Lock Layers… in a layer or multi-selection menu opens the Lock Layers dialog, as the panel menu's entry does;
    // only a lone group's Lock Group locks at once. Cmd+/ and the Layer menu keep the direct command.
    if command == "layer.lockLayers" {
        let lone_group =
            !target.on_selection && app.session.active().and_then(|st| layer.and_then(|id| st.doc.layer(id))).is_some_and(crate::layer_menu_ui::plain_group);
        if !lone_group {
            crate::layers_panel_ui::open_lock_layers(app);
            return;
        }
    }
    if command == layers_tree::RENAME {
        // On a multi-selection one rename names every selected layer, as Layer › Rename Layer does (#11828).
        if target.on_selection && crate::dialogs::rename_layers_ui::open(app).is_some() {
            return;
        }
        if let Some(id) = layer {
            app.layers_rename = Some(id);
        }
        return;
    }
    if command == layers_tree::COLLAPSE_ALL {
        actions.push(("layer.setExpanded".into(), json!({"all": true, "expanded": false})));
        return;
    }
    if command == layers_tree::LAYER_CLEANUP {
        return;
    }
    // The arrow menu's entries (#17358): view changes, no history step. Without `expanded` the engine
    // reads the state as the menu did: this group toggles, the others open when one of them is closed.
    if command == layers_tree::GROUP_THIS || command == layers_tree::GROUP_OTHERS {
        if let Some(id) = layer {
            actions.push(("layer.setExpanded".into(), json!({"layer": id.0, "others": command == layers_tree::GROUP_OTHERS})));
        }
        return;
    }
    if let Some(size) = command.strip_prefix(layers_tree::THUMB_SIZE) {
        if let Some(size) = crate::layers_panel_ui::size_of_key(size) {
            app.ui.layers_settings.options.thumbnail_size = size;
            crate::layers_panel_ui::persist_options(app);
        }
        return;
    }
    if let Some(to_layer) = command.strip_prefix(layers_tree::CLIP_THUMBS) {
        let to_layer = to_layer == "true";
        if app.session.prefs().interface.clip_thumbnails_to_layer_bounds != to_layer {
            actions.push(("prefs.set".into(), json!({"path": "interface.clipThumbnailsToLayerBounds", "value": to_layer})));
        }
        return;
    }
    // A Smart Filter row or its filter mask: the entry names the layer and the engine index, and the
    // right-clicked row is picked before the command runs.
    if command.starts_with(layers_tree::SMART_FILTER) {
        if let Some((layer, index, action)) = layers_tree::parse_smart_filter_menu(command) {
            smart_filter_menu_pick(app, ctx, layer, index, action, actions);
        }
        return;
    }
    if command.starts_with(layers_tree::FILTER_MASK) {
        if let Some((layer, action)) = layers_tree::parse_filter_mask_menu(command) {
            filter_mask_menu_pick(app, layer, action, actions);
        }
        return;
    }
    let Some(id) = layer else { return };
    // The effects menu's Blending Options… and effect entries open Layer Style on the clicked layer, selecting it first
    // when another layer is active, as a double-click on its effect row does.
    if matches!(target.row, Some(LayerRowKey::Effects(..))) || target.on_effects_badge {
        let page =
            command.strip_prefix("layer.layerStyle.").filter(|k| *k == crate::layer_style::BLENDING || crate::layer_style::KINDS.iter().any(|(c, _)| c == k));
        if let Some(page) = page {
            crate::layer_style::open_for_layer(app, id, Some(page));
            return;
        }
    }
    // Disable (Enable) Layer Effects: the Effects row's eye on the clicked layer, one history step (#18488).
    if command == layers_tree::EFFECTS_TOGGLE {
        let Some(on) = app.session.active().and_then(|st| st.doc.layer(id)).map(|l| l.effects.enabled) else { return };
        actions.push(("layer.setEffectsVisible".into(), json!({"layer": id.0, "visible": !on})));
        return;
    }
    // A vector mask thumbnail's entry acts on the clicked layer; the toggle says its direction so the
    // history step is named Enable or Disable Vector Mask (#16781).
    if let Some(command) = command.strip_prefix(layers_tree::VECTOR_MASK) {
        let mut params = json!({"layer": id.0});
        if command == "layer.vectorMask.enabled" {
            let Some(enabled) = app.session.active().and_then(|st| st.doc.layer(id)).and_then(|l| l.vector_mask.as_ref()).map(|m| m.enabled) else { return };
            params["enabled"] = json!(!enabled);
        }
        actions.push((command.to_string(), params));
        return;
    }
    if let Some(kind) = command.strip_prefix(layers_tree::REPLACE_ADJUSTMENT) {
        actions.push(("layer.replaceAdjustment".into(), json!({"layer": id.0, "kind": kind})));
    } else if command == layers_tree::SELECT_PIXELS {
        actions.push(("select.loadSelection".into(), layers_tree::select_pixels(id)));
    } else if let Some(operation) = command.strip_prefix(layers_tree::LOAD_PIXELS) {
        actions.push(("select.loadSelection".into(), json!({"channel": "transparency", "layer": id.0, "operation": operation})));
    } else if let Some(operation) = command.strip_prefix(layers_tree::LOAD_MASK) {
        actions.push(("select.loadSelection".into(), json!({"channel": "mask", "layer": id.0, "operation": operation})));
    } else if command == layers_tree::MASK_REFINE {
        actions.push(("ui.maskTarget".into(), json!(true)));
        actions.push(("select.selectAndMask".into(), Value::Null));
    } else if command == layers_tree::MASK_OPTIONS {
        actions.push(("ui.maskTarget".into(), json!(true)));
        actions.push(("channel.options".into(), Value::Null));
    } else if command == layers_tree::MASK_ENHANCE {
        actions.push(("ui.maskTarget".into(), json!(true)));
        actions.push(("select.selectAndMask".into(), Value::Null));
    } else {
        let _ = ctx;
        actions.push((command.to_string(), Value::Null));
    }
}

/// The clicked Smart Filter row, so the panel highlight names it.
fn remember_filter(app: &mut PhotocraftApp, layer: LayerId, index: Option<usize>) {
    let Some(doc) = app.session.active().map(|st| st.doc.id) else { return };
    crate::smart_ui::pick(&mut app.smart_filter_picks, doc, (layer.0, index));
}

/// Drops the picked Smart Filter row of the active document. A delete or a clear drops it: the index
/// would otherwise point at the filter that slid into its place.
fn forget_filter(app: &mut PhotocraftApp) {
    let Some(doc) = app.session.active().map(|st| st.doc.id) else { return };
    crate::smart_ui::deselect(&mut app.smart_filter_picks, doc);
}

fn smart_clone(app: &PhotocraftApp, layer: LayerId) -> Option<photocraft_doc::SmartObject> {
    match &app.session.active()?.doc.layer(layer)?.content {
        LayerContent::Smart(sm) => Some(sm.clone()),
        _ => None,
    }
}

/// Edit and Blending Options open the dialogs a double-click opens; Edit runs nothing for a filter
/// with no editor ([`crate::smart_ui::has_editor`]). The other rows are one engine command.
fn smart_filter_menu_pick(app: &mut PhotocraftApp, ctx: &egui::Context, layer: LayerId, index: Option<usize>, action: &str, actions: &mut Vec<Action>) {
    let Some(sm) = smart_clone(app, layer) else { return };
    match action {
        "edit" => {
            let Some(index) = index.filter(|index| sm.smart_filters.get(*index).is_some()) else { return };
            if !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.setParams") || !crate::smart_ui::has_editor(&sm.smart_filters[index]) {
                return;
            }
            remember_filter(app, layer, Some(index));
            crate::smart_ui::open_editor(app, ctx, layer.0, &sm, index);
        }
        "blending" => {
            let Some(index) = index.filter(|index| sm.smart_filters.get(*index).is_some()) else { return };
            if !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.blendingOptions") {
                return;
            }
            remember_filter(app, layer, Some(index));
            if let Err(e) = crate::smart_filter_dialog::open(app, layer, index) {
                crate::notices::error(app, e);
            }
        }
        "visible" => {
            let Some(index) = index else { return };
            let Some(visible) = sm.smart_filters.get(index).map(|f| f.visible) else { return };
            if !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.setVisible") {
                return;
            }
            remember_filter(app, layer, Some(index));
            actions.push(crate::smart_ui::row_menu_action(layer.0, Some(index), crate::smart_ui::RowMenuPick::SetVisible(!visible)));
        }
        "delete" => {
            let Some(index) = index.filter(|index| sm.smart_filters.get(*index).is_some()) else { return };
            if !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.delete") {
                return;
            }
            forget_filter(app);
            actions.push(crate::smart_ui::row_menu_action(layer.0, Some(index), crate::smart_ui::RowMenuPick::Delete));
        }
        "disable" => {
            if index.is_some() || !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.disableSmartFilters") {
                return;
            }
            remember_filter(app, layer, None);
            actions.push(crate::smart_ui::row_menu_action(layer.0, None, crate::smart_ui::RowMenuPick::DisableFilters(!sm.filters_enabled)));
        }
        // The header's Delete Filter Mask: the header stays the picked row, since every filter stays.
        "deleteMask" => {
            if index.is_some() || sm.filter_mask.is_none() || !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.deleteFilterMask") {
                return;
            }
            remember_filter(app, layer, None);
            actions.push(crate::smart_ui::row_menu_action(layer.0, None, crate::smart_ui::RowMenuPick::DeleteMask));
        }
        "clear" => {
            if index.is_some() || !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.clearSmartFilters") {
                return;
            }
            forget_filter(app);
            actions.push(crate::smart_ui::row_menu_action(layer.0, None, crate::smart_ui::RowMenuPick::Clear));
        }
        _ => {}
    }
}

/// Disable/Enable and Delete on the filter mask. A row the engine predicate refuses changes nothing.
/// The mask is no filter row, so a pick drops the picked filter row: Delete would otherwise act on
/// it (the Smart Filters header's pick clears every filter).
fn filter_mask_menu_pick(app: &mut PhotocraftApp, layer: LayerId, action: &str, actions: &mut Vec<Action>) {
    let Some(sm) = smart_clone(app, layer) else { return };
    match action {
        "disable" => {
            let Some(enabled) = sm.filter_mask.as_ref().map(|m| m.enabled) else { return };
            if !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.disableFilterMask") {
                return;
            }
            forget_filter(app);
            actions.push(crate::smart_ui::row_menu_action(layer.0, None, crate::smart_ui::RowMenuPick::DisableMask(!enabled)));
        }
        "delete" => {
            if sm.filter_mask.is_none() || !crate::smart_ui::menu_admits(app, layer.0, "layer.smartFilter.deleteFilterMask") {
                return;
            }
            forget_filter(app);
            actions.push(crate::smart_ui::row_menu_action(layer.0, None, crate::smart_ui::RowMenuPick::DeleteMask));
        }
        _ => {}
    }
}

/// The commands that make `change` the layer selection, `selected` being the layers selected now.
pub(crate) fn selection_actions(change: SelectionChange<LayerId>, selected: &[LayerId], actions: &mut Vec<Action>) {
    match change {
        SelectionChange::Set(ids) if ids.is_empty() => actions.push(("select.deselectLayers".into(), json!({}))),
        SelectionChange::Set(ids) if ids.len() == 1 => {
            if let Some(id) = ids.first() {
                actions.push(("layer.select".into(), json!({"layer": id.0, "mode": "replace"})));
            }
        }
        SelectionChange::Set(ids) => actions.push(("layer.select".into(), json!({"layers": ids.iter().map(|id| id.0).collect::<Vec<_>>()}))),
        SelectionChange::Toggle(id) => actions.push(("layer.select".into(), json!({"layer": id.0, "mode": "toggle"}))),
        SelectionChange::Clear if !selected.is_empty() => {
            actions.push(("select.deselectLayers".into(), json!({})));
        }
        _ => {}
    }
}

/// The layer ids in the single `layer` or multiple `layers` parameters.
fn param_layer_ids(p: &Value) -> Vec<u64> {
    match p.get("layer").and_then(Value::as_u64) {
        Some(id) => vec![id],
        None => p.get("layers").and_then(Value::as_array).map(|ids| ids.iter().filter_map(Value::as_u64).collect()).unwrap_or_default(),
    }
}

fn changes_layer_properties(doc: &photocraft_doc::Document, p: &Value) -> bool {
    let opacity = p["opacity"].as_f64().map(|v| v as f32);
    let fill = p["fill"].as_f64().map(|v| v as f32);
    let blend = p["blend"].as_str().and_then(layers_tree::blend_of);
    param_layer_ids(p)
        .into_iter()
        .filter_map(|id| doc.layer(LayerId(id)))
        .any(|layer| opacity.is_some_and(|v| v != layer.opacity) || fill.is_some_and(|v| v != layer.fill_opacity) || blend.is_some_and(|v| v != layer.blend))
}

fn commit_filtered_properties(app: &mut PhotocraftApp, p: Value) {
    let Some(st) = app.session.active() else { return };
    // Compare with the document the scrub began on, which can differ from its predecessor in
    // non-linear History. The live document says whether the scrub still needs a write.
    let previous = p["coalesce"].as_str().filter(|key| st.coalesce.as_deref() == Some(*key)).and_then(|_| st.history.recorded_before());
    let changed = changes_layer_properties(previous.as_deref().unwrap_or(&st.doc), &p);
    let needs_apply = changed || (previous.is_some() && changes_layer_properties(&st.doc, &p));
    if needs_apply && run_with_field(app, "layer.setProps", p) && changed {
        // A refused deselection (an automation policy) leaves the selection as it is.
        let _ = super::layer_filter_ui::deselect_hidden(app);
    }
}

/// Runs the command, resolving a typed field's pending history key first. Whether it ran.
fn run_with_field(app: &mut PhotocraftApp, id: &str, mut p: Value) -> bool {
    let field = p
        .get("coalesce")
        .and_then(Value::as_str)
        .and_then(|pending| crate::history_keys::layer_field(&app.session, pending, app.ui.layer_field_commit.as_ref()));
    if let Some(key) = &field {
        p["coalesce"] = json!(key);
    }
    let ran = app.run(id, p).is_ok();
    if let Some(key) = field {
        app.ui.layer_field_commit = ran.then(|| app.session.active().map(|st| (key, st.revision))).flatten();
    }
    ran
}

/// Targets (`true`) or un-targets the active layer's mask, as `ui.maskTarget` does. `colour_rows_of_any_layer`: a
/// targeted mask also takes a targeted colour channel off whatever the active layer is, not only a pixel layer.
fn set_mask_target(app: &mut PhotocraftApp, target: bool, colour_rows_of_any_layer: bool) {
    app.end_filter_mask_view();
    app.ui.mask_target = target;
    app.ui.vector_mask_target = false;
    app.ui.filter_mask_target = None;
    if app.ui.mask_target {
        app.target_mask_over_colour_rows_of(colour_rows_of_any_layer);
    } else if let Some(st) = app.session.active_mut()
        && st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::LayerMask
    {
        // A mask the engine targeted (Remove Background, an adjustment layer's mask before a
        // click on its icon) is the channel target too; the sync below would target it again
        // from there (#22233, #18822).
        st.channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Composite;
    }
    app.sync_mask_targets();
}

/// Targets the board's mask once the row click's select landed on it. A select that never landed behaves as the click
/// did before: it untargets the mask unless the layer that stays active was active already.
fn artboard_mask_target_after_row_click(app: &mut PhotocraftApp, p: &Value) {
    let landed = p.get("layer").and_then(Value::as_u64).is_some_and(|board| app.session.active().is_some_and(|st| st.active_layer == Some(LayerId(board))));
    if landed {
        // A vector mask the engine targeted would be targeted again by the sync below, and the layer mask would not be.
        if let Some(st) = app.session.active_mut()
            && st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::VectorMask
        {
            st.channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Composite;
        }
        set_mask_target(app, true, true);
        // The click made the composite the channel target (#29031); the board's mask takes it over, as a targeted colour
        // channel gives way to it.
        if let Some(st) = app.session.active_mut()
            && st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::Composite
            && st.doc.quick_mask.is_none()
            && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| l.mask.is_some())
        {
            st.channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
            app.sync_mask_targets();
        }
    } else if p.get("was_active").and_then(Value::as_bool) == Some(false) {
        set_mask_target(app, false, false);
    }
}

/// Runs the actions in order: a type session commits before a select, the mask targets switch,
/// `Value::Null` params (and the fill layers that open a dialog) run as the menu item does.
pub(crate) fn run_actions(app: &mut PhotocraftApp, ctx: &egui::Context, actions: Vec<Action>) {
    for (id, p) in actions {
        if id == COMMIT_TYPE_BEFORE_LOCK_ALL {
            // This marker comes only from the Layers panel's explicit Lock All property event.
            // Validate the exact command before ending a Type session; authorized, control and
            // action-stack routes retain their existing authorization/ordering semantics. A click
            // the control channel injects (`ui.click`, `ui.pointer`) is the same panel click and
            // commits too (#26494), unless its automation gate refuses the lock, which then reports as before.
            if app.session.authorize.is_none() && !app.control_invoked && !app.programmatic_playback {
                if let Err(error) = app.session.precheck("layer.setProps", &p) {
                    app.ui.status = error.to_string();
                    app.ui.status_error = true;
                    continue;
                }
                // Both policies `app.run` applies to automation input: the command check and the step authorizer.
                let gate = if app.automation_input { app.services.automation_authorize } else { None };
                let command_ok =
                    !app.automation_input || app.services.automation_command.as_ref().is_none_or(|authorize| authorize("layer.setProps", &p).is_ok());
                if command_ok && gate.is_none_or(|authorize| authorize("layer.setProps", &p).is_ok()) {
                    crate::type_tool::commit_before_locking(app, &param_layer_ids(&p));
                }
            }
            run_with_field(app, "layer.setProps", p);
            continue;
        }
        if id == COMMIT_FILTERED_PROPERTIES {
            commit_filtered_properties(app, p);
            continue;
        }
        if id == UPDATE_FILTERED_PROPERTIES {
            if app.session.active().is_some_and(|st| changes_layer_properties(&st.doc, &p)) {
                run_with_field(app, "layer.setProps", p);
            }
            continue;
        }
        // A plain row click commits (#19595); toggles and multi-row selections that leave the
        // edited layer out are selection changes (#6483).
        if id == "layer.select" && app.ui.text_edit.is_some() {
            crate::type_tool::commit_before_selecting(app, &param_layer_ids(&p), p.get("mode").and_then(Value::as_str) == Some("toggle"));
        }
        if id == LOAD_BLANK_VIDEO_SELECTION {
            if app.run("select.loadSelection", p).is_ok_and(|result| result["selected"] == false) {
                let _ = crate::dialogs::alerts::alert_once(app, tl!("No pixels are selected."), "layer.blankVideo.noPixelsSelected");
            }
            continue;
        }
        if id == "ui.maskTarget" {
            set_mask_target(app, p.as_bool().unwrap_or(false), false);
            continue;
        }
        if id == ARTBOARD_MASK_TARGET_AFTER_ROW_CLICK {
            artboard_mask_target_after_row_click(app, &p);
            continue;
        }
        if id == "ui.vectorMaskTarget" {
            app.end_filter_mask_view();
            app.ui.vector_mask_target = p.as_bool().unwrap_or(false);
            app.ui.mask_target = false;
            app.ui.filter_mask_target = None;
            app.sync_mask_targets();
            continue;
        }
        if id == "ui.filterMaskTarget" {
            app.select_filter_mask_target(p.as_u64());
            continue;
        }
        if id == ARTBOARD_TOOL_AFTER_ROW_CLICK {
            // Only when the row click's select landed on the board (a refused one leaves it unselected) and Move is
            // still the tool.
            let landed =
                p.get("layer").and_then(Value::as_u64).is_some_and(|board| app.session.active().is_some_and(|st| st.active_layer == Some(LayerId(board))));
            if landed && move_is_current(app) {
                crate::tool_memory::select(app, crate::state::Tool::Artboard);
            }
            continue;
        }
        if id == "ui.pixelMaskDoubleClick" {
            if let Some(layer) = p.as_u64() {
                crate::mask_thumbs_ui::activate_pixel(app, ctx, LayerId(layer));
            }
            continue;
        }
        // Double-clicking a mask thumbnail opens its settings: show Properties.
        if id == "ui.properties" {
            if let Err(e) = crate::panel_docking::show_panel(app, "properties", Some(true)) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
            continue;
        }
        // A command the runtime carries out (Fit Layer(s) on Screen after an Alt-click) fires there; the canvas runs it.
        if crate::shortcut_dispatch::fire_bridged(ctx, &id).is_some() {
            continue;
        }
        if p.is_null()
            || id == "layer.new.frameFromLayers"
            || (id == crate::new_layer_ui::COMMAND && crate::new_layer_ui::from_footer_request(&p))
            || id == "layer.newFillLayer.solidColor"
            || id == photocraft_engine::pattern_fill_cmds::CREATE
        {
            let params = if p.is_null() { json!({}) } else { p };
            if let Err(e) = crate::menus::invoke(app, ctx, &id, params) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
            continue;
        }
        if id == "prefs.set" {
            if let Err(e) = app.run(&id, p) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
            continue;
        }
        run_with_field(app, &id, p);
    }
}

#[cfg(test)]
#[path = "layer_alt_drag_duplicate_tests.rs"]
mod layer_alt_drag_duplicate_tests;

#[cfg(test)]
#[path = "layers_selection_into_group_tests.rs"]
mod layers_selection_into_group_tests;

#[cfg(test)]
#[path = "layers_vector_mask_click_tests.rs"]
mod layers_vector_mask_click_tests;

#[cfg(test)]
#[path = "vector_mask_alt_click_tests.rs"]
mod vector_mask_alt_click_tests;

#[cfg(test)]
#[path = "layers_mask_menu_tests.rs"]
mod layers_mask_menu_tests;

#[cfg(test)]
#[path = "layers_smart_filter_menu_tests.rs"]
mod layers_smart_filter_menu_tests;

#[cfg(test)]
#[path = "mask_dblclick_question_tests.rs"]
mod mask_dblclick_question_tests;

#[cfg(test)]
#[path = "../layers_frame_content_click_tests.rs"]
mod layers_frame_content_click_tests;

#[cfg(test)]
#[path = "layers_lock_board_tool_tests.rs"]
mod layers_lock_board_tool_tests;

#[cfg(test)]
#[path = "../layers_blank_video_ctrl_click_tests.rs"]
mod layers_blank_video_ctrl_click_tests;

#[cfg(test)]
#[path = "layers_fill_row_target_tests.rs"]
mod layers_fill_row_target_tests;

#[cfg(test)]
#[path = "layers_artboard_row_tool_tests.rs"]
mod layers_artboard_row_tool_tests;

#[cfg(test)]
#[path = "layers_artboard_mask_target_tests.rs"]
mod layers_artboard_mask_target_tests;

#[cfg(test)]
#[path = "mask_drag_no_drop_select_tests.rs"]
mod mask_drag_no_drop_select_tests;
