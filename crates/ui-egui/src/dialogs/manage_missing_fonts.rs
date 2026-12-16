//! Manage Missing Fonts: the dialog the missing-font question's Manage opens (#21057), with the parts of #18322 that
//! button needs. One row per missing font family of the whole document, sorted by family name, each a dropdown that
//! opens at Don't Replace and offers the default font and, after a separator, the installed fonts the document already
//! uses (never a missing one, nor a family label the font database lacks). A check box replaces every missing font with
//! the default font; while it is ticked the dropdowns are greyed. The dialog remembers nothing, so every open starts at
//! Don't Replace with the box unticked.
//!
//! OK runs the engine's own commands, one history step: `type.replaceAllMissingFonts` with the box ticked, else
//! `type.resolveMissingFonts` with the chosen map. OK with every row at Don't Replace and Cancel (Escape) change nothing
//! and add no history step.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::{DocId, Document, LayerContent};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key (not a command of its own: OK runs the two missing-font commands).
pub const KEY: &str = "type.manageMissingFonts";
/// The "Replace all missing fonts with the default font" check box.
pub const ALL: &str = "replaceAll";
/// The dropdown entry that leaves a family as it is.
pub const KEEP: &str = "keep";
/// The prefix of the dropdown entries that replace a family with the installed family after it.
pub const USE: &str = "use:";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The key of the dropdown of the `index`th missing family, in the dialog's sorted order.
pub fn row_key(index: usize) -> String {
    format!("font{index}")
}

/// The document the dialog is about, from its captured value: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// The installed families the type layers of `doc` draw in, sorted. A run draws in the family layout picks for it:
/// an exact PostScript face wins over its stored family label, and a guessed face family stands in only for a label
/// the font database lacks (`adopt_postscript_face` in `photocraft_text`'s shaping). That family is offered only when
/// it is installed and not missing, so a stored label the font database lacks (a PSD's guessed family) is never
/// offered, while a run that shares a missing label but draws in an installed face still offers that face's family.
fn families_in_use(doc: &Document, missing: &[String]) -> Vec<String> {
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<String> = Vec::new();
    for (_, _, layer) in doc.walk() {
        let LayerContent::Text(t) = &layer.content else { continue };
        for run in t.char_runs() {
            let family = run.style.font_family;
            if family.is_empty() {
                continue;
            }
            let label_installed = engine.has_family(&family);
            let drawn = match &run.style.postscript_name {
                Some(ps) if !engine.fonts.faces(&family).iter().any(|f| f.postscript_name.as_deref() == Some(ps.as_str())) => {
                    let resolved = engine.fonts.resolve_postscript(ps);
                    if resolved.exact || (!label_installed && engine.has_family(&resolved.family)) { resolved.family } else { family }
                }
                _ => family,
            };
            if engine.has_family(&drawn) && !missing.contains(&drawn) && !out.contains(&drawn) {
                out.push(drawn);
            }
        }
    }
    out.sort();
    out
}

/// Opens the dialog on the active document. `None` when no font is missing: then there is nothing to manage and
/// nothing opens.
pub fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let st = app.session.active()?;
    let mut missing = photocraft_engine::type_extra_cmds::missing_fonts(&st.doc);
    if missing.is_empty() {
        return None;
    }
    missing.sort();
    let default_family = photocraft_text::fonts::DEFAULT_FAMILY;
    // The default font first, then the other installed families of the document.
    let offered: Vec<String> =
        std::iter::once(default_family.to_owned()).chain(families_in_use(&st.doc, &missing).into_iter().filter(|family| family != default_family)).collect();
    let captured = json!({"document": st.doc.id.0, "missing": missing});
    Some(params::open_param_unsaved(app, KEY, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let options: Vec<(String, Label)> = std::iter::once((KEEP.to_owned(), Label::from(tl!("Don't Replace").to_owned())))
            .chain(offered.iter().map(|family| (format!("{USE}{family}"), Label::from(family.clone()))))
            .collect();
        let mut rows = vec![
            Param::content_line(
                "about",
                tl!("Some fonts in this document are not installed. Replace each one with the default font or with a font the document already uses, or replace all of them with the default font. Changes apply to the whole document.")
                    .to_owned(),
            ),
        ];
        for (index, family) in missing.iter().enumerate() {
            rows.push(
                Param::new(row_key(index), format!("{family}:"), ParamKind::choice(options.clone(), Some(KEEP.to_owned())))
                    // The separator sits between the default font and the document's own fonts.
                    .separated_at(2)
                    .enabled_when(ALL, false)
                    .not_remembered(),
            );
        }
        rows.push(Param::new(ALL, tl!("Replace all missing fonts with the default font").to_owned(), ParamKind::bool(false)).not_remembered());
        ParamDialog::command(KEY, tl!("Manage Missing Fonts").to_owned(), rows).values(Bind::bound(fields))
    }))
}

/// OK: replaces in the document the dialog opened on, as one history step, or changes nothing when nothing is chosen.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, KEY);
    let Some(doc) = document(&captured) else { return };
    let outcome = if result.fields.bool(ALL) == Some(true) {
        app.with_document(doc, |app| app.run("type.replaceAllMissingFonts", json!({})))
    } else {
        let missing = captured.get("missing").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut map = Map::new();
        for (index, family) in missing.iter().enumerate() {
            let Some(family) = family.as_str() else { continue };
            if let Some(to) = result.fields.text(&row_key(index)).and_then(|choice| choice.strip_prefix(USE)) {
                map.insert(family.to_owned(), json!(to));
            }
        }
        // Every row at Don't Replace: nothing to run, and no history step.
        if map.is_empty() {
            return;
        }
        app.with_document(doc, |app| app.run("type.resolveMissingFonts", json!({"map": map})))
    };
    super::alerts::report(app, outcome);
}
