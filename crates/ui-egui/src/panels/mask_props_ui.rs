//! Non-destructive layer-mask controls (pixel and vector), shown in the Properties panel.

use craft::behavior::IconId;
use craft::keymap::CommandRef;
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer};
use craft::ui::display::{Picture, PictureSize};
use craft::ui::form::SliderField;
use craft::ui::list::ThumbSize;
use craft::ui::runtime::env::{ThemeScope, UnitKind, with_env};
use craft::ui::sections::Section;
use craft::ui::style::StyleCx;
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use photocraft_doc::{Layer, LayerContent, VectorMask};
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
    let section = MaskSection { key: "pixel-mask", title: tl!("Layer Mask"), command: "layer.layerMask.edit", refine: Refine::Live, tooltips: true };
    mask_section(app, ui, layer, &section, mask.density, mask.feather);
}

/// The vector-mask section: Density and Feather, likewise non-destructive. The Refine row is drawn
/// as in the pixel-mask section, but its controls are greyed: none of them acts on a vector mask.
pub fn vector_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let Some(vm) = &layer.vector_mask else { return };
    let section = MaskSection { key: "vector-mask", title: tl!("Vector Mask"), command: "layer.vectorMask.edit", refine: Refine::Greyed, tooltips: true };
    mask_section(app, ui, layer, &section, vm.density, vm.feather);
}

/// A shape layer's path is its vector mask (Photoshop's Properties › Masks): its Density and
/// Feather soften the fill through `layer.vectorMask.edit`, the shape staying editable.
pub fn shape_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let LayerContent::Shape(sh) = &layer.content else { return };
    if layer.vector_mask.is_some() {
        return;
    }
    let section = MaskSection { key: "shape-mask", title: tl!("Vector Mask"), command: "layer.vectorMask.edit", refine: Refine::Greyed, tooltips: false };
    mask_section(app, ui, layer, &section, sh.density, sh.feather);
}

/// The dedicated Masks page for a shape layer's path (#31403): thumbnail and `Shape Path` name,
/// Add Layer Mask and Target Shape Path buttons (pressed while the shape's path is the target path, and targeting it
/// when clicked), Density and Feather through `layer.vectorMask.edit`,
/// greyed Refine buttons, and the four-button mask footer.
pub fn shape_mask_page(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let LayerContent::Shape(sh) = &layer.content else { return };
    if layer.vector_mask.is_some() {
        return;
    }
    let gap = StyleCx::with_scoped(ui, &ThemeScope::new(), |cx| cx.tokens.space.gap.row);
    // The button is pressed while this shape's own path is the one path commands act on: not while a saved path, the
    // shown Work Path or another layer's path takes precedence, nor after a Path Selection click put the path away.
    let shape_path_targeted = app.session.active().is_some_and(|st| st.active_layer == Some(layer.id))
        && crate::vector_ui::active_path_name(app).as_deref() == Some("layer")
        && !crate::vector_ui::active_path_is_saved(app);
    let (add_mask, target_path) = {
        let Some(doc) = app.session.active().map(|st| &st.doc) else { return };
        let preview = VectorMask { path: sh.path.clone(), enabled: true, linked: true, density: 1.0, feather: 0.0 };
        let thumb_key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (doc.id, layer.id, doc.size.width, doc.size.height, crate::mask_thumbs_ui::vector_fingerprint(&preview)).hash(&mut h);
            h.finish()
        };
        ui.horizontal(|ui| {
            Picture::new(tl!("Shape Path"), thumb_key, || crate::mask_thumbs_ui::vector_thumb_image(doc, &preview, 48))
                .extent(PictureSize::Sample(ThumbSize::Small))
                .checker(false)
                .show(ui);
            ui.label(tl!("Shape Path"));
            let add = IconButton::new(IconId::new("layer_mask"))
                .label(tl!("Add Layer Mask"))
                .tooltip(tl!("Add Layer Mask"))
                .enabled(layer.mask.is_none())
                .show(ui)
                .clicked();
            let target = IconButton::new(IconId::new("vector-shape"))
                .label(tl!("Target Shape Path"))
                .tooltip(tl!("Target Shape Path"))
                .selected(shape_path_targeted)
                .show(ui)
                .clicked();
            (add, target)
        })
        .inner
    };

    let section = MaskSection { key: "shape-mask", title: tl!("Vector Mask"), command: "layer.vectorMask.edit", refine: Refine::Greyed, tooltips: false };
    mask_section(app, ui, layer, &section, sh.density, sh.feather);

    ui.add_space(gap);
    let load_selection = ui
        .horizontal(|ui| {
            let load =
                IconButton::new(IconId::new("rect_dashed")).label(tl!("Load Selection from Mask")).tooltip(tl!("Load Selection from Mask")).show(ui).clicked();
            IconButton::new(IconId::new("check")).label(tl!("Apply Mask")).tooltip(tl!("Apply Mask")).enabled(false).show(ui);
            IconButton::new(IconId::new("eye")).label(tl!("Disable Mask")).tooltip(tl!("Disable Mask")).enabled(false).show(ui);
            IconButton::new(IconId::new("trash")).label(tl!("Delete Mask")).tooltip(tl!("Delete Mask")).enabled(false).show(ui);
            load
        })
        .inner;

    // `app.run` reports a refusal in the status bar itself, in the interface language.
    // A live shape selected beside another layer may be shown while that layer is active: the mask target and the
    // path Make Selection reads both belong to the active layer, so the shown shape becomes the active one first, the
    // selection kept.
    let shown_is_active = !(add_mask || load_selection || target_path)
        || app.session.active().is_none_or(|st| st.active_layer == Some(layer.id))
        || app.run("layer.select", json!({"layer": layer.id.0, "mode": "add"})).is_ok();
    if !shown_is_active {
        return;
    }
    if target_path {
        // As a click on the layer's row in the Paths panel: the shape's path is the target path commands act on, ahead
        // of a saved path or the Work Path, and a Path Selection click no longer leaves it put away.
        app.ui.unselected_shape_path = None;
        crate::vector_ui::select_layer_path(app, layer.id.0);
    }
    if add_mask {
        let _ = app.run("layer.layerMask.revealAll", json!({"layer": layer.id.0}));
    }
    if load_selection {
        // The area of the shape's path, as Make Selection takes it, not the fill and stroke the shape paints (its
        // transparency): a shape without a fill still selects its inside, and a stroke past the path adds nothing.
        // Feather 0 and nothing remembered for the Make Selection dialog; the one step is named as its selections are.
        let revision = app.session.active().map(|st| st.revision);
        if app.run("path.toSelection", json!({"name": "layer", "feather": 0, "remember": false})).is_ok() {
            crate::canvas_tool_menu::pen_dialogs::name_make_selection_step(app, revision);
        }
    }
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

/// A section of Density (%) and Feather (px) fields writing one undoable edit per gesture: the value lives on
/// the mask, not in its pixels. The gesture's id keys the coalescing, so two drags are two undo steps.
fn mask_section(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, section: &MaskSection, density: f32, feather: f32) {
    let Some(document) = app.session.active().map(|s| s.doc.id.0) else { return };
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
                        if let Some(gesture) = event.id() {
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
