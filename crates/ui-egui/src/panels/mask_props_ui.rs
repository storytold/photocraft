//! Non-destructive layer-mask controls (pixel and vector), shown in the Properties panel.

use craft::keymap::CommandRef;
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer};
use craft::ui::form::SliderField;
use craft::ui::runtime::env::{UnitKind, with_env};
use craft::ui::sections::Section;
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use photocraft_doc::{Layer, LayerContent};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::option_cells::{invalid_entry_alert, range_alert};

/// Image › Adjustments › Invert, which inverts a targeted layer mask in place (#780).
const INVERT: &str = "image.adjustments.invert";

/// The Layers panel targets the active layer's pixel mask (not its vector mask) and Properties
/// shows it: a just-created adjustment or fill layer shows its own settings instead (#3369).
pub fn targeted(app: &PhotocraftApp, layer: &Layer) -> bool {
    app.ui.mask_target && !app.ui.vector_mask_target && layer.mask.is_some() && app.ui.properties_layer != Some(layer.id.0)
}

/// The Layers panel targets the active layer's vector mask.
pub fn vector_targeted(app: &PhotocraftApp, layer: &Layer) -> bool {
    app.ui.vector_mask_target && layer.vector_mask.is_some()
}

/// One mask section: its title, the command that edits it and whether it has the Refine row.
struct MaskSection {
    /// Keys the section's ids and its coalescing.
    key: &'static str,
    title: &'static str,
    command: &'static str,
    refine: Refine,
    /// Whether Density and Feather carry a tooltip; a shape layer's path keeps none (#31398).
    tooltips: bool,
    /// Whether changes in a row on one field are one history step rather than one step per gesture.
    merge_changes: bool,
}

/// Which Refine row a mask section draws (#20900).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refine {
    /// The row, and every control acts on this section's mask.
    Live,
    /// The row, with every control greyed out: none of them can act on this section's mask, so
    /// the row shows where the pixel mask's row stands and stays put until that changes.
    Greyed,
}

/// The pixel-mask section: Density, Feather and the Refine row. Pixels stay intact; the two
/// properties ride on the mask and are applied by the compositor.
pub fn properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let Some(mask) = &layer.mask else { return };
    let section = MaskSection {
        key: "pixel-mask",
        title: tl!("Layer Mask"),
        command: "layer.layerMask.edit",
        refine: Refine::Live,
        tooltips: true,
        merge_changes: false,
    };
    mask_section(app, ui, layer, &section, mask.density, mask.feather);
}

/// The vector-mask section: Density and Feather, likewise non-destructive. The Refine row is drawn
/// as in the pixel-mask section, but its controls are greyed: none of them acts on a vector mask.
pub fn vector_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let Some(vm) = &layer.vector_mask else { return };
    let section = MaskSection {
        key: "vector-mask",
        title: tl!("Vector Mask"),
        command: "layer.vectorMask.edit",
        refine: Refine::Greyed,
        tooltips: true,
        merge_changes: true,
    };
    mask_section(app, ui, layer, &section, vm.density, vm.feather);
}

/// A shape layer's path is its vector mask (Photoshop's Properties › Masks): its Density and
/// Feather soften the fill through `layer.vectorMask.edit`, the shape staying editable.
pub fn shape_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let LayerContent::Shape(sh) = &layer.content else { return };
    if layer.vector_mask.is_some() {
        return;
    }
    let section = MaskSection {
        key: "shape-mask",
        title: tl!("Vector Mask"),
        command: "layer.vectorMask.edit",
        refine: Refine::Greyed,
        tooltips: false,
        merge_changes: false,
    };
    mask_section(app, ui, layer, &section, sh.density, sh.feather);
}

fn feather_scale(key: &str) -> SliderScale {
    if key == "vector-mask" {
        SliderScale::Table(&[(0.0, 0.0), (4.6, 0.25), (36.2, 0.5), (159.7, 0.75), (867.1, 0.97), (1000.0, 1.0)])
    } else {
        SliderScale::Power(3.0)
    }
}

#[cfg(test)]
#[path = "mask_feather_curve_tests.rs"]
mod mask_feather_curve_tests;

/// A section of Density (%) and Feather (px) fields writing undoable edits: the value lives on the mask, not
/// in its pixels. Each gesture is one undo step, keyed by its id; with `merge_changes`, changes in a row on one
/// field (drags, arrow keys, track clicks, resets) share one step until a save or a change of the active layer
/// or document.
fn mask_section(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, section: &MaskSection, density: f32, feather: f32) {
    let Some((document, saved)) = app.session.active().map(|s| (s.doc.id.0, s.saved_revision)) else { return };
    let layer_changes = app.session.active_layer_changes();
    let layer_id = layer.id.0;
    let mut edits: Vec<Value> = Vec::new();
    let mut alerts: Vec<(RangeAlert, bool)> = Vec::new();
    with_env(
        ui,
        |set| set.id_salt = Some(egui::Id::unique((document, layer.id, section.key))),
        |ui| {
            Section::new(section.title).show(ui, |ui, _| {
                // Feather's track is curved like Photoshop's, so a few px can be dragged to (#6545).
                let rows = [
                    (
                        "density",
                        tl!("Density"),
                        tl!("Set the density of the mask"),
                        f64::from(density) * 100.0,
                        100.0,
                        100.0,
                        UnitKind::Percent,
                        SliderScale::Linear,
                    ),
                    (
                        "feather",
                        tl!("Feather"),
                        tl!("Set the feather of the mask"),
                        f64::from(feather),
                        1000.0,
                        0.0,
                        UnitKind::Pixels,
                        feather_scale(section.key),
                    ),
                ];
                for (field, label, tip, value, max, reset, unit, scale) in rows {
                    let mut slider = SliderField::new(label, Bind::given(value).reset(reset), 0.0..=max).scale(scale).unit_kind(unit).invalid_entries();
                    if section.tooltips {
                        slider = slider.controls_tooltip(tip);
                    }
                    let out = slider.show(ui);
                    // A typed value past the range was clamped to its closest end and still lands below; text that is no
                    // number is cancelled, and the cancel's edit below writes the value from before typing back. Each says so
                    // once (#31690).
                    if let Some(alert) = out.out_of_range.clone() {
                        alerts.push((alert, false));
                    }
                    if let Some(alert) = out.invalid_entry.clone() {
                        alerts.push((alert, true));
                    }
                    for event in &out.events {
                        // A cancel lands on the value from before the drag, written into the same undo step.
                        let Some(value) = event.landed() else { continue };
                        // The pixel mask's command refuses a stale dialog by its document; the
                        // vector mask's takes no `document`.
                        let mut params = json!({"layer": layer_id});
                        if section.command != "layer.vectorMask.edit" {
                            params["document"] = json!(document);
                        }
                        // A vector mask's changes in a row on one field are one step, like the reference
                        // application's (#31391), one-shot changes without a gesture included; a save or
                        // another active layer or document ends the run. The other sections take one step
                        // per gesture.
                        if section.merge_changes {
                            params["coalesce"] = json!(format!("{}:{document}:{layer_id}:{field}:{layer_changes}:{saved}", section.key));
                        } else if let Some(gesture) = event.id() {
                            params["coalesce"] = json!(format!("{}:{document}:{layer_id}:{field}:{}", section.key, gesture.0));
                        }
                        params[field] = json!(value);
                        edits.push(params);
                    }
                }
                match section.refine {
                    Refine::Live => refine_row(ui, false),
                    Refine::Greyed => refine_row(ui, true),
                }
            });
        },
    );
    for (alert, invalid) in alerts {
        if invalid {
            invalid_entry_alert(app, ui, &alert);
        } else {
            range_alert(app, ui, &alert);
        }
    }
    for params in edits {
        if let Err(error) = app.run(section.command, params) {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    }
}

/// Photoshop's Refine row below Density and Feather: Select and Mask… and Color Range… open their
/// dialogs (the mask is Select and Mask's input when nothing is selected), and Invert flips the
/// mask. Invert names its target itself (`"target":"mask"`) rather than leaning on the shell's
/// target routing, so it edits the mask and never the layer's pixels (#1137).
///
/// With `greyed` the row is drawn but none of its three commands can act on the section's mask: a
/// vector mask is not Select and Mask's or Color Range's input, and what Invert would do to one is
/// unmeasured (#20900). The row is then added to a disabled `Ui`, which greys it, denies the click,
/// and reports each control unavailable to assistive technology.
fn refine_row(ui: &mut egui::Ui, greyed: bool) {
    Bar::new(tl!("Refine"), BarKind::Options).wrap().enabled(!greyed).show(ui, |ui, _| {
        Button::command(CommandRef::with_params("select.selectAndMask", crate::select_mask_ui::on_mask_params())).label(tl!("Select and Mask…")).show(ui);
        Button::command(CommandRef::new("select.colorRange")).label(tl!("Color Range…")).show(ui);
        Button::command(CommandRef::with_params(INVERT, json!({"target": "mask"}))).label(tl!("Invert")).show(ui);
    });
}

#[cfg(test)]
#[path = "mask_refine_row_width_tests.rs"]
mod mask_refine_row_width_tests;

#[cfg(test)]
#[path = "properties_vector_mask_refine_row_tests.rs"]
mod properties_vector_mask_refine_row_tests;

#[cfg(test)]
#[path = "vector_mask_merge_tests.rs"]
mod vector_mask_merge_tests;
