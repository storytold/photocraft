//! Type › Manage Missing Fonts (#18322): one row per missing font of the whole document (family and style, the style
//! left out when it is Regular), sorted by family name (then style), each a dropdown that opens at Don't Replace and offers the
//! default font and, after a separator, the installed fonts the document already uses (never a missing one). A check
//! box replaces every missing font with the default font; while it is ticked the dropdowns are greyed. The dialog
//! remembers nothing, so every open starts at Don't Replace with the box unticked. With no missing font nothing opens.
//!
//! OK runs the engine's own commands, one history step: `type.replaceAllMissingFonts` with the box ticked, else
//! `type.resolveMissingFonts` with the chosen faces. OK with every row at Don't Replace and Cancel (Escape) change
//! nothing and add no history step.
//!
//! Started from the dialog part of #24396 by @dylanmtaylor.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::{DocId, Document, LayerContent};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key (not a command of its own: OK runs the two missing-font commands).
pub const KEY: &str = "type.manageMissingFonts";
/// The Type menu's Manage Missing Fonts command, which opens the dialog and which OK runs with the chosen faces.
pub const COMMAND: &str = "type.resolveMissingFonts";
/// The "Replace all missing fonts with the default font" check box.
pub const ALL: &str = "replaceAll";
/// The dropdown entry that leaves a font as it is.
pub const KEEP: &str = "keep";
/// The prefix of the dropdown entries that replace a font with the installed family after it.
pub const USE: &str = "use:";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The key of the dropdown of the `index`th missing font, in the dialog's sorted order.
pub fn row_key(index: usize) -> String {
    format!("font{index}")
}

/// A row's label: `<family> <style>`, the style left out when it is Regular or unnamed (the form adds the colon).
pub fn row_label(family: &str, style: &str) -> String {
    if style.is_empty() || style.eq_ignore_ascii_case("regular") { family.to_owned() } else { format!("{family} {style}") }
}

/// The document the dialog is about, from its captured value: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// The installed families the type layers of `doc` draw in, sorted. A run draws in the family layout picks for it:
/// an exact PostScript face wins over its stored family label, and a guessed face family stands in only for a label
/// the font database lacks (`adopt_postscript_face` in `photocraft_text`'s shaping). That family is offered only when
/// it is installed and not missing, so a stored label the font database lacks (a PSD's guessed family) is never
/// offered, while a run that shares a missing label, or has no label at all, but draws in an installed face still offers
/// that face's family.
fn families_in_use(doc: &Document, missing: &[(String, String)]) -> Vec<String> {
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<String> = Vec::new();
    for (_, _, layer) in doc.walk() {
        let LayerContent::Text(t) = &layer.content else { continue };
        for run in t.char_runs() {
            let family = run.style.font_family;
            let label_installed = engine.has_family(&family);
            let drawn = match &run.style.postscript_name {
                Some(ps) if !engine.fonts.faces(&family).iter().any(|f| f.postscript_name.as_deref() == Some(ps.as_str())) => {
                    let resolved = engine.fonts.resolve_postscript(ps);
                    if resolved.exact || (!label_installed && engine.has_family(&resolved.family)) { resolved.family } else { family }
                }
                _ => family,
            };
            if !drawn.is_empty() && engine.has_family(&drawn) && !missing.iter().any(|(f, _)| *f == drawn) && !out.contains(&drawn) {
                out.push(drawn);
            }
        }
    }
    out.sort();
    out
}

/// Opens the dialog on the active document. `None` when no document is open or no font is missing: then there is
/// nothing to manage and nothing opens.
pub fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let st = app.session.active()?;
    let missing = photocraft_engine::type_extra_cmds::missing_faces(&st.doc);
    if missing.is_empty() {
        return None;
    }
    let default_family = photocraft_text::fonts::DEFAULT_FAMILY;
    // The default font first, then the other installed families of the document.
    let offered: Vec<String> =
        std::iter::once(default_family.to_owned()).chain(families_in_use(&st.doc, &missing).into_iter().filter(|family| family != default_family)).collect();
    let faces: Vec<Value> = missing.iter().map(|(family, style)| json!({"family": family, "style": style})).collect();
    let captured = json!({"document": st.doc.id.0, "faces": faces});
    Some(params::open_param_unsaved(app, KEY, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let options: Vec<(String, Label)> = std::iter::once((KEEP.to_owned(), Label::from(tl!("Don't Replace").to_owned())))
            .chain(offered.iter().map(|family| (format!("{USE}{family}"), Label::from(family.clone()))))
            .collect();
        let mut rows = vec![Param::content_line(
            "about",
            tl!("Some fonts in this document are missing. Replace each one with the default font or with a font this document already uses, or replace all of them with the default font. Changes apply to the whole document.")
                .to_owned(),
        )];
        for (index, (family, style)) in missing.iter().enumerate() {
            rows.push(
                Param::new(row_key(index), row_label(family, style), ParamKind::choice(options.clone(), Some(KEEP.to_owned())))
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
        let missing = captured.get("faces").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut chosen = Vec::new();
        for (index, face) in missing.iter().enumerate() {
            if let Some(to) = result.fields.text(&row_key(index)).and_then(|choice| choice.strip_prefix(USE)) {
                chosen.push(json!({"family": face["family"], "style": face["style"], "to": to}));
            }
        }
        // Every row at Don't Replace: nothing to run, and no history step.
        if chosen.is_empty() {
            return;
        }
        app.with_document(doc, |app| app.run(COMMAND, json!({"faces": chosen})))
    };
    super::alerts::report(app, outcome);
}
