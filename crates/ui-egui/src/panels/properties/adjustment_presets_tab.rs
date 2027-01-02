//! The Adjustments panel's tabs and its Presets tab (#27430): the presets by group, each a tile that shows the preset
//! on a sample picture drawn in code. A click on a tile, or Enter on the one the arrow keys reached, runs `adjustment.presets.apply`, which adds
//! the preset's group of adjustment layers in one history state. A preset the document does not take is disabled:
//! its picture is veiled and crossed by a diagonal line, and its tooltip says why.
//!
//! The recipes, their names and the sample picture are PhotoCraft's own (`photocraft_engine::cmd::adjustment_presets_cmds`).

use std::borrow::Cow;
use std::sync::Arc;

use craft::behavior::{DisplayOrder, ItemSource, SelectionChange};
use craft::ui::contract::{ActivateOn, CollectionEvent, Props as _, SelectMode, ShowCollection as _, TooltipSpec};
use craft::ui::list::{ThumbAspect, ThumbPoints, ThumbSize};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::tabs::{Tab, TabKind, TabStrip};
use craft::ui::tile_grid::{CaptionPlace, GridEvent, Tile, TileGrid, TileGroup};
use photocraft_color::ColorMode;
use photocraft_engine::cmd::adjustment_presets_cmds::{APPLY, GROUPS, PRESETS, Preset, Unavailable, kind_label, unavailable};
use serde_json::json;

use crate::PhotocraftApp;

/// The panel's pages, in the order of their tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Presets,
    Single,
}

/// Whether the Presets tab is the one shown, kept across sessions. Off until picked: which tab a new profile opens
/// on is not measured, so the panel opens on the single adjustments it has always shown.
const PRESETS_SHOWN: SaveKey = SaveKey::new("photocraft.adjustments.presetsTab");

/// Whether each group of [`GROUPS`] is closed, kept across sessions (every group starts open).
const GROUP_CLOSED: [SaveKey; 4] = [
    SaveKey::new("photocraft.adjustments.presets.closed.tone"),
    SaveKey::new("photocraft.adjustments.presets.closed.color"),
    SaveKey::new("photocraft.adjustments.presets.closed.monochrome"),
    SaveKey::new("photocraft.adjustments.presets.closed.stylized"),
];

/// The side of a tile's picture, in points.
const TILE_SIDE: u16 = 60;

/// The side of the pictures as rendered, in pixels: twice the tile, for a display of two pixels to the point.
const PICTURE_SIDE: u32 = 120;

/// The two tabs, in order.
struct Pages;

impl DisplayOrder<usize> for Pages {
    fn len(&self) -> usize {
        2
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < 2).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(tab_name(at)))
    }
}

impl ItemSource<usize> for Pages {}

fn tab_name(at: usize) -> &'static str {
    if at == 0 { tl!("Presets") } else { tl!("Single adjustments") }
}

/// Shows the panel's tab strip and returns the page to draw under it.
pub(super) fn tabs(ui: &mut egui::Ui) -> Page {
    let mut presets = saved_value::<bool>(ui.ctx(), &PRESETS_SHOWN);
    let strip = TabStrip::new(Label::from(tl!("Adjustments pages")))
        .kind(TabKind::Text)
        .shown(usize::from(!presets))
        .show_items(ui, &Pages, &mut |key, _| Tab::new(Label::from(tab_name(*key))));
    for event in strip.response.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(key) = keys.into_iter().last()
            && presets != (key == 0)
        {
            presets = key == 0;
            set_saved_value(ui.ctx(), &PRESETS_SHOWN, presets);
            ui.ctx().request_repaint();
        }
    }
    if presets { Page::Presets } else { Page::Single }
}

/// The tiles, by their index in [`PRESETS`].
struct Tiles;

impl DisplayOrder<usize> for Tiles {
    fn len(&self) -> usize {
        PRESETS.len()
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < PRESETS.len()).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        PRESETS.get(at).map(|preset| Cow::Borrowed(tl!(preset.name)))
    }
}

impl ItemSource<usize> for Tiles {}

/// The key of group `group`'s header row: past the tiles' keys.
fn header_key(group: usize) -> usize {
    PRESETS.len() + group
}

/// The groups as the grid takes them: [`PRESETS`] lists each group's presets together, in the order of [`GROUPS`].
fn groups(ctx: &egui::Context) -> Vec<TileGroup<usize>> {
    let mut start = 0;
    GROUPS
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let count = PRESETS.iter().filter(|preset| preset.group == *name).count();
            let mut group = TileGroup::new(header_key(at), start, count, tl!(*name));
            group.open = !GROUP_CLOSED.get(at).is_some_and(|key| saved_value::<bool>(ctx, key));
            start += count;
            group
        })
        .collect()
}

/// The tiles' pictures, one per preset in the order of [`PRESETS`], rendered once per context.
fn pictures(ctx: &egui::Context) -> Arc<Vec<Option<egui::TextureHandle>>> {
    let id = egui::Id::unique("photocraft.adjustments.presets.pictures");
    if let Some(pictures) = ctx.data(|data| data.get_temp::<Arc<Vec<Option<egui::TextureHandle>>>>(id)) {
        return pictures;
    }
    let side = PICTURE_SIDE as usize;
    let pictures: Vec<Option<egui::TextureHandle>> = PRESETS
        .iter()
        .map(|preset| {
            let rgba = photocraft_engine::cmd::adjustment_presets_cmds::thumbnail(Some(preset), PICTURE_SIDE).ok()?;
            (rgba.len() == side * side * 4).then(|| {
                let image = egui::ColorImage::from_rgba_unmultiplied([side, side], &rgba);
                ctx.load_texture(format!("adjustment-preset-{}", preset.id), image, egui::TextureOptions::LINEAR)
            })
        })
        .collect();
    let pictures = Arc::new(pictures);
    ctx.data_mut(|data| data.insert_temp(id, pictures.clone()));
    pictures
}

/// Why the tile of `preset` is greyed: the document does not take it, or the app greys one of its adjustments, as the
/// single adjustments page does (an open transform box greys the Layer menu, for one).
fn greyed_reason(app: &PhotocraftApp, preset: &Preset) -> Option<Unavailable> {
    let mode = app.session.active().map_or(ColorMode::Rgb, |state| state.doc.mode);
    unavailable(&app.session, preset).or_else(|| {
        preset
            .steps
            .iter()
            .map(|step| (step, format!("layer.newAdjustmentLayer.{}", step.kind)))
            .find(|(_, id)| !crate::menus::is_enabled(app, id))
            .map(|(step, id)| Unavailable::KindDisabled { kind: kind_label(step, mode), reason: crate::shortcut_dispatch::disabled_reason(app, &id) })
    })
}

/// The reason in the interface language: the sentence's template and its parts (the adjustment's name and the
/// command's own reason) are translated one by one, as a composed sentence matches no catalog key.
fn reason_text(reason: &Unavailable) -> String {
    use crate::i18n::fmt;
    match reason {
        Unavailable::NoDocument => tl!("no document open").to_string(),
        Unavailable::Bitmap => tl!("not available in Bitmap mode").to_string(),
        Unavailable::Indexed => tl!("not available in Indexed Color mode").to_string(),
        Unavailable::TooDeep => fmt(tl!("layers are already nested {depth} groups deep"), &[("depth", &photocraft_doc::MAX_GROUP_DEPTH.to_string())]),
        Unavailable::KindDisabled { kind, reason } => fmt(tl!("{kind}: {reason}"), &[("kind", tl!(kind)), ("reason", tl!(reason))]),
        Unavailable::WrittenForRgb { kind } => fmt(tl!("its {kind} settings are written for RGB documents"), &[("kind", tl!(kind))]),
        Unavailable::LightNeedsRgb => tl!("its Light settings are written for 8 and 16-bit RGB documents").to_string(),
    }
}

/// A preset's name as its tile, its tooltip and a screen reader give it.
fn tile_name(preset: &Preset) -> String {
    tl!(preset.name).to_string()
}

/// The Presets page: the groups with their tiles. A pick on a tile the document takes applies its preset.
pub(super) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let pictures = pictures(&ctx);
    let reasons: Vec<Option<String>> = PRESETS.iter().map(|preset| greyed_reason(app, preset).map(|reason| reason_text(&reason))).collect();
    let groups = groups(&ctx);
    let grid = TileGrid::<usize>::new(tl!("Adjustment presets"))
        .thumb_size(ThumbSize::Custom(ThumbPoints::new(TILE_SIDE)))
        .caption(CaptionPlace::Below)
        .name_lines(2)
        .select(SelectMode::Single)
        .activate(ActivateOn::Click)
        .groups(&groups)
        .collapsible()
        .natural_height(true);
    let shown = grid.show_items(ui, &Tiles, &mut |key, _| {
        let Some(preset) = PRESETS.get(*key) else { return Tile::new(Label::Empty) };
        let name = tile_name(preset);
        let reason = reasons.get(*key).cloned().flatten();
        let texture = pictures.get(*key).cloned().flatten();
        let refused = reason.is_some();
        let mut tooltip = TooltipSpec::new(name.clone());
        let mut tile = Tile::new(name.clone());
        if let Some(reason) = reason {
            tooltip = tooltip.disabled_text(crate::i18n::fmt(tl!("{name} (not available: {reason})"), &[("name", &name), ("reason", &reason)]));
            tile = tile.enabled(false).description(reason);
        }
        tile.tooltip(tooltip).thumb(ThumbAspect::SQUARE, move |cx, rect| {
            if let Some(texture) = &texture {
                cx.picture(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), 0.0);
            }
            if refused {
                // More than colour: a veil in the surface's colour and a line from corner to corner.
                let tokens = crate::theme::Tokens::get(cx.painter.ctx());
                cx.painter.rect_filled(rect, 0.0, tokens.dock.gamma_multiply(0.6));
                cx.painter.line_segment([rect.left_bottom(), rect.right_top()], egui::Stroke::new(1.5, tokens.text));
            }
        })
    });
    for event in shown.events {
        let (group, open) = match event {
            GridEvent::GroupOpen { group, open } => (group, Some(open)),
            GridEvent::GroupPicked { group, .. } => (group, None),
            _ => continue,
        };
        if let Some(key) = GROUP_CLOSED.get(group) {
            let closed = saved_value::<bool>(&ctx, key);
            // A click anywhere on the header toggles the group; the disclosure and the keys ask for a state.
            set_saved_value(&ctx, key, open.map_or(!closed, |open| !open));
            ctx.request_repaint();
        }
    }
    for event in shown.response.events {
        let CollectionEvent::Activate(key) = event else { continue };
        let Some(preset) = PRESETS.get(key) else { continue };
        if reasons.get(key).is_some_and(Option::is_some) {
            continue;
        }
        match app.run(APPLY, json!({"preset": preset.id})) {
            // The group lands in the Layers panel, away from the focus: a screen reader hears it.
            Ok(_) => announce(&ctx, crate::i18n::fmt(tl!("Preset {name} applied."), &[("name", &tile_name(preset))]), Politeness::Polite),
            Err(err) => {
                app.ui.status = err;
                app.ui.status_error = true;
            }
        }
    }
}

#[cfg(test)]
#[path = "adjustment_presets_tab_tests.rs"]
mod adjustment_presets_tab_tests;
