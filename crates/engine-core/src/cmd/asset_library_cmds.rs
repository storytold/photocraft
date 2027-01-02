//! Window › Libraries: the commands that keep colours, character styles, layer styles and graphics in named libraries for use in
//! every document (#31322). The files are [`crate::preset_store::Libraries`]'s. Only `library.applyItem` changes the document and
//! its history (#31325), the other commands change the libraries alone. A session without a preset store (headless, and tests) has libraries of its own until it ends, and says so with
//! `stored: false`.

use photocraft_color::ColorMode;
use photocraft_doc::effects::FxCommon;
use photocraft_doc::text::CharStyle;
use photocraft_doc::text_styles::{StyleAttrs, apply_attrs};
use photocraft_doc::{BlendMode, Color, Document, Effect, FxPaint, Layer, LayerContent, LayerId, Pattern, StrokeFx};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::preset_store::{Asset, Library, LibraryItem, MAX_LIBRARY_NAME, PresetStoreExt};
use crate::presets::styles::StylePreset;
use crate::presets::swatches::{SwatchColor, SwatchConv, color_from_param, color_json, hex};
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

/// The `name` param without spaces around it; `None` when it is not given.
fn name_param(p: &Value, cmd: &str) -> Result<Option<String>> {
    let name = match p.get("name") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v.as_str().ok_or_else(|| bad(cmd, "`name` must be a string"))?.trim(),
    };
    if name.is_empty() || name.chars().count() > MAX_LIBRARY_NAME || name.chars().any(char::is_control) {
        return Err(bad(cmd, format!("`name` must have 1 to {MAX_LIBRARY_NAME} characters and no control characters")));
    }
    Ok(Some(name.to_string()))
}

fn required_name(p: &Value, cmd: &str) -> Result<String> {
    name_param(p, cmd)?.ok_or_else(|| bad(cmd, "pass `name`"))
}

/// A name taken from a document, which may hold anything, or `other` when nothing is left of it.
fn usable_name(name: &str, other: &str) -> String {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(MAX_LIBRARY_NAME).collect();
    if name.is_empty() { other.into() } else { name }
}

/// The library `library` picks by its id, or by its name when no other one is called the same.
fn library_param(s: &Session, p: &Value, cmd: &str) -> Result<Library> {
    let key = p.get("library").and_then(Value::as_str).ok_or_else(|| bad(cmd, "pass `library`, a library's id or name"))?;
    let mut found = s.libraries()?.list().map_err(EngineError::Other)?.found;
    if let Some(at) = found.iter().position(|l| l.id == key) {
        return Ok(found.swap_remove(at));
    }
    found.retain(|l| l.name == key);
    match found.len() {
        0 => Err(bad(cmd, format!("there is no library `{key}`"))),
        1 => Ok(found.swap_remove(0)),
        n => Err(bad(cmd, format!("{n} libraries are called `{key}`; pass the id"))),
    }
}

fn item_param<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    p.get("item").and_then(Value::as_str).ok_or_else(|| bad(cmd, "pass `item`, an item's id"))
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let libraries = s.libraries()?;
    let listing = libraries.list().map_err(EngineError::Other)?;
    let found: Vec<Value> =
        listing.found.iter().map(|l| json!({"id": l.id, "name": l.name, "items": l.items, "created": l.created, "modified": l.modified})).collect();
    Ok(json!({"libraries": found, "problems": listing.problems, "stored": libraries.stored}))
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let library = library_param(s, p, "library.get")?;
    let libraries = s.libraries()?;
    let listing = libraries.items(&library.id).map_err(EngineError::Other)?;
    let conv = SwatchConv::new(s);
    let items: Vec<Value> = listing.found.iter().map(|item| item_json(&conv, item)).collect();
    Ok(json!({"library": library.id, "name": library.name, "items": items, "problems": listing.problems, "stored": libraries.stored}))
}

fn item_json(conv: &SwatchConv, item: &LibraryItem) -> Value {
    let mut v = match &item.asset {
        Asset::Color { color } => {
            let mut v = color_json(color);
            v["type"] = json!("color");
            v["hex"] = json!(hex(conv.rgb(color)));
            v
        }
        Asset::CharacterStyle { attrs } => json!({"type": "characterStyle", "attrs": attrs}),
        Asset::LayerStyle { style, .. } => {
            json!({"type": "layerStyle", "effects": style.effects.iter().map(crate::layer_style::kind_of).collect::<Vec<_>>()})
        }
        Asset::Graphic { width, height, .. } => json!({"type": "graphic", "width": width, "height": height}),
    };
    v["id"] = json!(item.id);
    v["name"] = json!(item.name);
    v["created"] = json!(item.created);
    v["modified"] = json!(item.modified);
    v["size"] = json!(item.size);
    v
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let name = required_name(p, "library.create")?;
    let libraries = s.libraries()?;
    let id = libraries.create(&name).map_err(EngineError::Other)?;
    Ok(json!({"library": id, "name": name, "stored": libraries.stored}))
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "library.rename";
    let (library, name) = (library_param(s, p, CMD)?, required_name(p, CMD)?);
    s.libraries()?.rename(&library.id, &name).map_err(EngineError::Other)?;
    Ok(json!({"library": library.id, "name": name}))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let library = library_param(s, p, "library.delete")?;
    s.libraries()?.delete(&library.id).map_err(EngineError::Other)?;
    Ok(json!({"library": library.id, "name": library.name}))
}

/// An asset to add: the name it gets when none is given, what it is, and the document it keeps beside it.
type NewAsset = (String, Asset, Option<Document>);

/// What a layer has for a library, in the order the Libraries panel offers it, and the foreground colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    StrokeColor,
    TextColor,
    ForegroundColor,
    LayerStyle,
    CharacterStyle,
    Graphic,
}

impl Element {
    const ALL: [Self; 6] = [Self::StrokeColor, Self::TextColor, Self::ForegroundColor, Self::LayerStyle, Self::CharacterStyle, Self::Graphic];

    /// The `type` of `library.add`.
    pub fn id(self) -> &'static str {
        match self {
            Self::StrokeColor => "strokeColor",
            Self::TextColor => "textColor",
            Self::ForegroundColor => "color",
            Self::LayerStyle => "layerStyle",
            Self::CharacterStyle => "characterStyle",
            Self::Graphic => "graphic",
        }
    }

    fn asset(self, s: &Session, p: &Value, cmd: &str) -> Result<NewAsset> {
        match self {
            Self::StrokeColor | Self::TextColor => {
                let layer = target(s, p)?;
                let color = layer_color(self, layer).ok_or_else(|| EngineError::Other(format!("the layer has no {}", self.id())))?;
                Ok(color_asset(s, color))
            }
            Self::ForegroundColor => color(s, p, cmd),
            Self::LayerStyle => layer_style(s, p),
            Self::CharacterStyle => character_style(s, p),
            Self::Graphic => graphic(s, p, cmd),
        }
    }
}

/// Whether the layer can have a picture of its own: an adjustment has none, nor has a layer nothing was ever painted on, as a new
/// one. Quick to tell, for a menu asks in every pass.
fn has_picture(layer: &Layer) -> bool {
    match &layer.content {
        LayerContent::Adjustment(_) | LayerContent::Filter(_) => false,
        LayerContent::Raster(surface) => surface.tile_count() > 0 || !surface.format().alpha || surface.default_pixel().last() != Some(&0.0),
        _ => true,
    }
}

/// The elements of `layer`, with their colours, the foreground colour and the graphic of the layers `pictured`.
pub fn elements(s: &Session, layer: Option<&Layer>, pictured: &[LayerId]) -> Vec<(Element, Option<SwatchColor>)> {
    let graphic = |doc: &Document| crate::layer_copy_cmds::layered(doc.mode) && pictured.iter().any(|id| doc.layer(*id).is_some_and(has_picture));
    let offered = |element: Element| match element {
        Element::ForegroundColor => Some(Some(foreground(s))),
        Element::StrokeColor | Element::TextColor => layer_color(element, layer?).map(Some),
        Element::LayerStyle => (!layer?.effects.items.is_empty()).then_some(None),
        Element::CharacterStyle => matches!(layer?.content, LayerContent::Text(_)).then_some(None),
        Element::Graphic => s.active().is_some_and(|d| graphic(&d.doc)).then_some(None),
    };
    Element::ALL.into_iter().filter_map(|element| offered(element).map(|color| (element, color))).collect()
}

/// The colour of the layer's Stroke effect, of a visible one if it can, or of the start of its text.
fn layer_color(element: Element, layer: &Layer) -> Option<SwatchColor> {
    let color = match (element, &layer.content) {
        (Element::StrokeColor, _) => {
            let strokes = layer.effects.items.iter().filter_map(|effect| match effect {
                Effect::Stroke(StrokeFx { paint: FxPaint::Color(color), .. }) => Some((effect.enabled(), *color)),
                _ => None,
            });
            strokes.min_by_key(|(visible, _)| !visible)?.1
        }
        (Element::TextColor, LayerContent::Text(text)) => crate::type_extra_cmds::style_at(text, 0).unwrap_or_default().color,
        _ => return None,
    };
    let c = color.c;
    Some(match color.mode {
        ColorMode::Cmyk => SwatchColor::Cmyk(c),
        ColorMode::Lab => SwatchColor::Lab([c[0] * 100.0, c[1] * 255.0 - 128.0, c[2] * 255.0 - 128.0]),
        _ => SwatchColor::Rgb(color.to_rgb()),
    })
}

fn target<'a>(s: &'a Session, p: &Value) -> Result<&'a Layer> {
    let id = crate::commands::layer_param(s, p)?;
    s.active().and_then(|d| d.doc.layer(id)).ok_or(EngineError::NoLayer(id))
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "library.add";
    let library = library_param(s, p, CMD)?;
    let name = name_param(p, CMD)?;
    let kind = p.get("type").and_then(Value::as_str).unwrap_or_default();
    let all = kind == "all";
    let wanted: Vec<Element> = if all {
        if name.is_some() || p.get("color").is_some() {
            return Err(bad(CMD, "`all` takes no `name` and no `color`"));
        }
        elements(s, Some(target(s, p)?), &graphic_layers(s, p, CMD)?).into_iter().map(|(element, _)| element).collect()
    } else {
        vec![
            Element::ALL
                .into_iter()
                .find(|element| element.id() == kind)
                .ok_or_else(|| bad(CMD, "pass `type`: color, textColor, strokeColor, characterStyle, layerStyle, graphic or all"))?,
        ]
    };
    // Everything is made before anything is written: all of it is added, or nothing.
    let mut made = Vec::with_capacity(wanted.len());
    for element in wanted {
        let (own_name, asset, document) = element.asset(s, p, CMD)?;
        let name = name.clone().unwrap_or(own_name);
        let document = document
            .map(|d| {
                photocraft_format::save_to_bytes(&d, &Default::default()).map_err(|e| EngineError::Other(format!("can't keep `{name}` in the library: {e}")))
            })
            .transpose()?;
        made.push((name, asset, document));
    }
    let libraries = s.libraries()?;
    let mut added: Vec<(String, String)> = Vec::new();
    for (name, asset, document) in made {
        match libraries.add(&library.id, &name, &asset, document.as_deref()) {
            Ok(item) => added.push((item, name)),
            Err(mut e) => {
                for (item, name) in &added {
                    if libraries.remove_item(&library.id, item).is_err() {
                        e = format!("{e}; `{name}` was added and could not be removed again");
                    }
                }
                return Err(EngineError::Other(e));
            }
        }
    }
    let mut reply = json!({"library": library.id, "stored": libraries.stored});
    if all {
        reply["items"] = added.into_iter().map(|(item, name)| json!({"item": item, "name": name})).collect();
    } else if let Some((item, name)) = added.pop() {
        reply["item"] = json!(item);
        reply["name"] = json!(name);
    }
    Ok(reply)
}

fn foreground(s: &Session) -> SwatchColor {
    let [r, g, b, _] = s.tools.foreground;
    SwatchColor::Rgb([r, g, b].map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }))
}

/// A colour: the one given, else the foreground colour.
fn color(s: &Session, p: &Value, cmd: &str) -> Result<NewAsset> {
    let color = match p.get("color") {
        None | Some(Value::Null) => foreground(s),
        Some(v) => color_from_param(v).map_err(|e| bad(cmd, e))?,
    };
    Ok(color_asset(s, color))
}

/// A colour is called by its hex value.
fn color_asset(s: &Session, color: SwatchColor) -> NewAsset {
    (hex(SwatchConv::new(s).rgb(&color)).to_uppercase(), Asset::Color { color }, None)
}

/// The style a type layer's text starts with. It is called by its font.
fn character_style(s: &Session, p: &Value) -> Result<NewAsset> {
    let LayerContent::Text(text) = &target(s, p)?.content else { return Err(EngineError::Other("the layer is not a type layer".into())) };
    let style = crate::type_extra_cmds::style_at(text, 0).unwrap_or_default();
    // The document's named style it was made with means nothing in another document.
    let attrs = photocraft_doc::text_styles::char_attrs(&CharStyle { style_sheet: None, ..style.clone() });
    Ok((usable_name(&style.font_family, "Character Style"), Asset::CharacterStyle { attrs }, None))
}

/// A layer's effects, with the patterns they paint with. The style is called as the layer.
fn layer_style(s: &Session, p: &Value) -> Result<NewAsset> {
    let id = crate::commands::layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if layer.effects.items.is_empty() {
        return Err(EngineError::Other("the layer has no layer effects".into()));
    }
    // A layer with these effects alone, to find and bind the patterns as a copied layer's are.
    let empty = Document::new("Patterns", photocraft_geom::Size::new(1, 1), ColorMode::Rgb, doc.depth);
    let (effects, holder) = bound_effects(empty.clone(), layer.effects.items.clone(), doc.patterns.clone(), &empty);
    let style = StylePreset { name: String::new(), effects, blend: None, fill_opacity: None, opacity: None, blend_if: None, builtin_reset: false };
    // Drawn with its own patterns, as it will be used.
    let mut scratch = Session::new();
    scratch.patterns.items.clone_from(&holder.patterns);
    let preview = png(STYLE_PREVIEW_SIDE, STYLE_PREVIEW_SIDE, crate::presets::styles::thumbnail(&scratch, &style, STYLE_PREVIEW_SIDE))?;
    let patterns = (!holder.patterns.is_empty()).then_some(holder);
    Ok((usable_name(&layer.name, "Layer Style"), Asset::LayerStyle { style, patterns: patterns.is_some(), preview }, patterns))
}

/// `effects` with their patterns out of `patterns` under ids that are theirs in `dest`, and `holder` with the patterns they use.
fn bound_effects(mut holder: Document, effects: Vec<Effect>, patterns: Vec<Pattern>, dest: &Document) -> (Vec<Effect>, Document) {
    let mut wearer = Layer::raster("", holder.pixel_format());
    wearer.effects.items = effects;
    holder.layers.push(wearer);
    holder.patterns = patterns;
    crate::layer_copy_cmds::bind_copied_patterns(&mut holder, dest);
    let effects = holder.layers.pop().map(|l| l.effects.items).unwrap_or_default();
    (effects, holder)
}

/// The layers a graphic is made of: the ones given, else the selected ones.
fn graphic_layers(s: &Session, p: &Value, cmd: &str) -> Result<Vec<LayerId>> {
    match layers_param(s, p, cmd)? {
        Some(ids) => Ok(ids),
        None => Ok(crate::commands::explicit_layer(s, p)?.map_or_else(|| crate::layer_multi_cmds::selected(s), |id| vec![id])),
    }
}

/// The [`graphic_layers`], cropped to what they show. The graphic is called as the topmost.
fn graphic(s: &Session, p: &Value, cmd: &str) -> Result<NewAsset> {
    let state = s.active().ok_or(EngineError::NoDocument)?;
    // A selection that is being moved is taken where it shows, and stays afloat.
    let shown = crate::float_cmds::displayed(state, (0, 0));
    let doc = shown.as_ref().unwrap_or(&state.doc);
    if !crate::layer_copy_cmds::layered(doc.mode) {
        return Err(EngineError::Other(format!("a graphic can't be kept from a {:?} document", doc.mode)));
    }
    let ids = graphic_layers(s, p, cmd)?;
    let ids = crate::layer_multi_cmds::top_level(doc, &ids);
    let top = ids.last().and_then(|id| doc.layer(*id)).ok_or_else(|| EngineError::Other("no layer is selected".into()))?;
    let name = usable_name(&top.name, "Graphic");
    let mut graphic = crate::smart_cmds::document_of_layers(doc, &name, &ids)?;
    let empty = Document::new("", graphic.size, graphic.mode, graphic.depth);
    crate::layer_copy_cmds::bind_copied_patterns(&mut graphic, &empty);
    // The named styles its type uses come along.
    graphic.text_styles.clone_from(&doc.text_styles);
    crate::layer_copy_cmds::adopt_text_styles(&mut graphic, &Default::default())?;
    // So does the document's own Basic Paragraph, or type that inherits from it would gain overrides.
    graphic.text_styles.basic.clone_from(&doc.text_styles.basic);
    let asset = Asset::Graphic { width: graphic.size.width, height: graphic.size.height, preview: preview(&graphic)? };
    Ok((name, asset, Some(graphic)))
}

/// The longest side of a graphic's preview in pixels.
const PREVIEW_SIDE: u32 = 160;
/// The side of a layer style's preview, as in the Styles panel.
const STYLE_PREVIEW_SIDE: u32 = 64;

fn preview(graphic: &Document) -> Result<String> {
    let small = photocraft_compose::thumbnail(graphic, PREVIEW_SIDE);
    png(small.width, small.height, small.pixels)
}

/// RGBA pixels as a PNG in base64.
fn png(width: u32, height: u32, pixels: Vec<u8>) -> Result<String> {
    use photocraft_codecs::{ChannelLayout, Format, Image, SampleType};
    let png = Image::from_raw(width, height, ChannelLayout::Rgba, SampleType::U8, pixels)
        .and_then(|image| photocraft_codecs::encode(&image, Format::Png, &Default::default()))
        .map_err(|e| EngineError::Other(format!("can't draw the preview: {e}")))?;
    Ok(crate::paint::tile::b64_encode(&png))
}

fn rename_item(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "library.renameItem";
    let (library, item, name) = (library_param(s, p, CMD)?, item_param(p, CMD)?, required_name(p, CMD)?);
    s.libraries()?.rename_item(&library.id, item, &name).map_err(EngineError::Other)?;
    Ok(json!({"library": library.id, "item": item, "name": name}))
}

fn duplicate_item(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "library.duplicateItem";
    let (library, item) = (library_param(s, p, CMD)?, item_param(p, CMD)?);
    let copy = s.libraries()?.duplicate_item(&library.id, item).map_err(EngineError::Other)?;
    Ok(json!({"library": library.id, "item": copy}))
}

/// Uses an item as a click on it in the panel does (#31325).
fn apply_item(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "library.applyItem";
    let (library, item) = (library_param(s, p, CMD)?, item_param(p, CMD)?);
    let overlay = match p.get("colorOverlay") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`colorOverlay` must be true or false"))?,
    };
    let asset = s.libraries()?.asset(&library.id, item).map_err(EngineError::Other)?;
    if let Some(range) = p.get("range") {
        if !range.as_array().is_some_and(|ends| ends.len() == 2 && ends.iter().all(Value::is_u64)) {
            return Err(bad(CMD, "`range` must be [start,end], two positions in the text"));
        }
        let one_layer = p.get("layers").and_then(Value::as_array).is_some_and(|ids| ids.len() == 1);
        if overlay || !one_layer || !matches!(asset, Asset::Color { .. }) {
            return Err(bad(CMD, "`range` is for a color on the text of the one layer in `layers`"));
        }
    }
    let layers = match asset {
        Asset::Color { color } if overlay => overlay_color(s, p, CMD, &color)?,
        _ if overlay => return Err(bad(CMD, "only a color goes on a layer as a Color Overlay")),
        Asset::Color { color } => use_color(s, p, CMD, color)?,
        Asset::CharacterStyle { attrs } => restyle_text(s, p, CMD, &attrs)?,
        Asset::LayerStyle { .. } => {
            let (style, patterns) = item_layer_style(s, &library.id, item)?;
            replace_style(s, p, CMD, &style, patterns)?
        }
        Asset::Graphic { .. } => return Err(EngineError::Other("a graphic is not something a layer can take".into())),
    };
    Ok(json!({"library": library.id, "item": item, "layers": layers.into_iter().map(|id| id.0).collect::<Vec<_>>()}))
}

/// The layers of the document that `layers` lists.
fn layers_param(s: &Session, p: &Value, cmd: &str) -> Result<Option<Vec<LayerId>>> {
    let Some(value) = p.get("layers").filter(|v| !v.is_null()) else { return Ok(None) };
    let ids: Option<Vec<LayerId>> = value.as_array().and_then(|ids| ids.iter().map(|id| id.as_u64().map(LayerId)).collect());
    let ids = ids.ok_or_else(|| bad(cmd, "`layers` must be a list of layer ids"))?;
    match ids.iter().find(|id| s.active().is_none_or(|d| d.doc.layer(**id).is_none())) {
        Some(missing) => Err(EngineError::NoLayer(*missing)),
        None => Ok(Some(ids)),
    }
}

/// The layers `p` lists, else the selected ones.
fn wanted_layers(s: &Session, p: &Value, cmd: &str) -> Result<Vec<LayerId>> {
    Ok(layers_param(s, p, cmd)?.unwrap_or_else(|| crate::layer_multi_cmds::selected(s)))
}

/// Those of `ids` that are type.
fn type_layers(s: &Session, mut ids: Vec<LayerId>) -> Vec<LayerId> {
    ids.retain(|id| s.active().is_some_and(|d| matches!(d.doc.layer(*id).map(|l| &l.content), Some(LayerContent::Text(_)))));
    ids
}

/// `color` as a document of `mode` keeps it: with its own inks or Lab values where the document has them, else in RGB.
fn color_in(s: &Session, mode: ColorMode, color: &SwatchColor) -> Color {
    let own = |c: [f32; 4]| Color { mode, c: c.map(|v| v.clamp(0.0, 1.0)), alpha: 1.0 };
    match (mode, *color) {
        (ColorMode::Cmyk, SwatchColor::Cmyk(inks)) => own(inks),
        (ColorMode::Lab, SwatchColor::Lab([l, a, b])) => own([l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0, 0.0]),
        _ => {
            let [r, g, b] = SwatchConv::new(s).rgb(color);
            Color::rgb(r, g, b)
        }
    }
}

/// A selection that is being moved lands before its document changes, in a step of its own. Not before a refusal, and not for what
/// changes no document: `float_cmds` leaves both to the libraries' commands.
fn land_selection(s: &mut Session) -> Result<()> {
    if s.active().is_some_and(|d| crate::float_cmds::floating(d).is_some()) {
        crate::float_cmds::drop_floating(s)?;
    }
    Ok(())
}

/// Those of `ids`, type layers, that are not locked.
fn unlocked_type(s: &Session, mut ids: Vec<LayerId>) -> Vec<LayerId> {
    ids.retain(|id| s.active().is_some_and(|d| crate::type_cmds::check_text_unlocked(&d.doc, *id).is_ok()));
    ids
}

/// The foreground colour, and the colour of the type among the layers. Locked type keeps its own.
fn use_color(s: &mut Session, p: &Value, cmd: &str, color: SwatchColor) -> Result<Vec<LayerId>> {
    let ids = unlocked_type(s, type_layers(s, wanted_layers(s, p, cmd)?));
    if let Some(d) = s.active() {
        let ink = color_in(s, d.doc.mode, &color);
        restyle(s, &ids, p.get("range"), "Set color", &|style| style.color = ink)?;
    }
    crate::swatch_cmds::pick(s, 0, color);
    Ok(ids)
}

/// The type among the layers gets the whole style: also what the style leaves at its default. Locked type is passed over, unless
/// there is no other.
fn restyle_text(s: &mut Session, p: &Value, cmd: &str, attrs: &StyleAttrs) -> Result<Vec<LayerId>> {
    let unusable = |e: String| EngineError::Other(format!("can't use the character style: {e}"));
    let style = apply_attrs(&CharStyle::default(), attrs).map_err(unusable)?;
    if !crate::type_cmds::type_size_in_range(f64::from(style.size_pt)) {
        return Err(unusable(format!("no type can have a size of {} pt", style.size_pt)));
    }
    let wanted = type_layers(s, wanted_layers(s, p, cmd)?);
    let Some(first) = wanted.first().copied() else { return Err(EngineError::Other("select a type layer".into())) };
    let ids = unlocked_type(s, wanted);
    if ids.is_empty() {
        crate::type_cmds::check_text_unlocked(&s.active().ok_or(EngineError::NoDocument)?.doc, first)?;
    }
    // The document's named style the text had is not this one.
    restyle(s, &ids, None, "Apply character style", &|style| {
        *style = CharStyle { style_sheet: None, ..apply_attrs(style, attrs).unwrap_or_else(|_| style.clone()) };
    })?;
    Ok(ids)
}

/// Changes all the text of the unlocked type layers `ids`, or the characters `range` of the only one, as one history state; none when it is
/// so already.
fn restyle(s: &mut Session, ids: &[LayerId], range: Option<&Value>, label: &str, change: &dyn Fn(&mut CharStyle)) -> Result<()> {
    let target = match (range, ids) {
        (Some(range), [only]) => json!({"layer": only.0, "range": range}),
        _ => json!({"layers": ids.iter().map(|id| id.0).collect::<Vec<_>>()}),
    };
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let has_it = |id: &LayerId| {
        let Some(LayerContent::Text(text)) = doc.layer(*id).map(|l| &l.content) else { return true };
        let (from, to) = crate::type_cmds::range_param(&text.text, &target);
        let mut end = 0;
        text.char_runs().into_iter().all(|run| {
            let start = end;
            end += run.len;
            let mut style = run.style.clone();
            change(&mut style);
            style == run.style || (run.len > 0 && (from == to || end <= from || start >= to))
        })
    };
    if ids.iter().all(has_it) {
        return Ok(());
    }
    land_selection(s)?;
    crate::type_cmds::with_text_targets(s, &target, label, |text, (a, b)| {
        crate::type_cmds::style_range(text, a, b, change);
        Ok(())
    })?;
    Ok(())
}

/// The layers effects can go to, as the Styles panel's.
fn style_layers(s: &Session, p: &Value, cmd: &str) -> Result<Vec<LayerId>> {
    let ids = wanted_layers(s, p, cmd)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if !crate::layer_copy_cmds::layered(doc.mode) {
        return Err(EngineError::Other(format!("a {:?} document has no layer effects", doc.mode)));
    }
    if ids.is_empty() {
        return Err(EngineError::Other("select a layer".into()));
    }
    crate::presets::styles::check_background(s, &ids, cmd)?;
    crate::presets::styles::check_locks(s, &ids)?;
    Ok(ids)
}

/// Changes the effects of the layers `ids`, as one history state; none when they are so already.
fn change_effects(s: &mut Session, ids: &[LayerId], label: &str, patterns: Vec<Pattern>, change: &dyn Fn(&mut Layer)) -> Result<()> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let has_it = |id: &LayerId| {
        doc.layer(*id).is_some_and(|layer| {
            let mut changed = layer.clone();
            change(&mut changed);
            changed.effects.items == layer.effects.items && layer.effects.enabled && changed.blend_if == layer.blend_if
        })
    };
    if ids.iter().all(has_it) {
        return Ok(());
    }
    land_selection(s)?;
    s.edit(label, |doc, _| {
        crate::layer_copy_cmds::add_landed_patterns(doc, patterns);
        for id in ids {
            crate::extra_cmds::background_to_layer(doc, *id);
            change(doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?);
        }
        Ok(())
    })
}

/// A Color Overlay in the colour, Normal at 100 %. One the layer has already takes the colour and shows, and keeps its blending.
fn overlay_color(s: &mut Session, p: &Value, cmd: &str, color: &SwatchColor) -> Result<Vec<LayerId>> {
    let ids = style_layers(s, p, cmd)?;
    let mode = s.active().ok_or(EngineError::NoDocument)?.doc.mode;
    let new = color_in(s, mode, color).in_mode(mode);
    change_effects(s, &ids, "Apply color overlay", Vec::new(), &|layer| {
        match layer.effects.items.iter_mut().find(|effect| matches!(effect, Effect::ColorOverlay { .. })) {
            Some(Effect::ColorOverlay { common, color }) => (common.enabled, *color) = (true, new),
            _ => layer.effects.items.push(Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: new }),
        }
        photocraft_doc::sort_effects_canonical(&mut layer.effects.items);
        layer.effects.enabled = true;
        crate::layer_style::discard_preserved_style_blocks(layer);
    })?;
    Ok(ids)
}

/// The effects of the style in the place of the layers' own.
fn replace_style(s: &mut Session, p: &Value, cmd: &str, style: &StylePreset, patterns: Vec<Pattern>) -> Result<Vec<LayerId>> {
    let ids = style_layers(s, p, cmd)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let holder = Document::new("Patterns", photocraft_geom::Size::new(1, 1), ColorMode::Rgb, doc.depth);
    let (effects, holder) = bound_effects(holder, style.effects.clone(), patterns, doc);
    let effects: Vec<Effect> = effects.into_iter().map(|effect| effect.in_mode(doc.mode)).collect();
    let new = holder.patterns.into_iter().filter(|pattern| !doc.patterns.iter().any(|held| held.id == pattern.id)).collect();
    let ranges = style.blend_if_ranges(doc.mode)?;
    change_effects(s, &ids, "Apply Style", new, &|layer| crate::presets::styles::apply_to_layer(layer, style, &effects, &ranges, false))?;
    Ok(ids)
}

/// Another colour for a colour item. A name that was only the colour's hex value goes with it.
fn set_color(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "library.setColor";
    let (library, item) = (library_param(s, p, CMD)?, item_param(p, CMD)?);
    let color = color_from_param(p.get("color").ok_or_else(|| bad(CMD, "pass `color`"))?).map_err(|e| bad(CMD, e))?;
    let libraries = s.libraries()?;
    let found = libraries.items(&library.id).map_err(EngineError::Other)?.found;
    let Some(LibraryItem { name, asset, .. }) = found.into_iter().find(|entry| entry.id == item) else {
        return Err(bad(CMD, format!("there is no item `{item}` in this library")));
    };
    let Asset::Color { color: old } = asset else { return Err(EngineError::Other("the library item is not a color".into())) };
    let (old_name, ..) = color_asset(s, old);
    let (new_name, asset, _) = color_asset(s, color);
    let name = if name == old_name { new_name } else { name };
    libraries.change_item(&library.id, item, &name, &asset).map_err(EngineError::Other)?;
    Ok(json!({"library": library.id, "item": item, "name": name}))
}

fn remove_item(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "library.removeItem";
    let (library, item) = (library_param(s, p, CMD)?, item_param(p, CMD)?);
    s.libraries()?.remove_item(&library.id, item).map_err(EngineError::Other)?;
    Ok(json!({"library": library.id, "item": item}))
}

fn document(s: &Session, library: &str, item: &str) -> Result<Option<Document>> {
    let bytes = s.libraries()?.document(library, item).map_err(EngineError::Other)?;
    bytes.map(|bytes| photocraft_format::load_from_bytes(&bytes).map_err(|e| EngineError::Other(format!("can't read the library item: {e}")))).transpose()
}

/// The document of a graphic, by the ids of its library and itself: its layers as they were added.
pub fn graphic_document(s: &Session, library: &str, item: &str) -> Result<Document> {
    document(s, library, item)?.ok_or_else(|| EngineError::Other("the library item is not a graphic".into()))
}

/// A layer style, by the ids of its library and itself, with the patterns its effects paint with.
pub fn item_layer_style(s: &Session, library: &str, item: &str) -> Result<(StylePreset, Vec<Pattern>)> {
    match s.libraries()?.asset(library, item).map_err(EngineError::Other)? {
        Asset::LayerStyle { style, patterns, .. } => match document(s, library, item)? {
            None if patterns => Err(EngineError::Other("the patterns of the layer style are missing".into())),
            document => Ok((style, document.map(|d| d.patterns).unwrap_or_default())),
        },
        _ => Err(EngineError::Other("the library item is not a layer style".into())),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    let spec = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        spec(
            "library.list",
            "List Libraries",
            "{} → libraries [{id,name,items,created,modified}] (items: how many are on the disk, with those that can't be read; dates in ms since 1970), problems (files that can't be read), stored (false: this session has no settings store, so its libraries end with it)",
            list,
        ),
        spec("library.get", "Show Library", r##"{"library":id|name} → library, name, items [{id,type,name,created,modified,size,…}], problems, stored"##, get),
        spec("library.create", "Create New Library", r##"{"name":str} → library (its id), name, stored"##, create),
        spec("library.rename", "Rename Library", r##"{"library":id|name,"name":str}"##, rename),
        spec("library.delete", "Delete Library", r##"{"library":id|name} (with everything in it; can't be undone)"##, delete),
        spec(
            "library.add",
            "Add to Library",
            r##"{"library":id|name,"type":"color|textColor|strokeColor|characterStyle|layerStyle|graphic|all","name":str? (default a color's hex value, a character style's font, else the layer's name),"color":"#rrggbb"|{"model":"rgb|hsb|cmyk|lab|gray","values":[…]}? (color; default the foreground color),"layer":id? (the other types; default the active layer, for a graphic the selected layers),"layers":[id,…]? (graphic)} → library, item (its id), name, stored; `all` (the foreground color and everything the layer has) → library, items [{item,name}], stored. Leaves the document as it is"##,
            add,
        ),
        spec("library.renameItem", "Rename Library Item", r##"{"library":id|name,"item":id,"name":str}"##, rename_item),
        spec("library.duplicateItem", "Duplicate Library Item", r##"{"library":id|name,"item":id} → item (the copy, with the same name)"##, duplicate_item),
        spec("library.removeItem", "Delete Library Item", r##"{"library":id|name,"item":id}"##, remove_item),
        CommandSpec {
            journal: true,
            ..spec(
                "library.applyItem",
                "Apply Library Item",
                r##"{"library":id|name,"item":id,"layers":[ids]? (default: the selected layers),"range":[start,end]? (characters: a color on a part of the text of the one layer in "layers"),"colorOverlay":bool=false (a color as a Color Overlay effect)} → layers (those it went to). A color becomes the foreground color, also without a document, and the color of the type among the layers; a character style restyles that type; a layer style replaces the layers' effects"##,
                apply_item,
            )
        },
        spec(
            "library.setColor",
            "Edit Library Color",
            r##"{"library":id|name,"item":id (a color),"color":"#rrggbb"|{"model","values"}} → name (a name that was the color's hex value follows)"##,
            set_color,
        ),
    ]
}

#[cfg(test)]
#[path = "asset_library_store_tests.rs"]
mod asset_library_store_tests;
