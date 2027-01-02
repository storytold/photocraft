//! Layer Style contours: the engine's contour parameters as the framework's `Contour`, the user's
//! contour library, and the Contour Editor opened as a child of the Layer Style dialog.

use craft::imaging::layer_style::{Contour, ContourPoint};
use craft::imaging::ui::layer_style::{ContourAction, ContourEditorDialog, ContourRequest, HostedLayerStyle};
use craft::ui::dialog::{DialogId, DialogResult};
use photocraft_doc::Contour as DocContour;
use photocraft_doc::adjust::CurvePoint;
use photocraft_engine::layer_style::{builtin_contour, contour_from_param, contour_param, contour_to_shc};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{Child, child_of, take_child};
use crate::PhotocraftApp;

/// The levels of the contour editor's curve (it plots `0..=LEVELS` on both axes).
const LEVELS: f32 = 255.0;

/// `c` in the framework. The engine's built-in is the framework's preset of that name, so the picker recognises it
/// even when the two tables' points differ. A saved curve that only the framework still has as its preset gets a mark,
/// else it would go back by name and become the engine's built-in.
fn from_doc(c: &DocContour) -> Contour {
    let curve = curve_of(c);
    if builtin_contour(&curve.name).as_ref() == Some(c)
        && let Some(preset) = Contour::preset(&curve.name)
    {
        return preset;
    }
    if is_outdated(&curve) { with_mark_flipped(curve) } else { curve }
}

/// Whether `curve` is a framework preset whose points the engine's built-in of that name doesn't have.
fn is_outdated(curve: &Contour) -> bool {
    curve.is_preset() && builtin_contour(&curve.name).is_some_and(|built_in| curve_of(&built_in) != *curve)
}

/// `curve` with the corner of its first point, the mark of [`from_doc`], on or off. That corner changes nothing in the
/// curve drawn.
fn with_mark_flipped(mut curve: Contour) -> Contour {
    if let Some(first) = curve.points.first_mut() {
        first.corner = !first.corner;
    }
    curve
}

/// `curve` without the mark of [`from_doc`].
fn unmarked(curve: &Contour) -> Contour {
    let plain = with_mark_flipped(curve.clone());
    if is_outdated(&plain) { plain } else { curve.clone() }
}

fn curve_of(c: &DocContour) -> Contour {
    match c {
        DocContour::Linear => Contour::linear(),
        DocContour::Custom { name, points, .. } => Contour {
            name: name.clone(),
            points: points.iter().enumerate().map(|(i, p)| ContourPoint { input: p.input, output: p.output, corner: c.is_corner(i) }).collect(),
        },
    }
}

fn to_doc(c: &Contour) -> DocContour {
    let c = unmarked(c);
    if c == Contour::linear() {
        return DocContour::Linear;
    }
    DocContour::Custom {
        name: c.name,
        points: c.points.iter().map(|p| CurvePoint { input: p.input, output: p.output }).collect(),
        corners: c.points.iter().map(|p| p.corner).collect(),
    }
}

fn name_of(c: &DocContour) -> String {
    match c {
        DocContour::Linear => "Linear".into(),
        DocContour::Custom { name, .. } => name.clone(),
    }
}

/// The contour a command parameter names (a preset's name or a curve object).
pub(super) fn from_param(v: &Value) -> Option<Contour> {
    contour_from_param(v).map(|c| from_doc(&c))
}

/// The command parameter for `c`: the name of an unchanged framework preset, so the engine applies its own curve of
/// that name, else the curve itself.
pub(super) fn to_param(c: &Contour) -> Value {
    if c.is_preset() {
        return json!(c.name);
    }
    contour_param(&to_doc(c))
}

/// The user's contour library.
pub(super) fn user_contours(app: &PhotocraftApp) -> Vec<Contour> {
    app.session.presets().contours.iter().map(from_doc).collect()
}

/// The engine's interpolation of a contour's points (levels `0..=255` on both axes) as one output
/// level per input level.
pub(super) fn sampler(points: &[[f32; 2]]) -> Vec<f32> {
    let points: Vec<CurvePoint> = points.iter().map(|p| CurvePoint { input: p[0] / LEVELS, output: p[1] / LEVELS }).collect();
    let lut = photocraft_compose::adjust::contour_curve_lut(&points, &[]);
    (0..=LEVELS as usize)
        .map(|level| {
            let at = (level as f32 / LEVELS * lut.len().saturating_sub(1) as f32).round() as usize;
            lut.get(at).copied().unwrap_or(0.0) * LEVELS
        })
        .collect()
}

/// Opens the Contour Editor on `request` as a child of the Layer Style dialog `parent`.
pub(super) fn open_editor(app: &mut PhotocraftApp, parent: DialogId, request: ContourRequest) {
    let (key, initial) = (request.key.clone(), request.contour.clone());
    let id = app.framework.dialogs.open_child(ContourEditorDialog::new(request).sampler(sampler), parent);
    app.layer_style_child = Some((parent, Child::Editor { id, key, initial }));
}

/// Once per pass: while the editor is open its edits are the draft's contour (the preview follows)
/// and its library asks are answered; when it is gone, OK keeps its contour and Cancel restores the
/// one it opened with.
pub(super) fn answered(app: &mut PhotocraftApp, parent: DialogId) {
    let Some(Child::Editor { id, key, initial }) = child_of(app, parent).cloned() else { return };
    if let Some(open) = app.framework.dialogs.get_mut_by_id::<ContourEditorDialog>(id) {
        let action = open.take_action();
        let current = open.current().clone();
        let live = open.changed().then(|| current.clone());
        if let Some(contour) = live {
            set_contour(app, parent, &key, contour);
        }
        match action {
            // The editor's Save… writes the curve being edited, not the library (#30621).
            Some(ContourAction::Save) => save_curve(app, &current),
            Some(action) => library_action(app, action),
            None => {}
        }
        return;
    }
    take_child(app, parent);
    match app.framework.dialogs.take_by_id::<ContourEditorDialog>(id) {
        Some(DialogResult::Ok(contour)) => set_contour(app, parent, &key, contour),
        _ => set_contour(app, parent, &key, initial),
    }
}

fn set_contour(app: &mut PhotocraftApp, parent: DialogId, key: &str, contour: Contour) {
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(parent) {
        dialog.set_contour(key, contour);
    }
}

/// Gives the open Layer Style dialog the library as it is now.
fn refresh(app: &mut PhotocraftApp) {
    let list = user_contours(app);
    if let Some((id, ..)) = app.layer_style_target
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id)
    {
        dialog.set_user_contours(list);
    }
}

/// Load, Replace, Save, Delete or New for the user's contours: the library lives in the session,
/// the file is an `.shc`.
pub(super) fn library_action(app: &mut PhotocraftApp, action: ContourAction) {
    let r = match action {
        ContourAction::Load | ContourAction::Replace => {
            let replace = action == ContourAction::Replace;
            app.pick_file_bytes_filtered(&["shc"], move |app, name, bytes| {
                let mut p = crate::swatches_ui::source(&name, &bytes);
                p["mode"] = json!(if replace { "replace" } else { "append" });
                let r = app.run("layer.layerStyle.contours.load", p)?;
                refresh(app);
                let template = "Loaded contours from {file}";
                app.ui.status_error = false;
                app.ui.status = crate::i18n::fmt(tl!(template), &[("file", &crate::file_open::display_name(&name))]);
                Ok(r)
            })
        }
        ContourAction::Save => app.run("layer.layerStyle.contours.save", json!({})).and_then(|r| {
            let bytes = r["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the export returned no data")?;
            app.pick_save("Contours.shc", move |app, path| {
                let write = app.services.write.as_mut().ok_or("no writer configured")?;
                write(&path, &bytes)?;
                let template = "Saved contours to {file}";
                app.ui.status_error = false;
                app.ui.status = crate::i18n::fmt(tl!(template), &[("file", &crate::file_open::display_name(&path))]);
                Ok(json!({"path": path}))
            })
        }),
        ContourAction::Delete(i) => match app.session.presets().contours.get(i).map(name_of) {
            Some(name) => app.run("layer.layerStyle.contours.delete", json!({"name": name})),
            None => Err("no such contour".into()),
        },
        ContourAction::New(contour) => app.run("layer.layerStyle.contours.new", json!({"contour": to_param(&contour), "name": contour.name})),
        // The editor is opened through `LayerStyleAsk::EditContour`.
        _ => return,
    };
    refresh(app);
    report(app, r);
}

/// The name the reference application gives the contour inside a file the editor's Save… writes, whatever the
/// Preset field showed.
const SAVED_NAME: &str = "Custom";

/// The suggested file name of the editor's Save….
const SAVED_FILE: &str = "Untitled.shc";

/// The Contour Editor's Save…: the contour as an `.shc` file. An unchanged preset gives the engine's points, which the
/// layer draws with, and not the framework's.
pub(super) fn contour_file(c: &Contour) -> Result<Vec<u8>, String> {
    let points = match builtin_contour(&c.name) {
        Some(built_in) if c.is_preset() => curve_of(&built_in).points,
        _ => unmarked(c).points,
    };
    let named = Contour { name: SAVED_NAME.into(), points };
    contour_to_shc(&to_doc(&named)).map_err(|e| e.to_string())
}

/// The editor's Save…: asks for a file and writes the curve being edited into it as one contour. The curve, the
/// Preset field and the user's library stay as they were.
fn save_curve(app: &mut PhotocraftApp, curve: &Contour) {
    let r = contour_file(curve).and_then(|bytes| {
        app.pick_save(SAVED_FILE, move |app, path| {
            let write = app.services.write.as_mut().ok_or("no writer configured")?;
            write(&path, &bytes)?;
            let template = "Saved contours to {file}";
            app.ui.status_error = false;
            app.ui.status = crate::i18n::fmt(tl!(template), &[("file", &crate::file_open::display_name(&path))]);
            Ok(json!({"path": path}))
        })
    });
    report(app, r);
}

fn report(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status_error = true;
        app.ui.status = e;
    }
}
