//! Shapes panel adapter and Custom Shape tool UI.

use egui::{Color32, ColorImage, Pos2, Rect, Sense, Stroke, TextureHandle, pos2, vec2};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::pickers::browser::asset_browser::{BrowserAction, BrowserAdapter, BrowserCapabilities, BrowserOptions, GroupView, ItemPaintState, ItemView};
use crate::pickers::browser::browser_actions::{generic, run};
use crate::pickers::browser::browser_interaction::canvas_drop_rect;
use crate::pickers::browser::context_menu::{standard_group_context_menu, standard_item_context_menu};
use crate::pickers::footer::FooterOptions;
use crate::pickers::preset_previews::{cached_texture, content_fingerprint};
use crate::pickers::shell::{CreationWorkflow, ShellOptions, picker_shell};
use crate::state::Tool;
use crate::theme::Tokens;

use super::flat_presets::flat_preset_projection_keys;

fn shape_texture(ctx: &egui::Context, sh: &photocraft_engine::presets::shapes::ShapePreset) -> TextureHandle {
    let serialized = serde_json::to_string(&sh.path).unwrap_or_else(|_| format!("{:?}", sh.path));
    cached_texture(ctx, ("shape", sh.name.clone()), content_fingerprint(&serialized), || {
        const S: u32 = 64;
        let cov = photocraft_engine::presets::shapes::thumbnail(&sh.path, S);
        ColorImage::new([S as usize, S as usize], cov.iter().map(|a| Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0).round() as u8)).collect())
    })
}

pub fn shapes_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let src = photocraft_engine::presets::shapes::all_groups(&app.session);
    let groups: Vec<GroupView> = src
        .iter()
        .map(|g| GroupView {
            label: String::new(),
            name: g.name.clone(),
            root_only: false,
            items: g.items.iter().map(|i| ItemView { key: i.name.clone(), name: i.name.clone(), group_path: Vec::new() }).collect(),
        })
        .collect();
    // `Custom Shapes` is a separate engine collection and may legally contain a name also used by
    // a saved preset. Keep its tokens in a distinct namespace rather than conflating two cards.
    let custom_source_index = (!app.session.edit_state.custom_shapes.is_empty()).then_some(src.len().saturating_sub(1));
    let projection_keys = flat_preset_projection_keys(&groups, "shapes", custom_source_index);
    let canvas = canvas_drop_rect(app);
    let mut st = std::mem::take(&mut app.ui.asset_browser_ui);
    let ctx = ui.ctx().clone();
    let events = {
        let mut commit_item_move = |source_group: &str, key: &str, destination_group: &str, index: usize| {
            run(app, "shape.presets.edit", json!({"action": "move", "preset": key, "group": source_group, "to": destination_group, "index": index}))
                .map(|_| ())
                .ok_or_else(|| "The Shape library rejected the item move.".to_owned())
        };
        let mut adapter = BrowserAdapter {
            panel: "shapes",
            groups: &groups,
            projection_keys: Some(&projection_keys),
            options: BrowserOptions {
                canvas,
                flush: false,
                center_grid: false,
                compact_context_menus: false,
                root_item_group: groups.first().map(|group| group.name.clone()),
            },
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
                let texture = shape_texture(&ctx, &src[group_index].items[item_index]);
                ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, egui::Color32::BLACK);
                ui.painter().image(texture.id(), rect.shrink(2.0), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Tokens::get(ui.ctx()).text);
            },
            paint_list_item: None,
        };
        picker_shell(
            ui,
            &mut st,
            &mut adapter,
            ShellOptions {
                footer: Some(FooterOptions { new_item: false, ..FooterOptions::standard(tl!("Create new shape")) }),
                creation_workflow: CreationWorkflow::NamedPreset,
                ..Default::default()
            },
        )
    };
    app.ui.asset_browser_ui = st;
    let fill = shape_fill(app);
    for e in events {
        match &e {
            BrowserAction::SelectItem { group, group_path, key } => {
                app.ui.asset_browser_ui.set_selected_item("shapes", group, group_path, key);
                app.ui.asset_browser_ui.custom_shape = key.clone();
                app.ui.tool = Tool::CustomShape;
            }
            BrowserAction::Drop(k, pos) => {
                app.ui.asset_browser_ui.custom_shape = k.clone();
                app.ui.presets_ui.custom_shape = k.clone();
                let mut p = json!({"preset": k, "fill": fill});
                if let (Some(c), Some(d)) = (crate::canvas::document_display::doc_point_at(app, *pos), app.session.active()) {
                    let side = (d.doc.size.width.min(d.doc.size.height) as f64 * 0.3).max(8.0);
                    p["rect"] = json!([c.x - side / 2.0, c.y - side / 2.0, side, side]);
                }
                run(app, "shape.presets.place", p);
            }
            _ => {
                generic(app, "shapes", "shape.presets", crate::pickers::adapters::GenericBrowserAdapter::Shapes, &e, json!({"name": "Shape"}));
            }
        }
    }
}

fn shape_fill(app: &PhotocraftApp) -> Value {
    let f = app.session.tools.foreground;
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if app.ui.tool_options.shape_fill { json!(format!("#{:02x}{:02x}{:02x}", q(f[0]), q(f[1]), q(f[2]))) } else { Value::Null }
}

/// Options-bar shape picker for the Custom Shape tool.
pub fn shape_picker(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(tl!("Shape:")).color(t.text_dim).size(12.0));
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let cur = app.ui.asset_browser_ui.shape().to_string();
    let ctx = ui.ctx().clone();
    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 22.0), Sense::click());
    ui.painter().rect_filled(r, 3.0, t.field);
    ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, t.field_border), egui::StrokeKind::Inside);
    if let Some(sh) = groups.iter().flat_map(|g| g.items.iter()).find(|s| s.name == cur) {
        let tex = shape_texture(&ctx, sh);
        ui.painter().image(
            tex.id(),
            Rect::from_center_size(r.center() - vec2(5.0, 0.0), vec2(18.0, 18.0)),
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            t.text,
        );
    }
    crate::pickers::ui_helpers::paint_icon(ui, Rect::from_center_size(pos2(r.right() - 8.0, r.center().y), vec2(10.0, 10.0)), "chevron-down", t.text_dim);
    let resp = resp.on_hover_text(&cur);
    egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(232.0);
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for g in &groups {
                ui.label(egui::RichText::new(&g.name).color(t.text_dim).size(11.0));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                    for sh in &g.items {
                        let (cr, cresp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                        let on = sh.name == cur;
                        ui.painter().rect_filled(
                            cr,
                            2.0,
                            if on {
                                t.accent_soft
                            } else if cresp.hovered() {
                                t.hover
                            } else {
                                t.field
                            },
                        );
                        let tex = shape_texture(&ctx, sh);
                        ui.painter().image(tex.id(), cr.shrink(4.0), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), t.text);
                        if cresp.on_hover_text(&sh.name).clicked() {
                            app.ui.asset_browser_ui.custom_shape = sh.name.clone();
                            app.ui.presets_ui.custom_shape = sh.name.clone();
                            ui.close();
                        }
                    }
                });
            }
        });
    });
}

/// Custom Shape tool drag: places the selected shape in the dragged rect (⇧ keeps proportions).
pub fn finish_custom_shape(app: &mut PhotocraftApp, rect: [f64; 4], keep: bool, fill: Value, stroke: Value) {
    let name = app.ui.asset_browser_ui.shape().to_string();
    let r = run(app, "shape.presets.place", json!({"preset": name, "rect": rect, "keepAspect": keep, "fill": fill, "stroke": stroke}));
    if r.is_none() && !photocraft_engine::presets::shapes::all_groups(&app.session).iter().any(|g| g.items.iter().any(|s| s.name == name)) {
        let template = "No custom shape \"{name}\": pick one in the options bar or Window › Shapes";
        app.ui.status = crate::i18n::fmt(tl!(template), &[("name", &name)]);
    }
}

#[cfg(test)]
mod tests {
    use super::flat_preset_projection_keys;
    use crate::pickers::browser::asset_browser::{BrowserAction, BrowserAdapter, BrowserCapabilities, BrowserOptions, GroupView, ItemPaintState, ItemView};
    use crate::pickers::browser::context_menu::{standard_group_context_menu, standard_item_context_menu};
    use crate::pickers::browser::identity::ProjectionNodeRef;

    #[test]
    fn custom_source_keeps_distinct_identity_when_names_overlap() {
        let groups = vec![
            GroupView {
                label: String::new(),
                name: "Custom Shapes".into(),
                root_only: false,
                items: vec![ItemView { key: "Star".into(), name: "Star".into(), group_path: Vec::new() }],
            },
            GroupView {
                label: String::new(),
                name: "Custom Shapes".into(),
                root_only: false,
                items: vec![ItemView { key: "Star".into(), name: "Star".into(), group_path: Vec::new() }],
            },
        ];
        let keys = flat_preset_projection_keys(&groups, "shapes", Some(1));

        assert_ne!(keys.key(&ProjectionNodeRef::Group(0)), keys.key(&ProjectionNodeRef::Group(1)));
        assert_ne!(keys.key(&ProjectionNodeRef::Item { group_index: 0, item_index: 0 }), keys.key(&ProjectionNodeRef::Item { group_index: 1, item_index: 0 }));
        assert_eq!(keys.all_keys().len(), 4);
    }
}
