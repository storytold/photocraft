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
use craft::ui::runtime::env::{ThemeScope, UnitKind, with_env};
use craft::ui::sections::Section;
use craft::ui::style::StyleCx;
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use photocraft_doc::{Layer, LayerContent, VectorMask};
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
    let section =
        MaskSection { key: "vector-mask", title: tl!("Vector Mask"), command: "layer.vectorMask.edit", refine: Refine::Greyed, tooltips: true, actions: None };
    mask_section(app, ui, layer, &section, None, vm.density, vm.feather);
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
    mask_section(app, ui, layer, &section, None, sh.density, sh.feather);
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

    // This page draws its own four-button footer below, so the section has no action row.
    let section =
        MaskSection { key: "shape-mask", title: tl!("Vector Mask"), command: "layer.vectorMask.edit", refine: Refine::Greyed, tooltips: false, actions: None };
    mask_section(app, ui, layer, &section, None, sh.density, sh.feather);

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
                if let Some(top) = top {
                    picked = top_row(ui, section.title, top);
                }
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
    picked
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

#[cfg(test)]
#[path = "mask_thumbnail_row_tests.rs"]
mod mask_thumbnail_row_tests;
