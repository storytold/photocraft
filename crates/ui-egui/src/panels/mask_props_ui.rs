//! Non-destructive layer-mask controls (pixel and vector), shown in the Properties panel.

use craft::behavior::IconId;
use craft::keymap::CommandRef;
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer};
use craft::ui::form::SliderField;
use craft::ui::layout_components::Row;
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

/// The four-button action row at the bottom of a mask section (#31683): load the mask as a
/// selection, apply it (when the mask kind supports apply), switch it off or on, and delete it.
struct MaskActions {
    load_channel: &'static str,
    apply_cmd: Option<&'static str>,
    enabled_cmd: &'static str,
    delete_cmd: &'static str,
    mask_enabled: bool,
}

/// Whether each button in [`MaskActions`] can run in the current session state.
#[derive(Clone, Copy)]
struct ActionEnablement {
    load: bool,
    apply: bool,
    toggle: bool,
    delete: bool,
}

/// One mask section: its title, the command that edits it, whether it has the Refine row, and its
/// optional bottom action row.
struct MaskSection {
    /// Keys the section's ids and its coalescing.
    key: &'static str,
    title: &'static str,
    command: &'static str,
    refine: Refine,
    /// Whether Density and Feather carry a tooltip; a shape layer's path keeps none (#31398).
    tooltips: bool,
    /// Bottom action row (load selection, apply, toggle enabled, delete), when this mask kind shows one.
    actions: Option<MaskActions>,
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

/// The pixel-mask section: Density, Feather, the Refine row, and the four-button action row.
/// Pixels stay intact; the two properties ride on the mask and are applied by the compositor.
pub fn properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let Some(mask) = &layer.mask else { return };
    let section = MaskSection {
        key: "pixel-mask",
        title: tl!("Layer Mask"),
        command: "layer.layerMask.edit",
        refine: Refine::Live,
        tooltips: true,
        actions: Some(MaskActions {
            load_channel: "mask",
            apply_cmd: Some("layer.layerMask.apply"),
            enabled_cmd: "layer.layerMask.enabled",
            delete_cmd: "layer.layerMask.delete",
            mask_enabled: mask.enabled,
        }),
    };
    mask_section(app, ui, layer, &section, mask.density, mask.feather);
}

/// The vector-mask section: Density and Feather, likewise non-destructive. The Refine row is drawn
/// as in the pixel-mask section, but its controls are greyed: none of them acts on a vector mask.
pub fn vector_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let Some(vm) = &layer.vector_mask else { return };
    let section =
        MaskSection { key: "vector-mask", title: tl!("Vector Mask"), command: "layer.vectorMask.edit", refine: Refine::Greyed, tooltips: true, actions: None };
    mask_section(app, ui, layer, &section, vm.density, vm.feather);
}

/// A shape layer's path is its vector mask (Photoshop's Properties › Masks): its Density and
/// Feather soften the fill through `layer.vectorMask.edit`, the shape staying editable.
pub fn shape_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer) {
    let LayerContent::Shape(sh) = &layer.content else { return };
    if layer.vector_mask.is_some() {
        return;
    }
    let section =
        MaskSection { key: "shape-mask", title: tl!("Vector Mask"), command: "layer.vectorMask.edit", refine: Refine::Greyed, tooltips: false, actions: None };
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

/// Whether Apply Layer Mask would be refused by a lock on `layer`. The engine bakes into the pixels, so it refuses Lock
/// All and Lock Image Pixels, except that the layer's own pixel lock is set aside when it is the layer's only lock; a
/// lock inherited from a group always counts.
fn apply_refused_by_locks(doc: &photocraft_doc::Document, layer: &Layer) -> bool {
    let Some(path) = doc.path_of(layer.id) else { return false };
    let inherited = doc.locks_at(path.split_last().map_or(&[][..], |(_, parents)| parents));
    let own_pixels_only = layer.locks == (photocraft_doc::Locks { pixels: true, ..Default::default() });
    let own = if own_pixels_only { photocraft_doc::Locks::default() } else { layer.locks };
    let locks = inherited.union(own);
    locks.pixels || locks.all
}

/// A section of Density (%) and Feather (px) fields writing one undoable edit per gesture: the value lives on
/// the mask, not in its pixels. The gesture's id keys the coalescing, so two drags are two undo steps.
fn mask_section(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, section: &MaskSection, density: f32, feather: f32) {
    let Some(document) = app.session.active().map(|s| s.doc.id.0) else { return };
    let layer_id = layer.id.0;
    // Apply, Disable/Enable and Delete go by `can_run`, as the Layers panel's mask controls do: the Layer › Layer Mask
    // menu greys as a whole with several layers selected or a Lock All (#30512), but each button names its layer and
    // its command still runs. Lock All (the layer's own or its group's) is refused by Apply and Delete alone, and Apply
    // also refuses a pixel lock beyond the layer's own sole one (`apply_refused_by_locks`) and a generative layer,
    // whose pixels are a variation that baking would overwrite until it is rasterized; Disable/Enable needs only the
    // mask.
    let locked = app.session.active().is_some_and(|s| s.doc.effective_locks(layer.id).all);
    let apply_locked = layer.generative.is_some() || app.session.active().is_some_and(|s| apply_refused_by_locks(&s.doc, layer));
    let action_enablement = section.actions.as_ref().map(|a| ActionEnablement {
        load: crate::menus::is_enabled(app, "select.loadSelection"),
        apply: !apply_locked && a.apply_cmd.is_some_and(|cmd| crate::menus::can_run(app, cmd)),
        toggle: crate::menus::can_run(app, a.enabled_cmd),
        delete: !locked && crate::menus::can_run(app, a.delete_cmd),
    });
    let mut edits: Vec<Value> = Vec::new();
    let mut commands: Vec<(&'static str, Value)> = Vec::new();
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
                if let (Some(actions), Some(enablement)) = (&section.actions, action_enablement)
                    && let Some(fired) = action_row(ui, layer_id, actions, enablement)
                {
                    commands.push(fired);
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
    for (command, params) in commands {
        if let Err(error) = app.run(command, params) {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    }
}

/// The four-button action row at the bottom of a mask section (#31683): load selection from mask,
/// apply mask, disable/enable mask, and delete mask. Returns the command and parameters to run if
/// a button was clicked.
fn action_row(ui: &mut egui::Ui, layer_id: u64, actions: &MaskActions, enablement: ActionEnablement) -> Option<(&'static str, Value)> {
    let mut fired = None;
    Row::new().show(ui, |ui, _| {
        let load = IconButton::new(IconId::new("circle-dashed"))
            .label(tl!("Load selection from mask"))
            .tooltip(tl!("Load the mask as a selection."))
            .enabled(enablement.load)
            .show(ui);
        if load.clicked() {
            fired = Some(("select.loadSelection", json!({"channel": actions.load_channel, "layer": layer_id})));
        }

        let apply =
            IconButton::new(IconId::new("check")).label(tl!("Apply mask")).tooltip(tl!("Apply the mask to the layer.")).enabled(enablement.apply).show(ui);
        if apply.clicked()
            && let Some(cmd) = actions.apply_cmd
        {
            fired = Some((cmd, json!({"layer": layer_id})));
        }

        let eye = IconId::new(if actions.mask_enabled { "eye" } else { "eye_off" });
        let toggle_tip = if actions.mask_enabled { tl!("Disable this mask.") } else { tl!("Enable this mask.") };
        let toggle =
            IconButton::new(eye).label(tl!("Disable or enable mask")).tooltip(toggle_tip).selected(actions.mask_enabled).enabled(enablement.toggle).show(ui);
        if toggle.clicked() {
            fired = Some((actions.enabled_cmd, json!({"layer": layer_id, "enabled": !actions.mask_enabled})));
        }

        let delete = IconButton::new(IconId::new("trash")).label(tl!("Delete mask")).tooltip(tl!("Delete this mask.")).enabled(enablement.delete).show(ui);
        if delete.clicked() {
            fired = Some((actions.delete_cmd, json!({"layer": layer_id})));
        }
    });
    fired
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
#[path = "mask_button_row_tests.rs"]
mod mask_button_row_tests;
