mod catalog;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod parity;

use crate::PhotocraftApp;
use craft_wingman::{Host, Tool};
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};

#[cfg(test)]
mod tests;

pub(super) fn available(app: &PhotocraftApp) -> bool {
    app.session.prefs().interface.show_wingman_pane
        && !app.ui.view.screen_mode.body_only()
        && !app.smart_svg.modal_open()
        && crate::distort_ui::modal_workspace(app).is_none()
}

fn visible_image(app: &PhotocraftApp) -> bool {
    app.session.active().is_some() && (app.ui.chrome.home != Some(app.session.documents().len()) || !app.jobs.opens.is_empty())
}

pub(super) fn toggle(app: &mut PhotocraftApp) {
    app.wingman_open = !app.wingman_open;
    if !app.wingman_open {
        app.wingman.close();
    }
}

pub(super) fn close_if_unavailable(app: &mut PhotocraftApp, panels_hidden: bool) {
    if app.wingman_open && (panels_hidden || !available(app)) {
        toggle(app);
    }
}

pub(super) fn pane(app: &mut PhotocraftApp, ui: &mut egui::Ui, panels_hidden: bool) -> Option<egui::Ui> {
    close_if_unavailable(app, panels_hidden);
    if !app.wingman_open {
        return None;
    }
    let max = (ui.available_width() * 0.65).max(1.0);
    let mut chat = std::mem::take(&mut app.wingman);
    let panel = egui::Panel::right("wingman")
        .resizable(true)
        .min_size(max.min(195.0))
        .default_size(max.min(330.0))
        .max_size(max)
        .frame(egui::Frame::NONE.fill(ui.visuals().panel_fill).inner_margin(8))
        .show(ui, |ui| chat.show(ui, app));
    app.wingman = chat;
    if panel.inner {
        app.wingman_open = false;
        if let Some(id) = app.wingman_launcher {
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
    // The document and its drop target use max_rect, not the cursor advanced by Panel::show.
    let bounds = ui.available_rect_before_wrap();
    let mut workspace = ui.new_child(egui::UiBuilder::new().id_salt("wingman-workspace").max_rect(bounds));
    workspace.shrink_clip_rect(bounds);
    Some(workspace)
}
struct Action {
    tool: Tool,
    name: &'static str,
    command: &'static str,
    schema: Value,
}

fn action(name: &'static str, command: &'static str, section: &str, description: &str, properties: Value, required: &[&str]) -> Action {
    let schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
    Action { tool: Tool::new(name, description, schema.clone(), !command.is_empty()).section(section), name, command, schema }
}

fn arguments(name: &str, args: &Value) -> Result<Action, String> {
    let action = actions().into_iter().find(|spec| spec.name == name).ok_or("Unknown Wingman tool")?;
    let obj = args.as_object().ok_or("Expected a JSON object")?;
    for key in action.schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !obj.contains_key(key) {
            return Err(format!("Missing {key}"));
        }
    }
    for (key, value) in obj {
        let prop = action.schema["properties"].get(key).ok_or_else(|| format!("Unknown parameter {key}"))?;
        let valid = match prop["type"].as_str() {
            Some("object") => value.is_object() && value.to_string().len() <= 65536,
            Some("integer") => value.is_i64() || value.is_u64(),
            Some("number") => value.is_number(),
            Some("string") => value.as_str().is_some_and(|s| s.len() <= 65536),
            Some("boolean") => value.is_boolean(),
            Some("array") => value.as_array().is_some_and(|a| {
                a.len() >= prop["minItems"].as_u64().unwrap_or(0) as usize
                    && a.len() <= prop["maxItems"].as_u64().unwrap_or(256) as usize
                    && a.iter().all(|v| if prop["items"]["type"] == "integer" { v.is_u64() } else { v.is_number() })
            }),
            _ => false,
        };
        if !valid
            || prop["enum"].as_array().is_some_and(|values| !values.contains(value))
            || value.as_f64().is_some_and(|v| prop["minimum"].as_f64().is_some_and(|min| v < min) || prop["maximum"].as_f64().is_some_and(|max| v > max))
        {
            return Err(format!("Invalid {key}: expected {prop}"));
        }
    }
    Ok(action)
}

fn actions() -> Vec<Action> {
    vec![
        action(
            "find_photo_command",
            "",
            "Photo tools",
            "Search the native tool and filter catalog by command, menu, label or keyword. Returns accepted parameters, access mode and current selection availability.",
            json!({"query":{"type":"string"},"offset":{"type":"integer","minimum":0}}),
            &[],
        ),
        action(
            "read_photo_command",
            "",
            "Photo tools",
            "Inspect the active image using an ID and argument object from find_photo_command.",
            json!({"id":{"type":"string"},"parameters":{"type":"object"}}),
            &["id", "parameters"],
        ),
        action(
            "edit_photo_command",
            "wingman.native",
            "Photo tools",
            "Apply a native command from find_photo_command to the active image; use its documented target and parameters. One command per approval.",
            json!({"id":{"type":"string"},"parameters":{"type":"object"}}),
            &["id", "parameters"],
        ),
        action(
            "read_layer_text",
            "",
            "Type",
            "Read a text layer by ID, with base font and point size. Offset and returned next are Unicode character counts.",
            json!({"layer":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":8192}}),
            &["layer"],
        ),
        action(
            "edit_layer_text",
            "type.edit",
            "Type",
            "Replace the whole text of an editable text layer by ID, preserving its styles.",
            json!({"layer":{"type":"integer","minimum":0},"text":{"type":"string"}}),
            &["layer", "text"],
        ),
        action(
            "hue_saturation",
            "image.adjustments.hueSaturation",
            "Color",
            "Adjust hue in degrees and saturation/lightness as signed percentages.",
            json!({"hue":{"type":"integer","minimum":-180,"maximum":180},"saturation":{"type":"integer","minimum":-100,"maximum":100},"lightness":{"type":"integer","minimum":-100,"maximum":100}}),
            &[],
        ),
        action(
            "gaussian_blur",
            "filter.blur.gaussianBlur",
            "Filter",
            "Apply native Gaussian blur to the targeted layer/selection with a pixel radius.",
            json!({"radius":{"type":"number","minimum":0.1,"maximum":250}}),
            &["radius"],
        ),
        action(
            "inspect_context",
            "",
            "Document",
            "Read the active document, selection or layers before editing.",
            json!({"view":{"type":"string","enum":["document","selection","layers"]}}),
            &["view"],
        ),
        action(
            "solid_fill_layer",
            "layer.newFillLayer.solidColor",
            "Color",
            "Create an editable solid-color fill layer using a CSS hex color.",
            json!({"color":{"type":"string"}}),
            &["color"],
        ),
        action(
            "create_text_layer",
            "type.create",
            "Type",
            "Create editable point text at a document position, with font, size in points and hex color.",
            json!({"x":{"type":"number"},"y":{"type":"number"},"text":{"type":"string"},"font":{"type":"string"},"size":{"type":"number","minimum":photocraft_engine::type_cmds::TYPE_SIZE_MIN_PT,"maximum":photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT},"color":{"type":"string"},"align":{"type":"string","enum":["left","center","right"]}}),
            &["x", "y", "text"],
        ),
        action(
            "crop_canvas",
            "image.crop",
            "Canvas",
            "Crop the image to this pixel rectangle.",
            json!({"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0},"width":{"type":"integer","minimum":1,"maximum":32768},"height":{"type":"integer","minimum":1,"maximum":32768}}),
            &["x", "y", "width", "height"],
        ),
        action(
            "list_layers",
            "",
            "Layers",
            "List the current stack or children of a group by ID. Layers are bottom-to-top.",
            json!({"group":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":128}}),
            &[],
        ),
        action("select_layer", "layer.select", "Layers", "Select the layer by exact ID.", json!({"layer":{"type":"integer","minimum":0}}), &["layer"]),
        action(
            "set_layer_properties",
            "layer.setProps",
            "Layers",
            "Rename the target layer or set blend, visibility, lock and opacity (0–1). Omit layer to edit the current layer.",
            json!({"layer":{"type":"integer","minimum":0},"name":{"type":"string"},"visible":{"type":"boolean"},"opacity":{"type":"number","minimum":0,"maximum":1},"fill":{"type":"number","minimum":0,"maximum":1},"blend":{"type":"string"},"locked":{"type":"boolean"}}),
            &[],
        ),
        action(
            "new_layer",
            "layer.new.layer",
            "Layers",
            "Create a named empty pixel layer above the selected layer.",
            json!({"name":{"type":"string"}}),
            &["name"],
        ),
        action("new_group", "layer.new.group", "Layers", "Create a named layer group.", json!({"name":{"type":"string"}}), &["name"]),
        action("duplicate_layer", "layer.duplicate", "Layers", "Duplicate the active layer in this document.", json!({}), &[]),
        action(
            "move_layer",
            "layer.translate",
            "Arrange",
            "Translate selected layers, or a layer by ID, in document pixels.",
            json!({"layer":{"type":"integer","minimum":0},"dx":{"type":"integer","minimum":-2147483648,"maximum":2147483647},"dy":{"type":"integer","minimum":-2147483648,"maximum":2147483647}}),
            &["dx", "dy"],
        ),
        action("bring_forward", "layer.arrange.bringForward", "Arrange", "Move the selected layer forward one stacking position.", json!({}), &[]),
        action("send_backward", "layer.arrange.sendBackward", "Arrange", "Move the selected layer backward one stacking position.", json!({}), &[]),
        action(
            "select_rectangle",
            "select.rect",
            "Selection",
            "Create a pixel selection, optionally elliptical. Coordinates are document pixels.",
            json!({"x":{"type":"integer","minimum":-2147483648,"maximum":2147483647},"y":{"type":"integer","minimum":-2147483648,"maximum":2147483647},"width":{"type":"integer","minimum":1,"maximum":32768},"height":{"type":"integer","minimum":1,"maximum":32768},"mode":{"type":"string","enum":["replace","add","subtract","intersect"]},"ellipse":{"type":"boolean"}}),
            &["x", "y", "width", "height"],
        ),
        action("deselect", "select.deselect", "Selection", "Clear the pixel selection.", json!({}), &[]),
        action("invert_selection", "select.inverse", "Selection", "Invert the current pixel selection.", json!({}), &[]),
        action(
            "mask_selection",
            "layer.layerMask.revealSelection",
            "Masks",
            "Create a mask revealing the pixel selection on the current layer.",
            json!({}),
            &[],
        ),
        action("create_clipping_mask", "layer.createClippingMask", "Masks", "Clip the active layer to the layer below.", json!({}), &[]),
        action("remove_clipping_mask", "layer.releaseClippingMask", "Masks", "Release the active layer’s clipping mask.", json!({}), &[]),
        action(
            "brightness_contrast",
            "image.adjustments.brightnessContrast",
            "Color",
            "Adjust brightness (−150 to 150) and contrast (−50 to 100) on the selected pixels/layer.",
            json!({"brightness":{"type":"integer","minimum":-150,"maximum":150},"contrast":{"type":"integer","minimum":-50,"maximum":100}}),
            &["brightness", "contrast"],
        ),
        action("desaturate", "image.adjustments.desaturate", "Color", "Desaturate the selected pixels through the native adjustment.", json!({}), &[]),
        action("flip_horizontal", "image.imageRotation.flipCanvasHorizontal", "Canvas", "Mirror the entire canvas horizontally.", json!({}), &[]),
        action("flip_vertical", "image.imageRotation.flipCanvasVertical", "Canvas", "Flip the entire canvas vertically.", json!({}), &[]),
    ]
}

fn layer_info(l: &photocraft_doc::Layer) -> Value {
    json!({"id":l.id.0,"name":l.name,"kind":l.content.kind_name(),"children":l.children().map_or(0,<[photocraft_doc::Layer]>::len),"visible":l.visible,"opacity":l.opacity,"blend":format!("{:?}", l.blend),"fillOpacity":l.fill_opacity,"clipped":l.clipped,"locks":l.locks,"effects":l.effects.items.len(),"effectsEnabled":l.effects.enabled,"mask":l.mask.as_ref().map(|m|json!({"enabled":m.enabled,"linked":m.linked,"density":m.density,"feather":m.feather})),"vectorMask":l.vector_mask.as_ref().map(|m|json!({"enabled":m.enabled,"linked":m.linked,"density":m.density,"feather":m.feather}))})
}

impl Host for PhotocraftApp {
    fn supports_visual(&self) -> bool {
        visible_image(self)
    }
    fn visual_png(&self) -> Result<Vec<u8>, String> {
        use image::ImageEncoder as _;
        if !visible_image(self) {
            return Err("Open an image to attach its preview".into());
        }
        let d = self.session.active().ok_or("No image is open")?;
        let preview = photocraft_compose::thumbnail(&d.doc, 1024);
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(&preview.pixels, preview.width, preview.height, image::ExtendedColorType::Rgba8)
            .map_err(|e| e.to_string())?;
        Ok(out)
    }
    fn app_name(&self) -> &'static str {
        "PhotoCraft"
    }
    fn target(&self) -> String {
        if !visible_image(self) {
            return "home".into();
        }
        self.session.active().map_or_else(
            || "home".into(),
            |d| {
                let mut hash = DefaultHasher::new();
                let tool = &self.session.tools;
                (
                    tool.brush_rev,
                    tool.presets_rev,
                    self.session.active_layer_changes(),
                    tool.mask_targeted,
                    tool.foreground.map(f32::to_bits),
                    tool.background.map(f32::to_bits),
                )
                    .hash(&mut hash);
                format!("{:?}", d.channel_view.target).hash(&mut hash);
                d.channel_view.selected_colors.hash(&mut hash);
                (self.ui.mask_target, self.ui.vector_mask_target, &self.ui.selected_path).hash(&mut hash);
                // Tool state can change without changing the document revision.
                if let Some(f) = photocraft_engine::float_cmds::floating(d) {
                    (f.layer.0, f.offset, f.revision, f.moved, std::sync::Arc::as_ptr(&f.parts)).hash(&mut hash);
                }
                match &d.symmetry {
                    Some(photocraft_engine::symmetry_cmds::PaintingSymmetry::Path(p)) => {
                        p.source.hash(&mut hash);
                        for segment in &p.segments {
                            for point in segment {
                                point.map(f64::to_bits).hash(&mut hash);
                            }
                        }
                    }
                    Some(photocraft_engine::symmetry_cmds::PaintingSymmetry::Preset(p)) => {
                        (p.mode.id(), p.center.map(f64::to_bits), p.rotation.to_bits()).hash(&mut hash);
                    }
                    None => {}
                }
                d.selected_layers().hash(&mut hash);
                format!("{}:{}:{}:{}:{}", d.doc.id.0, self.session.active_generation(), d.revision, d.active_layer.map(|l| l.0).unwrap_or(0), hash.finish())
            },
        )
    }
    fn references(&self) -> &'static [&'static str] {
        &["document", "selection", "layers"]
    }
    fn reference(&self, name: &str) -> Option<Value> {
        if !visible_image(self) {
            return None;
        }
        let d = self.session.active()?;
        Some(match name {
            "document" => {
                json!({"name":d.doc.name,"width":d.doc.size.width,"height":d.doc.size.height,"mode":format!("{:?}",d.doc.mode),"bitDepth":d.doc.depth.bits(),"resolutionDpi":d.doc.resolution_dpi,"revision":d.revision})
            }
            "selection" => {
                let bounds = d.doc.selection.as_ref().map(|s| {
                    let r = s.content_bounds();
                    json!({"x":r.x0,"y":r.y0,"width":r.width(),"height":r.height()})
                });
                json!({"activeLayer":d.active_layer,"selectedLayers":d.selected_layers().iter().take(128).collect::<Vec<_>>(),"count":d.selected_layers().len(),"bounds":bounds})
            }
            "layers" => json!({"count":d.doc.layers.len(),"layers":d.doc.layers.iter().take(64).map(layer_info).collect::<Vec<_>>()}),
            _ => return None,
        })
    }
    fn tools(&self) -> Vec<Tool> {
        actions().into_iter().map(|s| s.tool).collect()
    }
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let spec = arguments(name, args)?;
        if !visible_image(self) {
            return Err("Open an image to use document tools".into());
        }
        match name {
            "find_photo_command" => return Ok(catalog::find(self, args)),
            "read_photo_command" | "edit_photo_command" => return catalog::run(self, name == "edit_photo_command", args),
            _ => {}
        }
        if name == "inspect_context" {
            return self.reference(args["view"].as_str().ok_or("Expected a view name")?).ok_or_else(|| "No active document".into());
        }
        let d = self.session.active().ok_or("No image is open")?;
        if name == "list_layers" {
            let layers: &[photocraft_doc::Layer] = match args["group"].as_u64() {
                Some(id) => d.doc.layer(photocraft_doc::LayerId(id)).and_then(|l| l.children()).ok_or("Unknown layer group")?,
                None => &d.doc.layers,
            };
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let limit = args["limit"].as_u64().unwrap_or(64) as usize;
            return Ok(json!({"offset":offset,"count":layers.len(),"layers":layers.iter().skip(offset).take(limit).map(layer_info).collect::<Vec<_>>() }));
        }
        if name == "read_layer_text" {
            let id = args["layer"].as_u64().ok_or("Expected a layer ID")?;
            let layer = d.doc.layer(photocraft_doc::LayerId(id)).ok_or("Unknown layer")?;
            let photocraft_doc::LayerContent::Text(text) = &layer.content else {
                return Err("This is not an editable text layer".into());
            };
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let mut chars = text.text.chars().skip(offset);
            let slice: String = chars.by_ref().take(args["limit"].as_u64().unwrap_or(2048) as usize).collect();
            return Ok(
                json!({"font":text.font_family,"sizePt":text.size_pt,"next":offset.saturating_add(slice.chars().count()),"more":chars.next().is_some(),"text":slice}),
            );
        }
        if crate::menus::menu_gate(self).0.modal {
            return Err("Finish the current dialog before editing".into());
        }
        if self.session.active_job().is_some() {
            return Err("A PhotoCraft job is still running. Wait for it to finish before editing.".into());
        }
        // The regular dispatcher owns undo and view invalidation. Mark the caller as
        // automation so configured script events don't inherit a physical user click.
        if photocraft_engine::float_cmds::floating(d).is_some() || self.ui.transform.is_some() {
            return Err("Finish the current floating selection or transform before editing".into());
        }
        catalog::dispatch(self, spec.command, args.clone())
    }
}
