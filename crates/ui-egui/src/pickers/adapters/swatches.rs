//! Window › Swatches: the swatch library (`photocraft_engine::presets::swatches`) in the shared
//! preset browser: groups with disclosure triangles, a colour grid with name tooltips, a context
//! menu (Rename, Delete, Move to), and the footer (size · New Group · New Swatch · Delete).
//!
//! As in Photoshop, clicking a swatch sets the foreground colour (and recolours selected type);
//! Alt- or Ctrl/Cmd-clicking sets the background colour; double-clicking renames it. The
//! shared panel menu owns New Swatch and New Swatch Group; this adapter contributes
//! Import (`.aco`, `.ase`), selected export (`.aco`), Export for Exchange (`.ase`) and append defaults. Every action is a
//! `swatches.*` engine command; this module only draws and dispatches. Colours are shown in the
//! RGB working space through `photocraft-cms` (cached per library revision and colour settings).

use std::sync::Arc;

use egui::{Color32, CornerRadius, Rect};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::pickers::browser::asset_browser::{
    BrowserAction, BrowserAdapter, BrowserCapabilities, BrowserOptions, GroupView, ItemPaintState, ItemView, standard_group_context_menu,
    standard_item_context_menu,
};
use crate::pickers::browser::browser_actions::run;
use crate::pickers::browser::context_menu::SelectionMenuModel;
use crate::pickers::browser::identity::{PickerIdentityKey, PickerNodeIdentity, PickerProjectionKeys, ProjectionNodeRef};
use crate::pickers::browser::labels::{PickerAsset, menu_labels};
use crate::pickers::footer::FooterOptions;
use crate::pickers::shell::{CreationWorkflow, ShellOptions, picker_shell};
use crate::pickers::state::{PickerDisplayMode, PresetUi};

/// The browser's panel key (selection, group state and thumbnail size live under it).
pub const PANEL: &str = "swatches";
/// Default cell size: Photoshop's small swatches.
const DEFAULT_SIZE: f32 = 22.0;

/// Translate the shared browser's group operations into the Swatches command vocabulary.
pub(crate) fn generic_group_command(action: super::GenericGroupAction, group: Option<&str>, name: Option<&str>) -> (String, Value) {
    let command = match action {
        super::GenericGroupAction::Rename => "swatches.renameGroup",
        super::GenericGroupAction::Delete => "swatches.deleteGroup",
        super::GenericGroupAction::Create => "swatches.newGroup",
    };
    let mut params = json!({});
    if let Some(group) = group {
        params["group"] = json!(group);
    }
    if let Some(name) = name {
        params["name"] = json!(name);
    }
    (command.to_owned(), params)
}

type SwatchColorTable = Vec<Vec<Color32>>;
type SharedSwatchColorTable = Arc<SwatchColorTable>;

fn swatch_projection_keys(groups: &[GroupView]) -> PickerProjectionKeys {
    let mut keys = PickerProjectionKeys::default();
    for (group_index, group) in groups.iter().enumerate() {
        keys.insert(
            ProjectionNodeRef::Group(group_index),
            PickerIdentityKey::from_parts("swatches-group", [group.name.as_str()]),
            PickerNodeIdentity::Group(group.name.clone()),
        );
        for (item_index, item) in group.items.iter().enumerate() {
            keys.insert(
                ProjectionNodeRef::Item { group_index, item_index },
                PickerIdentityKey::from_parts("swatches-item", [item.key.as_str()]),
                PickerNodeIdentity::Item { group: group.name.clone(), key: item.key.clone() },
            );
        }
    }
    keys
}

fn c32(c: [f32; 3]) -> Color32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(q(c[0]), q(c[1]), q(c[2]))
}

/// Display colours of every swatch, rebuilt when the library or the working spaces change.
fn colors(app: &PhotocraftApp, ctx: &egui::Context) -> SharedSwatchColorTable {
    let c = &app.session.color.settings;
    let key = egui::Id::new(("swatch-colors", app.session.presets.rev, &c.working_rgb, &c.working_cmyk, &c.working_gray));
    if let Some(v) = ctx.data(|d| d.get_temp::<SharedSwatchColorTable>(key)) {
        return v;
    }
    let conv = photocraft_engine::presets::swatches::SwatchConv::new(&app.session);
    let v: SharedSwatchColorTable = Arc::new(app.session.presets.swatches.iter().map(|g| g.items.iter().map(|s| c32(conv.rgb(&s.color))).collect()).collect());
    ctx.data_mut(|d| {
        // Only the newest table is kept.
        if let Some(old) = d.get_temp::<egui::Id>(egui::Id::new("swatch-colors-key")) {
            d.remove::<SharedSwatchColorTable>(old);
        }
        d.insert_temp(egui::Id::new("swatch-colors-key"), key);
        d.insert_temp(key, v.clone());
    });
    v
}

/// Set the foreground (or background) colour from a swatch.
pub fn use_swatch(app: &mut PhotocraftApp, name: &str, background: bool) {
    let target = if background { "background" } else { "foreground" };
    if run(app, "swatches.use", json!({"swatch": name, "target": target})).is_some() && !background {
        // Clicking a swatch while characters are selected recolours them (#364).
        crate::type_tool::foreground_changed(app);
    }
}

/// The Swatches panel body.
pub fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let library = app.session.presets.swatches.clone();
    let groups: Vec<GroupView> = library
        .iter()
        .map(|g| GroupView {
            label: String::new(),
            name: g.name.clone(),
            root_only: false,
            items: g.items.iter().map(|s| ItemView { key: s.name.clone(), name: s.name.clone(), group_path: Vec::new() }).collect(),
        })
        .collect();
    let projection_keys = swatch_projection_keys(&groups);
    let mut st = std::mem::take(&mut app.ui.presets_ui);
    let table = colors(app, ui.ctx());
    // Swatches are applied by clicking; dragging a swatch onto the canvas has no action. Keep
    // hierarchy reordering enabled without advertising a dead canvas-drop destination.
    let canvas = Rect::NOTHING;
    // In a very short dock, the menu and footer need priority over the optional search row.
    // Preserve the user's search preference so it returns when the panel is tall enough again.
    let compact = ui.available_height() < 90.0;
    let search_was_visible = st.search_visible.get(PANEL).copied();
    if compact {
        st.search_visible.insert(PANEL.into(), false);
    }
    st.sizes.entry(PANEL.to_string()).or_insert(DEFAULT_SIZE);
    let tiny_thumbnail = st.display_mode(PANEL) == PickerDisplayMode::TinyThumbnail;
    if tiny_thumbnail {
        st.custom_item_sizes.insert(PANEL.into(), egui::vec2(12.0, 12.0));
    } else {
        st.custom_item_sizes.remove(PANEL);
    }
    let events = {
        let mut commit_item_move = |source_group: &str, key: &str, destination_group: &str, index: usize| {
            run(app, "swatches.move", json!({"swatch": key, "group": source_group, "to": destination_group, "position": index}))
                .map(|_| ())
                .ok_or_else(|| "The Swatches library rejected the item move.".to_owned())
        };
        // Flat, touching squares, as in Photoshop's Swatches panel (#5103).
        let mut adapter = BrowserAdapter {
            panel: PANEL,
            groups: &groups,
            projection_keys: Some(&projection_keys),
            options: BrowserOptions {
                canvas,
                flush: true,
                center_grid: false,
                compact_context_menus: false,
                domain_hierarchy_actions: false,
                root_item_group: groups.first().map(|group| group.name.clone()),
            },
            // Cross-group membership uses the Swatches domain command; sibling/group order is saved
            // in the canonical picker layout state.
            capabilities: BrowserCapabilities { tiny_thumbnail_border: false, ..Default::default() },
            item_context_menu: Some(standard_item_context_menu),
            group_context_menu: Some(standard_group_context_menu),
            nested_group_context_menu: None,
            canonical_hierarchy_move: None,
            rekey_hierarchy_after_move: None,
            hierarchy_item_move: Some(&mut commit_item_move),
            hierarchy_group_move: None,
            paint_group: None,
            paint_item: &mut |ui, rect: Rect, group_index, item_index, _paint_state: ItemPaintState| {
                let color = table.get(group_index).and_then(|items| items.get(item_index)).copied().unwrap_or(Color32::GRAY);
                ui.painter().rect_filled(rect, CornerRadius::ZERO, color);
                if tiny_thumbnail {
                    let border = crate::theme::Tokens::get(ui.ctx()).card_border;
                    ui.painter().rect_filled(Rect::from_min_size(rect.min, egui::vec2(rect.width(), 1.0)), CornerRadius::ZERO, border);
                    ui.painter().rect_filled(Rect::from_min_size(rect.min, egui::vec2(1.0, rect.height())), CornerRadius::ZERO, border);
                }
            },
            paint_list_item: None,
        };
        picker_shell(
            ui,
            &mut st,
            &mut adapter,
            ShellOptions {
                footer: Some(FooterOptions::standard(tl!("Create new swatch"))),
                creation_workflow: CreationWorkflow::NamedPreset,
                ..Default::default()
            },
        )
    };
    if compact {
        if let Some(was_visible) = search_was_visible {
            st.search_visible.insert(PANEL.into(), was_visible);
        } else {
            st.search_visible.remove(PANEL);
        }
    }
    app.ui.presets_ui = st;
    let mods = ui.input(|i| i.modifiers);
    for e in events {
        handle(app, e, mods.alt || mods.command || mods.ctrl);
    }
}

fn handle(app: &mut PhotocraftApp, e: BrowserAction, background: bool) {
    match e {
        BrowserAction::SelectItem { group, group_path, key } => {
            app.ui.presets_ui.set_selected_item(PANEL, &group, &group_path, &key);
            use_swatch(app, &key, background);
        }
        // Swatches don't drop onto the canvas.
        BrowserAction::Drop(..) => {}
        BrowserAction::AppendDefault => {
            if let Err(error) = app.run("swatches.reset", json!({"append": true})) {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        }
        BrowserAction::Import => {
            if let Err(error) = import_dialog(app, false)
                && error != crate::file_dialog::CANCELLED
            {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        }
        BrowserAction::ExportSelected(names) => {
            if let Err(error) = export_dialog(app, "aco", Some(&names))
                && error != crate::file_dialog::CANCELLED
            {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        }
        BrowserAction::ExportAll(format) => {
            if let Err(error) = export_dialog(app, &format, None)
                && error != crate::file_dialog::CANCELLED
            {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        }
        BrowserAction::CopyItem { group, key, text } => {
            let insertion_index = app
                .session
                .presets
                .swatches
                .iter()
                .find(|g| g.name == group)
                .and_then(|g| g.items.iter().position(|item| item.name == key))
                .map(|index| index + 1);
            match app.run("swatches.copy", json!({"group": group, "swatch": key, "name": text})) {
                Ok(result) => {
                    if let Some(name) = result["name"].as_str() {
                        if let Some(position) = insertion_index {
                            let _ = app.run("swatches.move", json!({"group":group, "swatch":name, "to":group, "position":position}));
                        }
                        app.ui.presets_ui.clear_browser_selection(PANEL);
                        app.ui.presets_ui.set_selected_item(PANEL, &group, &[], name);
                    }
                }
                Err(error) => {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
            }
        }
        action => {
            crate::pickers::browser::browser_actions::generic(
                app,
                PANEL,
                "swatches",
                crate::pickers::adapters::GenericBrowserAdapter::Swatches,
                &action,
                json!({}),
            );
        }
    }
}

/// New Swatch: the foreground colour, named and selected, then renamed in place (Photoshop asks
/// for the name).
#[cfg(test)]
fn new_swatch(app: &mut PhotocraftApp, state: &mut PresetUi) {
    let group =
        state.selected.get(PANEL).and_then(|k| app.session.presets.swatches.iter().find(|g| g.items.iter().any(|s| &s.name == k)).map(|g| g.name.clone()));
    let p = group.as_ref().map_or_else(|| json!({}), |g| json!({"group": g}));
    if let Some(r) = run(app, "swatches.add", p) {
        let name = r["name"].as_str().unwrap_or_default().to_string();
        state.selected.insert(PANEL.into(), name.clone());
        state.item_renaming = Some(crate::pickers::state::ItemRenameState {
            panel: PANEL.into(),
            group: group.unwrap_or_default(),
            group_path: Vec::new(),
            key: name.clone(),
            text: name,
            focused: false,
        });
    }
}

/// Command params for a picked file: a real path keeps the journal small; browser files arrive
/// as bytes.
fn source(name: &str, bytes: &[u8]) -> Value {
    #[cfg(not(target_arch = "wasm32"))]
    if std::path::Path::new(name).is_absolute() && std::path::Path::new(name).is_file() {
        return json!({"path": name});
    }
    let _ = name;
    json!({"data": photocraft_engine::paint::tile::b64_encode(bytes)})
}

/// Import an `.aco`/`.ase` file's bytes (File › Open, drag and drop, the panel menu).
pub fn import_bytes(app: &mut PhotocraftApp, name: &str, bytes: &[u8], replace: bool) -> Result<Value, String> {
    let stem = std::path::Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.trim().is_empty());
    let mut p = source(name, bytes);
    p["mode"] = json!(if replace { "replace" } else { "append" });
    if let Some(stem) = stem {
        p["group"] = json!(stem);
    }
    let r = app.run("swatches.import", p)?;
    let n = r["count"].as_u64().unwrap_or(0);
    let warnings: Vec<String> = r.get("warnings").and_then(|w| serde_json::from_value(w.clone()).ok()).unwrap_or_default();
    let shown = crate::file_open::display_name(name);
    app.ui.status_error = false;
    let imported = crate::i18n::fmt(
        &crate::i18n::trn(crate::i18n::current(), n, "Imported {n} swatch from {file}", "Imported {n} swatches from {file}"),
        &[("file", &shown)],
    );
    app.ui.status = match warnings.first() {
        Some(warning) => {
            let template = "{message} (notes: {n}; {warning})";
            crate::i18n::fmt(tl!(template), &[("message", &imported), ("n", &warnings.len().to_string()), ("warning", warning)])
        }
        None => imported,
    };
    app.ui.panels.color = true;
    Ok(r)
}

fn import_dialog(app: &mut PhotocraftApp, replace: bool) -> Result<Value, String> {
    app.pick_file_bytes_filtered(&["aco", "ase"], move |app, name, bytes| {
        let ext = std::path::Path::new(&name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "aco" | "ase") {
            return Err("Choose a swatch file (.aco or .ase).".into());
        }
        import_bytes(app, &name, &bytes, replace)
    })
}

fn export_dialog(app: &mut PhotocraftApp, format: &str, selected: Option<&[String]>) -> Result<Value, String> {
    let mut params = json!({"format": format});
    if let Some(names) = selected {
        params["swatches"] = json!(names);
    }
    let r = app.run("swatches.export", params)?;
    let bytes = r["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the export returned no data")?;
    let n = r["count"].as_u64().unwrap_or(0);
    app.pick_save(&format!("Swatches.{format}"), move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(
            &crate::i18n::trn(crate::i18n::current(), n, "Exported {n} swatch to {file}", "Exported {n} swatches to {file}"),
            &[("file", &crate::file_open::display_name(&path))],
        );
        Ok(json!({"path": path, "count": n}))
    })
}

/// Swatches domain actions for the shared picker menu. The shared shell owns the section boundary.
pub fn panel_menu(app: &mut PhotocraftApp, ui: &mut egui::Ui, state: &mut PresetUi) {
    let empty = app.session.presets.swatches.iter().all(|g| g.items.is_empty());
    let selection = state.browser_selection_snapshot.get(PANEL).cloned().unwrap_or_default();
    let mut act: Option<&str> = None;
    let labels = menu_labels(PickerAsset::Swatch);
    if crate::menu_keys::menu_item_button(ui, &labels.append, true).clicked() {
        act = Some("append");
    }
    if crate::menu_keys::menu_item_button(ui, &labels.import, true).clicked() {
        act = Some("import");
    }
    if crate::menu_keys::menu_item_button(ui, &labels.export_selected, !SelectionMenuModel::new(PickerAsset::Swatch, &selection).export_items.is_empty())
        .clicked()
    {
        act = Some("selected");
    }
    if crate::menu_keys::menu_item_button(ui, tl!("Export Swatches for Exchange…"), !empty).clicked() {
        act = Some("ase");
    }
    let Some(a) = act else { return };
    ui.close();
    let r = match a {
        "append" => app.run("swatches.reset", json!({"append": true})),
        "import" => import_dialog(app, false),
        "selected" => export_dialog(app, "aco", Some(&SelectionMenuModel::new(PickerAsset::Swatch, &selection).export_items)),
        "ase" => export_dialog(app, "ase", None),
        _ => return,
    };
    if let Err(e) = r
        && e != "cancelled"
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The Color Picker's Add to Swatches: the picked colour, in the model the user typed it in
/// (CMYK or Lab values kept by the picker), else RGB.
pub fn add_from_picker(app: &mut PhotocraftApp, f: &serde_json::Map<String, Value>) {
    let color = if let Some(c) = f.get("__cmyk").and_then(|v| serde_json::from_value::<[f32; 4]>(v.clone()).ok()) {
        json!({"model": "cmyk", "values": c.map(|v| v * 100.0)})
    } else if let Some(l) = f.get("__lab").and_then(|v| serde_json::from_value::<[f32; 3]>(v.clone()).ok()) {
        json!({"model": "lab", "values": l})
    } else {
        json!(f.get("color").and_then(Value::as_str).unwrap_or("#000000"))
    };
    if let Some(r) = run(app, "swatches.add", json!({"color": color})) {
        let name = r["name"].as_str().unwrap_or_default().to_string();
        app.ui.status_error = false;
        let template = "Added swatch {name}";
        app.ui.status = crate::i18n::fmt(tl!(template), &[("name", &name)]);
        app.ui.presets_ui.selected.insert(PANEL.into(), name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Tool;
    use egui::{Modifiers, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn click(h: &mut Harness<'_, PhotocraftApp>, p: egui::Pos2, modifiers: Modifiers) {
        h.hover_at(p);
        // Held modifiers, as when the user holds Alt while clicking.
        h.event(egui::Event::ModifiersChanged(modifiers));
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers });
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers });
        h.run_steps(2);
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(1);
    }

    /// Drag from `from` to `to` in steps, as when a user drags a group header.
    fn drag(h: &mut Harness<'_, PhotocraftApp>, from: egui::Pos2, to: egui::Pos2) {
        h.event(egui::Event::PointerMoved(from));
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        for i in 1..=6 {
            h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 6.0)));
            h.run_steps(1);
        }
        h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(3);
    }

    /// The first swatch's actual rendered bounds keep the target stable across shell controls and
    /// layout insets.
    fn first_cell(h: &Harness<'_, PhotocraftApp>) -> egui::Pos2 {
        let first_name = h.state().session.presets.swatches.first().and_then(|group| group.items.first()).map(|item| item.name.as_str()).unwrap();
        h.get_by_label(first_name).rect().center()
    }

    /// Harness construction renders once before the test installs the app's named theme fonts.
    /// Skip only that uninitialized frame; subsequent assertions exercise the real panel.
    fn panel_after_font_setup(ui: &mut egui::Ui, app: &mut PhotocraftApp) {
        let seeded_id = egui::Id::new("swatches-test-groups-seeded");
        let seeded = ui.ctx().data(|data| data.get_temp::<bool>(seeded_id).unwrap_or(false));
        if !seeded {
            if app.ui.presets_ui.layout.expanded_groups.is_empty() {
                app.ui.presets_ui.layout.expanded_groups.extend(
                    app.session.presets.swatches.iter().map(|group| format!("{PANEL}/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))),
                );
            }
            // The harness calls this helper every frame; remember the one-time test setup so
            // tests that deliberately collapse groups are not reseeded.
            ui.ctx().data_mut(|data| data.insert_temp(seeded_id, true));
        }
        let installed = ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into())));
        if installed {
            panel(app, ui);
        }
    }

    /// #5103: the swatches touch, as in Photoshop's panel. A click just past the first cell's
    /// right edge lands on the second swatch; with the preset grids' 4 px gap it hit nothing.
    #[test]
    fn swatches_touch_without_a_gap() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let second = app.session.presets.swatches.first().and_then(|g| g.items.get(1)).map(|s| s.name.clone()).unwrap();
        let mut h = Harness::builder().with_size(vec2(300.0, 300.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);
        assert_eq!(h.state().ui.presets_ui.selected.get(PANEL), None);
        let first_rect = h.get_by_label(h.state().session.presets.swatches[0].items[0].name.as_str()).rect();
        let second_rect = h.get_by_label(&second).rect();
        assert!((second_rect.left() - first_rect.right()).abs() <= 0.5, "adjacent swatches share an edge: first={first_rect:?}, second={second_rect:?}");
        click(&mut h, egui::pos2(second_rect.left() + 1.0, second_rect.center().y), Modifiers::NONE);
        assert_eq!(h.state().ui.presets_ui.selected.get(PANEL), Some(&second), "the second swatch, not a gap");
    }

    #[test]
    fn tiny_thumbnail_uses_eleven_pixel_swatches() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.presets_ui.display_modes.insert(PANEL.into(), PickerDisplayMode::TinyThumbnail);
        let mut harness = Harness::builder().with_size(vec2(300.0, 300.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        assert_eq!(
            harness.state().ui.presets_ui.custom_item_sizes.get(PANEL),
            Some(&egui::vec2(12.0, 12.0)),
            "Tiny Thumbnail allocates 12px square cells so the top/left edges leave 11px of colour"
        );
    }

    /// Clicking a swatch while characters are selected recolours them, not just the foreground.
    #[test]
    fn clicking_a_swatch_recolours_selected_type() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
        let id = app.run("type.create", json!({"text": "Hello world", "size": 40, "x": 20, "y": 100, "color": "#ffffff"})).unwrap()["layer"].as_u64().unwrap();
        app.ui.tool = Tool::Type;
        app.ui.text_edit = Some(crate::state::TextEdit {
            layer: id,
            caret: 0,
            anchor: 5,
            session: "s".into(),
            created: false,
            mask: false,
            dragging: false,
            resize: None,
            preedit: None,
        });
        // Recolour with a visible colour: put Red first.
        app.run("swatches.move", json!({"swatch": "Red", "to": "Grays", "position": 0})).unwrap();
        let mut h = Harness::builder().with_size(vec2(300.0, 300.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);
        let p = first_cell(&h);
        click(&mut h, p, Modifiers::NONE);
        let red = [230.0 / 255.0, 40.0 / 255.0, 40.0 / 255.0, 1.0];
        assert_eq!(h.state().session.tools.foreground, red);
        let st = h.state().session.active().unwrap();
        let Some(photocraft_doc::LayerContent::Text(t)) = st.doc.layer(photocraft_doc::LayerId(id)).map(|l| &l.content) else { panic!("type layer") };
        let runs = t.char_runs();
        assert_eq!(runs[0].len, 5, "the selection is its own run");
        assert_eq!(runs[0].style.color.to_rgba8(), [230, 40, 40, 255]);
        assert_eq!(runs[1].style.color.to_rgba8(), [255, 255, 255, 255]);
    }

    /// #4790: the footer (New Group, New, Delete) stays inside the panel however short
    /// the dock makes it: the list scrolls instead of pushing the footer out of view.
    #[test]
    fn the_footer_fits_below_a_full_list() {
        use egui_kittest::kittest::Queryable;
        for h_px in [80.0, 100.0, 120.0, 160.0, 300.0] {
            let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            let mut h = Harness::builder().with_size(vec2(260.0, h_px)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
            PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
            h.run_steps(3);
            let bottom = h.ctx.input(|i| i.viewport_rect()).max.y;
            let delete = h.get_by_label("Delete").rect().max.y;
            let new_item = h.get_by_label("Create new swatch").rect().max.y;
            let new_group = h.get_by_label("Create new group").rect().max.y;
            assert!(
                delete <= bottom + 0.5 && new_item <= bottom + 0.5 && new_group <= bottom + 0.5,
                "{h_px} px panel: Delete ends at {delete}, New at {new_item}, New Group at {new_group}, panel at {bottom}"
            );
        }
    }

    #[test]
    fn alt_click_sets_the_background_and_selects() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
        let mut h = Harness::builder().with_size(vec2(300.0, 300.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);
        let p = first_cell(&h);
        click(&mut h, p, Modifiers::ALT);
        assert_eq!(h.state().session.tools.background, [0.0, 0.0, 0.0, 1.0], "Black");
        assert_eq!(h.state().session.tools.foreground, [0.0, 0.0, 0.0, 1.0], "foreground untouched (default black)");
        assert_eq!(h.state().ui.presets_ui.selected.get(PANEL).map(String::as_str), Some("Black"));
        // The footer's trash deletes the selection.
        let n = h.state().session.presets.swatches[0].items.len();
        let group = h.state().session.presets.swatches[0].name.clone();
        handle(h.state_mut(), BrowserAction::DeleteItem { group, group_path: Vec::new(), key: "Black".into() }, false);
        assert_eq!(h.state().session.presets.swatches[0].items.len(), n - 1);
    }

    #[test]
    fn new_swatch_from_the_foreground_and_picker() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.tools.foreground = [0.5, 0.25, 1.0, 1.0];
        app.ui.presets_ui.selected.insert(PANEL.into(), "Dark Red".into());
        let mut state = app.ui.presets_ui.clone();
        new_swatch(&mut app, &mut state);
        let dark = app.session.presets.swatches.iter().find(|g| g.name == "Dark").unwrap();
        assert_eq!(dark.items.last().unwrap().name, "Color Swatch 1", "into the selected swatch's group");
        assert!(state.item_renaming.is_some(), "renamed in place");
        let mut f = serde_json::Map::new();
        f.insert("color".into(), json!("#00ffff"));
        f.insert("__cmyk".into(), json!([1.0, 0.0, 0.0, 0.0]));
        add_from_picker(&mut app, &f);
        let s = app.session.presets.swatches[0].items.last().unwrap();
        assert_eq!(s.color, photocraft_engine::presets::swatches::SwatchColor::Cmyk([1.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn shared_browser_action_dispatch_creates_a_swatch_in_the_selected_group() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.presets_ui.selected.insert(PANEL.into(), "Dark Red".into());
        let handled = crate::pickers::browser::browser_actions::generic(
            &mut app,
            PANEL,
            "swatches",
            crate::pickers::adapters::GenericBrowserAdapter::Swatches,
            &BrowserAction::New,
            json!({}),
        );

        assert!(handled);
        let group = app.session.presets.swatches.iter().find(|group| group.name == "Dark").unwrap();
        let selected = group.items.iter().position(|item| item.name == "Dark Red").unwrap();
        assert_eq!(group.items.get(selected + 1).map(|item| item.name.as_str()), Some("Color Swatch 1"));
        assert_eq!(app.ui.presets_ui.selected.get(PANEL).map(String::as_str), Some("Color Swatch 1"));
        assert!(app.ui.presets_ui.item_renaming.is_some());
    }

    #[test]
    fn shared_group_actions_use_the_swatches_adapter_command_contract() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut state = app.ui.presets_ui.clone();

        assert!(crate::pickers::browser::browser_actions::generic_with_state(
            &mut app,
            &mut state,
            PANEL,
            "swatches",
            crate::pickers::adapters::GenericBrowserAdapter::Swatches,
            &BrowserAction::CreateGroup("Adapter Group".into()),
            json!({}),
        ));
        assert!(app.session.presets.swatches.iter().any(|group| group.name == "Adapter Group"));

        assert!(crate::pickers::browser::browser_actions::generic_with_state(
            &mut app,
            &mut state,
            PANEL,
            "swatches",
            crate::pickers::adapters::GenericBrowserAdapter::Swatches,
            &BrowserAction::RenameGroup("Adapter Group".into(), "Renamed Group".into()),
            json!({}),
        ));
        assert!(app.session.presets.swatches.iter().any(|group| group.name == "Renamed Group"));

        assert!(crate::pickers::browser::browser_actions::generic_with_state(
            &mut app,
            &mut state,
            PANEL,
            "swatches",
            crate::pickers::adapters::GenericBrowserAdapter::Swatches,
            &BrowserAction::DeleteGroup("Renamed Group".into()),
            json!({}),
        ));
        assert!(!app.session.presets.swatches.iter().any(|group| group.name == "Renamed Group"));
        assert!(app.session.journal.iter().any(|(command, params)| command == "swatches.newGroup" && params == &json!({"name":"Adapter Group"})));
        assert!(
            app.session
                .journal
                .iter()
                .any(|(command, params)| command == "swatches.renameGroup" && params == &json!({"group":"Adapter Group", "name":"Renamed Group"}))
        );
        assert!(app.session.journal.iter().any(|(command, params)| command == "swatches.deleteGroup" && params == &json!({"group":"Renamed Group"})));
    }

    #[test]
    fn creating_a_swatch_with_a_group_selected_appends_to_that_group() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.presets_ui.browser_selection_snapshot.insert(
            PANEL.into(),
            crate::pickers::browser::selection::BrowserSelection {
                targets: vec![crate::pickers::browser::selection::SelectionTarget::Group("Dark".into())],
                ..Default::default()
            },
        );
        let previous_len = app.session.presets.swatches.iter().find(|group| group.name == "Dark").unwrap().items.len();

        assert!(crate::pickers::browser::browser_actions::generic(
            &mut app,
            PANEL,
            "swatches",
            crate::pickers::adapters::GenericBrowserAdapter::Swatches,
            &BrowserAction::New,
            json!({})
        ));

        let group = app.session.presets.swatches.iter().find(|group| group.name == "Dark").unwrap();
        assert_eq!(group.items.len(), previous_len + 1);
        assert_eq!(app.ui.presets_ui.selected_group.get(PANEL).map(String::as_str), Some("Dark"));
        assert_eq!(app.ui.presets_ui.selected.get(PANEL).map(String::as_str), Some("Color Swatch 1"));
    }

    #[test]
    fn creating_a_named_swatch_uses_the_confirmed_popup_name_and_selected_group() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut state = app.ui.presets_ui.clone();
        state.browser_selection_snapshot.insert(
            PANEL.into(),
            crate::pickers::browser::selection::BrowserSelection {
                targets: vec![crate::pickers::browser::selection::SelectionTarget::Group("Dark".into())],
                ..Default::default()
            },
        );

        assert!(crate::pickers::browser::browser_actions::generic_with_state(
            &mut app,
            &mut state,
            PANEL,
            "swatches",
            crate::pickers::adapters::GenericBrowserAdapter::Swatches,
            &BrowserAction::NewNamed("Named Palette Entry".into()),
            json!({}),
        ));

        let group = app.session.presets.swatches.iter().find(|group| group.name == "Dark").unwrap();
        assert!(group.items.iter().any(|item| item.name == "Named Palette Entry"));
        assert_eq!(state.selected.get(PANEL).map(String::as_str), Some("Named Palette Entry"));
    }

    #[test]
    fn copying_a_swatch_inserts_after_its_source_and_replaces_the_selection() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.presets_ui.select_browser_node(PANEL, crate::pickers::browser::path_identity_model::PickerId::item("Dark", "Dark Red"), false);
        handle(&mut app, BrowserAction::CopyItem { group: "Dark".into(), key: "Dark Red".into(), text: "Dark Red Copy".into() }, false);

        let group = app.session.presets.swatches.iter().find(|group| group.name == "Dark").unwrap();
        let source = group.items.iter().position(|item| item.name == "Dark Red").unwrap();
        assert_eq!(group.items.get(source + 1).map(|item| item.name.as_str()), Some("Dark Red Copy"));
        assert_eq!(app.ui.presets_ui.selected.get(PANEL).map(String::as_str), Some("Dark Red Copy"));
        assert!(app.ui.presets_ui.browser_selection.get(PANEL).is_none_or(|selected| selected.is_empty()));
    }

    #[test]
    fn import_and_export_through_the_services() {
        use std::sync::{Arc, Mutex};
        type Written = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
        let written: Written = Arc::default();
        let w = written.clone();
        let aco =
            photocraft_psd::aco::write(&[photocraft_psd::aco::AcoSwatch { name: "Teal".into(), color: photocraft_psd::aco::AcoColor::Rgb([0, 32768, 32768]) }])
                .unwrap();
        use crate::file_dialog::FileDialogAnswer;
        let answers = vec![
            Some(FileDialogAnswer::Contents("Ocean.aco".into(), aco.clone())),
            Some(FileDialogAnswer::Contents("Ocean.aco".into(), aco)),
            Some(FileDialogAnswer::SaveTo("out/Swatches.ase".into())),
        ];
        let services = crate::Services {
            file_dialog: Some(crate::file_dialog::fake(answers).0),
            write: Some(Box::new(move |p: &str, b: &[u8]| {
                w.lock().unwrap().push((p.to_string(), b.to_vec()));
                Ok(())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        // Each dialog answers at the end of the frame.
        let frame = |app: &mut PhotocraftApp| app.poll_file_dialog(&egui::Context::default(), None);
        import_dialog(&mut app, false).unwrap();
        frame(&mut app);
        assert_eq!(app.session.presets.swatches.last().unwrap().name, "Ocean");
        import_dialog(&mut app, true).unwrap();
        frame(&mut app);
        assert_eq!(app.session.presets.swatches.len(), 1, "replace");
        export_dialog(&mut app, "ase", None).unwrap();
        frame(&mut app);
        let out = written.lock().unwrap();
        assert_eq!(out[0].0, "out/Swatches.ase");
        assert!(out[0].1.starts_with(b"ASEF"));
    }

    /// Group order is persisted as part of the canonical picker hierarchy state.
    #[test]
    fn dragging_a_group_header_reorders_and_persists() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut h = Harness::builder().with_size(vec2(300.0, 4000.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);
        let headers = crate::pickers::browser::asset_browser::last_group_headers(&h.ctx, PANEL);
        assert!(headers.len() >= 2, "the default library has groups: {headers:?}");
        let names: Vec<String> = headers.iter().map(|(n, _)| n.clone()).collect();
        let (first, first_r) = &headers[0];
        let (last, _) = headers.last().unwrap();
        let last_card = h.state().session.presets.swatches.iter().find(|group| &group.name == last).and_then(|group| group.items.last()).unwrap().name.clone();
        let last_card_rect = h.get_by_label(&last_card).rect();
        // Dropping in the explicit root-end area still reorders groups without targeting a group.
        drag(&mut h, first_r.center(), egui::pos2(first_r.center().x, last_card_rect.bottom() + 8.0));
        let order = h.state().ui.presets_ui.layout.display_order(PANEL, &names);
        assert_eq!(order.len(), names.len());
        assert_eq!(names.get(*order.last().unwrap()).map(String::as_str), Some(first.as_str()), "the dragged group moved to the end: {order:?}");
        assert_eq!(h.state().ui.presets_ui.layout.hierarchy_order[PANEL][""].last(), Some(&crate::pickers::state::HierarchyOrderEntry::Group(first.clone())));
        assert!(serde_json::to_value(&h.state().ui.presets_ui).unwrap().get("groupOrder").is_none());
    }

    #[test]
    fn dropping_a_group_on_another_group_header_nests_it_at_the_front() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut h = Harness::builder().with_size(vec2(300.0, 4000.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);
        let headers = crate::pickers::browser::asset_browser::last_group_headers(&h.ctx, PANEL);
        let (target_group, target_rect) = &headers[0];
        let (moving_group, moving_rect) = headers.last().unwrap();

        // The header body is the drop-onto target; its top and bottom edge bands are sibling boundaries.
        drag(&mut h, moving_rect.center(), target_rect.center());

        assert_eq!(h.state().ui.presets_ui.layout.parent_of(PANEL, moving_group), Some(target_group.as_str()));
        assert_eq!(
            h.state().ui.presets_ui.layout.hierarchy_order[PANEL][target_group].first(),
            Some(&crate::pickers::state::HierarchyOrderEntry::Group(moving_group.clone()))
        );
    }

    #[test]
    fn dropping_a_card_on_the_top_of_a_group_moves_it_into_that_group() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let source_group = app.session.presets.swatches[0].name.clone();
        let card = app.session.presets.swatches[0].items[0].name.clone();
        let target_group = app.session.presets.swatches.last().unwrap().name.clone();
        let mut h = Harness::builder().with_size(vec2(300.0, 4000.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);
        let target_rect = crate::pickers::browser::asset_browser::last_group_headers(&h.ctx, PANEL)
            .into_iter()
            .find(|(name, _)| name == &target_group)
            .map(|(_, rect)| rect)
            .unwrap();
        let source_rect = h.get_by_label(&card).rect();

        // A card and a group use the same drop-onto-group target semantics through the header body.
        drag(&mut h, source_rect.center(), target_rect.center());

        let presets = &h.state().session.presets.swatches;
        assert!(!presets.iter().find(|group| group.name == source_group).unwrap().items.iter().any(|item| item.name == card));
        assert_eq!(presets.iter().find(|group| group.name == target_group).unwrap().items.first().map(|item| item.name.as_str()), Some(card.as_str()));
    }

    #[test]
    fn dragging_a_group_before_a_card_uses_the_same_sibling_sequence() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut h = Harness::builder().with_size(vec2(300.0, 4000.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);
        let headers = crate::pickers::browser::asset_browser::last_group_headers(&h.ctx, PANEL);
        assert!(headers.len() >= 2);
        let (target_group, _) = &headers[0];
        let (moving_group, moving_rect) = headers.last().unwrap();
        let target_item =
            h.state().session.presets.swatches.iter().find(|group| &group.name == target_group).and_then(|group| group.items.first()).unwrap().name.clone();
        let root_order_before = h.state().ui.presets_ui.layout.display_order(PANEL, &headers.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>());

        // Aim at the left half of the first swatch so the group is inserted before that card.
        let target = first_cell(&h) - vec2(5.0, 0.0);
        drag(&mut h, moving_rect.center(), target);

        let state = &h.state().ui.presets_ui;
        assert_eq!(state.layout.parent_of(PANEL, moving_group), Some(target_group.as_str()));
        assert_eq!(state.layout.hierarchy_order[PANEL][target_group].first(), Some(&crate::pickers::state::HierarchyOrderEntry::Group(moving_group.clone())));
        assert_eq!(state.layout.hierarchy_order[PANEL][target_group].get(1), Some(&crate::pickers::state::HierarchyOrderEntry::Item(target_item)));
        let names: Vec<String> = headers.iter().map(|(name, _)| name.clone()).collect();
        assert_eq!(state.layout.display_order(PANEL, &names), root_order_before, "a card-level drop must not also reorder root groups");
    }

    #[test]
    fn dragging_a_card_before_another_reorders_the_same_sibling_sequence() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let group_name = app.session.presets.swatches[0].name.clone();
        let first = app.session.presets.swatches[0].items[0].name.clone();
        let second = app.session.presets.swatches[0].items[1].name.clone();
        let mut h = Harness::builder().with_size(vec2(300.0, 4000.0)).build_ui_state(|ui, app: &mut PhotocraftApp| panel_after_font_setup(ui, app), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
        h.run_steps(2);

        let first_cell = first_cell(&h);
        drag(&mut h, first_cell + vec2(DEFAULT_SIZE, 0.0), first_cell - vec2(5.0, 0.0));

        assert_eq!(h.state().session.presets.swatches[0].items[0].name, second);
        assert_eq!(
            h.state().ui.presets_ui.layout.hierarchy_order[PANEL][&group_name][0..2],
            [crate::pickers::state::HierarchyOrderEntry::Item(second), crate::pickers::state::HierarchyOrderEntry::Item(first),]
        );
    }
}
