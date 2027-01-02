//! The Channels panel (tab of the Layers card): composite, colour, layer-mask, alpha / spot and
//! Quick Mask rows over the framework's `ChannelsPanel`. Every action is an engine command
//! (`channel.*`, `select.loadSelection`, `select.saveSelection`, …); the targeted channel and the
//! eyes live in the engine's `DocState::channel_view`, so agents see the same state through
//! `inspect`. The panel reports `ChannelsEvent`s; [`apply`] is the one map from an event to its command.

use egui::RichText;
use photocraft_engine::channel_cmds::{self, ChannelTarget};
use serde_json::{Value, json};

// PLAN: assumed paths of the framework items (imaging channels, keymap, ui contract and runtime).
use craft::behavior::geometry::SelectionOperation;
use craft::imaging::ui::channels::{self as channels, ChannelKind, ChannelRow, ChannelsCommands, ChannelsEvent, ChannelsFooterButton, ChannelsPanel};
use craft::keymap::Mods;
use craft::ui::contract::{CommandSet, SweepStep};
use craft::ui::menu::PanelRow;
use craft::ui::primitives::textures::{ThumbnailOptions, Thumbnails};
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Env;

use crate::PhotocraftApp;
use crate::app::thumbs::ChannelThumbs;
use crate::theme::Tokens;

/// One row of the panel: its key, its thumbnail's key and the key of its events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Row {
    Composite,
    Color(usize),
    Alpha(usize),
    QuickMask,
    /// The selected layer's mask: a temporary channel, listed while the layer is selected.
    LayerMask,
}

impl Row {
    /// The channel reference the engine commands take.
    fn reference(self) -> Value {
        match self {
            Row::Composite => json!("composite"),
            Row::Color(k) => json!({ "color": k }),
            Row::Alpha(i) => json!(i),
            Row::QuickMask => json!("quickMask"),
            Row::LayerMask => json!("mask"),
        }
    }

    /// The `channel.target` reference a click records: a colour row by the mode's colour name,
    /// which a recorded action can save as Photoshop's component select (an index can't be).
    fn target_reference(self, mode: photocraft_doc::ColorMode) -> Value {
        let names = channel_cmds::color_names(mode);
        match self {
            Row::QuickMask => json!("composite"),
            Row::Color(k) if names.len() > 1 => names.get(k).map_or_else(|| self.reference(), |name| json!({ "color": name.to_ascii_lowercase() })),
            _ => self.reference(),
        }
    }
}

struct RowPresentationContext<'a> {
    doc: &'a photocraft_doc::Document,
    view: &'a photocraft_engine::channel_cmds::ChannelView,
    mode: photocraft_doc::ColorMode,
    colors: usize,
    gray_view: bool,
    quick: bool,
    mask_targeted: bool,
    masked: Option<&'a photocraft_doc::Layer>,
    /// The alpha channel targeted together with the colour channels (#28560).
    joint_alpha: Option<usize>,
}

struct RowPresentation {
    name: String,
    visible: bool,
    selected: bool,
}

/// What clicking `row`'s eye asks for.
fn eye_action(row: Row, visible: bool, gray_view: bool, layer_id: Option<u64>) -> (String, Value) {
    let view_cmd = photocraft_engine::mask_view_cmds::ID.to_string();
    match row {
        // The mask's eye: the overlay on, or the mask view off.
        Row::LayerMask => (view_cmd, json!({ "layer": layer_id, "mode": if visible { "off" } else { "overlay" } })),
        // Showing the composite again over a gray mask view keeps the mask as an overlay.
        Row::Composite if gray_view => (view_cmd, json!({ "layer": layer_id, "mode": "overlay" })),
        _ => ("channel.setVisible".into(), json!({ "channel": row.reference(), "visible": !visible })),
    }
}

fn row_presentation(row: Row, context: &RowPresentationContext<'_>, mask_visible: bool) -> RowPresentation {
    let (name, visible, selected) = match row {
        Row::Composite => (
            channel_cmds::duotone_channel_name(context.doc).unwrap_or(channel_cmds::composite_name(context.mode)).to_string(),
            context.view.visible_colors(context.colors) == context.colors && !context.gray_view,
            context.view.target == ChannelTarget::Composite && !context.quick && !context.mask_targeted,
        ),
        Row::Color(k) => (
            channel_cmds::duotone_channel_name(context.doc).unwrap_or(channel_cmds::color_names(context.mode)[k]).to_string(),
            context.view.color_visible(k) && !context.gray_view,
            (context.view.target == ChannelTarget::Composite && !context.quick && !context.mask_targeted)
                || context.view.color_selection(context.colors).is_some_and(|c| c.contains(k)),
        ),
        Row::Alpha(i) => {
            let channel = &context.doc.channels[i];
            // The engine's real target: one row, or every ink while a Multichannel document has all
            // its inks targeted, as the colour rows are while the composite is (#19850).
            let targeted = context.view.target == ChannelTarget::Alpha(i)
                || context.joint_alpha == Some(i)
                || (context.view.all_inks && !context.quick && channel.spot.is_some());
            (channel.name.clone(), context.view.alpha_shown(i), targeted)
        }
        Row::QuickMask => ("Quick Mask".to_string(), !context.view.quick_mask_hidden, context.view.quick_mask_targeted(context.doc)),
        Row::LayerMask => (context.masked.map_or_else(String::new, mask_row_name), mask_visible, context.mask_targeted),
    };
    RowPresentation { name, visible, selected }
}

/// The framework's Color Indicates setting for the document's.
fn indicates(setting: photocraft_doc::ColorIndicates) -> channels::ColorIndicates {
    match setting {
        photocraft_doc::ColorIndicates::MaskedAreas => channels::ColorIndicates::MaskedAreas,
        photocraft_doc::ColorIndicates::SelectedAreas => channels::ColorIndicates::SelectedAreas,
    }
}

/// The kind the framework panel shows `row` as.
fn row_kind(row: Row, context: &RowPresentationContext<'_>) -> ChannelKind {
    match row {
        Row::Composite => ChannelKind::Composite,
        Row::Color(_) => ChannelKind::Color,
        Row::Alpha(i) => {
            let channel = &context.doc.channels[i];
            match channel.spot {
                Some((ink, _)) => {
                    let c = ink.to_rgb().map(|v| v.clamp(0.0, 1.0));
                    ChannelKind::Spot(craft::theme::Srgba::rgb(c[0], c[1], c[2]))
                }
                None => ChannelKind::Alpha(indicates(channel.indicates)),
            }
        }
        Row::QuickMask => ChannelKind::QuickMask(context.doc.quick_mask.as_ref().map_or_else(Default::default, |mask| indicates(mask.indicates))),
        Row::LayerMask => ChannelKind::LayerMask(context.masked.and_then(|layer| layer.mask.as_ref()).is_none_or(|mask| mask.enabled)),
    }
}

/// The ⌥-click mask view of the active document: gray shows the mask alone (#196).
fn gray_view(st: &photocraft_engine::DocState) -> bool {
    photocraft_engine::mask_view_cmds::current(st).map(|v| v.mode) == Some(photocraft_engine::mask_view_cmds::MaskViewMode::Gray)
}

/// The rows of the active document in display order: Composite (not in Multichannel), the colour channels when
/// there is more than one, the active layer's mask, the alpha and spot channels, Quick Mask. Empty without a document.
pub(crate) fn rows(app: &PhotocraftApp) -> Vec<ChannelRow<Row>> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let doc = &st.doc;
    let view = &st.channel_view;
    let mask_view = photocraft_engine::mask_view_cmds::current(st).map(|v| v.mode);
    let mode = channel_cmds::display_mode(doc);
    let colors = doc.pixel_format().mode.color_channels();
    let quick = doc.quick_mask.is_some();
    let masked = st.active_layer.and_then(|id| doc.layer(id)).filter(|l| l.mask.is_some());
    // The Quick Mask row can be listed and inactive: the composite then means the layers (#28363).
    let quick_active = view.quick_mask_takes_composite(doc);
    let mask_targeted = mask_row_targeted(masked.is_some(), app.ui.mask_target, view.target, quick_active);
    let context = RowPresentationContext {
        doc,
        view,
        mode,
        colors,
        gray_view: gray_view(st),
        quick: quick_active,
        mask_targeted,
        masked,
        joint_alpha: channel_cmds::joint_alpha(st),
    };
    // Multichannel images are their ink channels only (no composite or colour rows).
    let multichannel = doc.mode == photocraft_doc::ColorMode::Multichannel;
    let mut keys = if multichannel { Vec::new() } else { vec![Row::Composite] };
    let names = channel_cmds::color_names(mode);
    if names.len() > 1 && !multichannel {
        keys.extend((0..names.len()).map(Row::Color));
    }
    if masked.is_some() {
        keys.push(Row::LayerMask);
    }
    keys.extend((0..doc.channels.len()).map(Row::Alpha));
    if quick {
        keys.push(Row::QuickMask);
    }
    keys.into_iter()
        .map(|key| {
            let RowPresentation { name, visible, selected } = row_presentation(key, &context, mask_view.is_some());
            // Built-in names are translated; alpha and spot names and "{layer} Mask" stay verbatim.
            let name = match key {
                Row::Composite | Row::Color(_) | Row::QuickMask => tl!(&name).to_owned(),
                Row::Alpha(_) | Row::LayerMask => name,
            };
            let mut row = ChannelRow::new(key, row_kind(key, &context), name);
            row.visible = visible;
            row.targeted = selected;
            // In Quick Mask the footer greys Save Selection and lets Delete leave Quick Mask (#19852).
            row.quick_mask_footer = key == Row::QuickMask;
            // `channel.delete` refuses the only channel of a Multichannel document, so the trash is greyed for it (#28412).
            row.refuse_footer_delete = multichannel && doc.channels.len() == 1 && matches!(key, Row::Alpha(_));
            // In an RGB document without alpha channels the Quick Mask row shows the number after the colour rows,
            // Ctrl+6 (#17800). Other modes and alpha channels before it were not measured: no number there.
            if key == Row::QuickMask && doc.mode == photocraft_doc::ColorMode::Rgb && doc.channels.is_empty() {
                row.shortcut_number = u8::try_from(3 + names.len()).ok();
            }
            row
        })
        .collect()
}

/// With Use Legacy Channel Shortcuts on, the key column shows the legacy keys (#18436): RGB `Ctrl+~`, Red `Ctrl+1` …,
/// Alpha 1 `Ctrl+4`; Grayscale Gray `Ctrl+1`, Alpha 1 `Ctrl+2`. `None` while the default keys apply.
pub(crate) fn legacy_shortcut_labels(app: &PhotocraftApp, rows: &[ChannelRow<Row>]) -> Option<Vec<Option<String>>> {
    let layout = crate::shortcut_dispatch::legacy_channel_layout(app)?;
    // Gray, the composite row, also counts as slot 3 (`channel_cmds::numbers_single_row_from_3`).
    let colors = rows.iter().filter(|row| matches!(row.key, Row::Color(_))).count().max(1);
    let label = |row: &ChannelRow<Row>| {
        let slot = match row.key {
            Row::Composite => 2,
            Row::Color(k) => 3 + k,
            Row::Alpha(i) => 3 + colors + i,
            Row::QuickMask | Row::LayerMask => return None,
        };
        channel_chord_text(&photocraft_engine::prefs::legacy_channel_key(layout, slot)?)
    };
    Some(rows.iter().map(label).collect())
}

/// The key column: each channel row's key, and on the layer mask's row the key that shows the mask as an
/// overlay (`\` unless the user changed it). The mask row takes no number, so the rows after it keep theirs.
fn shortcut_labels(app: &PhotocraftApp, rows: &[ChannelRow<Row>]) -> Option<Vec<Option<String>>> {
    let mut labels = channel_key_labels(app, rows)?;
    for (row, label) in rows.iter().zip(&mut labels) {
        if row.key == Row::LayerMask {
            *label = crate::shortcuts::shortcut_label(app, photocraft_engine::mask_view_cmds::OVERLAY_ID);
        }
    }
    Some(labels)
}

/// The channel keys of `rows`: the legacy keys when they apply, else numbers in row order up to the last bound
/// digit. The composite is 2; Multichannel has no composite row, so its inks start at 3, and so does the one colour
/// row of a Grayscale or Indexed document (#27556).
fn channel_key_labels(app: &PhotocraftApp, rows: &[ChannelRow<Row>]) -> Option<Vec<Option<String>>> {
    let doc = &app.session.active()?.doc;
    let multichannel = channel_cmds::uses_multichannel_shortcuts(doc);
    if !multichannel && let Some(labels) = legacy_shortcut_labels(app, rows) {
        return Some(labels);
    }
    let mut slots = if multichannel || channel_cmds::numbers_single_row_from_3(doc) { 3..=9 } else { 2..=9 };
    let label = |row: &ChannelRow<Row>| {
        let number = match row.key {
            Row::LayerMask => None,
            // Outside Multichannel the row itself says whether Quick Mask has a number.
            Row::QuickMask if !multichannel => row.shortcut_number,
            Row::Composite | Row::Color(_) | Row::Alpha(_) | Row::QuickMask => slots.next(),
        };
        channel_chord_text(&number?.to_string())
    };
    Some(rows.iter().map(label).collect())
}

/// The chord text of the channel key `key` (a digit or `` ` ``) on this platform. The reference application
/// names the key left of 1 by its shifted glyph: `Ctrl+~`.
fn channel_chord_text(key: &str) -> Option<String> {
    let chord = craft::keymap::Chord::new(Mods::CMD, craft::keymap::Key::parse(key)?).display(craft::keymap::Platform::current());
    match key {
        "`" => chord.strip_suffix('`').map(|mods| format!("{mods}~")),
        _ => Some(chord),
    }
}

/// The layer whose mask the temporary mask row shows.
fn masked_layer(app: &PhotocraftApp) -> Option<u64> {
    let st = app.session.active()?;
    st.active_layer.and_then(|id| st.doc.layer(id)).filter(|l| l.mask.is_some()).map(|l| l.id.0)
}

/// Where the Rename Channel… command leaves the row (an `Option<Row>`) whose rename field the next pass opens.
fn rename_request() -> egui::Id {
    egui::Id::unique("photocraft.channels.rename")
}

/// What the last pass that showed the rows had.
#[derive(Clone)]
struct Shown {
    document: photocraft_doc::DocId,
    /// The active row.
    active: Option<Row>,
    /// The names of the alpha and spot channels, in order.
    channels: Vec<String>,
}

impl Shown {
    /// The name of the active alpha or spot channel.
    fn active_name(&self) -> Option<&String> {
        match self.active {
            Some(Row::Alpha(i)) => self.channels.get(i),
            _ => None,
        }
    }
}

/// The row to scroll into view in this pass: the active one, when another channel became active since the panel last
/// showed this document (a new channel, a channel key, a command). A switch of document leaves the list where it is,
/// and so does an active channel that stays the same, so the user can scroll away from it.
fn reveal(ctx: &egui::Context, st: &photocraft_engine::DocState, rows: &[ChannelRow<Row>]) -> Option<Row> {
    let now = Shown {
        document: st.doc.id,
        active: channels::targeted_row(rows).map(|row| row.key),
        channels: st.doc.channels.iter().map(|channel| channel.name.clone()).collect(),
    };
    let slot = egui::Id::unique("photocraft.channels.shown");
    let before = ctx.data_mut(|d| {
        let before = d.get_temp::<Shown>(slot);
        d.insert_temp(slot, now.clone());
        before
    });
    let Some(before) = before else { return now.active };
    if before.document != now.document || before.active == now.active {
        return None;
    }
    let count = |shown: &Shown, name: &String| shown.channels.iter().filter(|other| *other == name).count();
    // Deleting the active channel falls back to the composite: the list does not jump to it. The channel that went must
    // be the active one (its name occurs less often now), not another one deleted before the composite was targeted.
    let deleted = st.channel_view.target == ChannelTarget::Composite && before.active_name().is_some_and(|name| count(&now, name) < count(&before, name));
    // Rows are named by their index, so a move or a deleted channel above gives the same active channel another row.
    // Channels have no id, and two can share a name: the name tells the channel only while it is the only one of that
    // name and no channel was added or renamed.
    let only = |shown: &Shown, name: &String| count(shown, name) == 1;
    let renumbered = now.channels != before.channels
        && now.channels.iter().all(|name| before.channels.contains(name))
        && now.active_name().is_some_and(|name| before.active_name() == Some(name) && only(&before, name) && only(&now, name));
    if deleted || renumbered { None } else { now.active }
}

/// The current index for an original alpha index in a Delete batch, or `None` when that original channel was
/// already successfully removed in this pass. A refused deletion is not recorded, so a repeat still tries.
fn remapped_delete(original: usize, deleted: &[usize]) -> Option<usize> {
    if deleted.contains(&original) {
        return None;
    }
    Some(original - deleted.iter().filter(|&&gone| gone < original).count())
}

/// The Channels panel body.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    if app.session.active().is_none() {
        let t = Tokens::get(&ctx);
        ui.add_space(6.0);
        ui.label(RichText::new(tl!("No document")).color(t.text_faint));
        return;
    }
    let rows = rows(app);
    let thumbnails = Thumbnails::<Row>::in_context(&ctx, "photocraft.channels", ThumbnailOptions::new());
    let rename = ctx.data_mut(|d| d.remove_temp::<Option<Row>>(rename_request())).flatten();
    let events = {
        let Some(st) = app.session.active() else { return };
        let source = ChannelThumbs::new(app, st);
        // A Multichannel document's inks are its image, not extra spot plates: their names are upright, like alpha
        // channel names (#19850). Spot channels of other modes stay italic.
        let upright_inks = st.doc.mode == photocraft_doc::ColorMode::Multichannel;
        let mut panel = ChannelsPanel::new(&rows).thumbnails(&thumbnails, &source).upright_spot_labels(upright_inks);
        if let Some(labels) = shortcut_labels(app, &rows) {
            panel = panel.shortcut_labels(labels);
        }
        if let Some(key) = rename {
            panel = panel.start_rename(key);
        }
        // The dock also runs the body to measure it: only the pass that shows the rows can scroll them.
        if super::region_versions::real_pass(ui)
            && let Some(key) = reveal(&ctx, st, &rows)
        {
            panel = panel.reveal(key);
        }
        panel.show(ui).events
    };
    // A Delete batch from one key press carries every active row's index from before the first deletion. Each
    // successful alpha deletion shifts the rows below it, so remap later alpha Deletes in this batch by the
    // deletions already made; a deletion the engine refuses (its last-channel guard) shifts nothing.
    let mut deleted: Vec<usize> = Vec::new();
    for event in events {
        let original = match &event {
            ChannelsEvent::Command { command: ChannelsCommands::Delete, key: Some(Row::Alpha(index)), .. } => Some(*index),
            _ => None,
        };
        let Some(original) = original else {
            apply(app, &ctx, event);
            continue;
        };
        let Some(adjusted) = remapped_delete(original, &deleted) else {
            // Already removed this pass: a repeat of the same original index (keyboard Delete plus a context-menu
            // Delete for the same row) must not resolve to the channel that shifted into its place.
            continue;
        };
        let before = app.session.active().map_or(0, |st| st.doc.channels.len());
        run_command(app, &ctx, ChannelsCommands::Delete, Some(Row::Alpha(adjusted)));
        if app.session.active().is_some_and(|st| st.doc.channels.len() < before) {
            deleted.push(original);
        }
    }
}

/// Runs the engine command of `event`. `ctx` serves the commands that ask first (`menus::invoke`).
// PLAN: the sheet's `apply(app, event)` has no context; `menus::invoke` needs one, so it is a parameter.
pub(crate) fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, event: ChannelsEvent<Row>) {
    match event {
        ChannelsEvent::Target { key, extend, .. } => target(app, key, extend),
        ChannelsEvent::Visibility(step) => {
            let edit = match step {
                SweepStep::Flip(e) | SweepStep::ShowOnly(e) | SweepStep::Restore(e) | SweepStep::UndoShowOnly(e) => e,
                _ => return,
            };
            apply_visibility(app, edit.key, edit.on);
        }
        ChannelsEvent::LoadSelection { key, operation, .. } => {
            load_selection(app, key, operation);
        }
        ChannelsEvent::Rename { key: Row::Alpha(index), text, .. } => {
            let _ = app.run("channel.rename", json!({ "channel": index, "name": text }));
        }
        ChannelsEvent::Options(key) => open_options(app, key),
        ChannelsEvent::Reorder(edit) => reorder(app, edit),
        ChannelsEvent::Footer { button, rows, mods, .. } => apply_footer(app, ctx, button, &rows, mods),
        ChannelsEvent::FooterDrop { button, rows, .. } => apply_footer_drop(app, button, &rows),
        ChannelsEvent::Command { command, key, .. } => run_command(app, ctx, command, key),
        _ => {}
    }
}

/// An eye set to `on`: the engine command takes the value the eye had before.
// PLAN: `ChannelsEvent` variants are `#[non_exhaustive]`, so tests cannot build them; the event arms delegate to these functions.
fn apply_visibility(app: &mut PhotocraftApp, key: Row, on: bool) {
    let Some(st) = app.session.active() else { return };
    let (cmd, params) = eye_action(key, !on, gray_view(st), masked_layer(app));
    let _ = app.run(&cmd, params);
}

/// Loads `key`'s channel as a selection, combined with the current one by `operation`.
fn load_selection(app: &mut PhotocraftApp, key: Row, operation: SelectionOperation) {
    let params = match key {
        Row::LayerMask => json!({ "channel": "mask", "layer": masked_layer(app), "operation": operation.name() }),
        _ => json!({ "channel": key.reference(), "operation": operation.name() }),
    };
    run_load(app, params);
}

/// A footer click. `rows` is the targeted row's key (empty without rows). Alt on New and on Save Selection asks for
/// the channel's options first; Shift and Alt on Load Selection add, subtract and intersect, as on a row's thumbnail.
fn apply_footer(app: &mut PhotocraftApp, ctx: &egui::Context, button: ChannelsFooterButton, rows: &[Row], mods: Mods) {
    match button {
        ChannelsFooterButton::New if mods == Mods::CMD => {
            let spot = CommandRef::from(ChannelsCommands::NewSpotChannel);
            if command_states(app).iter().any(|(key, state)| *key == spot && state.is_enabled()) {
                let _ = crate::channel_options_ui::open_new_spot(app);
            }
        }
        ChannelsFooterButton::New if mods.alt => {
            let asked = crate::menus::invoke(app, ctx, "channel.new", json!({}));
            report(app, asked)
        }
        ChannelsFooterButton::New => {
            let _ = app.run("channel.new", crate::channel_options_ui::last_new_channel_params(ctx));
        }
        ChannelsFooterButton::SaveSelection if mods.alt => {
            let asked = crate::channel_options_ui::open_save_selection(app);
            report(app, asked)
        }
        ChannelsFooterButton::SaveSelection => {
            let _ = app.run("select.saveSelection", json!({}));
        }
        ChannelsFooterButton::LoadSelection => {
            if let Some(&key) = rows.first() {
                load_selection(app, key, SelectionOperation::from_mods(mods));
            }
        }
        ChannelsFooterButton::Delete => apply_footer_drop(app, button, rows),
        _ => {}
    }
}

/// A row dropped on a footer button (or the button acting on the targeted row): the first of `rows` is acted on.
fn apply_footer_drop(app: &mut PhotocraftApp, button: ChannelsFooterButton, rows: &[Row]) {
    if let Some(&key) = rows.first() {
        run_drop(app, key, button);
    }
}

fn report<T>(app: &mut PhotocraftApp, result: Result<T, String>) {
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// A click on a row targets its channel; the mask row targets the layer mask, the composite and colour rows the pixels.
fn target(app: &mut PhotocraftApp, key: Row, extend: bool) {
    let Some((mode, quick_inactive)) = app.session.active().map(|st| (st.doc.pixel_format().mode, st.channel_view.quick_mask_inactive)) else { return };
    if key == Row::QuickMask && quick_inactive {
        // The composite reference would keep the colour channels active.
        let _ = app.run("channel.target", json!({ "channel": key.reference() }));
    } else if key == Row::LayerMask {
        let _ = app.run("channel.target", json!({ "channel": "mask" }));
        app.ui.mask_target = true;
    } else {
        if matches!(key, Row::Composite | Row::Color(_)) {
            app.ui.mask_target = false;
        }
        // Where the engine cannot combine the row with the targeted ones, the last click wins.
        let clicked = match key {
            Row::Composite => Some(ChannelTarget::Composite),
            Row::Color(k) => Some(ChannelTarget::Color(k)),
            Row::Alpha(i) => Some(ChannelTarget::Alpha(i)),
            Row::QuickMask | Row::LayerMask => None,
        };
        let extend = extend && clicked.zip(app.session.active()).is_some_and(|(t, st)| channel_cmds::can_extend_target(st, t));
        let _ = app.run("channel.target", json!({ "channel": key.target_reference(mode), "extend": extend }));
    }
    app.sync_mask_targets();
}

fn open_options(app: &mut PhotocraftApp, key: Row) {
    let _ = crate::channel_options_ui::open(app, &key.reference());
}

/// An alpha or spot row moved. `to` of the event counts the rows that remain once the moved row is out, over every
/// row of the panel; `channel.move` counts alpha and spot channels only, so it is the number of moving rows among
/// the first `to` remaining rows.
fn reorder(app: &mut PhotocraftApp, edit: craft::behavior::value::EditEvent<craft::ui::contract::ReorderMove<Row>>) {
    use craft::behavior::value::EditEvent;
    let mv = match edit {
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => after,
        _ => return,
    };
    let Row::Alpha(from) = mv.key else { return };
    let rows = rows(app);
    let to = rows.iter().filter(|r| !mv.keys.contains(&r.key)).take(mv.to).filter(|r| r.kind.moves()).count();
    if to != from {
        let _ = app.run("channel.move", json!({ "channel": from, "to": to }));
    }
}

/// What dropping `row` (named `name`) on a footer button does, as in Photoshop; `None` where
/// Photoshop does nothing either (colour channels can't be deleted here). `mask_layer` is the
/// layer whose mask the temporary mask row shows.
fn drop_action(row: Row, mask_layer: Option<u64>, on: ChannelsFooterButton) -> Option<(String, Value)> {
    match (on, row) {
        (ChannelsFooterButton::Delete, Row::Alpha(i)) => Some(("channel.delete".into(), json!({ "channel": i }))),
        // `PhotocraftApp::run` asks "Apply mask to layer before removing?", like dropping the mask's Layers thumbnail.
        (ChannelsFooterButton::Delete, Row::LayerMask) => {
            Some(crate::mask_trash_prompt::drop_action(mask_layer?, crate::mask_thumbs_ui::MaskKind::Pixel, false))
        }
        // Delete on the Quick Mask row leaves Quick Mask, as the Quick Mask button does (#19852).
        (ChannelsFooterButton::Delete, Row::QuickMask) => Some(("select.editInQuickMaskMode".into(), json!({ "on": false }))),
        (ChannelsFooterButton::Delete, _) => None,
        // The engine names a mask's copy after its layer and numbers it ("Layer 1 Mask copy", then "… copy 2", #29522).
        (ChannelsFooterButton::New, Row::LayerMask) => Some(("channel.duplicate".into(), json!({ "channel": "mask" }))),
        (ChannelsFooterButton::New, _) => Some(("channel.duplicate".into(), json!({ "channel": row.reference() }))),
        (ChannelsFooterButton::LoadSelection, Row::LayerMask) => Some(("select.loadSelection".into(), json!({ "channel": "mask", "layer": mask_layer? }))),
        (ChannelsFooterButton::LoadSelection, _) => Some(("select.loadSelection".into(), json!({ "channel": row.reference() }))),
        _ => None,
    }
}

/// Loads a channel as a selection and warns when no pixel ends up more than half selected, as the channel keys do
/// (#29168). A background load warns when it lands, if its document is still the one shown (`jobs_ui`).
fn run_load(app: &mut PhotocraftApp, params: Value) {
    let Ok(reply) = app.run("select.loadSelection", params) else { return };
    match crate::jobs_ui::pending_job(&reply) {
        Some(job) => app.jobs.panel_channel_loads.push(job),
        None => crate::shortcut_dispatch::warn_weak_load(app, &reply),
    }
}

/// Runs what `button` does to `key`: a footer click on the targeted row, or the row dropped on it.
fn run_drop(app: &mut PhotocraftApp, key: Row, button: ChannelsFooterButton) {
    if let Some((cmd, params)) = drop_action(key, masked_layer(app), button) {
        if button == ChannelsFooterButton::LoadSelection {
            return run_load(app, params);
        }
        // Leaving Quick Mask goes where the Quick Mask button goes, so an empty mask warns "No pixels are selected.".
        let _ = if cmd == super::QUICK_MASK { super::run_quick_mask(app, params) } else { app.run(&cmd, params) };
    }
}

/// Runs a command of the set on `key`, the row it was opened on (the targeted row for the panel menu).
fn run_command(app: &mut PhotocraftApp, ctx: &egui::Context, command: ChannelsCommands, key: Option<Row>) {
    // New Channel… and Merge Channels… ask first.
    match command {
        ChannelsCommands::NewChannel => {
            let asked = crate::menus::invoke(app, ctx, "channel.new", json!({}));
            return report(app, asked);
        }
        ChannelsCommands::MergeChannels => {
            let asked = crate::menus::invoke(app, ctx, "channel.merge", json!({}));
            return report(app, asked);
        }
        ChannelsCommands::NewSpotChannel => {
            let _ = crate::channel_options_ui::open_new_spot(app);
            return;
        }
        ChannelsCommands::SplitChannels => {
            let _ = app.run("channel.split", json!({}));
            return;
        }
        ChannelsCommands::SaveSelection => {
            let _ = app.run("select.saveSelection", json!({}));
            return;
        }
        ChannelsCommands::ExitQuickMask => {
            let _ = super::run_quick_mask(app, json!({ "on": false }));
            return;
        }
        _ => {}
    }
    let Some(key) = key else { return };
    if let Some(preset) = command.overlay_color() {
        let [r, g, b] = preset.rgb();
        let _ = app.run("channel.options", json!({ "channel": key.reference(), "color": format!("#{r:02x}{g:02x}{b:02x}") }));
        return;
    }
    if let Some(opacity) = command.overlay_opacity() {
        let _ = app.run("channel.options", json!({ "channel": key.reference(), "opacity": opacity }));
        return;
    }
    match command {
        ChannelsCommands::Duplicate => run_drop(app, key, ChannelsFooterButton::New),
        ChannelsCommands::Delete => run_drop(app, key, ChannelsFooterButton::Delete),
        ChannelsCommands::LoadSelection => run_drop(app, key, ChannelsFooterButton::LoadSelection),
        ChannelsCommands::ChannelOptions => open_options(app, key),
        ChannelsCommands::MergeSpot => {
            if let Row::Alpha(i) = key {
                // Asks "Flatten layers?" first when there are layers to flatten (#27563).
                crate::dialogs::merge_spot_prompt::merge_or_ask(app, i);
            }
        }
        ChannelsCommands::ConvertToAlpha => {
            if let Row::Alpha(i) = key {
                let _ = app.run("channel.options", json!({ "channel": i, "indicates": "masked" }));
            }
        }
        ChannelsCommands::ColorIndicatesMasked => {
            let _ = app.run("channel.options", json!({ "channel": key.reference(), "indicates": "masked" }));
        }
        ChannelsCommands::ColorIndicatesSelected => {
            let _ = app.run("channel.options", json!({ "channel": key.reference(), "indicates": "selected" }));
        }
        ChannelsCommands::ToggleLayerMask => {
            let _ = app.run("layer.layerMask.enabled", json!({}));
        }
        ChannelsCommands::DeleteLayerMask => {
            let _ = app.run("layer.layerMask.delete", json!({}));
        }
        // Moving runs through the reorder event.
        _ => {}
    }
}

/// Whether the selected layer's mask row is the one shown targeted: the layer has a mask, and it
/// (not the composite) is what painting edits, outside Quick Mask.
fn mask_row_targeted(has_mask: bool, mask_target: bool, target: ChannelTarget, quick: bool) -> bool {
    has_mask && (mask_target || target == ChannelTarget::LayerMask) && matches!(target, ChannelTarget::Composite | ChannelTarget::LayerMask) && !quick
}

/// The layer mask row's name, "<layer> Mask", as Photoshop lists it.
fn mask_row_name(layer: &photocraft_doc::Layer) -> String {
    format!("{} Mask", layer.name)
}

/// The Channels entries of the panel menu: Photoshop's fixed list.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    channels::panel_rows()
}

/// [`panel_rows`] as the open menu shows them: with the Quick Mask row targeted, Channel Options… reads Quick Mask
/// Options…, the dialog it opens there (#28366). The panel publishes its own command states, so the row carries the label.
pub(super) fn shown_panel_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let mut rows = panel_rows(app);
    let quick_mask = channels::targeted_row(&self::rows(app)).is_some_and(|row| matches!(row.kind, ChannelKind::QuickMask(_)));
    let options = CommandRef::from(ChannelsCommands::ChannelOptions);
    if quick_mask && let Some(row) = rows.iter_mut().find(|row| matches!(row, PanelRow::Command(command) if *command == options)) {
        let label = Env::of_root(app.ctx()).words::<channels::ChannelsWords>().quick_mask_options.clone();
        *row = PanelRow::Labelled(label, options);
    }
    rows
}

/// The state of each command of the set: the framework's rule over the rows, with engine
/// preconditions for New Channel…, New Spot Channel…, Merge Spot Channel and Merge Channels….
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let merge = crate::menus::is_enabled(app, "channel.merge");
    let rows = rows(app);
    // A composite of several colour channels, or several targeted rows, have nothing to duplicate; the gray composite
    // is its one channel.
    let composite_of_several = channels::targeted_row(&rows).is_some_and(|row| row.kind == ChannelKind::Composite)
        && app.session.active().is_some_and(|st| st.doc.pixel_format().mode.color_channels() > 1);
    let several_targeted = rows.iter().filter(|row| row.targeted).count() > 1;
    channels::states(&rows)
        .into_iter()
        .map(|(command, state)| {
            let state = match command {
                ChannelsCommands::NewChannel => CommandState::new().enabled(app.session.is_enabled(crate::channel_options_ui::NEW_CHANNEL)),
                ChannelsCommands::NewSpotChannel => CommandState::new().enabled(app.session.is_enabled(crate::channel_options_ui::NEW_SPOT)),
                ChannelsCommands::MergeSpot if !app.session.is_enabled("channel.mergeSpot") => CommandState::new().enabled(false),
                ChannelsCommands::MergeChannels => CommandState::new().enabled(merge),
                ChannelsCommands::Duplicate if composite_of_several || several_targeted => CommandState::new().enabled(false),
                _ => state,
            };
            (CommandRef::from(command), state)
        })
        .collect()
}

/// What [`command_states`] reads: the rules (the active document and its channel view among them) and the mask target.
#[derive(craft::ui::contract::MemoProps)]
struct StatesFacts<'a> {
    rules: crate::menus::facts::RuleFacts<'a>,
    mask_target: bool,
}

/// [`command_states`], derived from [`StatesFacts`].
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = StatesFacts { rules: crate::menus::facts::RuleFacts::of(app), mask_target: app.ui.mask_target };
    crate::app::framework::derived_states(app, name, &facts, || command_states(app))
}

/// Runs a fired command of the Channels set; false for another set's command.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(command) = ChannelsCommands::from_ref(command) else { return false };
    // The panel opens the rename field itself, so the command has no event: leave the request for the next pass.
    if command == ChannelsCommands::RenameChannel {
        let rows = rows(app);
        if let Some(row) = channels::targeted_row(&rows).filter(|r| r.kind.renames()) {
            ctx.data_mut(|d| d.insert_temp(rename_request(), Some(row.key)));
        }
        return true;
    }
    let mods = craft::ui::runtime::pointer::mods(ctx);
    if let Some(event) = command.event(&rows(app), mods) {
        apply(app, ctx, event);
    }
    true
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "merge_spot_confirm_tests.rs"]
mod merge_spot_confirm_tests;

#[cfg(test)]
#[path = "channels_legacy_keys_tests.rs"]
mod channels_legacy_keys_tests;

#[cfg(test)]
#[path = "channels_indexed_rows_tests.rs"]
mod channels_indexed_rows_tests;

#[cfg(test)]
#[path = "channels_reveal_tests.rs"]
mod channels_reveal_tests;

#[cfg(test)]
#[path = "channels_multichannel_rows_tests.rs"]
mod channels_multichannel_rows_tests;

#[cfg(test)]
#[path = "channels_multichannel_thumbnail_tests.rs"]
mod channels_multichannel_thumbnail_tests;

#[cfg(test)]
#[path = "new_channel_last_choice_tests.rs"]
mod new_channel_last_choice_tests;

#[cfg(test)]
#[path = "channels_footer_modifiers_tests.rs"]
mod channels_footer_modifiers_tests;

#[cfg(test)]
#[path = "new_spot_ctrl_click_tests.rs"]
mod new_spot_ctrl_click_tests;

#[cfg(test)]
#[path = "channels_quick_mask_footer_tests.rs"]
mod channels_quick_mask_footer_tests;

#[cfg(test)]
#[path = "channels_quick_mask_options_label_tests.rs"]
mod channels_quick_mask_options_label_tests;

#[cfg(test)]
#[path = "channels_quick_mask_delete_key_tests.rs"]
mod channels_quick_mask_delete_key_tests;

#[cfg(test)]
#[path = "channels_quick_mask_menu_delete_tests.rs"]
mod channels_quick_mask_menu_delete_tests;

#[cfg(test)]
#[path = "channels_quick_mask_shortcut_tests.rs"]
mod channels_quick_mask_shortcut_tests;

#[cfg(test)]
#[path = "channels_weak_selection_tests.rs"]
mod channels_weak_selection_tests;

#[cfg(test)]
#[path = "channels_multichannel_shortcuts_tests.rs"]
mod channels_multichannel_shortcuts_tests;

#[cfg(test)]
#[path = "channels_mask_row_shortcut_tests.rs"]
mod channels_mask_row_shortcut_tests;

#[cfg(test)]
#[path = "channels_color_and_alpha_target_tests.rs"]
mod channels_color_and_alpha_target_tests;
