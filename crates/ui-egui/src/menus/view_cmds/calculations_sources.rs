use std::sync::Arc;

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft::ui::runtime::env::Label;
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_engine::channel_cmds::has_native_source_pixels;
use serde_json::{Map, Value, json};

use super::{PhotocraftApp, apply_image_alpha_options, apply_image_channel_selector, calculations_channels, channels, choice};

pub(super) struct Sources {
    documents: Vec<SourceDocument>,
    target: usize,
}

struct SourceDocument {
    index: usize,
    instance: u64,
    doc: Arc<Document>,
    active_layer: Option<LayerId>,
}

const PREVIOUS_DOCUMENT: [&str; 2] = ["__calculationsSource1PreviousDocument", "__calculationsSource2PreviousDocument"];

/// The open document each source had at the last OK: a tab index would name another one once tabs move or close.
const KEPT_DOCUMENT: [&str; 2] = ["__calculationsSource1KeptDocument", "__calculationsSource2KeptDocument"];

const SOURCE_KEYS: [[&str; 4]; 2] =
    [["source1Document", "source1Layer", "source1Channel", "source1Invert"], ["source2Document", "source2Layer", "source2Channel", "source2Invert"]];

impl Sources {
    pub(super) fn new(app: &PhotocraftApp) -> Option<Self> {
        let target = app.session.active_index()?;
        let states = app.session.documents();
        let target_doc = &states.get(target)?.doc;
        let documents = app
            .session
            .document_opening_order()
            .iter()
            .filter_map(|id| states.iter().enumerate().find(|(_, state)| state.doc.id == *id))
            .filter(|(_, state)| state.doc.size == target_doc.size && state.doc.depth == target_doc.depth)
            .map(|(index, state)| SourceDocument { index, instance: state.source(), doc: Arc::clone(&state.doc), active_layer: state.active_layer })
            .collect();
        Some(Self { documents, target })
    }

    pub(super) fn capture(&self, fixed: Value) -> Value {
        let mut fixed = fixed.as_object().cloned().unwrap_or_default();
        let instances: Map<String, Value> = self.documents.iter().map(|doc| (doc.index.to_string(), json!(doc.instance))).collect();
        let target = self.documents.iter().find(|doc| doc.index == self.target).map(|doc| doc.instance);
        fixed.insert("calculationsSources".into(), json!({"target": target, "instances": instances}));
        Value::Object(fixed)
    }

    /// Puts the sources [`keep`] left in `fields` back: each at the current index of its document. When that document
    /// is closed or no longer listed, or the layer is gone, the whole source starts at its defaults.
    pub(super) fn restore(&self, fields: &mut DialogFields) {
        for (kept, keys) in KEPT_DOCUMENT.into_iter().zip(SOURCE_KEYS) {
            let [document_key, layer_key, ..] = keys;
            let instance = fields.text(kept).and_then(|id| id.parse::<u64>().ok());
            fields.remove(kept);
            let has_layer = |doc: &Document| match fields.text(layer_key) {
                None | Some("merged") => true,
                Some(id) => id.parse().is_ok_and(|id| doc.layer(LayerId(id)).is_some()),
            };
            let index = self.documents.iter().find(|doc| Some(doc.instance) == instance && has_layer(&doc.doc)).map(|doc| doc.index);
            if let Some(index) = index {
                fields.set(document_key, FieldValue::Text(index.to_string()));
            } else {
                for key in keys {
                    fields.remove(key);
                }
            }
        }
    }

    /// The dialog's rows: a group per source, built for the document and layer `fields` names, then the rows of
    /// `params` from Blending on.
    pub(super) fn with_rows(&self, params: &[Param], fields: &mut DialogFields) -> Vec<Param> {
        let documents: Vec<_> = self.documents.iter().map(|source| (source.index.to_string(), Label::from(source.doc.name.clone()))).collect();
        let target = self.target.to_string();
        let labels =
            [[tl!("Source 1"), tl!("Source 1 Layer"), tl!("Channel"), tl!("Invert")], [tl!("Source 2"), tl!("Source 2 Layer"), tl!("Channel"), tl!("Invert")]];
        let mut rows = Vec::new();
        for (source, ([document_key, layer_key, channel_key, invert_key], [document_label, layer_label, channel_label, invert_label])) in
            SOURCE_KEYS.into_iter().zip(labels).enumerate()
        {
            rows.push(Param::section(document_label));
            let selected = fields.text(document_key).unwrap_or(&target).parse::<usize>().ok();
            let Some(document) = self.documents.iter().find(|doc| Some(doc.index) == selected) else { continue };
            let selected = document.index.to_string();
            let previous_key = PREVIOUS_DOCUMENT[source];
            if fields.text(previous_key).is_some_and(|previous| previous != selected.as_str()) {
                fields.remove(layer_key);
                fields.remove(channel_key);
            }
            fields.set(previous_key, FieldValue::Text(selected.clone()));
            fields.set(document_key, FieldValue::Text(selected));
            rows.push(choice(document_key, document_label, documents.clone(), &target).not_remembered());

            let all = document.doc.walk();
            // The picture of a converted Multichannel document is in its inks, and its one row is empty.
            let inks_only = document.doc.is_multichannel_inks_only();
            // One layer stands for the merged picture only when it has colours of its own to read.
            let merged = inks_only || !matches!(all.as_slice(), [(_, _, layer)] if has_native_source_pixels(layer));
            let mut layers: Vec<_> = all
                .into_iter()
                .rev()
                .map(|(_, _, layer)| layer)
                .filter(|layer| !inks_only && !matches!(&layer.content, LayerContent::Group(_)))
                .map(|layer| (layer.id.0.to_string(), Label::from(layer.name.clone()), Some(layer)))
                .collect();
            if merged {
                layers.insert(0, ("merged".to_owned(), Label::from(tl!("Merged")), None));
            }
            let active = if source == 1 { document.active_layer } else { None };
            let Some(default_layer) = layers.iter().find(|(_, _, layer)| layer.is_some_and(|layer| Some(layer.id) == active)).or_else(|| layers.first()) else {
                continue;
            };
            let chosen_layer = fields.text(layer_key).and_then(|id| layers.iter().find(|(layer_id, _, _)| layer_id == id)).unwrap_or(default_layer);
            fields.set(layer_key, FieldValue::Text(chosen_layer.0.clone()));
            let layer_options = layers.iter().map(|(id, label, _)| (id.clone(), label.clone())).collect();
            let mut layer_row = choice(layer_key, layer_label, layer_options, &default_layer.0).not_remembered();
            if merged && layers.len() > 1 {
                layer_row = layer_row.separated_at(1);
            }
            rows.push(layer_row);

            let (channel_options, default_channel) = source_channels(&document.doc, chosen_layer.2, document.active_layer);
            if fields.text(channel_key).is_none_or(|id| !channel_options.iter().any(|(option, _)| option == id)) {
                fields.set(channel_key, FieldValue::Text(default_channel.clone()));
            }
            rows.push(choice(channel_key, channel_label, channel_options, &default_channel).not_remembered());
            rows.push(Param::new(invert_key, invert_label, ParamKind::bool(false)).not_remembered());
        }
        // Ends the Source 2 group: Blending and the rows after it are not part of it (#24857).
        rows.push(Param::section_end("__source2End"));
        // An open form passes the rows of its last pass: their source groups are the ones rebuilt above.
        rows.extend(params.iter().skip_while(|param| param.key != "blending").cloned());
        rows
    }
}

fn source_channels(doc: &Document, layer: Option<&Layer>, active_layer: Option<LayerId>) -> (Vec<(String, Label)>, String) {
    use photocraft_engine::channel_cmds::{color_names, composite_name};

    let mode = doc.pixel_format().mode;
    let alphas = apply_image_alpha_options(doc);
    let (mut options, mut default) = if let Some((mut options, default)) = calculations_channels(mode, layer, doc.background().is_some(), &[]) {
        options.extend(alphas);
        (options, default)
    } else {
        // Modes and merged sources outside the measured cases keep the shared list.
        let composite = composite_name(mode).to_owned();
        let mut ids = vec![composite.clone()];
        if mode.color_channels() > 1 {
            ids.extend(color_names(mode).iter().map(|name| (*name).to_owned()));
        }
        let mut options = channels(&ids);
        options.extend(alphas);
        // Keep the fallback's existing Transparency availability. With Merged the engine
        // reads composite transparency, not the active layer's pixels.
        if layer.is_some() || active_layer.is_some_and(|id| doc.layer(id).is_some()) {
            options.extend(channels(&["transparency".into()]));
        }
        if layer.is_some_and(|layer| layer.mask.is_some()) {
            options.extend(channels(&["mask".into()]));
        }
        options.extend(channels(&["selection".into()]));
        (options, composite)
    };
    // Don't advertise colour reads on a layer with no native pixels. Its own mask
    // and Transparency are separate planes, and document alpha channels remain readable.
    if layer.is_some_and(|layer| !has_native_source_pixels(layer)) {
        let composite = composite_name(mode);
        let colors = color_names(mode);
        options.retain(|(id, _)| id != composite && !colors.contains(&id.as_str()));
        // The layer's own mask, else its Transparency: the lists differ in the order of these and the alpha channels.
        let own = |plane: &str| options.iter().find(|(id, _)| id == plane);
        if let Some((id, _)) = own("mask").or_else(|| own("transparency")).or_else(|| options.first()) {
            default.clone_from(id);
        }
    }
    (options, default)
}

/// Makes the confirmed `fields` fit to keep: the opening-time index of each source's document (see
/// [`Sources::capture`]) becomes the open document itself, for [`Sources::restore`].
pub(super) fn keep(captured: &Value, fields: &mut DialogFields) {
    for key in PREVIOUS_DOCUMENT {
        fields.remove(key);
    }
    for (kept, [document_key, ..]) in KEPT_DOCUMENT.into_iter().zip(SOURCE_KEYS) {
        let instance = fields.text(document_key).and_then(|index| captured["calculationsSources"]["instances"][index].as_u64());
        fields.remove(document_key);
        if let Some(instance) = instance {
            fields.set(kept, FieldValue::Text(instance.to_string()));
        }
    }
}

/// Turn picker IDs into the existing engine selectors for both preview and OK.
pub(crate) fn nest(fields: &mut Map<String, Value>) {
    for key in PREVIOUS_DOCUMENT {
        fields.remove(key);
    }
    for (key, [document, layer, channel, invert]) in ["source1", "source2"].into_iter().zip(SOURCE_KEYS) {
        let Some(index) = fields.remove(document).and_then(|value| value.as_str()?.parse::<usize>().ok()) else { continue };
        let layer =
            fields.remove(layer).map_or_else(|| json!("merged"), |value| value.as_str().and_then(|id| id.parse::<u64>().ok()).map_or(value, |id| json!(id)));
        let channel = fields.remove(channel).map_or(Value::Null, |value| value.as_str().map_or_else(|| value.clone(), apply_image_channel_selector));
        let invert = fields.remove(invert).and_then(|value| value.as_bool()).unwrap_or(false);
        fields.insert(key.to_owned(), json!({"document": index, "layer": layer, "channel": channel, "invert": invert}));
    }
}

/// Resolve the menu's opening-time picker indexes by open instance, not the current tab order.
pub(crate) fn resolve(app: &PhotocraftApp, captured: &Value, params: &mut Value) -> Result<(), String> {
    let Some(capture) = captured.get("calculationsSources") else { return Ok(()) };
    let invalid = || tl!("A Calculations source or the target changed. Return to the original document or reopen the dialog.").to_owned();
    let target = app.session.active_tracked().ok_or_else(invalid)?;
    if capture["target"].as_u64() != Some(target.source()) {
        return Err(invalid());
    }
    let current_index = |picked: &Value| {
        let picked = picked.as_u64().ok_or_else(invalid)?;
        let instance = capture["instances"][picked.to_string().as_str()].as_u64().ok_or_else(invalid)?;
        let (index, document) = app.session.documents().iter().enumerate().find(|(_, doc)| doc.source() == instance).ok_or_else(invalid)?;
        if document.doc.size != target.doc.size || document.doc.depth != target.doc.depth {
            return Err(invalid());
        }
        Ok(index)
    };
    for key in ["source1", "source2"] {
        let index = current_index(&params[key]["document"])?;
        params[key]["document"] = json!(index);
    }
    // The hosted Mask group shares the source list but sends its selection as a flat field.
    if let Some(mask) = params.get_mut("maskDocument").filter(|value| !value.is_null()) {
        *mask = json!(current_index(mask)?);
    }
    Ok(())
}
