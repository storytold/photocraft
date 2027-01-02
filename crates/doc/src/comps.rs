//! Layer comps (Window › Layer Comps) and artboards: pure data plus capture/apply helpers that need
//! nothing beyond the document model.
//!
//! A layer comp records, per layer, its visibility, position and appearance (blend mode, opacity,
//! fill opacity, layer style). Three flags choose which of those [`apply`](LayerComp) restores,
//! like the checkboxes of Photoshop's Layer Comp Options. Position is tracked across whole-pixel
//! layer moves ([`Layer::comp_position`], latched from content/artboard bounds), so applying a comp
//! restores moves without shifting a layer just because its pixel bounds changed from painting or a
//! pixel transform.

use photocraft_color::{BlendMode, Color};
use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};

use crate::{Document, Effects, Layer, LayerContent, LayerId};

/// One layer's state as captured by a comp. `None` = not recorded (PSD comps record only what
/// their capture flags asked for).
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct CompLayerState {
    pub layer: LayerId,
    pub visible: Option<bool>,
    /// Tracked move position of the layer (latched from content bounds or artboard rect). None for
    /// layers without a position (adjustment and fill layers, empty layers, plain groups).
    pub position: Option<(i32, i32)>,
    pub appearance: Option<CompAppearance>,
}

/// Layer › Layer Style state captured by "Appearance".
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct CompAppearance {
    pub blend: BlendMode,
    pub opacity: f32,
    pub fill_opacity: f32,
    pub effects: Effects,
}

#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct LayerComp {
    /// Stable id (the PSD `compID`). Never 0: Photoshop uses 0 for the Last Document State.
    pub id: u32,
    pub name: String,
    pub comment: String,
    pub apply_visibility: bool,
    pub apply_position: bool,
    pub apply_appearance: bool,
    /// Per-layer state, in document walk order.
    pub states: Vec<CompLayerState>,
}

impl LayerComp {
    /// PSD `capturedInfo` bit flags: 1 visibility, 2 position, 4 appearance.
    pub fn captured_info(&self) -> i32 {
        i32::from(self.apply_visibility) | i32::from(self.apply_position) << 1 | i32::from(self.apply_appearance) << 2
    }
    pub fn set_captured_info(&mut self, v: i32) {
        self.apply_visibility = v & 1 != 0;
        self.apply_position = v & 2 != 0;
        self.apply_appearance = v & 4 != 0;
    }
    pub fn state(&self, id: LayerId) -> Option<&CompLayerState> {
        self.states.iter().find(|s| s.layer == id)
    }
    /// Ids of recorded layers that no longer exist in `doc` (Photoshop's warning triangle).
    pub fn missing_layers(&self, doc: &Document) -> Vec<LayerId> {
        let live: std::collections::HashSet<LayerId> = doc.walk().into_iter().map(|(_, _, l)| l.id).collect();
        self.states.iter().map(|s| s.layer).filter(|id| !live.contains(id)).collect()
    }
}

/// Content bounds used for comp positions: pixels (or the rendered cache) of a layer, the board of
/// an artboard. Empty for adjustment/fill layers and plain groups.
pub fn position_bounds(l: &Layer) -> Rect {
    match &l.content {
        LayerContent::Group(g) => g.artboard.as_ref().map_or(Rect::EMPTY, |a| a.rect),
        LayerContent::Adjustment(_) | LayerContent::Fill(_) => Rect::EMPTY,
        _ => l.surface().map_or(Rect::EMPTY, |s| s.content_bounds()),
    }
}

/// Comp position of a layer: its tracked move position when latched, else the top-left of
/// [`position_bounds`].
pub fn layer_position(l: &Layer) -> Option<(i32, i32)> {
    if let Some(pos) = l.comp_position {
        return Some(pos);
    }
    let r = position_bounds(l);
    (!r.is_empty()).then_some((r.x0, r.y0))
}

/// Latches [`Layer::comp_position`] on every layer that has a position and does not have one yet,
/// so later painting, filling, or pixel transforms do not look like layer moves to comps.
pub fn latch_comp_positions(doc: &mut Document) {
    fn latch(layers: &mut [Layer]) {
        for l in layers {
            if l.comp_position.is_none() {
                let r = position_bounds(l);
                if !r.is_empty() {
                    l.comp_position = Some((r.x0, r.y0));
                }
            }
            if let LayerContent::Group(g) = &mut l.content {
                latch(&mut g.children);
            }
        }
    }
    latch(&mut doc.layers);
}

/// Capture the full state of every layer.
pub fn capture_states(doc: &Document) -> Vec<CompLayerState> {
    doc.walk()
        .into_iter()
        .map(|(_, _, l)| CompLayerState {
            layer: l.id,
            visible: Some(l.visible),
            position: layer_position(l),
            appearance: Some(CompAppearance { blend: l.blend, opacity: l.opacity, fill_opacity: l.fill_opacity, effects: l.effects.clone() }),
        })
        .collect()
}

/// Whether `now` equals what `comp` records, for the properties it restores.
pub fn comp_matches(comp: &LayerComp, now: &[CompLayerState]) -> bool {
    let saved: std::collections::HashMap<_, _> = comp.states.iter().map(|st| (st.layer, st)).collect();
    now.len() == saved.len()
        && now.iter().all(|live| {
            saved.get(&live.layer).is_some_and(|saved| {
                (!comp.apply_visibility || saved.visible.is_none() || saved.visible == live.visible)
                    && (!comp.apply_position || saved.position.is_none() || saved.position == live.position)
                    && (!comp.apply_appearance || saved.appearance.is_none() || saved.appearance == live.appearance)
            })
        })
}

/// Whether `comp` restores and records, for each layer, every property `states` holds among those
/// selected (visibility, position, appearance).
pub fn records_what(comp: &LayerComp, [visibility, position, appearance]: [bool; 3], states: &[CompLayerState]) -> bool {
    states.iter().all(|held| {
        let Some(own) = comp.state(held.layer) else { return false };
        (!visibility || held.visible.is_none() || (comp.apply_visibility && own.visible.is_some()))
            && (!position || held.position.is_none() || (comp.apply_position && own.position.is_some()))
            && (!appearance || held.appearance.is_none() || (comp.apply_appearance && own.appearance.is_some()))
    })
}

/// Whether `marked`, a comp that took the marker without being applied, may stand for the live
/// layout `now` in place of `source`, the comp the layers came from: it matches `now` and restores
/// and records every property `source` does. Apply and the PSD writer both decide this way.
pub fn stands_in_for(marked: Option<&LayerComp>, source: &LayerComp, now: &[CompLayerState]) -> bool {
    let restored = [source.apply_visibility, source.apply_position, source.apply_appearance];
    marked.is_some_and(|comp| comp_matches(comp, now) && records_what(comp, restored, &source.states))
}

/// A fresh comp id, unique among `doc`'s comps (never 0).
pub fn next_comp_id(doc: &Document) -> u32 {
    // Photoshop uses large pseudo-random ids; any unique non-zero value round-trips.
    let mut id = doc.layer_comps.iter().map(|c| c.id).max().unwrap_or(0).wrapping_add(1).max(1);
    while doc.layer_comps.iter().any(|c| c.id == id) {
        id = id.wrapping_add(1).max(1);
    }
    id
}

/// What an artboard paints behind its contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum ArtboardBackground {
    #[default]
    White,
    Black,
    Transparent,
    Custom(Color),
}

impl ArtboardBackground {
    /// sRGB colour painted under the contents (None = transparent).
    pub fn rgba(&self) -> Option<[f32; 4]> {
        match self {
            ArtboardBackground::White => Some([1.0, 1.0, 1.0, 1.0]),
            ArtboardBackground::Black => Some([0.0, 0.0, 0.0, 1.0]),
            ArtboardBackground::Transparent => None,
            ArtboardBackground::Custom(c) => {
                let [r, g, b] = c.to_rgb();
                (c.alpha > 0.0).then_some([r, g, b, c.alpha])
            }
        }
    }
    /// PSD `artboardBackgroundType`: 1 white, 2 black, 3 transparent, 4 other.
    pub fn psd_type(&self) -> i32 {
        match self {
            ArtboardBackground::White => 1,
            ArtboardBackground::Black => 2,
            ArtboardBackground::Transparent => 3,
            ArtboardBackground::Custom(_) => 4,
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            ArtboardBackground::White => "white",
            ArtboardBackground::Black => "black",
            ArtboardBackground::Transparent => "transparent",
            ArtboardBackground::Custom(_) => "custom",
        }
    }
}

/// An artboard: a top-level group that clips its children to `rect` and paints `background`
/// behind them (Layer › New › Artboard).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct Artboard {
    /// The board in document pixels.
    pub rect: Rect,
    pub background: ArtboardBackground,
    /// Size preset the board was made from ("" = custom).
    #[serde(default)]
    pub preset: String,
}

impl Artboard {
    pub fn new(rect: Rect) -> Self {
        Self { rect, background: ArtboardBackground::White, preset: String::new() }
    }
}

impl Document {
    /// Top-level artboards, bottom to top: (layer id, name, artboard).
    pub fn artboards(&self) -> Vec<(LayerId, &str, &Artboard)> {
        self.layers
            .iter()
            .filter_map(|l| match &l.content {
                LayerContent::Group(g) => g.artboard.as_ref().map(|a| (l.id, l.name.as_str(), a)),
                _ => None,
            })
            .collect()
    }
    pub fn has_artboards(&self) -> bool {
        self.layers.iter().any(|l| l.artboard().is_some())
    }
    pub fn comp(&self, id: u32) -> Option<&LayerComp> {
        self.layer_comps.iter().find(|c| c.id == id)
    }
    /// The artboard containing layer `id` (itself, or its top-level ancestor).
    pub fn artboard_of(&self, id: LayerId) -> Option<LayerId> {
        let path = self.path_of(id)?;
        let top = self.layers.get(*path.first()?)?;
        top.artboard().map(|_| top.id)
    }

    /// Whether layer `id` sits inside an artboard, or in a temporary document whose caller took
    /// it out of one ([`Document::from_artboard`]): effects that frame themselves differently
    /// inside an artboard must do so in both.
    pub fn in_artboard(&self, id: LayerId) -> bool {
        self.artboard_of(id).is_some() || self.path_of(id).and_then(|p| self.layers.get(*p.first()?)).is_some_and(|top| self.from_artboard.contains(&top.id))
    }

    /// Marks the top-level layers `ids` of this (temporary) document as taken out of an artboard
    /// in `source`, the document they came from (see [`Document::in_artboard`]).
    pub fn mark_from_artboard(&mut self, source: &Document, ids: impl IntoIterator<Item = LayerId>) {
        for id in ids {
            if source.in_artboard(id) && !self.from_artboard.contains(&id) {
                self.from_artboard.push(id);
            }
        }
    }
}

impl Layer {
    pub fn artboard(&self) -> Option<&Artboard> {
        match &self.content {
            LayerContent::Group(g) => g.artboard.as_ref(),
            _ => None,
        }
    }
    pub fn artboard_mut(&mut self) -> Option<&mut Artboard> {
        match &mut self.content {
            LayerContent::Group(g) => g.artboard.as_mut(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorMode, PixelFormat, SampleType, Size};

    fn doc() -> Document {
        let mut d = Document::with_background("t", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut l = Layer::raster("A", PixelFormat::RGBA8);
        l.surface_mut().unwrap().fill_rect(Rect::new(10, 12, 20, 22), &[1.0, 0.0, 0.0, 1.0]);
        d.layers.push(l);
        d
    }

    #[test]
    fn capture_records_every_layer() {
        let d = doc();
        let s = capture_states(&d);
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].position, Some((10, 12)));
        assert_eq!(s[1].visible, Some(true));
        assert!(s[1].appearance.is_some());
    }

    #[test]
    fn captured_info_bits() {
        let mut c = LayerComp {
            id: 1,
            name: "c".into(),
            comment: String::new(),
            apply_visibility: false,
            apply_position: false,
            apply_appearance: false,
            states: vec![],
        };
        c.set_captured_info(5);
        assert!(c.apply_visibility && !c.apply_position && c.apply_appearance);
        assert_eq!(c.captured_info(), 5);
    }

    #[test]
    fn missing_layers_and_ids() {
        let mut d = doc();
        let states = capture_states(&d);
        d.layer_comps.push(LayerComp {
            id: next_comp_id(&d),
            name: "c".into(),
            comment: String::new(),
            apply_visibility: true,
            apply_position: true,
            apply_appearance: true,
            states,
        });
        assert_eq!(d.layer_comps[0].id, 1);
        assert_eq!(next_comp_id(&d), 2);
        let gone = d.layers[1].id;
        d.layers.pop();
        assert_eq!(d.layer_comps[0].missing_layers(&d), vec![gone]);
    }

    #[test]
    fn artboards_listed_and_found() {
        let mut d = doc();
        let child = Layer::raster("in", PixelFormat::RGBA8);
        let cid = child.id;
        let mut g = Layer::group("Artboard 1", vec![child]);
        if let LayerContent::Group(gr) = &mut g.content {
            gr.artboard = Some(Artboard::new(Rect::new(0, 0, 32, 32)));
        }
        let gid = g.id;
        d.layers.push(g);
        assert!(d.has_artboards());
        assert_eq!(d.artboards().len(), 1);
        assert_eq!(d.artboard_of(cid), Some(gid));
        assert_eq!(layer_position(d.layer(gid).unwrap()), Some((0, 0)));
        assert_eq!(ArtboardBackground::Black.rgba(), Some([0.0, 0.0, 0.0, 1.0]));
        assert_eq!(ArtboardBackground::Transparent.rgba(), None);
    }
}
