use super::editing::edit_home;
use super::insertion_style;
use super::{LayerId, PhotocraftApp, TextLayer, json, text_layer};
use crate::color_picker_ui::document_color;

/// Representative for the displayed properties: the edit layer, else a selected type layer.
pub(crate) fn target(app: &PhotocraftApp) -> Option<(u64, Option<[usize; 2]>)> {
    if let Some(ed) = &app.ui.text_edit {
        let (a, b) = (ed.caret.min(ed.anchor), ed.caret.max(ed.anchor));
        return Some((ed.layer, (a < b).then_some([a, b])));
    }
    let st = app.session.active()?;
    let id = st
        .active_layer
        .filter(|id| text_layer(&st.doc, *id).is_some())
        .or_else(|| st.selected_layers().iter().copied().find(|id| text_layer(&st.doc, *id).is_some()))?;
    Some((id.0, None))
}

/// The type layer whose properties the Type controls and dialogs show (see [`target`]).
pub(crate) fn target_text(app: &PhotocraftApp) -> Option<&TextLayer> {
    let (id, _) = target(app)?;
    text_layer(&target_doc(app)?.doc, LayerId(id))
}

/// The document [`target`]'s layer is in: a text edit's own, which can stay in a background
/// document where the same layer id may name another layer, else the active one.
pub(super) fn target_doc(app: &PhotocraftApp) -> Option<&photocraft_engine::DocState> {
    match &app.ui.text_edit {
        Some(ed) => app.session.documents().get(edit_home(app, ed)?).map(|st| &**st),
        None => app.session.active(),
    }
}

/// Snapshot the mutation scope separately from the representative used to display properties.
/// An inline edit remains on its layer/range; layer selection formats every selected type layer.
pub(crate) fn formatting_params(app: &PhotocraftApp) -> Option<serde_json::Value> {
    if let Some(ed) = &app.ui.text_edit {
        let mut params = json!({"layer": ed.layer, "coalesce": ed.session});
        let (a, b) = (ed.caret.min(ed.anchor), ed.caret.max(ed.anchor));
        if a < b {
            params["range"] = json!([a, b]);
        }
        return Some(params);
    }
    let st = app.session.active()?;
    let layers: Vec<u64> = st.selected_layers().iter().copied().filter(|id| text_layer(&st.doc, *id).is_some()).map(|id| id.0).collect();
    (!layers.is_empty()).then(|| json!({"layers": layers}))
}

/// [`formatting_params`] for a paragraph setting: a bare caret stands for its own paragraph, where a missing range
/// would mean the whole text (#31457).
pub(super) fn paragraph_formatting_params(app: &PhotocraftApp) -> Option<serde_json::Value> {
    let mut params = formatting_params(app)?;
    if let Some(ed) = app.ui.text_edit.as_ref().filter(|ed| ed.caret == ed.anchor) {
        params["range"] = json!([ed.caret, ed.caret]);
    }
    Some(params)
}

/// The type layers `formatting_params` formats, each with the character range it covers (`None`: all of it): the edit
/// layer with its selected range, else every selected type layer (the representative [`target_text`] when none is
/// selected). What a Type menu row can change, where [`target`] only shows what one run has.
pub(crate) fn formatting_targets(app: &PhotocraftApp) -> Vec<(&TextLayer, Option<[usize; 2]>)> {
    if app.ui.text_edit.is_some() {
        return target(app).and_then(|(_, range)| target_text(app).map(|t| (t, range))).into_iter().collect();
    }
    let Some(st) = app.session.active() else { return Vec::new() };
    let selected: Vec<_> = st.selected_layers().iter().filter_map(|id| text_layer(&st.doc, *id)).map(|t| (t, None)).collect();
    if selected.is_empty() { target_text(app).map(|t| (t, None)).into_iter().collect() } else { selected }
}

/// Scale of the target layer's transform ([`TextLayer::shown_scale`]). Like Photoshop, sizes show
/// and edit as the layer appears: a 12 pt layer scaled 200% (common in PSDs) reads 24 pt.
pub(super) fn shown_scale(app: &PhotocraftApp) -> f32 {
    let Some((id, _)) = target(app) else { return 1.0 };
    app.session.active().and_then(|st| text_layer(&st.doc, LayerId(id))).map_or(1.0, TextLayer::shown_scale)
}

/// The styles a new Type-tool layer will receive. Use the same command parameters for the
/// panels and creation so defaults also survive action recording/replay. The older options-bar
/// fields remain authoritative, and text colour is [`new_type_color`]. `o` is
/// the options-bar state to read: today's live one for a panel or a plain gesture, a snapshot taken
/// when the Paragraph Text Size dialog opened for its OK (#12044).
pub(super) fn default_style_params(app: &PhotocraftApp, o: &crate::state::ToolOptions) -> serde_json::Value {
    let mut p = json!({});
    // Settings are editable JSON: only recognized formatting keys may reach type.create.
    // In particular a stray `text`, `box`, or `coalesce` key must not become a create parameter.
    let (mut c, mut para) = (photocraft_doc::text::CharStyle::default(), photocraft_doc::text::ParagraphStyle::default());
    for (key, value) in &o.type_style_defaults {
        // These belong to the existing options-bar fields. Apart from being redundant,
        // parsing a saved font key here would wait for the background font scan.
        if matches!(key.as_str(), "font" | "family" | "fontStyle" | "weight" | "italic" | "postscriptName") {
            continue;
        }
        let one = json!({ (key): value });
        if !finite_style_value(value)
            || photocraft_engine::type_cmds::check_size_tracking(&one).is_err()
            || photocraft_engine::type_cmds::check_kerning(&one).is_err()
        {
            continue;
        }
        // Checking the shape of saved axes needs no installed face. Applying an axis edit
        // would resolve the font on the UI thread while the system scan is still running.
        let recognized = if key == "variations" {
            value.is_object()
        } else {
            photocraft_engine::type_cmds::apply_char_props(&mut c, &one) | photocraft_engine::type_cmds::apply_para_props(&mut para, &one)
        };
        if recognized {
            p[key] = value.clone();
        }
    }
    // New text is in the interface language's language unless the tool sets one (#20244). Only new layers and the panels' defaults read this: a layer that sets no language keeps none.
    if p.get("language").is_none()
        && let Some(tag) = super::values::locale_language(crate::i18n::current().code())
    {
        p["language"] = json!(tag);
    }
    p["font"] = json!(o.type_font);
    p["fontStyle"] = json!(o.type_style);
    p["size"] = json!(o.type_size);
    p["align"] = json!(o.type_align);
    p["direction"] = json!(o.type_direction);
    p["color"] = document_color(app.session.active().map(|st| &*st.doc), new_type_color(app, o));
    p
}

/// The style new type in `family` takes when the tool's style is `style`, for a family set without
/// one: `style` where `family` has a face of that name, else its first face's, as the task bar's family
/// field picks. Kept, a style the family has no face for would have new type drawn in the nearest face
/// (slanted or bold with neither chosen) under a Style the Character panel can't name. A family the
/// catalog doesn't list (not installed, or not scanned yet) keeps `style`: its faces aren't known.
pub(super) fn style_for_family(family: &str, style: &str) -> String {
    let faces = photocraft_text::fonts::catalog().styles(family);
    match faces.first() {
        Some(first) if !faces.iter().any(|f| f.style == style) => first.style.clone(),
        _ => style.into(),
    }
}

/// The colour of new type: the one a tool preset set (#31825), else the foreground colour.
pub(crate) fn new_type_color(app: &PhotocraftApp, o: &crate::state::ToolOptions) -> [f32; 4] {
    let foreground = app.session.tools.foreground;
    o.type_color.filter(|set| set.foreground == foreground && set.color.iter().all(|v| v.is_finite())).map_or(foreground, |set| set.color)
}

/// Give new type `color` and leave the foreground colour alone, until the foreground changes.
pub(crate) fn set_new_type_color(app: &mut PhotocraftApp, color: [f32; 4]) {
    app.ui.tool_options.type_color = Some(crate::state::TypeColor { color, foreground: app.session.tools.foreground });
}

/// The foreground colour is the colour of new type again.
pub(crate) fn forget_new_type_color(app: &mut PhotocraftApp) {
    if app.ui.tool_options.type_color.is_some() {
        app.ui.tool_options.type_color = None;
    }
}

/// After a command: a changed foreground colour is the colour of new type again, also once the
/// earlier foreground comes back.
pub(crate) fn follow_foreground(app: &mut PhotocraftApp) {
    if app.ui.tool_options.type_color.is_some_and(|set| set.foreground != app.session.tools.foreground) {
        forget_new_type_color(app);
    }
}

/// The `type.create` keys a new Type Mask takes from the document's active text layer (#12077):
/// the font, style and size the options bar shows for that layer, so the mask starts in the same
/// type settings instead of the tool's fresh defaults. Measured is only a click (not a paragraph
/// box) with the Horizontal Type Mask over a horizontal text layer, so any other active layer
/// gives `None` and today's tool options apply. The colour stays the foreground colour, as the
/// rest of the create parameters do. A type preset chosen since the layer was selected wins over
/// the layer (#31404).
pub(super) fn mask_style_from_active_layer(app: &PhotocraftApp) -> Option<serde_json::Value> {
    if super::chosen_preset::in_force(app) {
        return None;
    }
    let st = app.session.active()?;
    let t = text_layer(&st.doc, st.active_layer?)?;
    if t.orientation != photocraft_doc::text::Orientation::Horizontal {
        return None;
    }
    // The same first run the options bar names the layer by (`bar_character_values`), at the same
    // shown size: a 12 pt layer scaled 200 % shows 24 pt. Only reached with no type session open,
    // where `shown_scale` reads this very layer.
    let c = t.char_runs().into_iter().next()?.style;
    let mut p = json!({});
    // An empty name is the layer's placeholder for the default family, not a name to hand to
    // `type.create`: the key is only taken when the layer names one.
    if !c.font_family.is_empty() {
        p["font"] = json!(c.font_family);
    }
    if !c.font_style.is_empty() {
        p["fontStyle"] = json!(c.font_style);
    } else if let Some(name) = c.postscript_name.as_deref().filter(|name| !name.is_empty()) {
        // The active face can be known by PostScript name alone. Replace the tool's
        // style and pass the identity and attributes that shaping uses.
        p["fontStyle"] = json!(super::fonts::selected_style(&c));
        p["postscriptName"] = json!(name);
        p["weight"] = json!(c.weight);
        p["italic"] = json!(c.italic);
    }
    let size = c.size_pt * shown_scale(app);
    // Only inherit a size `type.create` would itself accept, asked through the engine's own
    // `check_size_tracking` so the range stays single-sourced (0.01–1296 pt). `json!` turns
    // a non-finite product into `null`, which the check refuses; a FINITE shown size can leave
    // the range too: an 800 pt layer under a 2x transform shows 1600 pt, and a corrupt document
    // can carry a 0 pt run. A refused parameter fails the whole create, and the click would make
    // no mask at all - so such a size stays out of the parameters and the tool's own applies, as
    // it does for a family or style the layer does not name.
    if photocraft_engine::type_cmds::check_size_tracking(&json!({ "size": size })).is_ok() {
        p["size"] = json!(size);
    }
    Some(p)
}

/// The same keys for new text the Type tool starts with a click (#17913): measured only with a
/// horizontal point text layer active outside any group, so a paragraph or path text layer, or
/// one inside a group, gives `None` and the tool's options apply.
pub(super) fn type_style_from_active_layer(app: &PhotocraftApp) -> Option<serde_json::Value> {
    let st = app.session.active()?;
    let id = st.active_layer?;
    let point = matches!(text_layer(&st.doc, id)?.shape, photocraft_doc::text::TextShape::Point);
    (point && st.doc.layers.index().parent(id).is_none()).then(|| mask_style_from_active_layer(app)).flatten()
}

/// Once per frame: the Type tool's stored anti-aliasing method becomes the active text layer's when that layer
/// becomes active, with any tool, or its method changes (#28616). Leaving the layer keeps the method, and a pick, a
/// tool preset or a reset stays until the next such change; activating the same layer again is one. Measured with one
/// selected horizontal point text layer; others leave the stored method alone, and so does new text whose commit leaves
/// no layer (in Indexed and Bitmap documents, and as ink in Multichannel ones).
pub(crate) fn follow_anti_alias(app: &mut PhotocraftApp) {
    // New text that went away under its open edit (Undo by key, this frame): the layer from before it is only active
    // again. The next frame's `end_if_left` ends the edit and keeps the tool's method; the selection marker taken here
    // lets it tell a layer chosen after this point from the restored one.
    if new_text_gone_under_open_edit(app) {
        app.ui.type_aa_gone_changes = Some(app.session.active_layer_changes());
        return;
    }
    app.ui.type_aa_gone_changes = None;
    let active = active_anti_alias(app);
    if active == app.ui.type_aa_followed {
        return;
    }
    app.ui.type_aa_followed = active;
    if let Some((_, _, method)) = active
        && app.ui.tool_options.type_aa != method
    {
        app.ui.tool_options.type_aa = method.into();
    }
}

/// The active text layer is active again without the user's choice, after new text that left no layer: the tool keeps
/// its method.
pub(super) fn keep_anti_alias(app: &mut PhotocraftApp) {
    app.ui.type_aa_followed = active_anti_alias(app);
}

/// Is the open edit's new text gone from its (active) document, with the edit still open?
fn new_text_gone_under_open_edit(app: &PhotocraftApp) -> bool {
    let Some(ed) = app.ui.text_edit.as_ref().filter(|ed| ed.created) else { return false };
    edit_home(app, ed).is_some_and(|home| Some(home) == app.session.active_index())
        && app.session.active().is_some_and(|st| text_layer(&st.doc, LayerId(ed.layer)).is_none())
}

/// The layer [`follow_anti_alias`] follows, with its document source and method.
fn active_anti_alias(app: &PhotocraftApp) -> Option<(u64, u64, &'static str)> {
    let st = app.session.active_tracked()?;
    let id = st.active_layer.filter(|id| st.selected_layers() == [*id])?;
    let editing = app.ui.text_edit.as_ref().filter(|ed| ed.layer == id.0);
    if editing.is_some_and(|ed| ed.mask) {
        return None;
    }
    let t = text_layer(&st.doc, id)?;
    let measured = matches!(t.shape, photocraft_doc::text::TextShape::Point) && t.orientation == photocraft_doc::text::Orientation::Horizontal;
    let leaves_no_layer = editing.is_some_and(|ed| ed.created)
        && (photocraft_engine::type_cmds::commits_as_selection(st.doc.mode, t) || photocraft_engine::type_cmds::commits_as_ink_fill(st, id));
    (measured && !leaves_no_layer).then(|| (st.source(), id.0, photocraft_engine::type_extra_cmds::aa_name(t.antialias)))
}

/// Style numbers become f32 in the engine. JSON itself permits finite f64 values too large
/// for that conversion; a hand-edited setting must not inject infinity into a new layer.
/// Style collections (features, axes, colour) contain only scalar values, so no recursion.
fn finite_style_value(value: &serde_json::Value) -> bool {
    let scalar = |v: &serde_json::Value| match v {
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|n| (n as f32).is_finite()),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => false,
        _ => true,
    };
    match value {
        serde_json::Value::Array(v) => v.iter().all(scalar),
        serde_json::Value::Object(v) => v.values().all(scalar),
        v => scalar(v),
    }
}

pub(super) fn default_styles(app: &PhotocraftApp) -> (photocraft_doc::text::CharStyle, photocraft_doc::text::ParagraphStyle) {
    default_styles_with(app, photocraft_text::try_shared().is_some())
}

/// [`default_styles`] with the font as the options name it, not looked up in the shared text engine: for a caller that
/// reads the other properties and must not be what builds the engine.
pub(super) fn default_styles_font_as_named(app: &PhotocraftApp) -> (photocraft_doc::text::CharStyle, photocraft_doc::text::ParagraphStyle) {
    default_styles_with(app, false)
}

fn default_styles_with(app: &PhotocraftApp, find_font: bool) -> (photocraft_doc::text::CharStyle, photocraft_doc::text::ParagraphStyle) {
    let (mut c, mut para) = <(photocraft_doc::text::CharStyle, photocraft_doc::text::ParagraphStyle)>::default();
    let mut p = default_style_params(app, &app.ui.tool_options);
    // The saved panels can appear on the very first frame. Style parsing resolves the named
    // font through shared(), which waits for the font scan; display the saved names meanwhile,
    // and let fonts_ready/axis_sliders expose the font controls when try_shared is ready.
    if !find_font {
        c.font_family = app.ui.tool_options.type_font.clone();
        c.font_style = app.ui.tool_options.type_style.clone();
        c.postscript_name = None;
        if let Some(p) = p.as_object_mut() {
            p.remove("font");
            p.remove("fontStyle");
            p.remove("variations");
        }
    }
    photocraft_engine::type_cmds::apply_char_props(&mut c, &p);
    photocraft_engine::type_cmds::apply_para_props(&mut para, &p);
    (c, para)
}

/// A newly chosen family or style brings its own width and slant, as it does on a layer, so the
/// `wdth` and `slnt` values kept for new type that it replaces go. They are compared with the
/// family the tool options hold now: call this before `type_font` takes the chosen family, since
/// the font pickers set it ahead of applying the choice. Before the font scan ends there are no
/// axes to read, and the font controls are not shown.
pub(super) fn drop_replaced_shape_defaults(app: &mut PhotocraftApp, props: &serde_json::Map<String, serde_json::Value>) {
    if !(props.contains_key("font") || props.contains_key("fontStyle")) || photocraft_text::try_shared().is_none() {
        return;
    }
    let o = &mut app.ui.tool_options;
    let family = o.type_font.clone();
    if let Some(axes) = o.type_style_defaults.get_mut("variations").and_then(serde_json::Value::as_object_mut) {
        photocraft_engine::type_cmds::drop_replaced_shape_axes(&family, &serde_json::Value::Object(props.clone()), axes);
    }
}

/// Change tool defaults without creating a document edit. The engine owns the style schema;
/// keep its property names rather than maintaining another style parser in the shell.
/// An explicit size also becomes the active document's choice for new horizontal type.
pub(crate) fn apply_defaults(app: &mut PhotocraftApp, props: &serde_json::Value) {
    let Some(props) = props.as_object() else { return };
    if let Some(size) = props.get("size").and_then(serde_json::Value::as_f64) {
        super::options_bar::remember_size_choice(app, size as f32);
    }
    drop_replaced_shape_defaults(app, props);
    let o = &mut app.ui.tool_options;
    for (key, value) in props {
        match key.as_str() {
            "font" => {
                if let Some(v) = value.as_str() {
                    if !props.contains_key("fontStyle") {
                        o.type_style = style_for_family(v, &o.type_style);
                    }
                    o.type_font = v.into();
                }
            }
            "fontStyle" => {
                if let Some(v) = value.as_str() {
                    o.type_style = v.into();
                    // A newly chosen named style replaces a weight-axis setting, as it does
                    // in apply_char_props. Other axes retain their independently chosen values.
                    if let Some(axes) = o.type_style_defaults.get_mut("variations").and_then(serde_json::Value::as_object_mut) {
                        axes.remove("wght");
                    }
                }
            }
            "size" => {
                if let Some(v) = value.as_f64() {
                    o.type_size = v as f32;
                }
            }
            "align" => {
                if let Some(v) = value.as_str() {
                    o.type_align = v.into();
                }
            }
            "direction" => {
                if let Some(v) = value.as_str() {
                    o.type_direction = v.into();
                }
            }
            "metricsAsShown" => {} // Defaults have no layer transform.
            "features" | "variations" => {
                if let Some(patch) = value.as_object() {
                    let old = o.type_style_defaults.entry(key.clone()).or_insert_with(|| json!({}));
                    if let Some(old) = old.as_object_mut() {
                        old.extend(patch.clone());
                    } else {
                        *old = value.clone();
                    }
                }
            }
            _ => {
                o.type_style_defaults.insert(key.clone(), value.clone());
            }
        }
    }
}

/// Reset Character with no type to format (#32336): the character settings of new type go back to the tool's defaults,
/// and no document changes. The tool's size, which a reset type layer gets too, stays, and so do the language, the
/// colour and the paragraph settings.
pub(super) fn reset_character_defaults(app: &mut PhotocraftApp) {
    app.ui.type_insertion_style = None;
    let fresh = crate::state::ToolOptions::default();
    let o = &mut app.ui.tool_options;
    (o.type_font, o.type_style, o.type_aa) = (fresh.type_font, fresh.type_style, fresh.type_aa);
    o.type_style_defaults.retain(|key, value| key == "language" || is_paragraph_setting(key, value));
}

/// A toggle uses dedicated fields for ligatures and the feature map for the other tags.
pub(super) fn opentype_props(tag: &str, on: bool) -> serde_json::Value {
    match tag {
        "liga" => json!({"ligatures": on}),
        "dlig" => json!({"discretionaryLigatures": on}),
        _ => json!({"features": {(tag): on}}),
    }
}

/// Remember the effective choice from a successful OpenType menu command, including an
/// implicit toggle whose direction the engine decided from the targeted text.
pub(crate) fn remember_opentype_result(app: &mut PhotocraftApp, result: &serde_json::Value) {
    use photocraft_engine::type_extra_cmds::{JAPANESE_FORM_TAGS, JapaneseForm, NUMERAL_FEATURE_TAGS, NumeralsStyle};

    if let (Some(tag), Some(on)) = (result.get("feature").and_then(serde_json::Value::as_str), result.get("on").and_then(serde_json::Value::as_bool)) {
        apply_defaults(app, &opentype_props(tag, on));
    } else if let Some(style) = result.get("numerals").and_then(serde_json::Value::as_str).and_then(NumeralsStyle::from_id) {
        let features: serde_json::Map<String, serde_json::Value> =
            NUMERAL_FEATURE_TAGS.into_iter().map(|tag| (tag.into(), json!(style.tags().contains(&tag)))).collect();
        apply_defaults(app, &json!({"features": features}));
    } else if let Some(form) = result.get("japaneseForm").and_then(serde_json::Value::as_str) {
        let active = JapaneseForm::from_id(form).and_then(JapaneseForm::tag);
        let features: serde_json::Map<String, serde_json::Value> = JAPANESE_FORM_TAGS.into_iter().map(|tag| (tag.into(), json!(active == Some(tag)))).collect();
        apply_defaults(app, &json!({"features": features}));
    }
}

/// Whether `key` is a character setting new type keeps when the user gives it to a type target
/// (#12463). The text colour is not one: new type takes the foreground colour. A relative step
/// (`trackingBy`, ...) is no setting of its own, and paragraph keys stay with their paragraphs. A
/// vertical scale of 0 % is none either: the engine ignores it, so the layer keeps its value.
fn kept_for_new_type(key: &str, value: &serde_json::Value) -> bool {
    !matches!(key, "color" | "metricsAsShown" | "leadingBy" | "baselineShiftBy" | "trackingBy")
        && !(key == "verticalScale" && value.as_f64() == Some(0.0))
        && !is_paragraph_setting(key, value)
}

fn is_paragraph_setting(key: &str, value: &serde_json::Value) -> bool {
    photocraft_engine::type_cmds::apply_para_props(&mut photocraft_doc::text::ParagraphStyle::default(), &json!({ (key): value }))
}

/// The character settings a change gave a type target also become the Type tool's, so the next
/// new type starts in them (#12463): the weight axis, tracking, faux styles and the rest, as the
/// font family, style and size already did.
fn remember_character_settings(app: &mut PhotocraftApp, props: &serde_json::Value) {
    let Some(props) = props.as_object() else { return };
    let kept: serde_json::Map<String, serde_json::Value> =
        props.iter().filter(|(key, value)| kept_for_new_type(key.as_str(), value)).map(|(key, value)| (key.clone(), value.clone())).collect();
    if !kept.is_empty() {
        apply_defaults(app, &serde_json::Value::Object(kept));
    }
}

/// Apply only the supplied properties to the text-edit scope or selected type layers, and keep
/// their character settings for new type; without a type target, prepare the defaults for the
/// next layer instead. `coalesce` is the gesture's history key (`history_keys::coalesce`); a
/// running type session's key wins.
pub(super) fn apply(app: &mut PhotocraftApp, props: serde_json::Value, coalesce: Option<String>) {
    let _ = apply_to_layers(app, props, coalesce, |_| true);
}

/// [`apply`] for the Paragraph controls' settings, on the paragraphs `target` names ([`paragraph_formatting_params`]);
/// `None` sets the defaults for new type.
pub(super) fn apply_to_paragraphs(app: &mut PhotocraftApp, target: Option<serde_json::Value>, props: serde_json::Value, coalesce: Option<String>) {
    match target {
        Some(params) => {
            let _ = apply_with_params(app, params, props, coalesce);
        }
        None => apply_defaults(app, &props),
    }
}

/// Apply `props` to the current type target (`formatting_params`) and keep their character
/// settings for new type. Fails when there is no type target or `type.setStyle` rejects the edit.
pub(crate) fn apply_to_target(app: &mut PhotocraftApp, props: serde_json::Value) -> Result<(), String> {
    apply_to_layers_result(app, props, None, |_| true)
}

/// [`apply`], with a layer selection narrowed to the type layers `takes` accepts. A text edit keeps its own scope.
pub(super) fn apply_to_layers(
    app: &mut PhotocraftApp,
    props: serde_json::Value,
    coalesce: Option<String>,
    takes: impl Fn(&TextLayer) -> bool,
) -> Result<(), String> {
    // A font chosen at a bare caret is for the letters typed next there, and for new type.
    if insertion_style::set_font(app, &props) {
        remember_character_settings(app, &props);
        return Ok(());
    }
    // So is a size (#34075).
    if insertion_style::set_size(app, &props) {
        // No command runs here to end an earlier refusal's status, as a `type.setStyle` that succeeds would.
        if app.ui.status_error {
            app.ui.status.clear();
            app.ui.status_error = false;
        }
        // A size the layer cannot store, here the caret's own set back, is no size for new type either.
        let size = props.get("size").and_then(serde_json::Value::as_f64);
        if size.is_none_or(|size| photocraft_engine::type_cmds::check_size_tracking(&json!({ "size": size })).is_ok()) {
            if let Some(size) = size {
                super::options_bar::remember_size_choice(app, size as f32);
            }
            remember_character_settings(app, &props);
        }
        return Ok(());
    }
    if formatting_params(app).is_none() {
        app.ui.type_insertion_style = None;
        apply_defaults(app, &props);
        return Ok(());
    }
    apply_to_layers_result(app, props, coalesce, takes)
}

fn apply_to_layers_result(
    app: &mut PhotocraftApp,
    props: serde_json::Value,
    coalesce: Option<String>,
    takes: impl Fn(&TextLayer) -> bool,
) -> Result<(), String> {
    let mut p = formatting_params(app).ok_or("No type to format")?;
    if let (Some(ids), Some(st)) = (p.get_mut("layers").and_then(serde_json::Value::as_array_mut), app.session.active()) {
        ids.retain(|id| id.as_u64().and_then(|id| text_layer(&st.doc, LayerId(id))).is_some_and(&takes));
    }
    apply_with_params(app, p, props, coalesce)
}

/// Run `type.setStyle` with `props` on the target `p` names.
fn apply_with_params(app: &mut PhotocraftApp, mut p: serde_json::Value, props: serde_json::Value, coalesce: Option<String>) -> Result<(), String> {
    // A font chosen at the caret and not yet typed outlives another change there (#10996).
    let kept = insertion_style::pending(app).cloned();
    app.ui.type_insertion_style = None;
    if let Some(props) = props.as_object() {
        for (key, value) in props {
            p[key] = value.clone();
        }
    }
    // The key of a text edit is in `p` already.
    if let Some(key) = coalesce.filter(|_| p.get("coalesce").is_none()) {
        p["coalesce"] = json!(key);
    }
    if let Err(refused) = app.run("type.setStyle", p) {
        app.ui.type_insertion_style = kept;
        return Err(refused);
    }
    if let Some(size) = props.get("size").and_then(serde_json::Value::as_f64) {
        super::options_bar::remember_size_choice(app, size as f32);
    }
    remember_character_settings(app, &props);
    if let Some(kept) = kept {
        insertion_style::rebase(app, kept, &props);
    }
    Ok(())
}

/// Open the shared Color Picker with a snapshot of the text target. Sampling or cancelling
/// the dialog never changes the text selection, tool colours, or document history.
/// While a Type Mask is edited a colour applies to nothing: the picker still opens, and its OK changes nothing (#12081).
pub fn open_color_picker(app: &mut PhotocraftApp, rgb: [f32; 3]) -> craft::ui::dialog::DialogId {
    if !super::options_bar::colour_applies(app) {
        let target = crate::color_picker_ui::PickTarget::Inapplicable;
        crate::color_picker_ui::open_for(app, "Color Picker (Text Color)", craft::theme::Srgba::from_rgb_array(rgb), None, target)
    } else if let Some(params) = formatting_params(app) {
        crate::color_picker_ui::open_for_command(app, "Color Picker (Text Color)", rgb, "type.setStyle", params)
    } else if new_type_color(app, &app.ui.tool_options) != app.session.tools.foreground {
        crate::color_picker_ui::open_foreground_at(app, rgb)
    } else {
        crate::color_picker_ui::open(app, "foreground")
    }
}

/// While characters are selected in a type layer, a new foreground colour (Color and Swatches
/// panels, the Color Picker) recolours them, in the editing session's history step. A Type Mask
/// edit has no colour: the foreground changes and its characters do not (#12081).
pub fn foreground_changed(app: &mut PhotocraftApp) {
    forget_new_type_color(app);
    if !super::options_bar::colour_applies(app) {
        return;
    }
    let Some((layer, Some(range))) = target(app) else { return };
    let Some(ed) = app.ui.text_edit.as_ref() else { return };
    let color = document_color(target_doc(app).map(|st| &*st.doc), app.session.tools.foreground);
    let p = json!({"layer": layer, "range": range, "color": color, "coalesce": ed.session});
    let _ = app.run("type.setStyle", p);
}
