//! Style Options of a character or paragraph style: what the pages of its dialog (`options_dialog`) show and change,
//! and the one conversion from a style to the values the type panels show.

use craft::text::ui::character::{
    BaselinePosition, Caps, CharacterChange, CharacterValues, Kerning, Leading, ParagraphChange, ParagraphDirection, ParagraphValues, StyleAttribute,
    StyleOptionValues, StyleOptionsChange, TextAlign,
};
use craft::theme::Rgba;
use photocraft_doc::text::{CharStyle, Digits, FontFeature, ParagraphStyle};
use photocraft_engine::type_extra_cmds::feature_on;
use serde_json::{Value, json};

/// The engine's attribute key of a style attribute (`attrs`, `characterAttrs`, `paragraphAttrs`, `resolved`).
/// `OpenType` has no key of its own: its boxes are several attributes ([`feature_attrs`]). Nor has an attribute this
/// build does not know (the enum is `non_exhaustive`).
pub(crate) fn attribute_key(attribute: StyleAttribute) -> &'static str {
    match attribute {
        StyleAttribute::Font => "font_family",
        StyleAttribute::Size => "size_pt",
        StyleAttribute::Leading => "leading_pt",
        StyleAttribute::Tracking => "tracking",
        StyleAttribute::BaselineShift => "baseline_shift_pt",
        StyleAttribute::Color => "color",
        StyleAttribute::FauxBold => "faux_bold",
        StyleAttribute::FauxItalic => "faux_italic",
        StyleAttribute::Underline => "underline",
        StyleAttribute::Strikethrough => "strikethrough",
        StyleAttribute::Align => "align",
        StyleAttribute::FirstLineIndent => "first_line_indent_pt",
        StyleAttribute::StartIndent => "start_indent_pt",
        StyleAttribute::EndIndent => "end_indent_pt",
        StyleAttribute::SpaceBefore => "space_before_pt",
        StyleAttribute::SpaceAfter => "space_after_pt",
        StyleAttribute::Hyphenate => "hyphenate",
        StyleAttribute::Kerning => "kerning",
        StyleAttribute::Case => "caps",
        StyleAttribute::Position => "baseline",
        StyleAttribute::UprightRoman => "rotate_roman",
        StyleAttribute::VerticalScale => "vertical_scale",
        StyleAttribute::HorizontalScale => "horizontal_scale",
        StyleAttribute::Language => "language",
        _ => "",
    }
}

/// The keys an attribute can store beside [`attribute_key`]: unsetting it clears them too.
fn further_keys(attribute: StyleAttribute) -> &'static [&'static str] {
    match attribute {
        StyleAttribute::Font => &["font_style", "postscript_name", "weight", "italic"],
        StyleAttribute::Kerning => &["kern"],
        _ => &[],
    }
}

fn is_paragraph_attribute(attribute: StyleAttribute) -> bool {
    matches!(
        attribute,
        StyleAttribute::Align
            | StyleAttribute::FirstLineIndent
            | StyleAttribute::StartIndent
            | StyleAttribute::EndIndent
            | StyleAttribute::SpaceBefore
            | StyleAttribute::SpaceAfter
            | StyleAttribute::Hyphenate
    )
}

/// The engine's name of an alignment.
fn align_name(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "Left",
        TextAlign::Center => "Center",
        TextAlign::Right => "Right",
        TextAlign::JustifyLeft => "JustifyLeft",
        TextAlign::JustifyCenter => "JustifyCenter",
        TextAlign::JustifyRight => "JustifyRight",
        TextAlign::JustifyAll => "JustifyAll",
        // `TextAlign` is `#[non_exhaustive]`: a later alignment the engine has no name for is Left, the default.
        _ => "Left",
    }
}

fn align_of(align: photocraft_doc::text::TextAlign) -> TextAlign {
    use photocraft_doc::text::TextAlign as A;
    match align {
        A::Left => TextAlign::Left,
        A::Center => TextAlign::Center,
        A::Right => TextAlign::Right,
        A::JustifyLeft => TextAlign::JustifyLeft,
        A::JustifyCenter => TextAlign::JustifyCenter,
        A::JustifyRight => TextAlign::JustifyRight,
        A::JustifyAll => TextAlign::JustifyAll,
    }
}

/// The values the Character controls show for `style`.
pub(crate) fn character_values(style: &CharStyle) -> CharacterValues {
    use photocraft_doc::text as d;
    let family = if style.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY.to_string() } else { style.font_family.clone() };
    let mut opentype = Vec::new();
    if style.ligatures {
        opentype.push("liga");
    }
    if style.discretionary_ligatures {
        opentype.push("dlig");
    }
    // The framework's value structs are `#[non_exhaustive]`: built from their default, field by field.
    let mut values = CharacterValues::default();
    values.family = Some(family);
    values.style = Some(crate::type_tool::selected_style(style));
    values.size = Some(style.size_pt);
    values.leading = Some(style.leading_pt.map_or(Leading::Auto, Leading::Fixed));
    values.kerning = Some(match style.kerning {
        // A style that stores only `kern` keeps the mode Metrics, but the number replaces the font's pair kerning in the
        // layout: it is what spaces the text.
        d::Kerning::Metrics if style.kern != 0.0 => Kerning::Manual(style.kern),
        d::Kerning::Metrics => Kerning::Metrics,
        d::Kerning::Optical => Kerning::Optical,
        d::Kerning::Off => Kerning::Manual(style.kern),
    });
    values.tracking = Some(style.tracking);
    values.vertical_scale = Some(style.vertical_scale * 100.0);
    values.horizontal_scale = Some(style.horizontal_scale * 100.0);
    values.baseline_shift = Some(style.baseline_shift_pt);
    values.color = Some(Rgba(style.color.to_rgba8()));
    values.faux_bold = Some(style.faux_bold);
    values.faux_italic = Some(style.faux_italic);
    values.caps = Some(match style.caps {
        d::Caps::Normal => Caps::Normal,
        d::Caps::SmallCaps => Caps::SmallCaps,
        d::Caps::AllCaps => Caps::AllCaps,
    });
    values.position = Some(match style.baseline {
        d::FontBaseline::Normal => BaselinePosition::Normal,
        d::FontBaseline::Superscript => BaselinePosition::Superscript,
        d::FontBaseline::Subscript => BaselinePosition::Subscript,
    });
    values.underline = Some(style.underline);
    values.strikethrough = Some(style.strikethrough);
    values.upright_roman = Some(!style.rotate_roman);
    values.opentype = opentype;
    values.language = style.language.clone();
    values.digits = Some(digit_name(style.digits).to_string());
    values.axes = stored_axes(style);
    values
}

/// The variable-font axis values `style` stores, as the axis controls take them (#12658): without them the sliders and
/// the instance list show the font's defaults once the edit ends, as if the settings had been undone. `None` when the
/// style sets no axis, so the sliders show what the style's weight and italic draw.
fn stored_axes(style: &CharStyle) -> Option<Vec<([u8; 4], f32)>> {
    let axes: Vec<([u8; 4], f32)> = style.variations.iter().filter(|v| v.value.is_finite()).filter_map(|v| Some((axis_tag(&v.axis)?, v.value))).collect();
    (!axes.is_empty()).then_some(axes)
}

/// A stored axis name as a 4-byte tag: the axis commands store tags with their trailing spaces trimmed, so a shorter
/// name is padded back with spaces. `None` for an empty or longer name.
fn axis_tag(axis: &str) -> Option<[u8; 4]> {
    let bytes = axis.as_bytes();
    let mut tag = [b' '; 4];
    tag.get_mut(..bytes.len()).filter(|_| !bytes.is_empty())?.copy_from_slice(bytes);
    Some(tag)
}

/// The engine's `digits` name of a digit style.
pub(crate) fn digit_name(d: Digits) -> &'static str {
    match d {
        Digits::AsTyped => "asTyped",
        Digits::Western => "western",
        Digits::Contextual => "contextual",
        Digits::Devanagari => "devanagari",
        Digits::Bengali => "bengali",
        Digits::Gurmukhi => "gurmukhi",
        Digits::Gujarati => "gujarati",
        Digits::Odia => "odia",
        Digits::Tamil => "tamil",
        Digits::Telugu => "telugu",
        Digits::Kannada => "kannada",
        Digits::Malayalam => "malayalam",
        Digits::ArabicIndic => "arabicIndic",
        Digits::Persian => "persian",
    }
}

/// The values the Paragraph controls show for `style`.
pub(crate) fn paragraph_values(style: &ParagraphStyle) -> ParagraphValues {
    use photocraft_doc::text::TextDirection as D;
    let mut values = ParagraphValues::default();
    values.align = Some(align_of(style.align));
    values.direction = Some(match style.direction {
        D::Auto => ParagraphDirection::Automatic,
        D::Ltr => ParagraphDirection::LeftToRight,
        D::Rtl => ParagraphDirection::RightToLeft,
    });
    values.start_indent = Some(style.start_indent_pt);
    values.end_indent = Some(style.end_indent_pt);
    values.first_line_indent = Some(style.first_line_indent_pt);
    values.space_before = Some(style.space_before_pt);
    values.space_after = Some(style.space_after_pt);
    values.hyphenate = Some(style.hyphenate);
    values
}

/// The engine's name of a case; a later one it has no name for is Normal, the default.
fn caps_name(caps: Caps) -> &'static str {
    match caps {
        Caps::AllCaps => "AllCaps",
        Caps::SmallCaps => "SmallCaps",
        _ => "Normal",
    }
}

/// The engine's name of a position; a later one it has no name for is Normal, the default.
fn position_name(position: BaselinePosition) -> &'static str {
    match position {
        BaselinePosition::Superscript => "Superscript",
        BaselinePosition::Subscript => "Subscript",
        _ => "Normal",
    }
}

/// The attributes one field change sets, in the engine's keys; `None` for a change the rows do not offer.
fn change_attrs(change: &StyleOptionsChange) -> Option<Value> {
    Some(match change {
        StyleOptionsChange::Character(c) => match c {
            CharacterChange::Family(f) => json!({ "font": f }),
            CharacterChange::Style(s) => json!({ "fontStyle": s }),
            CharacterChange::Size(v) => json!({ "size_pt": v }),
            CharacterChange::Leading(Leading::Auto) => json!({ "leading_pt": null }),
            CharacterChange::Leading(Leading::Fixed(v)) => json!({ "leading_pt": v }),
            CharacterChange::Tracking(v) => json!({ "tracking": v }),
            CharacterChange::BaselineShift(v) => json!({ "baseline_shift_pt": v }),
            // The model's own fields, a share of 1: the panel's key `verticalScale` ignores 0 %.
            CharacterChange::VerticalScale(v) => json!({ "vertical_scale": f64::from(*v) / 100.0 }),
            CharacterChange::HorizontalScale(v) => json!({ "horizontal_scale": f64::from(*v) / 100.0 }),
            CharacterChange::Language(tag) => json!({ "language": tag }),
            CharacterChange::FauxBold(v) => json!({ "faux_bold": v }),
            CharacterChange::FauxItalic(v) => json!({ "faux_italic": v }),
            CharacterChange::Underline(v) => json!({ "underline": v }),
            CharacterChange::Strikethrough(v) => json!({ "strikethrough": v }),
            CharacterChange::Caps(caps) => json!({ "caps": caps_name(*caps) }),
            CharacterChange::Position(position) => json!({ "baseline": position_name(*position) }),
            CharacterChange::UprightRoman(upright) => json!({ "rotate_roman": !upright }),
            _ => return None,
        },
        StyleOptionsChange::Paragraph(p) => match p {
            ParagraphChange::Align(a) => json!({ "align": align_name(*a) }),
            ParagraphChange::StartIndent(v) => json!({ "start_indent_pt": v }),
            ParagraphChange::EndIndent(v) => json!({ "end_indent_pt": v }),
            ParagraphChange::FirstLineIndent(v) => json!({ "first_line_indent_pt": v }),
            ParagraphChange::SpaceBefore(v) => json!({ "space_before_pt": v }),
            ParagraphChange::SpaceAfter(v) => json!({ "space_after_pt": v }),
            ParagraphChange::Hyphenate(v) => json!({ "hyphenate": v }),
            _ => return None,
        },
        _ => return None,
    })
}

/// The tags of the OpenType page's boxes.
const OPENTYPE_BOXES: [&str; 10] = ["liga", "calt", "dlig", "swsh", "onum", "salt", "titl", "ornm", "ordn", "frac"];

/// The entries of the `features` list among the attributes `attrs` that this build can read.
fn features_of(attrs: &Value) -> Vec<FontFeature> {
    let entries = attrs.get("features").and_then(Value::as_array);
    entries.into_iter().flatten().filter_map(|entry| serde_json::from_value(entry.clone()).ok()).collect()
}

/// The OpenType boxes that are ticked for a character style with the attributes `attrs`. A feature the style does not
/// set is off, Standard Ligatures and Contextual Alternates too, although text has them by default. A feature with an
/// alternate number above 1 is on, as in a paragraph style ([`in_use`]).
fn ticked_features(attrs: &Value) -> Vec<&'static str> {
    let on = |key: &str| attrs.get(key).and_then(Value::as_bool).unwrap_or(false);
    let own =
        CharStyle { ligatures: on("ligatures"), discretionary_ligatures: on("discretionary_ligatures"), features: features_of(attrs), ..CharStyle::default() };
    let ticked = |tag: &str| {
        if matches!(tag, "liga" | "dlig") { feature_on(&own, tag) } else { own.features.iter().find(|f| f.tag == tag).is_some_and(|f| f.value > 0) }
    };
    OPENTYPE_BOXES.into_iter().filter(|tag| ticked(tag)).collect()
}

/// The OpenType boxes that are ticked for a paragraph style, which results in `style` (#29170).
fn resulting_features(style: &CharStyle) -> Vec<&'static str> {
    let on = |tag: &str| if matches!(tag, "liga" | "dlig") { feature_on(style, tag) } else { in_use(&style.features, tag, true) };
    OPENTYPE_BOXES.into_iter().filter(|tag| on(tag)).collect()
}

/// Whether text with `features` is drawn with the feature `tag`: a number above 1 picks one of several alternates. Text
/// without a `calt` entry has contextual alternates, so they are on until a style switches them off; a character style
/// shows only what it sets (`calt_by_default` off).
fn in_use(features: &[FontFeature], tag: &str, calt_by_default: bool) -> bool {
    features.iter().find(|feature| feature.tag == tag).map_or(calt_by_default && tag == "calt", |feature| feature.value > 0)
}

/// Gives a box that an edit switched back to where it stood at the opening its entry of then again in `pending`, the
/// `features` list of a style after the edit: an alternate's number, or none. The style's features were those of
/// `opening` then (what a paragraph style resulted in, or what a character style sets itself), and those of `before`
/// right before the edit. A character style that had no entry keeps the 0 the box was switched off with.
pub(super) fn switch_boxes_back(pending: &mut Value, before: &Value, opening: &Value, paragraph: bool) {
    let entry = |attrs: &Value, tag: &str| attrs["features"].as_array().and_then(|list| list.iter().find(|feature| feature["tag"] == tag).cloned());
    let (now, was, then) = (features_of(&json!({ "features": pending })), features_of(before), features_of(opening));
    let Some(features) = pending.as_array_mut() else { return };
    for tag in OPENTYPE_BOXES {
        let on = in_use(&now, tag, paragraph);
        if on == in_use(&was, tag, paragraph) || on != in_use(&then, tag, paragraph) {
            continue;
        }
        match (features.iter().position(|feature| feature["tag"] == tag), entry(opening, tag)) {
            (Some(at), Some(then)) => features[at] = then,
            (Some(at), None) if paragraph => drop(features.remove(at)),
            _ => {}
        }
    }
}

/// The `features` list an edit of `style`, an entry of the style list, starts from: its own as stored, or else what a
/// paragraph style inherits.
pub(super) fn feature_source(style: &Value, paragraph: bool) -> Value {
    let own = &style[if paragraph { "characterAttrs" } else { "attrs" }]["features"];
    if paragraph && own.is_null() { style["resolved"]["character"]["features"].clone() } else { own.clone() }
}

/// The list `now` with the changes that lead from the list `before` to `pending`. An entry is told from the entry of the
/// same place among those of its tag, so a tag that the list has twice changes at the entry that was edited.
pub(super) fn merged_features(pending: &Value, before: &Value, now: &Value) -> Value {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let (pending, before, mut merged) = (list(pending), list(before), list(now));
    let of = |list: &[Value], tag: &Value| list.iter().position(|feature| feature["tag"] == *tag);
    // The `nth` entry of `tag` in `list`.
    let nth = |list: &[Value], tag: &Value, place: usize| list.iter().enumerate().filter(|(_, feature)| feature["tag"] == *tag).nth(place).map(|(at, _)| at);
    merged.retain(|feature| of(&before, &feature["tag"]).is_none() || of(&pending, &feature["tag"]).is_some());
    for (at, feature) in pending.iter().enumerate() {
        let place = pending[..at].iter().filter(|earlier| earlier["tag"] == feature["tag"]).count();
        if nth(&before, &feature["tag"], place).is_some_and(|was| before[was] == *feature) {
            continue;
        }
        match nth(&merged, &feature["tag"], place) {
            Some(slot) => merged[slot].clone_from(feature),
            None => merged.push(feature.clone()),
        }
    }
    json!(merged)
}

/// The attributes that switch the OpenType feature `tag` in a style whose features are those of `attrs`: a character
/// style's own attributes, or what a paragraph style results in. The command replaces `features` as a whole, so the
/// list keeps its other entries as they are, also one this build can't read; off is stored as 0. The first entry of a tag is the switch ([`feature_on`]).
fn feature_attrs(attrs: &Value, tag: &str, on: bool) -> Value {
    match tag {
        "liga" => json!({ "ligatures": on }),
        "dlig" => json!({ "discretionary_ligatures": on }),
        _ => {
            let mut features = attrs.get("features").and_then(Value::as_array).cloned().unwrap_or_default();
            let switch = json!(FontFeature { tag: tag.to_owned(), value: u16::from(on) });
            match features.iter_mut().find(|feature| feature["tag"] == tag) {
                Some(feature) => *feature = switch,
                None => features.push(switch),
            }
            json!({ "features": features })
        }
    }
}

/// Where the engine keeps the inherited value of `attribute` in a style list entry.
fn resolved(style: &Value, paragraph: bool, attribute: StyleAttribute) -> &Value {
    if is_paragraph_attribute(attribute) {
        &style["resolved"]["paragraph"]
    } else if paragraph {
        &style["resolved"]["character"]
    } else {
        &style["resolved"]
    }
}

/// One committed change of the editor.
pub(super) enum Edit {
    /// The style's new name.
    Rename(String),
    /// The parameters of the style's `set` command, without the id.
    Set(Value),
}

/// What one committed change of the editor over `style` does; `None` for a change that does nothing.
pub(super) fn edit_of(style: &Value, paragraph: bool, change: &StyleOptionsChange) -> Option<Edit> {
    match change {
        StyleOptionsChange::Rename(name) => {
            // An empty name reaches the character styles' dialog, whose OK refuses it with a message.
            let name = name.trim();
            (!(paragraph && name.is_empty()) && name != style["name"].as_str().unwrap_or("")).then(|| Edit::Rename(name.to_owned()))
        }
        StyleOptionsChange::Include { attribute, on, .. } => {
            let key = attribute_key(*attribute);
            if key.is_empty() {
                return None;
            }
            Some(Edit::Set(if *on {
                let resolved = resolved(style, paragraph, *attribute);
                let mut attrs = json!({ key: resolved[key] });
                // A shown number is `kerning: Off` and its `kern`.
                if *attribute == StyleAttribute::Kerning {
                    attrs["kern"] = resolved["kern"].clone();
                }
                // An unset alignment shows no tick, so ticking it stands the text upright whatever it inherits.
                if *attribute == StyleAttribute::UprightRoman {
                    attrs[key] = json!(false);
                }
                json!({ "attrs": attrs })
            } else {
                let clear: Vec<&str> = std::iter::once(key).chain(further_keys(*attribute).iter().copied()).collect();
                json!({ "clear": clear })
            }))
        }
        StyleOptionsChange::Character(CharacterChange::OpenType { tag, on, .. }) => {
            Some(Edit::Set(json!({ "attrs": feature_attrs(&json!({ "features": feature_source(style, paragraph) }), tag, *on) })))
        }
        // The command stores a number as `kerning` and `kern`. Metrics and Optical add `kern` to the pairs, so they store
        // 0: without it the number of a paragraph style below would still space the text.
        StyleOptionsChange::Character(CharacterChange::Kerning(kerning)) => Some(Edit::Set(match kerning {
            Kerning::Manual(value) => json!({ "attrs": { "kerning": value } }),
            Kerning::Optical => json!({ "attrs": { "kerning": "Optical", "kern": 0.0 } }),
            _ => json!({ "attrs": { "kerning": "Metrics", "kern": 0.0 } }),
        })),
        other => change_attrs(other).map(|attrs| Edit::Set(json!({ "attrs": attrs }))),
    }
}

/// The values the editor shows for `rows` of `style`, an entry of the style list, and the character style it
/// resolves to.
pub(super) fn option_values(style: &Value, paragraph: bool, rows: &[StyleAttribute]) -> (StyleOptionValues, CharStyle) {
    let (char_attrs, para_attrs) = if paragraph { (&style["characterAttrs"], &style["paragraphAttrs"]) } else { (&style["attrs"], &Value::Null) };
    let char_style: CharStyle = serde_json::from_value(resolved(style, paragraph, StyleAttribute::Size).clone()).unwrap_or_default();
    let mut values = StyleOptionValues::new(style["name"].as_str().unwrap_or(""), character_values(&char_style));
    if paragraph {
        let para_style: ParagraphStyle = serde_json::from_value(style["resolved"]["paragraph"].clone()).unwrap_or_default();
        values.paragraph = Some(paragraph_values(&para_style));
    }
    values.included = rows
        .iter()
        .copied()
        .filter(|a| {
            let attrs = if is_paragraph_attribute(*a) { para_attrs } else { char_attrs };
            // The further keys of a font do not make its row set; a lone `kern` does, so that it can be unset.
            attrs.get(attribute_key(*a)).is_some() || (*a == StyleAttribute::Kerning && attrs.get("kern").is_some())
        })
        .collect();
    // The check of a character style is off until the style sets the alignment, although its text stands upright by
    // default. A paragraph style's options show what the style results in.
    if !paragraph && !values.includes(StyleAttribute::UprightRoman) {
        values.character.upright_roman = Some(false);
    }
    if rows.contains(&StyleAttribute::OpenType) {
        values.character.opentype = if paragraph { resulting_features(&char_style) } else { ticked_features(char_attrs) };
    }
    (values, char_style)
}
