//! Channels panel › Merge Channels…: the mode (RGB, CMYK, Lab Color or Multichannel), the number of
//! channels and, for each channel, the open grayscale document that becomes it. Photoshop asks in
//! two steps (the mode and count, then the documents); here all are one dialog. The modes the open
//! documents can't fill are greyed (Multichannel needs two, RGB and Lab three, CMYK four), OK waits
//! for a different document per channel, and a merge the engine refuses keeps the dialog open with
//! the reason. The merge is the engine's `channel.merge`, which closes the sources; agents call it
//! directly with params (#11451).
//!
//! As in the reference application (#32100) the dialog opens on Multichannel with Channels at the
//! number of matching documents. Channels follows the mode (RGB and Lab 3, CMYK 4, Multichannel the
//! number of documents), and a count that doesn't fit the mode switches it to Multichannel. In 32
//! bit, which has no Multichannel, the dialog offers the modes it offered before, opens on RGB Color
//! and greys Channels.
//!
//! The dialog names documents by their [`photocraft_doc::DocId`], not their tab index: work that
//! runs while it is open (a script moving or closing a document) can shift the indices, and OK
//! must merge, and close, the documents that were picked. They are looked up again at OK.
//!
//! OK is held ([`check`]): the check resolves the picks and runs the merge, and answers the
//! engine's refusal as the reason shown in the dialog. [`run`] has nothing left to do.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::ColorMode;
use photocraft_engine::channel_cmds;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

pub const COMMAND: &str = "channel.merge";
const MODES: [(&str, &str); 4] = [("rgb", "RGB Color"), ("cmyk", "CMYK Color"), ("lab", "Lab Color"), (MULTICHANNEL, "Multichannel")];
const MULTICHANNEL: &str = "multichannel";
const CHANNELS: &str = "channels";
const TOO_FEW: &str = "Not enough grayscale documents for this mode.";
const REPEATED: &str = "Pick a different document for each channel.";
const CLOSED: &str = "A picked document is no longer open.";
const CHANGED: &str = "A picked document is no longer a grayscale document of the same size.";

/// A document the dialog offers: its id and name.
type Source = (u64, String);

/// Whether `key` is the Merge Channels dialog's.
pub fn owns(key: &str) -> bool {
    key == COMMAND
}

fn mode_of(key: &str) -> ColorMode {
    match key {
        "cmyk" => ColorMode::Cmyk,
        "lab" => ColorMode::Lab,
        MULTICHANNEL => ColorMode::Multichannel,
        _ => ColorMode::Rgb,
    }
}

/// The fewest documents the mode `key` takes: one per colour channel, two for Multichannel.
fn fewest(key: &str) -> usize {
    if key == MULTICHANNEL { 2 } else { mode_of(key).color_channels() }
}

/// The channels the mode `key` has with `count` documents offered: Multichannel takes them all.
fn count_for(key: &str, count: usize) -> usize {
    if key == MULTICHANNEL { count } else { mode_of(key).color_channels() }
}

/// The modes the Mode list shows for `count` documents, in the menu's order, and whether each takes
/// a pick. In 32 bit (`deep`) only the colour modes `count` documents can fill are listed, as
/// before #32100; otherwise all four, those it can't fill greyed.
fn modes(count: usize, deep: bool) -> Vec<(&'static str, &'static str, bool)> {
    let fits = |key: &str| fewest(key) <= count;
    MODES.iter().filter(|(key, _)| !deep || (*key != MULTICHANNEL && fits(key))).map(|(key, label)| (*key, *label, fits(key))).collect()
}

/// The mode the dialog opens on: Multichannel, or in 32 bit the first mode listed (RGB Color).
fn opening_mode(count: usize, deep: bool) -> &'static str {
    if deep { modes(count, deep).first().map_or("rgb", |(key, _, _)| key) } else { MULTICHANNEL }
}

/// The documents that can be merged, by document id and name: the engine's rule
/// ([`channel_cmds::mergeable`]: flat grayscale documents of the active document's size and bit
/// depth, #32099), in the order they were opened, as the engine picks them without params (#32095).
fn sources(app: &PhotocraftApp) -> Vec<Source> {
    let docs = app.session.documents();
    channel_cmds::mergeable(&app.session).into_iter().filter_map(|i| docs.get(i)).map(|d| (d.doc.id.0, d.doc.name.clone())).collect()
}

fn sources_of(captured: &Value) -> Vec<Source> {
    captured.get("sources").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

fn mode_field(f: &DialogFields) -> &str {
    f.text("mode").unwrap_or(MULTICHANNEL)
}

/// The number of channels: the Channels value, or the mode's count while the field holds none (a
/// changed mode resets it to that).
fn channel_count(f: &DialogFields, count: usize) -> usize {
    let mode = mode_field(f);
    match f.int(CHANNELS).and_then(|n| usize::try_from(n).ok()) {
        Some(n) if mode == MULTICHANNEL => n.min(count),
        _ => count_for(mode, count),
    }
}

/// Channels typed with a count the mode doesn't have: the mode becomes Multichannel (#32100).
fn follow_channels(f: &mut DialogFields) {
    let mode = mode_field(f);
    if mode != MULTICHANNEL && f.int(CHANNELS).is_some_and(|n| usize::try_from(n).ok() != Some(fewest(mode))) {
        f.set("mode", FieldValue::Text(MULTICHANNEL.into()));
    }
}

fn channel_key(k: usize) -> String {
    format!("channel{}", k + 1)
}

/// The picked document ids, one per channel.
fn picks(f: &DialogFields, count: usize) -> Vec<u64> {
    (0..channel_count(f, count)).filter_map(|k| f.text(&channel_key(k)).and_then(|s| s.parse().ok())).collect()
}

/// The open values: the opening mode, Channels at its count, and the merge-able documents in order,
/// one per channel.
fn open_fields(sources: &[Source], deep: bool) -> DialogFields {
    let mode = opening_mode(sources.len(), deep);
    let mut f = DialogFields::new();
    f.set("mode", FieldValue::Text(mode.to_string()));
    f.set(CHANNELS, FieldValue::Int(i64::try_from(count_for(mode, sources.len())).unwrap_or(i64::MAX)));
    for (k, (id, _)) in sources.iter().enumerate() {
        f.set(channel_key(k), FieldValue::Text(id.to_string()));
    }
    f
}

/// Why OK is greyed (English, for `tl!`): the mode needs more documents than are offered, or the
/// picks repeat a document or name one the dialog did not offer. `None` when OK can merge.
fn problem(sources: &[Source], f: &DialogFields) -> Option<&'static str> {
    let mode = mode_field(f);
    let n = channel_count(f, sources.len());
    let picks = picks(f, sources.len());
    if sources.len() < fewest(mode) || n < fewest(mode) || picks.len() < n {
        return Some(TOO_FEW);
    }
    let mut seen = std::collections::HashSet::new();
    let offered = |p: &u64| sources.iter().any(|(id, _)| id == p);
    if picks.iter().any(|p| !seen.insert(*p) || !offered(p)) {
        return Some(REPEATED);
    }
    None
}

/// The picked documents' current tab indices, looked up by id; refused (English, for `tl!`)
/// when one was closed, or is no longer a grayscale document of the others' size.
fn resolve(app: &PhotocraftApp, sources: &[Source], f: &DialogFields) -> Result<Vec<usize>, &'static str> {
    if let Some(why) = problem(sources, f) {
        return Err(why);
    }
    let docs = app.session.documents();
    let indices = picks(f, sources.len()).iter().map(|id| docs.iter().position(|d| d.doc.id.0 == *id).ok_or(CLOSED)).collect::<Result<Vec<_>, _>>()?;
    let first = indices.first().and_then(|&i| docs.get(i)).map(|d| d.doc.size);
    let fits = |i: &usize| docs.get(*i).is_some_and(|d| d.doc.mode == ColorMode::Grayscale && Some(d.doc.size) == first);
    if indices.iter().all(fits) { Ok(indices) } else { Err(CHANGED) }
}

/// The `channel.merge` params for the dialog's values: the mode and the picked documents' current
/// indices, one per channel.
pub fn params(app: &PhotocraftApp, sources: &[Source], f: &DialogFields) -> Result<Value, String> {
    let documents = resolve(app, sources, f).map_err(str::to_string)?;
    Ok(json!({ "mode": mode_field(f), "documents": documents }))
}

/// The rows for the values `f`, rebuilt each pass: the Mode choice, Channels, then one choice per
/// channel over the offered documents. A changed mode resets Channels to its count.
fn rows(sources: &[Source], deep: bool, f: &DialogFields) -> Vec<Param> {
    let count = sources.len();
    let mode = mode_field(f);
    let listed = modes(count, deep);
    let mode_options = listed.iter().map(|(key, label, _)| (key.to_string(), tl!(label).into())).collect();
    let mut mode_row = Param::new("mode", tl!("Mode:"), ParamKind::choice(mode_options, Some(mode.to_string()))).resets([CHANNELS]).not_remembered();
    for (key, _, fits) in &listed {
        if !fits {
            mode_row = mode_row.disabled_option(*key, Label::from(tl!(TOO_FEW)));
        }
    }
    let n = channel_count(f, count);
    let most = i64::try_from(count.max(2)).unwrap_or(i64::MAX);
    let default = i64::try_from(count_for(mode, count)).unwrap_or(most);
    let mut channels = Param::new(CHANNELS, tl!("Channels:"), ParamKind::int(Some(2), Some(most), default)).on_change(follow_channels).not_remembered();
    if deep {
        channels = channels.disabled();
    }
    let mut rows = vec![mode_row, channels];
    let names = channel_cmds::color_names(mode_of(mode));
    for k in 0..n {
        let label = match names.get(k).filter(|_| mode != MULTICHANNEL) {
            Some(channel) => format!("{}:", tl!(channel)),
            None => crate::i18n::fmt(tl!("Channel {n}:"), &[("n", &(k + 1).to_string())]),
        };
        let options = sources.iter().map(|(id, name)| (id.to_string(), Label::from(name.clone()))).collect();
        let default = sources.get(k).map(|(id, _)| id.to_string());
        rows.push(Param::new(channel_key(k), label, ParamKind::choice(options, default)));
    }
    rows
}

fn build(sources: Vec<Source>, deep: bool) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    move |f: &mut DialogFields| {
        let why = problem(&sources, f);
        let mut dialog = ParamDialog::new(COMMAND, tl!("Merge Channels"), rows(&sources, deep, f)).values(Bind::bound(f)).ok_enabled(why.is_none());
        if let Some(why) = why {
            dialog = dialog.ok_reason(Label::from(tl!(why)));
        }
        dialog
    }
}

/// Whether the active document is 32 bit, which has no Multichannel.
fn deep(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.depth == photocraft_doc::SampleType::F32)
}

/// Opens Merge Channels, or `None` without a document.
pub fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    app.session.active()?;
    let sources = sources(app);
    let deep = deep(app);
    let fields = open_fields(&sources, deep);
    let captured = json!({ "sources": sources });

    Some(params::open_param(app, COMMAND, fields, captured, build(sources, deep)))
}

/// The held OK's check: resolves the picks (a document closed or changed while the dialog was
/// open is refused) and runs the merge. The engine's refusal is the reason the dialog shows.
pub fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let sources = sources_of(&params::captured(app, &result.key));
    let merge = params(app, &sources, &result.fields).map_err(Label::from)?;
    app.run(COMMAND, merge).map(drop).map_err(Label::from)
}

/// OK: the merge ran in [`check`], so nothing is left to do.
pub fn run(_app: &mut PhotocraftApp, _ctx: &egui::Context, _result: ParamResult) {}

#[cfg(test)]
mod tests {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    use super::*;

    fn app(docs: usize) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for _ in 0..docs {
            app.run("file.new", json!({"width": 8, "height": 8, "mode": "grayscale"})).unwrap();
        }
        app
    }

    fn id(app: &PhotocraftApp, index: usize) -> u64 {
        app.session.documents()[index].doc.id.0
    }

    fn values(app: &PhotocraftApp, dialog: DialogId) -> DialogFields {
        app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).expect("the dialog is open").fields().clone()
    }

    fn is_open(app: &PhotocraftApp) -> bool {
        app.framework.dialogs.is_open::<HostedParamDialog>()
    }

    fn pick(app: &mut PhotocraftApp, dialog: DialogId, channel: usize, doc: u64) {
        set(app, dialog, &channel_key(channel), json!(doc.to_string()));
    }

    fn set(app: &mut PhotocraftApp, dialog: DialogId, key: &str, value: Value) {
        try_set(app, dialog, key, value).unwrap();
    }

    fn try_set(app: &mut PhotocraftApp, dialog: DialogId, key: &str, value: Value) -> Result<(), String> {
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, dialog, key, value).map(drop).map_err(|e| e.to_string())
    }

    /// The merged document's first pixel as 8-bit RGB.
    fn merged_pixel(app: &PhotocraftApp) -> [u8; 3] {
        let doc = &app.session.active().unwrap().doc;
        let px = photocraft_compose::render(doc, doc.bounds()).px[0];
        [px[0], px[1], px[2]].map(|v| (v * 255.0).round() as u8)
    }

    /// Three grayscale documents filled black, mid gray and white, then the active one is `active`.
    fn shaded(active: usize) -> Box<PhotocraftApp> {
        let mut app = app(3);
        for (i, gray) in ["#000000", "#808080", "#ffffff"].into_iter().enumerate() {
            app.session.set_active(i);
            app.run("edit.fill", json!({"color": gray})).unwrap();
        }
        app.session.set_active(active);
        app
    }

    #[test]
    fn fields_list_the_sources_by_id_and_params_take_their_indices() {
        let mut app = app(3);
        app.run("file.new", json!({"width": 9, "height": 8, "mode": "grayscale"})).unwrap();
        app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb"})).unwrap();
        // #32099: a 16-bit and a layered grayscale document of the size are not offered either.
        app.run("file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "depth": 16})).unwrap();
        app.run("file.new", json!({"width": 8, "height": 8, "mode": "grayscale"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.session.set_active(2);
        let ids = [id(&app, 0), id(&app, 1), id(&app, 2)];
        let offered = sources(&app);
        assert_eq!(offered.iter().map(|s| s.0).collect::<Vec<_>>(), ids, "in the order they opened, the active one too (#32095)");
        let f = open_fields(&offered, false);
        // #32100: the dialog opens on Multichannel, one channel per document.
        assert_eq!(f.text("mode"), Some(MULTICHANNEL));
        assert_eq!(picks(&f, offered.len()), ids, "one each, none repeated");
        assert_eq!(params(&app, &offered, &f).unwrap(), json!({"mode": MULTICHANNEL, "documents": [0, 1, 2]}));
        assert!(open(&mut PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())).is_none());
    }

    #[test]
    fn changing_merge_mode_updates_channel_assignments_and_merges_cmyk() {
        use egui::accesskit::Role;
        use egui_kittest::{Harness, kittest::Queryable};

        let mut app = app(4);
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 800.0))
            .with_max_steps(64)
            .with_context(ctx)
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        h.run_steps(4);

        // #32100: the dialog opens on Multichannel, whose rows are numbered.
        assert!(h.query_by_role_and_label(Role::ComboBox, "Channel 1").is_some());
        assert!(h.query_by_role_and_label(Role::ComboBox, "Black").is_none());

        for (mode, first_channel, has_black) in [("CMYK Color", "Cyan", true), ("Lab Color", "Lightness", false), ("CMYK Color", "Cyan", true)] {
            h.get_by_role_and_label(Role::ComboBox, "Mode").click();
            h.run_steps(3);
            h.get_by_role_and_label(Role::ListBoxOption, mode).click();
            h.run_steps(4);
            assert!(h.query_by_role_and_label(Role::ComboBox, first_channel).is_some(), "assignment rows should follow {mode}");
            assert_eq!(h.query_by_role_and_label(Role::ComboBox, "Black").is_some(), has_black);
        }

        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        let docs = h.state().session.documents();
        assert_eq!(docs.len(), 1, "the four sources have been merged");
        assert_eq!(docs[0].doc.mode, ColorMode::Cmyk);
    }

    /// A document picked for two channels greys OK with the reason; a refused OK keeps the dialog
    /// open and merges nothing.
    #[test]
    fn repeated_picks_grey_ok_and_keep_the_dialog_open() {
        let mut app = app(3);
        let ctx = app.ctx().clone();
        let (a, b) = (id(&app, 0), id(&app, 1));
        let dialog = open(&mut app).unwrap();
        let offered = sources(&app);
        pick(&mut app, dialog, 0, a);
        pick(&mut app, dialog, 1, a);
        pick(&mut app, dialog, 2, b);
        assert_eq!(problem(&offered, &values(&app, dialog)), Some(REPEATED));
        // A document the dialog did not offer.
        let host = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(dialog).unwrap();
        host.set_field(channel_key(1), FieldValue::Text("999999".into()));
        host.set_field(channel_key(0), FieldValue::Text(a.to_string()));
        assert_eq!(problem(&offered, &values(&app, dialog)), Some(REPEATED));
        assert!(crate::dialogs::confirm(&mut app, &ctx, dialog).is_err());
        assert!(is_open(&app), "the dialog stays open");
        assert_eq!(app.session.documents().len(), 3, "nothing merged or closed");
    }

    /// Documents moved while the dialog is open: OK still merges the ones picked, by id, into the
    /// channels picked for them.
    #[test]
    fn ok_merges_the_picked_documents_after_a_reorder() {
        let mut app = shaded(0);
        let ctx = app.ctx().clone();
        let (black, gray, white) = (id(&app, 0), id(&app, 1), id(&app, 2));
        let dialog = open(&mut app).unwrap();
        set(&mut app, dialog, "mode", json!("rgb"));
        pick(&mut app, dialog, 0, black);
        pick(&mut app, dialog, 1, white);
        pick(&mut app, dialog, 2, gray);
        // A script reorders the tabs while the dialog is open: white first, black last.
        app.session.execute("document.move", json!({"document": 2, "to": 0})).unwrap();
        app.session.execute("document.move", json!({"document": 1, "to": 2})).unwrap();
        assert_eq!([id(&app, 0), id(&app, 1), id(&app, 2)], [white, gray, black]);
        crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
        assert_eq!((app.session.documents().len(), app.session.active().unwrap().doc.mode), (1, ColorMode::Rgb));
        assert_eq!(merged_pixel(&app), [0, 255, 128], "red, green and blue from the documents picked, not their old tabs");
    }

    /// A picked document closed while the dialog is open: OK refuses with the reason, keeps the
    /// dialog and closes nothing, even when another same-size grayscale document took its tab.
    #[test]
    fn a_closed_pick_is_refused_and_no_other_document_merges() {
        let mut app = shaded(0);
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 8, "height": 8, "mode": "grayscale"})).unwrap();
        app.session.set_active(0);
        let spare = id(&app, 3);
        let dialog = open(&mut app).unwrap();
        // RGB Color takes the first three; Multichannel, which the dialog opens on, would take the spare too.
        set(&mut app, dialog, "mode", json!("rgb"));
        app.session.execute("file.close", json!({"document": 1})).unwrap();
        assert_eq!(id(&app, 2), spare, "the spare document is where a picked one was");
        assert_eq!(crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap_err(), CLOSED);
        assert!(is_open(&app), "the dialog stays open");
        assert_eq!(app.session.documents().len(), 3, "nothing merged or closed");
        assert!(app.session.documents().iter().any(|d| d.doc.id.0 == spare));
    }

    /// A picked document turned into another mode while the dialog is open is refused too.
    #[test]
    fn a_changed_pick_is_refused_and_keeps_the_dialog() {
        let mut app = app(3);
        let ctx = app.ctx().clone();
        let dialog = open(&mut app).unwrap();
        app.run("image.mode.rgb", json!({})).unwrap();
        assert_eq!(crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap_err(), CHANGED);
        assert!(is_open(&app));
        assert_eq!(app.session.documents().len(), 3);
    }

    /// #32099: a picked document given a layer or another bit depth while the dialog is open is
    /// refused at OK with its name; the dialog stays and nothing closes.
    #[test]
    fn a_pick_given_a_layer_or_another_depth_is_refused_and_keeps_the_dialog() {
        for change in ["layer.new.layer", "image.mode.bits16"] {
            let mut app = app(3);
            let ctx = app.ctx().clone();
            let dialog = open(&mut app).unwrap();
            // The Blue pick: its depth is compared with the first pick's (Red, the active one).
            app.session.set_active(1);
            let name = app.session.active().unwrap().doc.name.clone();
            app.run(change, json!({})).unwrap();
            let why = crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap_err();
            assert!(why.contains(&name), "{change}: {why}");
            assert!(is_open(&app), "{change}");
            assert_eq!(app.session.documents().len(), 3, "{change}");
        }
    }

    /// The offered documents for `count` documents with made-up ids.
    fn offered(count: usize) -> Vec<Source> {
        (0..count).map(|i| (100 + i as u64, format!("doc {i}"))).collect()
    }

    /// The Mode row's options and which of them take a pick.
    fn mode_options(rows: &[Param]) -> Vec<(String, bool)> {
        let ParamKind::Choice { options, .. } = &rows[0].kind else { panic!("Mode is a choice") };
        options.iter().map(|(key, _)| (key.clone(), rows[0].option_enabled(key))).collect()
    }

    /// #32100: Mode lists RGB, CMYK, Lab and Multichannel and opens on Multichannel with Channels at
    /// the number of documents; CMYK is greyed with fewer than four, RGB and Lab with fewer than three.
    #[test]
    fn mode_lists_four_entries_and_opens_on_multichannel() {
        for (count, rgb_lab, cmyk) in [(2, false, false), (3, true, false), (4, true, true)] {
            let sources = offered(count);
            let f = open_fields(&sources, false);
            assert_eq!((f.text("mode"), f.int(CHANNELS)), (Some(MULTICHANNEL), Some(count as i64)), "{count} documents");
            let rows = rows(&sources, false, &f);
            let want = [("rgb", rgb_lab), ("cmyk", cmyk), ("lab", rgb_lab), (MULTICHANNEL, true)].map(|(k, on)| (k.to_string(), on));
            assert_eq!(mode_options(&rows), want, "{count} documents");
            assert_eq!(rows.len(), 2 + count, "{count} documents: Mode, Channels and one row per channel");
            assert_eq!(rows[2].label.as_str(), "Channel 1:", "{count} documents");
        }
    }

    /// #32100: Channels follows the mode (RGB and Lab 3, CMYK 4, Multichannel the number of
    /// documents), and a count the mode doesn't have switches it to Multichannel.
    #[test]
    fn channels_follow_the_mode_and_a_count_that_does_not_fit_switches_to_multichannel() {
        let mut app = app(4);
        let dialog = open(&mut app).unwrap();
        let count = |app: &PhotocraftApp| channel_count(&values(app, dialog), 4);
        assert_eq!(count(&app), 4);
        for (mode, n) in [("rgb", 3), ("cmyk", 4), ("lab", 3), (MULTICHANNEL, 4), ("rgb", 3)] {
            set(&mut app, dialog, "mode", json!(mode));
            assert_eq!(count(&app), n, "{mode}");
        }
        // RGB Color with 4 channels: the mode becomes Multichannel.
        set(&mut app, dialog, CHANNELS, json!(4));
        assert_eq!((mode_field(&values(&app, dialog)).to_string(), count(&app)), (MULTICHANNEL.to_string(), 4));
        // A count the mode has keeps it.
        set(&mut app, dialog, "mode", json!("cmyk"));
        set(&mut app, dialog, CHANNELS, json!(4));
        assert_eq!(mode_field(&values(&app, dialog)), "cmyk");
        // Two channels in Multichannel: two picks, the first two documents in the order they opened (#32095).
        set(&mut app, dialog, CHANNELS, json!(2));
        let f = values(&app, dialog);
        assert_eq!((mode_field(&f), picks(&f, 4)), (MULTICHANNEL, vec![id(&app, 0), id(&app, 1)]));
        // With three documents CMYK can't be picked.
        let mut app = super::tests::app(3);
        let dialog = open(&mut app).unwrap();
        assert!(try_set(&mut app, dialog, "mode", json!("cmyk")).is_err(), "CMYK is greyed with three documents");
    }

    /// #32100: OK in Multichannel merges the picked documents, one channel each, and leaves the others.
    #[test]
    fn ok_in_multichannel_merges_the_picked_documents_into_alpha_channels() {
        let mut app = shaded(0);
        let ctx = app.ctx().clone();
        let (black, white) = (id(&app, 0), id(&app, 2));
        let dialog = open(&mut app).unwrap();
        set(&mut app, dialog, CHANNELS, json!(2));
        pick(&mut app, dialog, 0, white);
        pick(&mut app, dialog, 1, black);
        crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
        let docs = app.session.documents();
        assert_eq!(docs.len(), 2, "the gray document stays open");
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.mode, ColorMode::Multichannel);
        assert_eq!(doc.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Alpha 1", "Alpha 2"]);
        let tone = |k: usize| 1.0 - doc.channels[k].surface.pixel(0, 0)[0];
        assert_eq!([tone(0), tone(1)].map(|v| (v * 255.0).round() as u8), [255, 0], "white, then black");
    }

    /// #32100: in 32 bit the dialog opens on RGB Color with the modes it offered before and Channels greyed.
    #[test]
    fn thirty_two_bit_opens_on_rgb_with_todays_modes() {
        let sources = offered(4);
        let f = open_fields(&sources, true);
        assert_eq!((f.text("mode"), f.int(CHANNELS)), (Some("rgb"), Some(3)));
        let rows = rows(&sources, true, &f);
        let want = [("rgb", true), ("cmyk", true), ("lab", true)].map(|(k, on)| (k.to_string(), on));
        assert_eq!(mode_options(&rows), want);
        assert_eq!(rows[1].enable, craft::ui::patterns::form_dialogs::Enable::Off, "Channels is greyed");
        assert_eq!(rows.len(), 2 + 3);
        let three = rows_of(3);
        assert_eq!(mode_options(&three), [("rgb", true), ("lab", true)].map(|(k, on)| (k.to_string(), on)), "CMYK is left out with three, as before");
    }

    fn rows_of(count: usize) -> Vec<Param> {
        let sources = offered(count);
        rows(&sources, true, &open_fields(&sources, true))
    }

    /// #32100: Channels typed past its range takes the closest end, and an alert names the range.
    #[test]
    fn channels_outside_the_range_take_the_closest_value_with_an_alert() {
        use craft::ui::dialog::{HostedAlert, StackDialog};
        use egui::accesskit::Role;
        use egui_kittest::kittest::{NodeT, Queryable};

        for (typed, kept) in [("9", 3), ("0", 2)] {
            let mut app = app(3);
            let ctx = app.ctx().clone();
            crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
            let mut h = egui_kittest::Harness::builder()
                .with_size(egui::vec2(1280.0, 800.0))
                .with_max_steps(64)
                .with_context(ctx)
                .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
            PhotocraftApp::setup_context(&h.ctx, Default::default());
            h.run_steps(4);
            let field = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Channels"));
            field.expect("a Channels field").click();
            h.run_steps(1);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.event(egui::Event::Text(typed.into()));
            h.run_steps(1);
            h.key_press(egui::Key::Tab);
            h.run_steps(4);
            let dialogs = &h.state().framework.dialogs;
            let messages: Vec<String> = dialogs
                .open_dialogs()
                .into_iter()
                .filter_map(|d| dialogs.get_by_id::<HostedAlert>(d.id)?.json_fields()?.get("message").and_then(Value::as_str).map(str::to_owned))
                .collect();
            assert_eq!(messages, ["An integer between 2 and 3 is required. Closest value inserted."], "{typed}");
            let dialog = dialogs.open_dialogs().into_iter().find(|d| dialogs.get_by_id::<HostedParamDialog>(d.id).is_some()).unwrap().id;
            assert_eq!(values(h.state(), dialog).int(CHANNELS), Some(kept), "{typed}");
        }
    }
}
