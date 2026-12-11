use super::invoke::{panel_alias, proof_preset, workspace_id};
use super::{DOCUMENT_ITEM, PhotocraftApp, Value};

pub fn is_enabled(app: &PhotocraftApp, id: &str) -> bool {
    // Shortcut-only: the tool host owns presses during a gesture.
    if id == "layer.selectUnderCursor" {
        return app.session.active().is_some() && !app.brush_resize.active();
    }
    if crate::tool_shortcuts::tool(id).is_some() {
        return true;
    }
    // Fit Artboard on Screen needs a board to fit (the bridged view command carries no engine rule).
    if id == "view.fitArtboardOnScreen" {
        return app.session.active().is_some_and(|d| d.doc.has_artboards());
    }
    if id == "ui.symmetryTransform" {
        return crate::symmetry_ui::can_transform(app);
    }
    // Draft Pen points can be undone even when the document has no History entries; Redo would
    // put a finished Pen path back beside its own edited draft. Step Backward/Forward alike.
    if let Some(on) = crate::vector_ui::pen_history_enabled(app, id) {
        return on;
    }
    if id == "edit.undo" && crate::actions::library::edit_undo_label(app).is_some() {
        return true;
    }
    // Photoshop greys these for the Background layer, other layer kinds or single-layer documents.
    if crate::enable_rules::disabled(app, id) {
        return false;
    }
    // A pending crop greys what Photoshop greys during one (#1918).
    if crate::crop_ui::blocks(app, id) {
        return false;
    }
    // Filters stay live on a type layer: choosing one asks to rasterize it (#4303).
    if crate::rasterize_prompt::filter_needs(app, id).is_some() {
        return true;
    }
    if let Some(e) = crate::workspace_ui::is_enabled(app, id) {
        return e;
    }
    if crate::analysis::handles(id) {
        return true;
    }
    if let Some(e) = crate::view_cmds::is_enabled(app, id) {
        return e;
    }
    if let Some(e) = crate::plugin_ui::is_enabled(app, id) {
        return e;
    }
    if let Some(e) = crate::transform_tool::is_enabled(app, id) {
        return e;
    }
    if let Some(e) = crate::crop_ui::is_enabled(app, id) {
        return e;
    }
    match id {
        "window.panel.activate" | "window.panel.layout" | "ui.dock" => true,
        "window.panel.group"
        | "window.panel.move"
        | "window.panel.float"
        | "window.panel.window"
        | "window.panel.dock"
        | "window.panel.close"
        | "window.panel.closeGroup"
        | "window.panel.closeOthers"
        | "window.panel.minimize"
        | "window.panel.iconic" => !app.workspaces.set.locked,
        "file.open" | "file.exit" | "file.clearRecent" | "file.removeRecent" | "help.about" | "help.systemInfo" | "edit.search" => true,
        i if i.starts_with("file.openRecent.") => true,
        i if i.starts_with(DOCUMENT_ITEM) => true,
        i if crate::links::url_for(i).is_some() => true,
        // Interface brightness works with or without a document, as in Photoshop.
        "view.darkenInterface" | "view.lightenInterface" => true,
        "file.save" | "file.saveAs" | "file.export.exportAs" | "file.export.quickExportAsPng" => {
            app.session.active().is_some() && app.services.export.is_some()
        }
        i if i.starts_with("window.toggle.") => true,
        "window.togglePanels" => true,
        // With one document open the key stays quiet, as in Photoshop, rather than reporting why.
        "window.nextDocument" | "window.previousDocument" => app.session.active().is_some(),
        i if panel_alias(i).is_some() || workspace_id(i).is_some() => true,
        i if proof_preset(i).is_some() => app.session.active().is_some(),
        // "Custom…" is the full Proof Setup dialog.
        "view.proofSetup.custom" => app.session.active().is_some(),
        "view.rulers" | "view.show.grid" | "view.show.guides" | "view.snap" | "view.lockGuides" => true,
        "view.editSelectedGuides" | "view.clearSelectedGuides" => crate::guide_select::selected(app).is_some(),
        "edit.cut" | "edit.copy" if app.ui.text_edit.is_some() => crate::type_tool::selected_range(app).is_some(),
        "edit.paste" | "select.all" if app.ui.text_edit.is_some() => true,
        // An image copied in another app can only be seen by reading the OS clipboard, which happens
        // on an explicit paste: with a clipboard service these stay enabled. Paste and New from
        // Clipboard need no document (with none open, Paste makes one); Paste in Place does.
        "edit.paste" | "file.newFromClipboard" => app.session.is_enabled(id) || app.services.clipboard_get_image.is_some(),
        "edit.pasteSpecial.pasteInPlace" => app.session.is_enabled(id) || (app.services.clipboard_get_image.is_some() && app.session.active().is_some()),
        "select.selectAndMask" => app.session.is_enabled("select.refineEdge"),
        "type.editText" => app
            .session
            .active()
            .and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)))
            .is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Text(_))),
        "select.transformSelection" => app.ui.transform.is_none() && app.session.is_enabled("select.transformSelection"),
        // ⇧[ / ⇧] only step the hardness of a tool that paints with the brush tip, as in Photoshop.
        "tools.decreaseBrushHardness" | "tools.increaseBrushHardness" => app.ui.tool.is_brushlike(),
        i if (i.starts_with("view.zoom") || (i.starts_with("view.") && crate::shortcut_dispatch::is_bridged(i))) || i == "window.newWindowForDocument" => {
            app.session.active().is_some()
        }
        "edit.freeTransformCopy" => app.ui.transform.is_none() && app.session.active().and_then(|s| s.active_layer).is_some(),
        "edit.freeTransform"
        | "edit.transform.scale"
        | "edit.transform.rotate"
        | "edit.transform.skew"
        | "edit.transform.distort"
        | "edit.transform.perspective" => match &app.ui.transform {
            Some(t) => t.session.warp().is_none(),
            None => app.session.active().and_then(|s| s.active_layer).is_some(),
        },
        "edit.defineCustomShape" => define_custom_shape_enabled(app),
        // A targeted layer mask enables what edits it (Invert on an adjustment layer's mask).
        i => app.session.is_enabled_with(i, &app.with_mask_target(i, Value::Null)),
    }
}

/// Image › Mode items that carry a checkmark.
const MODE_CHECKS: [&str; 11] = ["rgb", "grayscale", "cmyk", "lab", "multichannel", "indexedColor", "bitmap", "duotone", "bits8", "bits16", "bits32"];

/// `window.panel.*` ids that are commands on a panel, not panels.
const PANEL_VERBS: [&str; 13] =
    ["activate", "layout", "group", "move", "float", "window", "dock", "close", "closeGroup", "closeOthers", "minimize", "iconic", "modifierKeys"];

/// The dock panel a Window menu id shows or hides.
fn panel_of(id: &str) -> Option<&str> {
    if let Some(toggle) = id.strip_prefix("window.toggle.") {
        // The toggle names are the dock panel ids (`toolbar` is the Tools panel); `dock` is not a panel.
        return (toggle != "dock").then_some(toggle);
    }
    let panel = id.strip_prefix("window.panel.")?;
    (!PANEL_VERBS.contains(&panel)).then_some(panel)
}

/// Is a UI-level toggle currently on (for checkmarks)?
pub(super) fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    use photocraft_doc::{ColorMode, SampleType};
    if let Some(c) = crate::view_cmds::checked(app, id) {
        return Some(c);
    }
    if let Some(c) = crate::analysis::checked(app, id).or_else(|| crate::workspace_ui::checked(app, id)).or_else(|| crate::file_ui::checked(app, id)) {
        return Some(c);
    }
    if let Some(alias) = panel_alias(id) {
        return checked(app, alias);
    }
    // Check items stay check items with no document open (`Some(false)`, not `None`): a native
    // menu can't change an item's kind in place, so a change would rebuild the whole menu.
    if id == "select.isolateLayers" {
        return Some(app.session.active().is_some_and(|d| !d.isolated_layers.is_empty()));
    }
    // Edit › Transform › Warp carries a check while the active layer is warped (a smart object
    // with a stored warp, or a Warp box open), as the reference's does: picking it then edits
    // that warp (#9798).
    if id == "edit.transform.warp" {
        return Some(crate::transform_tool::warps_active_layer(app));
    }
    if id == "view.proofColors" || id == "view.gamutWarning" {
        let Some(d) = app.session.active() else { return Some(false) };
        let pv = app.session.color.proof(d.doc.id);
        return Some(if id == "view.proofColors" { pv.enabled } else { pv.gamut_warning });
    }
    if let Some(rest) = id.strip_prefix("window.workspace.") {
        let set = &app.workspaces.set;
        let want = workspace_id(id).or_else(|| set.saved.iter().find(|w| w.id == rest).map(|w| w.id.as_str()))?;
        return Some(set.current == want);
    }
    if let Some(m) = id.strip_prefix("image.mode.") {
        let Some(d) = app.session.active().map(|s| &s.doc) else {
            return MODE_CHECKS.contains(&m).then_some(false);
        };
        return match m {
            "rgb" => Some(d.mode == ColorMode::Rgb),
            "grayscale" => Some(d.mode == ColorMode::Grayscale),
            "cmyk" => Some(d.mode == ColorMode::Cmyk),
            "lab" => Some(d.mode == ColorMode::Lab),
            "multichannel" => Some(d.mode == ColorMode::Multichannel),
            "indexedColor" => Some(d.mode == ColorMode::Indexed),
            "bitmap" => Some(d.mode == ColorMode::Bitmap),
            "duotone" => Some(d.mode == ColorMode::Duotone),
            "bits8" => Some(d.depth == SampleType::U8),
            "bits16" => Some(d.depth == SampleType::U16),
            "bits32" => Some(d.depth == SampleType::F32),
            _ => None,
        };
    }
    let e = &app.ui.extras;
    match id {
        "view.rulers" => return Some(e.rulers),
        "view.show.grid" => return Some(e.grid),
        "view.show.guides" => return Some(e.guides),
        "view.snap" => return Some(e.snap),
        "view.lockGuides" => return Some(e.lock_guides),
        _ => {}
    }
    let shown = |panel: &str| crate::panel_docking::is_checked(app, panel);
    Some(match id {
        "window.toggle.dock" => shown("dock"),
        "window.togglePanels" => ["tools", "options", "dock"].into_iter().any(shown),
        _ => return panel_of(id).map(shown),
    })
}

/// "Reveal in Finder" named after the file manager the engine opens on this platform (UI-217-19):
/// Explorer on Windows, a plain folder elsewhere (xdg-open, the web). English action key; each
/// display translates it.
pub(crate) fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(windows) {
        "Reveal in Explorer"
    } else {
        "Show in Folder"
    }
}

/// Translate the fixed command label and substitute the currently configured export format.
/// Reuse the existing translated PNG sentence, so dynamic formats work in every UI language.
pub(super) fn translated_menu_label(lang: crate::i18n::Lang, id: &str, label: &str) -> String {
    // A document's name is shown as it is.
    if id.starts_with(DOCUMENT_ITEM) {
        return label.to_string();
    }
    if id == "file.export.quickExportAsPng"
        && let Some(fmt) = label.strip_prefix("Quick Export as ")
    {
        return crate::i18n::tr_id(lang, id, "Quick Export as PNG").replace("PNG", fmt);
    }
    crate::i18n::tr_id(lang, id, label).to_string()
}

/// The path Define Custom Shape takes from the Paths panel: `"work"` or the name of the targeted saved path, when it
/// has anything to define. The layer's own path row (`"layer"`) is the shape-layer case, not a targeted path. A saved
/// path may also be named `layer`; it counts as targeted when the active layer has no path row of its own to share the
/// name (CodeRabbit on #16186).
pub(crate) fn targeted_custom_shape_path(app: &PhotocraftApp) -> Option<String> {
    let s = app.session.active()?;
    let ok = |p: &photocraft_doc::Path| !p.subpaths.is_empty();
    let name = app.ui.selected_path.as_deref()?;
    let has_layer_row = s.active_layer.and_then(|id| s.doc.layer(id)).is_some_and(|l| {
        l.vector_mask.is_some()
            || match &l.content {
                photocraft_doc::LayerContent::Shape(_) => true,
                photocraft_doc::LayerContent::Text(t) => photocraft_engine::type_extra_cmds::type_path(t).is_some(),
                _ => false,
            }
    });
    let found = match name {
        "layer" if has_layer_row => false,
        "work" => s.doc.work_path.as_ref().is_some_and(ok),
        name => s.doc.paths.iter().any(|n| n.name == name && ok(&n.path)),
    };
    found.then(|| name.to_owned())
}

/// Define Custom Shape, as in Photoshop (#14285): a saved path or the Work Path targeted in the
/// Paths panel enables it with any tool. Otherwise only a shape layer or a layer with a vector
/// mask does, and only with a path tool, Move or Type. Tools the reference wasn't measured with
/// keep the engine's rule.
fn define_custom_shape_enabled(app: &PhotocraftApp) -> bool {
    use crate::state::Tool;
    let Some(s) = app.session.active() else {
        return false;
    };
    let ok = |p: &photocraft_doc::Path| !p.subpaths.is_empty();
    let targeted = targeted_custom_shape_path(app).is_some();
    if targeted {
        return true;
    }
    // Tools whose enabled state was not measured keep the engine's rule, whatever the layer is (CodeRabbit on #16186).
    let measured = matches!(
        app.ui.tool,
        Tool::PathSelection
            | Tool::DirectSelection
            | Tool::Pen
            | Tool::FreeformPen
            | Tool::CurvaturePen
            | Tool::AddAnchorPoint
            | Tool::Rectangle
            | Tool::EllipseShape
            | Tool::Triangle
            | Tool::Polygon
            | Tool::Star
            | Tool::Line
            | Tool::CustomShape
            | Tool::Move
            | Tool::Type
            | Tool::RectMarquee
            | Tool::EllipseMarquee
            | Tool::Lasso
            | Tool::Brush
            | Tool::Eraser
            | Tool::Crop
            | Tool::Eyedropper
            | Tool::Hand
            | Tool::Zoom
    );
    if !measured {
        return app.session.is_enabled("edit.defineCustomShape");
    }
    let layer_path = s
        .active_layer
        .and_then(|id| s.doc.layer(id))
        .is_some_and(|l| matches!(&l.content, photocraft_doc::LayerContent::Shape(sh) if ok(&sh.path)) || l.vector_mask.as_ref().is_some_and(|v| ok(&v.path)));
    if !layer_path {
        return false;
    }
    match app.ui.tool {
        Tool::PathSelection
        | Tool::DirectSelection
        | Tool::Pen
        | Tool::FreeformPen
        | Tool::CurvaturePen
        | Tool::AddAnchorPoint
        | Tool::Rectangle
        | Tool::EllipseShape
        | Tool::Triangle
        | Tool::Polygon
        | Tool::Star
        | Tool::Line
        | Tool::CustomShape
        | Tool::Move
        | Tool::Type => true,
        Tool::RectMarquee | Tool::EllipseMarquee | Tool::Lasso | Tool::Brush | Tool::Eraser | Tool::Crop | Tool::Eyedropper | Tool::Hand | Tool::Zoom => false,
        _ => app.session.is_enabled("edit.defineCustomShape"),
    }
}
