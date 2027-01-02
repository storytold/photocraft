//! Every live preview the document area shows reaches its memoized view. The canvas runs again only when its version
//! (`region_versions::canvas`) changes or input reaches it, and a dialog, a panel or a list changes its preview with
//! neither: a preview whose state the version misses stays off the canvas (#22787).

use craft::imaging::layer_style::StyleValue;
use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::ui::dialog::StackDialog as _;
use egui_kittest::Harness;
use photocraft_color::BlendMode;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// A preview the canvas shows that a change outside the canvas drives.
struct Trial {
    /// The step of `canvas::display_doc` that shows it, or the canvas code that draws it.
    source: &'static str,
    name: &'static str,
    /// Puts the app where the preview shows: a dialog open on its opening value, a layer to preview on.
    open: fn(&mut PhotocraftApp),
    /// Changes what the preview shows, with no command and no input to the canvas.
    change: fn(&mut PhotocraftApp),
    /// What the canvas draws of the preview, as the code that draws it reads it.
    shown: fn(&mut PhotocraftApp) -> String,
}

/// The steps of `canvas::display_doc` whose preview changes only with input to the canvas itself (a drag or a box on
/// it), which runs the canvas, or with state the canvas version already holds that a trial can't set without that
/// input.
const CANVAS_DRIVEN: [(&str, &str); 10] = [
    ("frame_tool::display_doc", "a Frame tool drag or a frame's box on the canvas"),
    ("type_tool::special_mode_mask_layer", "the Type Mask being typed on the canvas (the caret)"),
    ("type_path_placement::display_doc", "the handles of type on a path, dragged on the canvas"),
    ("type_transform::display_doc", "a type transform box dragged on the canvas"),
    ("type_box_preview::display_doc", "a paragraph box handle dragged on the canvas; its render polls through the framework"),
    ("distort_ui::display_doc", "Puppet and Perspective Warp pins dragged on the canvas (their bars are in the version)"),
    ("move_ui::display_doc", "a Move tool drag on the canvas"),
    ("patch_preview::display_doc", "a Patch tool drag on the canvas"),
    (
        "cam_preview::display_doc",
        "a Content-Aware Move drag or box on the canvas; the worker's result lands with neither, and \
         `cam_preview`'s own test sees it change the version",
    ),
    ("adjustment_bottom_row::display_doc", "View previous state, held from the Properties panel while its button draws"),
];

const TRIALS: [Trial; 15] = [
    Trial {
        source: "layer_style::display_doc",
        name: "Layer Style effects",
        open: |app| {
            crate::layer_style::open(app, Some("dropShadow")).expect("the Layer Style dialog opens");
        },
        change: |app| {
            let (id, ..) = app.layer_style_target.expect("the dialog edits a layer");
            let draft = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id).expect("the dialog is open").draft_mut();
            let shadow = draft.style.effects[0].id;
            draft.set_param(shadow, "distance", StyleValue::Number(24.0));
        },
        shown: document_shown,
    },
    Trial {
        source: "solid_fill_ui::display_doc",
        name: "Color Picker on a Solid Color fill",
        open: |app| {
            app.run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
            crate::solid_fill_ui::open(app).expect("the fill's picker opens");
        },
        change: pick_orange,
        shown: document_shown,
    },
    Trial {
        source: "shape_fill_ui::display_doc",
        name: "Color Picker on a shape's fill",
        open: |app| {
            app.run("shape.create", json!({"rect": [8, 8, 40, 30], "fill": "#336699"})).unwrap();
            crate::shape_fill_ui::open(app).expect("the shape's picker opens");
        },
        change: pick_orange,
        shown: document_shown,
    },
    Trial {
        source: "color_picker_preview::display_doc",
        name: "Color Picker on the type's colour",
        open: |app| {
            app.ui.tool = Tool::Type;
            app.run("type.create", json!({"text": "Sample", "color": "#000000"})).unwrap();
            crate::type_tool::open_color_picker(app, [0.0; 3]);
        },
        change: pick_orange,
        shown: document_shown,
    },
    Trial {
        source: "type_panels_ui::color_picker::display_doc",
        name: "Color Picker on a character style's colour",
        open: |app| {
            let layer = app.run("type.create", json!({"x": 10, "y": 30, "text": "Styled", "size": 24})).unwrap()["layer"].as_u64().unwrap();
            let style = app.run("type.characterStyle.new", json!({"fromSelection": false, "attrs": {"color": "#ff0000"}})).unwrap()["id"].as_u64().unwrap();
            app.run("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
            crate::type_panels_ui::color_picker::open(app, crate::type_panels_ui::color_picker::Kind::Character, style as u32)
                .expect("the style's picker opens");
        },
        change: pick_orange,
        shown: document_shown,
    },
    Trial {
        source: "pattern_fill_ui::display_doc",
        name: "Pattern Fill options",
        open: |app| {
            crate::pattern_fill_ui::open_new(app).expect("the Pattern Fill dialog opens");
        },
        change: |app| {
            let id = app.framework.dialogs.stack().top().expect("the dialog is open");
            let ctx = app.ctx().clone();
            app.framework.dialogs.set_json_field(&ctx, id, "scale", json!(300.0)).unwrap();
        },
        shown: document_shown,
    },
    Trial {
        source: "gradient_fill_ui::display_doc",
        name: "Gradient Fill options",
        open: |app| {
            crate::gradient_fill_ui::open_new(app).expect("the Gradient Fill dialog opens");
        },
        change: |app| {
            let id = app.framework.dialogs.stack().top().expect("the dialog is open");
            let ctx = app.ctx().clone();
            app.framework.dialogs.set_json_field(&ctx, id, "style", json!("radial")).unwrap();
        },
        shown: document_shown,
    },
    Trial {
        source: "type_font_preview::display_doc",
        name: "a font hovered in the type bar",
        open: |app| {
            app.ui.tool = Tool::Type;
            app.run("type.create", json!({"text": "Sample", "font": "Inter", "size": 18})).unwrap();
        },
        change: |app| crate::type_font_preview::follow(app, Some("JetBrains Mono"), None),
        shown: document_shown,
    },
    Trial {
        source: "adjust_preview::display_doc",
        name: "an Image › Adjustments dialog",
        open: |app| {
            crate::adjust_dialog::open(app, "image.adjustments.brightnessContrast").expect("Brightness/Contrast opens");
        },
        change: |app| {
            let open = crate::adjust_dialog::open_value(app).expect("the adjustment dialog is open");
            let (id, kind) = (open.id, open.kind.clone());
            let dialog = app.framework.dialogs.get_mut_by_id::<crate::adjust_dialog::HostedAdjustDialog>(id).expect("the hosted dialog");
            let mut params = dialog.value().params(dialog.edited());
            params["brightness"] = json!(40);
            dialog.value_mut().value = crate::adjust_editors::values::from_params(&kind, &params, &dialog.value().cx).unwrap();
        },
        shown: document_shown,
    },
    Trial {
        source: "adjust_preview::live_shown",
        name: "an adjustment layer's live values",
        open: |app| {
            app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
        },
        change: |app| app.live_adjust = Some((active_layer(app), json!({"outWhite": 100}))),
        shown: document_shown,
    },
    Trial {
        source: "blend_preview::display_doc",
        name: "a blend mode previewed in the Layers panel",
        open: |_| {},
        change: |app| {
            let layer = active_layer(app);
            crate::blend_preview::hover(app, &[layer], Some(BlendMode::Multiply));
        },
        shown: document_shown,
    },
    Trial {
        source: "layers_panel_ui::display_reorder",
        name: "a layer dragged in the Layers panel",
        open: |app| {
            app.ui.layers_settings.options.preview_on_canvas_when_reordering = true;
            app.run("layer.new.layer", json!({})).unwrap();
        },
        change: |app| {
            let moved = active_layer(app);
            let st = app.session.active().unwrap();
            let target = st.doc.layers.iter().map(|l| l.id).find(|&id| id != moved && Some(id) != st.doc.layers.first().map(|l| l.id)).unwrap();
            crate::layers_panel_ui::preview_reorder(app, &json!({"layer": moved.0, "target": target.0, "position": "below"}));
        },
        shown: document_shown,
    },
    Trial {
        source: "gradient_ui::display_doc",
        name: "a gradient stop dragged in Properties",
        open: |app| {
            app.run("layer.newFillLayer.gradient", json!({"from": "#0000ff", "to": "#00ff00", "angle": 0})).unwrap();
        },
        change: |app| {
            let layer = active_layer(app);
            crate::gradient_ui::testing::drag_in_panel(app, layer, json!({"angle": 90}));
        },
        shown: document_shown,
    },
    Trial {
        source: "rulers: Edit Selected Guides' draft",
        name: "a guide's position typed in Edit Selected Guides",
        open: |app| {
            app.run("view.newGuide", json!({"orientation": "vertical", "position": 10})).unwrap();
            crate::guide_select::select(app, true, 0);
            crate::new_guide_ui::open_edit(app).expect("Edit Selected Guides opens on the guide");
        },
        change: |app| {
            let id = crate::new_guide_ui::dialog_id(app).expect("the dialog is open");
            crate::new_guide_ui::set_field(app, id, "position", json!(30.0)).unwrap();
        },
        shown: guides_shown,
    },
    Trial {
        source: "rulers: New Guide Layout's preview",
        name: "the columns of New Guide Layout",
        open: |app| {
            // The default layout's gutters fit no columns in the trials' small document.
            app.run("file.new", json!({"width": 1200, "height": 800})).unwrap();
            crate::guide_layout_ui::open(app).expect("New Guide Layout opens");
        },
        change: |app| {
            let id = app.framework.dialogs.stack().top().expect("the dialog is open");
            let ctx = app.ctx().clone();
            let dialog = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedGuideLayoutDialog>(id).expect("the hosted dialog");
            let mut columns = dialog.json_fields().unwrap()["columns"].clone();
            columns["enabled"] = json!(true);
            columns["number"] = json!(columns["number"].as_u64().unwrap_or(1) + 3);
            app.framework.dialogs.set_json_field(&ctx, id, "columns", columns).unwrap();
        },
        shown: guides_shown,
    },
];

fn active_layer(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

/// What the canvas shows of the document: the compositor key of `canvas::display_doc`.
fn document_shown(app: &mut PhotocraftApp) -> String {
    crate::canvas::display_doc(app, 0).1.to_string()
}

/// The guides the canvas draws over the document, read as `canvas::rulers` reads them: Edit Selected Guides' draft,
/// else New Guide Layout's preview.
fn guides_shown(app: &mut PhotocraftApp) -> String {
    let doc = app.session.active().unwrap().doc.clone();
    format!("{:?}{:?}", crate::new_guide_ui::edit_preview(app, &doc), crate::guide_layout_ui::preview(app, &doc))
}

/// Moves the Color Picker on top to orange, as a drag in its field does.
fn pick_orange(app: &mut PhotocraftApp) {
    let picker = crate::color_picker_ui::top(app).expect("a Color Picker is open");
    crate::color_picker_ui::testing::set_color(app, picker, "#ff8800");
}

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(4);
    h
}

/// The previews `canvas::display_doc` shows from another module, as its source names them (`crate::<path>(`).
fn display_doc_sources() -> Vec<String> {
    // A Windows checkout may hold the file with CRLF line ends; the function's end is found on LF ones.
    let source = include_str!("../canvas/display.rs").replace("\r\n", "\n");
    let start = source.find("fn display_doc_previews(").expect("canvas::display_doc_previews");
    let body = &source[start..];
    let body = &body[..body.find("\n}\n").expect("the function's end")];
    body.lines()
        .filter(|line| line.trim_start().starts_with("if let Some("))
        .filter_map(|line| {
            let path = &line[line.find("crate::")? + "crate::".len()..];
            Some(path[..path.find('(')?].to_owned())
        })
        .collect()
}

/// Each preview the canvas shows from a dialog, a panel or a list changes the canvas version when it changes, with no
/// command and no input to the canvas, and stays changed over the passes that follow. A new step of
/// `canvas::display_doc` must join this inventory, with a trial or with the canvas input that drives it.
#[test]
fn every_canvas_preview_changes_the_canvas_version() {
    let listed: Vec<&str> = TRIALS.iter().map(|t| t.source).chain(CANVAS_DRIVEN.iter().map(|(source, _)| *source)).collect();
    let unlisted: Vec<String> = display_doc_sources().into_iter().filter(|source| !listed.contains(&source.as_str())).collect();
    assert!(
        unlisted.is_empty(),
        "canvas::display_doc shows previews this inventory does not list: {unlisted:?}. Add a trial that changes each one and \
         sees `region_versions::canvas` change (or, when only input to the canvas changes it, a CANVAS_DRIVEN entry)"
    );

    let mut missing = Vec::new();
    for trial in &TRIALS {
        let mut h = harness();
        (trial.open)(h.state_mut());
        h.run_steps(6);
        let before = super::region_versions::canvas(h.state());
        h.run_steps(2);
        assert_eq!(super::region_versions::canvas(h.state()), before, "{}: the canvas version settles before the change", trial.name);
        let shown_before = (trial.shown)(h.state_mut());

        (trial.change)(h.state_mut());
        h.run_steps(4);
        let after = super::region_versions::canvas(h.state());
        assert_ne!((trial.shown)(h.state_mut()), shown_before, "{}: the trial changes what the canvas shows", trial.name);
        if after == before {
            missing.push(trial.name);
        }
    }
    assert!(
        missing.is_empty(),
        "these previews change what the canvas shows but not `region_versions::canvas`, so the memoized canvas replays \
         the old picture: {missing:?}. Add each preview's state to the canvas version (a `canvas_key` in its module)"
    );
}

/// The Navigator's thumbnail composites the canvas's display document, so a preview the canvas shows moves the
/// Navigator's version too.
#[test]
fn a_canvas_preview_moves_the_navigator_version() {
    let mut h = harness();
    let before = super::region_versions::panel(h.state(), "navigator");
    let layer = active_layer(h.state());
    crate::blend_preview::hover(h.state_mut(), &[layer], Some(BlendMode::Multiply));
    assert_ne!(super::region_versions::panel(h.state(), "navigator"), before, "the thumbnail shows the previewed blend mode");
}
