//! Non-destructive layer-mask controls (pixel and vector), shown in the Properties panel.

use craft::behavior::IconId;
use craft::keymap::CommandRef;
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer};
use craft::ui::display::{Picture, PictureSize, Text};
use craft::ui::form::SliderField;
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::Row;
use craft::ui::list::ThumbSize;
use craft::ui::primitives::textures::Revision;
use craft::ui::runtime::env::{UnitKind, with_env};
use craft::ui::sections::Section;
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use photocraft_doc::{Layer, LayerContent};
use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::mask_thumbs_ui::MaskKind;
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
    /// Whether a live shape's Lock All greys Density and Feather and shows them empty: on the shape's own page, not while Path Selection
    /// shows selected path components instead (#31449).
    shape_lock_greys: bool,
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
        shape_lock_greys: false,
    };
    let bounds = app.session.active().map(|st| st.doc.bounds()).unwrap_or_default();
    // A tile that fails to read shows black, and its pixels again once it reads.
    let state = Revision::of(&(mask.surface.generation(), crate::scratch_reads::generation(), bounds.width(), bounds.height()));
    let picture = |side: usize| {
        let mut value = [0.0f32; 1];
        super::layers_tree::reduced_image(bounds, side as u32, 1.0, |x, y| {
            mask.surface.read_pixel(x, y, &mut value);
            let gray = value[0].clamp(0.0, 1.0);
            [gray, gray, gray, 1.0]
        })
    };
    let top = TopRow { targets: MaskTargets::of(app, layer), thumbnail: tl!("Layer mask thumbnail"), state, picture: &picture };
    if let Some(picked) = mask_section(app, ui, layer, &section, Some(&top), mask.density, mask.feather) {
        pick_mask(app, ui.ctx(), layer, picked);
    }
}

/// The row above Density: the mask's thumbnail and name, then the buttons for the layer mask and the vector mask (#31687).
struct TopRow<'a> {
    targets: MaskTargets,
    /// The thumbnail's name for a screen reader.
    thumbnail: &'static str,
    /// Changes with what the thumbnail shows.
    state: Revision,
    /// The thumbnail at this many pixels a side.
    picture: &'a dyn Fn(usize) -> egui::ColorImage,
}

/// What the two buttons show: which mask is the target, and whether the layer has a vector mask or can get one.
struct MaskTargets {
    layer_mask: bool,
    vector_mask: bool,
    has_vector_mask: bool,
    adds_vector_mask: bool,
}

impl MaskTargets {
    fn of(app: &PhotocraftApp, layer: &Layer) -> Self {
        // A shape layer's path is its vector mask already, and the app targets no other one of it.
        let shape = matches!(layer.content, LayerContent::Shape(_));
        let has_vector_mask = layer.vector_mask.is_some() && !shape;
        MaskTargets {
            layer_mask: app.ui.mask_target,
            vector_mask: app.ui.vector_mask_target,
            has_vector_mask,
            adds_vector_mask: !has_vector_mask && !shape && crate::menus::is_enabled(app, "layer.vectorMask.revealAll"),
        }
    }
}

/// Draws the row for the mask called `name`; the button clicked.
fn top_row(ui: &mut egui::Ui, name: &'static str, row: &TopRow<'_>) -> Option<MaskKind> {
    let mut picked = None;
    let targets = &row.targets;
    Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let picture = Picture::sized(row.thumbnail, 0, row.picture).id_salt("thumbnail").revision(row.state);
            picture.extent(PictureSize::Thumb(ThumbSize::Medium)).checker(false).show(ui);
            Text::new(name).show(ui);
        });
        Row::new().show(ui, |ui, _| {
            let select = tl!("Select the layer mask");
            if IconButton::new(IconId::new("layer_mask")).label(select).tooltip(select).selected(targets.layer_mask).show(ui).clicked() {
                picked = Some(MaskKind::Pixel);
            }
            let vector = if targets.has_vector_mask { tl!("Select the vector mask") } else { tl!("Add a vector mask") };
            let button = IconButton::new(IconId::new("pen_tool")).label(vector).tooltip(vector).selected(targets.vector_mask);
            if button.enabled(targets.has_vector_mask || targets.adds_vector_mask).show(ui).clicked() {
                picked = Some(MaskKind::Vector);
            }
        });
    });
    picked
}

/// Targets a mask of the row. A vector mask the layer does not have is added first (#31384, measured): from a targeted saved
/// path, else one that reveals all. With Alt the new mask hides: what is inside the path, or all.
fn pick_mask(app: &mut PhotocraftApp, ctx: &egui::Context, layer: &Layer, kind: MaskKind) {
    if kind == MaskKind::Vector && layer.vector_mask.is_none() {
        // The Work Path was not measured and is not taken.
        let saved = || crate::vector_ui::current_path_params(app).is_some_and(|path| path["name"] != "work");
        let hide = ctx.input(|i| i.modifiers.alt);
        let (command, params) = match (saved(), hide) {
            (true, true) => ("layer.vectorMask.currentPath", json!({"hide": true})),
            (true, false) => ("layer.vectorMask.currentPath", json!({})),
            (false, true) => ("layer.vectorMask.hideAll", json!({})),
            (false, false) => ("layer.vectorMask.revealAll", json!({})),
        };
        if let Err(error) = crate::menus::invoke(app, ctx, command, params) {
            app.ui.status = error;
            app.ui.status_error = true;
            return;
        }
    } else if kind == MaskKind::Vector {
        app.ui.selected_path = Some("layer".into());
        app.ui.selected_path_saved = false;
    }
    // As a click on the mask's thumbnail in the Layers panel, but a click on the target keeps it. The page follows the mask
    // picked, also where it showed the layer's own settings.
    app.ui.properties_layer = None;
    // The Channels panel can hold the other mask as its target, and the canvas can show the layer mask: either would take the
    // target back.
    let (target, other) =
        if kind == MaskKind::Vector { ("ui.vectorMaskTarget", ChannelTarget::LayerMask) } else { ("ui.maskTarget", ChannelTarget::VectorMask) };
    let mut actions = Vec::new();
    if let Some(st) = app.session.active_mut() {
        if st.channel_view.target == other {
            st.channel_view.target = ChannelTarget::Composite;
        }
        if kind == MaskKind::Vector
            && let Some(shown) = photocraft_engine::mask_view_cmds::current(st)
        {
            let mask = if shown.filter { "filter" } else { "layer" };
            actions.push((photocraft_engine::mask_view_cmds::ID.to_owned(), json!({"layer": shown.layer.0, "mode": "off", "mask": mask})));
        }
    }
    actions.push((target.into(), json!(true)));
    super::layers_events::run_actions(app, ctx, actions);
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
        shape_lock_greys: false,
    };
    mask_section(app, ui, layer, &section, None, vm.density, vm.feather);
}

/// A shape layer's path is its vector mask (Photoshop's Properties › Masks): its Density and
/// Feather soften the fill through `layer.vectorMask.edit`, the shape staying editable. `components`: Path Selection's
/// selected path components are shown in place of the layer's Transform, and a Lock All leaves these rows usable.
pub fn shape_properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, components: bool) {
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
        shape_lock_greys: !components,
    };
    mask_section(app, ui, layer, &section, None, sh.density, sh.feather);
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
/// the mask, not in its pixels. The gesture's id keys the coalescing, so two drags are two undo steps. `top` stands above
/// them; the button of it clicked is returned.
fn mask_section(
    app: &mut PhotocraftApp,
    ui: &mut egui::Ui,
    layer: &Layer,
    section: &MaskSection,
    top: Option<&TopRow<'_>>,
    density: f32,
    feather: f32,
) -> Option<MaskKind> {
    let document = app.session.active().map(|s| s.doc.id.0)?;
    let mut picked = None;
    let layer_id = layer.id.0;
    let mut edits: Vec<Value> = Vec::new();
    // A live shape under Lock All greys its path's Density and Feather and shows them empty, as the reference does (#31449).
    // The section's header stays usable, as Transform's does: only the rows are greyed.
    let shape_locked = section.shape_lock_greys && layer.locks.all && crate::layer_props_ui::live_shape(layer);
    let mut alerts: Vec<(RangeAlert, bool)> = Vec::new();
    with_env(
        ui,
        |set| {
            set.id_salt = Some(egui::Id::unique((document, layer.id, section.key)));
        },
        |ui| {
            Section::new(section.title).show(ui, |ui, _| {
                if let Some(top) = top {
                    picked = top_row(ui, section.title, top);
                }
                with_env(
                    ui,
                    |set| {
                        if shape_locked {
                            set.enabled = Some(false);
                        }
                    },
                    |ui| {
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
                            // Greyed and empty under a live shape's Lock All: the field and the thumb show no value, and the
                            // stored value shows again once the layer is unlocked.
                            if shape_locked {
                                slider = slider.blank_when_disabled();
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
                    },
                );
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
    picked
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
#[path = "mask_thumbnail_row_tests.rs"]
mod mask_thumbnail_row_tests;
