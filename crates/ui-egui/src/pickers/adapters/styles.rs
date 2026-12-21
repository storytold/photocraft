//! Styles panel adapter: flat Style library projection, rendering, and mutations.

use egui::{Color32, ColorImage, Pos2, Rect, TextureHandle, pos2};
use serde_json::json;

use crate::PhotocraftApp;
use crate::pickers::browser::asset_browser::{BrowserAction, BrowserAdapter, BrowserCapabilities, BrowserOptions, GroupView, ItemPaintState, ItemView};
use crate::pickers::browser::browser_actions::{generic, run};
use crate::pickers::browser::browser_interaction::canvas_drop_rect;
use crate::pickers::browser::context_menu::{standard_group_context_menu, standard_item_context_menu};
use crate::pickers::footer::FooterOptions;
use crate::pickers::preset_previews::{cached_texture, content_fingerprint};
use crate::pickers::shell::{CreationWorkflow, ShellOptions, picker_shell};
use crate::theme::Tokens;
use photocraft_engine::presets::PresetsExt;

use super::flat_presets::flat_preset_projection_keys;

const NEW_STYLE_DIALOG: &str = "picker-new-style-dialog";

#[derive(Clone, Debug, PartialEq, Eq)]
struct StyleCreationRequest {
    name: String,
    layer: photocraft_doc::LayerId,
    include_effects: bool,
    include_blending: bool,
}

/// Open the Styles-owned creation workflow from a panel or context menu.
pub(crate) fn request_new_style_dialog(ctx: &egui::Context) {
    let request_id = egui::Id::new(NEW_STYLE_DIALOG);
    if ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
        return;
    }
    ctx.data_mut(|data| {
        data.insert_temp(request_id, true);
        data.insert_temp(request_id.with("name"), "Style".to_owned());
        data.insert_temp(request_id.with("include-effects"), true);
        data.insert_temp(request_id.with("include-blending"), true);
        data.insert_temp(request_id.with("layer-captured"), false);
        data.remove::<Option<photocraft_doc::LayerId>>(request_id.with("layer"));
        data.remove::<bool>(request_id.with("name").with("focused"));
    });
}

/// Present the Styles-specific creation dialog. The source layer is captured exactly once when
/// the dialog opens, so later active-layer changes cannot retarget the preset being created.
fn show_new_style_dialog(ui: &mut egui::Ui, app: &PhotocraftApp) -> Option<StyleCreationRequest> {
    let ctx = ui.ctx().clone();
    let request_id = egui::Id::new(NEW_STYLE_DIALOG);
    if !ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
        return None;
    }

    let captured_id = request_id.with("layer-captured");
    if !ctx.data(|data| data.get_temp::<bool>(captured_id).unwrap_or(false)) {
        let layer = app.session.active().and_then(|document| document.active_layer);
        ctx.data_mut(|data| {
            data.insert_temp(request_id.with("layer"), layer);
            data.insert_temp(captured_id, true);
        });
    }
    let layer_id = ctx.data(|data| data.get_temp::<Option<photocraft_doc::LayerId>>(request_id.with("layer")).flatten());
    let layer = layer_id.and_then(|id| app.session.active().and_then(|document| document.doc.layer(id)).cloned());
    let name_id = request_id.with("name");
    let mut name = ctx.data(|data| data.get_temp::<String>(name_id)).unwrap_or_else(|| "Style".to_owned());
    let effects_id = request_id.with("include-effects");
    let blending_id = request_id.with("include-blending");
    let mut include_effects = ctx.data(|data| data.get_temp::<bool>(effects_id)).unwrap_or(true);
    let mut include_blending = ctx.data(|data| data.get_temp::<bool>(blending_id)).unwrap_or(true);
    let preview_style = layer.as_ref().map(|layer| photocraft_engine::presets::styles::StylePreset {
        name: "__new-style-preview".into(),
        effects: if include_effects { layer.effects.items.clone() } else { Vec::new() },
        blend: include_blending.then_some(layer.blend),
        fill_opacity: include_blending.then_some(layer.fill_opacity),
        opacity: include_blending.then_some(layer.opacity),
    });
    let preview = preview_style.as_ref().map(|style| style_texture(app, &ctx, style));
    let mut decision = None;
    egui::Window::new(tl!("New Style Preset"))
        .id(request_id.with("modal"))
        .collapsible(false)
        .resizable(false)
        .movable(false)
        .fixed_size(egui::vec2(440.0, 100.0))
        .show(&ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (preview_rect, _) = ui.allocate_exact_size(egui::vec2(88.0, 88.0), egui::Sense::hover());
                let tokens = Tokens::get(ui.ctx());
                ui.painter().rect_filled(preview_rect, tokens.radius_sm, tokens.field);
                if let Some(texture) = &preview {
                    ui.painter().image(texture.id(), preview_rect.shrink(2.0), Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                ui.allocate_ui_with_layout(egui::vec2(260.0, ui.available_height()), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(tl!("Name:"));
                        let output = egui::TextEdit::singleline(&mut name).desired_width(ui.available_width()).cursor_at_end(true).show(ui);
                        if !ctx.data(|data| data.get_temp::<bool>(name_id.with("focused")).unwrap_or(false)) {
                            output.response.request_focus();
                            let mut state = output.state;
                            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(name.chars().count()),
                            )));
                            state.store(&ctx, output.response.id);
                            ctx.data_mut(|data| data.insert_temp(name_id.with("focused"), true));
                        }
                    });
                    ui.checkbox(&mut include_effects, tl!("Include Layer effects"));
                    ui.checkbox(&mut include_blending, tl!("Include Layer Blending options"));
                    if layer.is_none() {
                        ui.label(egui::RichText::new(tl!("Select a layer to create a Style preset.")).color(tokens.text_dim));
                    }
                });
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    let ok = ui.add_enabled(
                        !name.trim().is_empty() && (include_effects || include_blending) && layer.is_some(),
                        egui::Button::new(tl!("OK")).min_size(egui::vec2(72.0, 24.0)),
                    );
                    if ok.clicked() {
                        decision = Some(true);
                    }
                    let cancel = ui.add_sized(egui::vec2(72.0, 24.0), egui::Button::new(tl!("Cancel")));
                    if cancel.clicked() {
                        decision = Some(false);
                    }
                    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                        decision = Some(false);
                    } else if ui.input(|input| input.key_pressed(egui::Key::Enter))
                        && !name.trim().is_empty()
                        && (include_effects || include_blending)
                        && layer.is_some()
                    {
                        decision = Some(true);
                    }
                });
            });
        });

    match decision {
        Some(true) => {
            let request = layer_id.map(|layer| StyleCreationRequest { name: name.trim().to_owned(), layer, include_effects, include_blending });
            clear_new_style_dialog(&ctx, request_id, name_id);
            request
        }
        Some(false) => {
            clear_new_style_dialog(&ctx, request_id, name_id);
            None
        }
        _ => {
            ctx.data_mut(|data| {
                data.insert_temp(name_id, name);
                data.insert_temp(effects_id, include_effects);
                data.insert_temp(blending_id, include_blending);
            });
            None
        }
    }
}

fn clear_new_style_dialog(ctx: &egui::Context, request_id: egui::Id, name_id: egui::Id) {
    ctx.data_mut(|data| {
        data.remove::<String>(name_id);
        data.remove::<bool>(name_id.with("focused"));
        data.remove::<bool>(request_id);
        data.remove::<bool>(request_id.with("include-effects"));
        data.remove::<bool>(request_id.with("include-blending"));
        data.remove::<bool>(request_id.with("layer-captured"));
        data.remove::<Option<photocraft_doc::LayerId>>(request_id.with("layer"));
    });
}

pub(crate) fn style_texture(app: &PhotocraftApp, ctx: &egui::Context, st: &photocraft_engine::presets::styles::StylePreset) -> TextureHandle {
    // Effects carry the actual rendered appearance; counts alone are not a valid revision.
    let serialized = serde_json::to_string(st).unwrap_or_else(|_| format!("{:?}", st));
    let fingerprint = content_fingerprint(&serialized);
    cached_texture(ctx, ("style", st.name.clone()), fingerprint, || {
        const S: u32 = 64;
        let px = photocraft_engine::presets::styles::thumbnail(&app.session, st, S);
        ColorImage::from_rgba_unmultiplied([S as usize, S as usize], &px)
    })
}

pub fn styles_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let src = app.session.presets().styles.clone();
    let groups: Vec<GroupView> = src
        .iter()
        .map(|g| GroupView {
            label: String::new(),
            name: g.name.clone(),
            root_only: false,
            items: g.items.iter().map(|i| ItemView { key: i.name.clone(), name: i.name.clone(), group_path: Vec::new() }).collect(),
        })
        .collect();
    let projection_keys = flat_preset_projection_keys(&groups, "styles", None);
    let canvas = canvas_drop_rect(app);
    let mut st = std::mem::take(&mut app.ui.asset_browser_ui);
    let ctx = ui.ctx().clone();
    let t = Tokens::get(&ctx);
    let mut texes: Vec<Vec<TextureHandle>> = Vec::new();
    for g in &src {
        texes.push(g.items.iter().map(|s| style_texture(app, &ctx, s)).collect());
    }
    let events = {
        let mut commit_item_move = |source_group: &str, key: &str, destination_group: &str, index: usize| {
            run(app, "style.presets.edit", json!({"action": "move", "preset": key, "group": source_group, "to": destination_group, "index": index}))
                .map(|_| ())
                .ok_or_else(|| "The Style library rejected the item move.".to_owned())
        };
        let mut adapter = BrowserAdapter {
            panel: "styles",
            groups: &groups,
            projection_keys: Some(&projection_keys),
            options: BrowserOptions {
                canvas,
                flush: false,
                center_grid: false,
                compact_context_menus: false,
                root_item_group: groups.first().map(|group| group.name.clone()),
            },
            // Cross-group membership uses the Style domain command; sibling/group order is saved
            // in the canonical picker layout state.
            capabilities: BrowserCapabilities::default(),
            item_context_menu: Some(standard_item_context_menu),
            group_context_menu: Some(standard_group_context_menu),
            nested_group_context_menu: None,
            #[cfg(test)]
            test_move_observer: None,
            hierarchy_item_move: Some(&mut commit_item_move),
            hierarchy_group_move: None,
            paint_group: None,
            paint_item: &mut |ui, rect, group_index, item_index, _paint_state: ItemPaintState| {
                ui.painter().rect_filled(rect, 2.0, t.field);
                ui.painter().image(texes[group_index][item_index].id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
            },
            paint_list_item: None,
        };
        picker_shell(
            ui,
            &mut st,
            &mut adapter,
            ShellOptions {
                footer: Some(FooterOptions::standard(tl!("Create new style from the selected layer"))),
                creation_workflow: CreationWorkflow::AdapterOwned,
                ..Default::default()
            },
        )
    };
    app.ui.asset_browser_ui = st;
    let mut events = events;
    if events.iter().any(|event| matches!(event, BrowserAction::New)) {
        events.retain(|event| !matches!(event, BrowserAction::New));
        request_new_style_dialog(ui.ctx());
    }
    if let Some(request) = show_new_style_dialog(ui, app) {
        run(
            app,
            "style.presets.new",
            json!({
                "name": request.name,
                "layer": request.layer.0,
                "includeEffects": request.include_effects,
                "includeBlending": request.include_blending,
            }),
        );
    }
    let shift = ui.input(|i| i.modifiers.shift);
    for e in events {
        match &e {
            BrowserAction::SelectItem { group, group_path, key } => {
                app.ui.asset_browser_ui.set_selected_item("styles", group, group_path, key);
                run(app, "style.presets.apply", json!({"preset": key, "add": shift}));
            }
            BrowserAction::Drop(k, pos) => {
                // Dropping on the canvas styles the layer under the pointer's selection: the active layer.
                let _ = pos;
                run(app, "style.presets.apply", json!({"preset": k}));
            }
            BrowserAction::Import => crate::preset_files_ui::import_styles_dialog(app),
            BrowserAction::ExportSelected(names) => crate::preset_files_ui::export_styles_dialog(app, Some(names.clone())),
            _ => {
                generic(app, "styles", "style.presets", crate::pickers::adapters::GenericBrowserAdapter::Styles, &e, json!({"name": "Style"}));
            }
        }
    }
}

// ------------------------------------------------------------------ Shapes

#[cfg(test)]
mod style_creation_tests {
    use super::{StyleCreationRequest, request_new_style_dialog, show_new_style_dialog};
    use egui::vec2;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn new_style_dialog_previews_options_and_keeps_the_opening_active_layer() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 16, "height": 16})).unwrap();
        app.run("layer.new.layer", serde_json::json!({})).unwrap();
        let source_layer = app.session.active().and_then(|document| document.active_layer).unwrap();
        let mut harness = Harness::builder().with_size(vec2(800.0, 600.0)).build_ui_state(
            |ui, state: &mut (crate::PhotocraftApp, Option<StyleCreationRequest>)| {
                if let Some(request) = show_new_style_dialog(ui, &state.0) {
                    state.1 = Some(request);
                }
            },
            (app, None),
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        request_new_style_dialog(&harness.ctx);
        harness.run_steps(3);

        assert!(harness.query_by_label("Name:").is_some());
        assert!(harness.query_by_label("Include Layer effects").is_some());
        assert!(harness.query_by_label("Include Layer Blending options").is_some());
        assert!(harness.query_by_label("OK").is_some());
        assert!(harness.query_by_label("Cancel").is_some());
        assert!(
            harness.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Mesh(_))),
            "the popup includes the layer-style thumbnail"
        );

        harness.state_mut().0.run("layer.new.layer", serde_json::json!({})).unwrap();
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert_eq!(harness.state().1, Some(StyleCreationRequest { name: "Style".into(), layer: source_layer, include_effects: true, include_blending: true }));
    }

    #[test]
    fn cancelling_new_style_dialog_discards_the_pinned_layer_request() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"width": 16, "height": 16})).unwrap();
        app.run("layer.new.layer", serde_json::json!({})).unwrap();
        let mut harness = Harness::builder().with_size(vec2(800.0, 600.0)).build_ui_state(
            |ui, state: &mut (crate::PhotocraftApp, Option<StyleCreationRequest>)| {
                if let Some(request) = show_new_style_dialog(ui, &state.0) {
                    state.1 = Some(request);
                }
            },
            (app, None),
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        request_new_style_dialog(&harness.ctx);
        harness.run_steps(3);
        harness.get_by_label("Cancel").click();
        harness.run_steps(3);

        assert!(harness.state().1.is_none());
        assert!(!harness.ctx.data(|data| data.get_temp::<bool>(egui::Id::new(super::NEW_STYLE_DIALOG)).unwrap_or(false)));
    }
}
