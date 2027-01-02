//! Reduce Noise's Basic and Advanced modes (#30161). Advanced has two tabs: Overall with the settings of Basic, and Per
//! Channel with Strength and Preserve Details of each colour channel, which work in Basic too.
//!
//! The mode, the tab, the channel listed and the picture of it are the dialog's own: [`sent`] leaves them out of the
//! command's values.

use std::borrow::Cow;
use std::sync::Arc;

use craft::behavior::{DisplayOrder, ItemSource, SelectionChange};
use craft::keymap::{Chord, Key, Mods};
use craft::ui::contract::{CollectionEvent, Show as _, ShowCollection as _};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind, PreviewPane, PreviewState, PreviewView};
use craft::ui::primitives::TextureCache;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::{keys, overlay};
use craft::ui::tabs::{Tab, TabKind, TabStrip};
use egui::load::SizedTexture;
use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "filter.noise.reduceNoise";

/// Basic or Advanced. Always opens on Basic.
const MODE: &str = "noiseMode";
/// Advanced's tab, `overall` or `channels`.
const TAB: &str = "noiseTab";
/// The rows shown, `overall` or `channels`: [`settle`] works it out of [`MODE`] and [`TAB`].
const PAGE: &str = "noisePage";
/// The channel whose settings Per Channel shows.
const CHANNEL: &str = "noiseChannel";
/// The gray picture of that channel.
const VIEW: &str = "noiseChannelView";

/// Preserve Details of a channel whose Strength was just raised above 0, as measured.
const PRESERVE: f64 = 60.0;
/// The side of the channel's picture, in document pixels.
const VIEW_SIDE: u32 = 200;
/// Alt and these pick the channels while Per Channel is shown, as measured.
const CHANNEL_KEYS: [Key; 4] = [Key::Num3, Key::Num4, Key::Num5, Key::Num6];

/// The names the command gives the channels of every mode, in its `<name>Strength` and `<name>PreserveDetails`.
const NAMES: [&str; 10] = ["red", "green", "blue", "lightness", "a", "b", "cyan", "magenta", "yellow", "black"];

fn strength(name: &str) -> String {
    format!("{name}Strength")
}

fn preserve(name: &str) -> String {
    format!("{name}PreserveDetails")
}

/// The values of the channels that `fields` hold, as the whole numbers the rows show.
pub(super) fn whole(fields: &mut DialogFields) {
    for key in NAMES.iter().flat_map(|name| [strength(name), preserve(name)]) {
        if let Some(value) = fields.number(&key) {
            fields.set(key, value.round());
        }
    }
}

/// The command's names of a document's channels with their labels; none where the channels cannot be set.
fn channels(mode: ColorMode) -> Vec<(&'static str, &'static str)> {
    match mode {
        ColorMode::Rgb => vec![("red", tl!("Red")), ("green", tl!("Green")), ("blue", tl!("Blue"))],
        ColorMode::Lab => vec![("lightness", tl!("Lightness")), ("a", tl!("a")), ("b", tl!("b"))],
        ColorMode::Cmyk => vec![("cyan", tl!("Cyan")), ("magenta", tl!("Magenta")), ("yellow", tl!("Yellow")), ("black", tl!("Black"))],
        _ => Vec::new(),
    }
}

/// Advanced's two tabs, by position.
struct Tabs;

impl Tabs {
    fn label(at: usize) -> &'static str {
        if at == 0 { tl!("Overall") } else { tl!("Per Channel") }
    }
}

impl DisplayOrder<usize> for Tabs {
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
        Some(Cow::Borrowed(Self::label(at)))
    }
}

impl ItemSource<usize> for Tabs {}

fn tab_row() -> Param {
    Param::custom(TAB, Label::from(tl!("Settings")), |ui, fields, _| {
        let shown = usize::from(fields.text(TAB) == Some("channels"));
        let strip = TabStrip::new(Label::from(tl!("Reduce Noise settings")))
            .kind(TabKind::Text)
            .shown(shown)
            .show_items(ui, &Tabs, &mut |key, _| Tab::new(Label::from(Tabs::label(*key))));
        for event in strip.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.into_iter().last()
            {
                fields.set(TAB, if key == 0 { "overall" } else { "channels" });
                ui.ctx().request_repaint();
            }
        }
        strip.response.response
    })
    .full_width()
    .opens_with("overall")
    .on_set(|fields, _, value| match value.as_str() {
        Some(tab @ ("overall" | "channels")) => {
            fields.set(TAB, tab);
            Ok(())
        }
        _ => Err("noiseTab must be overall or channels".into()),
    })
}

/// The middle of the document in each of its channels, gray: light is a high value, or little ink. The active layer's
/// pixels, or the whole picture where it has none of its own.
fn pictures(app: &PhotocraftApp, count: usize) -> Vec<Arc<egui::ColorImage>> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let (doc, size) = (st.doc.as_ref(), st.doc.size);
    let side = size.width.min(size.height).clamp(1, VIEW_SIDE);
    let corner = |whole: u32| i32::try_from(whole.saturating_sub(side) / 2).unwrap_or(0);
    let area = Rect::from_xywh(corner(size.width), corner(size.height), side, side);
    let ink = doc.mode == ColorMode::Cmyk;
    let pixels: Vec<[f32; 4]> = match st.active_layer.and_then(|id| doc.layer(id)).and_then(|layer| layer.surface()).filter(|s| s.format().mode == doc.mode) {
        Some(surface) => {
            let (n, alpha) = (surface.channels().max(1), surface.format().alpha);
            surface
                .read_region(area)
                .chunks_exact(n)
                .map(|px| {
                    let cover = if alpha { px.last().copied().unwrap_or(1.0).clamp(0.0, 1.0) } else { 1.0 };
                    std::array::from_fn(|c| {
                        let v = px.get(c).copied().unwrap_or(0.0);
                        1.0 - cover + cover * if ink { 1.0 - v } else { v }
                    })
                })
                .collect()
        }
        None if ink => {
            let (xs, ys): (Vec<i32>, Vec<i32>) = ((area.x0..area.x1).collect(), (area.y0..area.y1).collect());
            crate::canvas::channel_view::ink_samples(doc, &xs, &ys).into_iter().map(|px| px.map(|v| 1.0 - v)).collect()
        }
        None => photocraft_compose::render(doc, area)
            .into_px()
            .into_iter()
            .map(|[r, g, b, a]| {
                let [r, g, b] = [r, g, b].map(|v| 1.0 - a + a * v);
                if doc.mode == ColorMode::Lab {
                    let [l, a, b] = photocraft_color::convert::srgb_to_lab([r, g, b]);
                    [l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0, 0.0]
                } else {
                    [r, g, b, 0.0]
                }
            })
            .collect(),
    };
    let side = side as usize;
    (0..count.min(4))
        .map(|c| {
            let gray = pixels.iter().map(|px| egui::Color32::from_gray((px[c].clamp(0.0, 1.0) * 255.0).round() as u8)).collect::<Vec<_>>();
            Arc::new(if gray.len() == side * side { egui::ColorImage::new([side, side], gray) } else { egui::ColorImage::filled([1, 1], egui::Color32::WHITE) })
        })
        .collect()
}

/// The channel's picture. It also answers the keys that pick a channel, as it is there only while Per Channel is shown.
fn view_row(app: &PhotocraftApp, listed: Vec<(&'static str, &'static str)>) -> Param {
    let pictures = pictures(app, listed.len());
    let opened = app.session.active().map(|st| (st.doc.id, st.revision, st.active_layer));
    Param::custom(VIEW, Label::from(tl!("Channel")), move |ui, fields, _| {
        if !ui.is_sizing_pass() && overlay::drawing_top_modal(ui.ctx()) {
            let owner = ui.scope_id().with("reduce-noise-channel-keys");
            // Every key is taken, also one that picks nothing here, so that no digit reaches a field with the focus.
            for (at, key) in CHANNEL_KEYS.into_iter().enumerate() {
                let chord = Chord::new(Mods::ALT, key);
                keys::capture(ui.ctx(), owner, chord);
                while keys::take_claimed(ui.ctx(), owner, chord) {
                    if let Some((name, _)) = listed.get(at) {
                        fields.set(CHANNEL, *name);
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        let at = listed.iter().position(|(name, _)| fields.text(CHANNEL) == Some(*name)).unwrap_or(0);
        let state = pictures.get(at).map_or(PreviewState::Pending(None), |picture| {
            let [w, h] = picture.size;
            let id = TextureCache::texture(ui.ctx(), ("reduce-noise-channel", opened, at), || (**picture).clone());
            PreviewState::Ready(SizedTexture::new(id, egui::vec2(w as f32, h as f32)))
        });
        let name = listed.get(at).map_or("", |(_, label)| *label);
        let label = crate::i18n::fmt(tl!("{channel} channel in gray"), &[("channel", name)]);
        PreviewPane::state(Label::from(label), state, &PreviewView::fixed()).aspect(1.0).show(ui).response
    })
    .full_width()
}

/// Builds the rows from those of the command's values.
pub(super) fn rows(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let listed = channels(app.session.active().map_or(ColorMode::Rgb, |st| st.doc.mode));
    params.retain(|p| !NAMES.iter().any(|name| p.key == strength(name) || p.key == preserve(name)));
    let like = |key: &str| params.iter().find(|p| p.key == key).cloned();
    let (Some(amount), Some(details)) = (like("strength"), like("preserveDetails")) else { return };
    for p in params.iter_mut() {
        *p = p.clone().visible_when(PAGE, "overall");
    }
    let mode = Param::new(
        MODE,
        Label::from(tl!("Mode")),
        ParamKind::radio(vec![("basic".into(), Label::from(tl!("Basic"))), ("advanced".into(), Label::from(tl!("Advanced")))], Some("basic".into())),
    )
    .options_in_row()
    .not_remembered();
    let Some((first, _)) = listed.first() else {
        params.insert(0, mode.disabled_option("advanced", Label::from(tl!("This document has no color channels to set."))));
        return;
    };
    params.splice(0..0, [mode, tab_row().visible_when(MODE, "advanced")]);
    params.push(view_row(app, listed.clone()).visible_when(PAGE, "channels"));
    let options = listed.iter().map(|(name, label)| ((*name).to_owned(), Label::from(*label))).collect();
    params.push(
        Param::new(CHANNEL, Label::from(tl!("Channel")), ParamKind::choice(options, Some((*first).to_owned()))).not_remembered().visible_when(PAGE, "channels"),
    );
    for (name, _) in &listed {
        let own = |like: &Param, key: String, default: f64| {
            let mut p = like.clone();
            p.key = key;
            if let ParamKind::Range { default: value, .. } = &mut p.kind {
                *value = default;
            }
            p.not_remembered().visible_when(PAGE, "channels").visible_when(CHANNEL, *name)
        };
        params.push(own(&amount, strength(name), 0.0));
        params.push(own(&details, preserve(name), PRESERVE).enabled_above(strength(name), 0.0).blank_when_disabled());
    }
}

/// Before the rows are drawn: which page shows, and Preserve Details of a channel without Strength goes back to its default.
pub(super) fn settle(fields: &mut DialogFields) {
    let page = if fields.text(MODE) == Some("advanced") && fields.text(TAB) == Some("channels") { "channels" } else { "overall" };
    if fields.text(PAGE) != Some(page) {
        fields.set(PAGE, page);
    }
    for name in NAMES {
        if fields.number(&strength(name)).is_some_and(|v| v <= 0.0) && fields.number(&preserve(name)).is_some_and(|v| v != PRESERVE) {
            fields.set(preserve(name), FieldValue::Number(PRESERVE));
        }
    }
}

/// The command's values from the dialog's: whole numbers, as the rows show them, and only the channels with a Strength.
pub(super) fn sent(command: &str, params: &mut Map<String, Value>) {
    if command != COMMAND {
        return;
    }
    for key in [MODE, TAB, PAGE, CHANNEL, VIEW] {
        params.remove(key);
    }
    for name in NAMES {
        let keys = [strength(name), preserve(name)];
        let on = params.get(&keys[0]).and_then(Value::as_f64).is_some_and(|v| v.round() > 0.0);
        for key in keys {
            if !on {
                params.remove(&key);
            } else if let Some(value) = params.get_mut(&key)
                && let Some(v) = value.as_f64()
            {
                *value = json!(v.round());
            }
        }
    }
}

/// `params`, which are merged into the `recorded` ones, must name a channel to switch it off.
pub(crate) fn switch_off_left_out(recorded: &Value, params: &mut Value) {
    let Some(params) = params.as_object_mut() else { return };
    for key in NAMES.map(strength) {
        if !params.contains_key(&key) && recorded.get(&key).and_then(Value::as_f64).is_some_and(|v| v > 0.0) {
            params.insert(key, json!(0));
        }
    }
}
