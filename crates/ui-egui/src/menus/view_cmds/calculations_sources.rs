use std::sync::Arc;

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft::ui::runtime::env::Label;
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use serde_json::{Map, Value, json};

use super::{PhotocraftApp, apply_image_alpha_options, apply_image_channel_selector, calculations_channels, channels, choice};

pub(super) struct Sources {
    documents: Vec<SourceDocument>,
    target: usize,
}

struct SourceDocument {
    index: usize,
    doc: Arc<Document>,
    active_layer: Option<LayerId>,
}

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
            .map(|(index, state)| SourceDocument { index, doc: Arc::clone(&state.doc), active_layer: state.active_layer })
            .collect();
        Some(Self { documents, target })
    }

    pub(super) fn with_rows(&self, params: &[Param], fields: &mut DialogFields) -> Vec<Param> {
        let documents: Vec<_> = self.documents.iter().map(|source| (source.index.to_string(), Label::from(source.doc.name.clone()))).collect();
        let target = self.target.to_string();
        let labels = [
            [tl!("Source 1"), tl!("Source 1 Layer"), tl!("Source 1 Channel"), tl!("Invert Source 1")],
            [tl!("Source 2"), tl!("Source 2 Layer"), tl!("Source 2 Channel"), tl!("Invert Source 2")],
        ];
        let mut rows = Vec::new();
        for (source, ([document_key, layer_key, channel_key, invert_key], [document_label, layer_label, channel_label, invert_label])) in
            SOURCE_KEYS.into_iter().zip(labels).enumerate()
        {
            let selected = fields.text(document_key).unwrap_or(&target).parse::<usize>().ok();
            let Some(document) = self.documents.iter().find(|doc| Some(doc.index) == selected) else { continue };
            fields.set(document_key, FieldValue::Text(document.index.to_string()));
            rows.push(choice(document_key, document_label, documents.clone(), &target).not_remembered());

            let mut layers: Vec<_> = document
                .doc
                .layers
                .iter()
                .rev()
                .filter(|layer| !matches!(&layer.content, LayerContent::Group(_)))
                .map(|layer| (layer.id.0.to_string(), Label::from(layer.name.clone()), Some(layer)))
                .collect();
            let merged = layers.len() != 1;
            if merged {
                layers.insert(0, ("merged".to_owned(), Label::from(tl!("Merged")), None));
            }
            let active = if source == 1 { document.active_layer } else { None };
            let default_layer = layers.iter().find(|(_, _, layer)| layer.is_some_and(|layer| Some(layer.id) == active)).unwrap_or(&layers[0]);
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
        rows.extend(params.iter().skip_while(|param| param.key.starts_with("source")).cloned());
        rows
    }
}

fn source_channels(doc: &Document, layer: Option<&Layer>, active_layer: Option<LayerId>) -> (Vec<(String, Label)>, String) {
    use photocraft_engine::channel_cmds::{color_names, composite_name};

    let mode = doc.pixel_format().mode;
    let alphas = apply_image_alpha_options(doc);
    let (mut options, default) = if let Some(list) = calculations_channels(mode, layer, doc.background().is_some(), &[]) {
        list
    } else {
        // Modes and merged sources outside the measured cases keep the shared list.
        let composite = composite_name(mode).to_owned();
        let mut ids = vec![composite.clone()];
        if mode.color_channels() > 1 {
            ids.extend(color_names(mode).iter().map(|name| (*name).to_owned()));
        }
        let mut options = channels(&ids);
        options.extend(alphas);
        let layer = layer.or_else(|| active_layer.and_then(|id| doc.layer(id)));
        if layer.is_some() {
            options.extend(channels(&["transparency".into()]));
        }
        if layer.is_some_and(|layer| layer.mask.is_some()) {
            options.extend(channels(&["mask".into()]));
        }
        options.extend(channels(&["selection".into()]));
        return (options, composite);
    };
    options.extend(alphas);
    (options, default)
}

pub(super) fn forget_pickers(fields: &mut DialogFields) {
    for [document, layer, _, _] in SOURCE_KEYS {
        fields.remove(document);
        fields.remove(layer);
    }
}

/// Turn picker IDs into the existing engine selectors for both preview and OK.
pub(crate) fn nest(fields: &mut Map<String, Value>) {
    for (key, [document, layer, channel, invert]) in ["source1", "source2"].into_iter().zip(SOURCE_KEYS) {
        let Some(index) = fields.remove(document).and_then(|value| value.as_str()?.parse::<usize>().ok()) else { continue };
        let layer =
            fields.remove(layer).map_or_else(|| json!("merged"), |value| value.as_str().and_then(|id| id.parse::<u64>().ok()).map_or(value, |id| json!(id)));
        let channel = fields.remove(channel).map_or(Value::Null, |value| value.as_str().map_or_else(|| value.clone(), apply_image_channel_selector));
        let invert = fields.remove(invert).and_then(|value| value.as_bool()).unwrap_or(false);
        fields.insert(key.to_owned(), json!({"document": index, "layer": layer, "channel": channel, "invert": invert}));
    }
}
