//! Image › Mode › Grayscale on a Bitmap document (#30435): asks for the 1–16 integer Size Ratio
//! (`bitmap_to_gray_dialog::KIND`) without remembering across openings, then runs
//! `image.mode.grayscale` with `{"ratio": n}`.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use photocraft_color::ColorMode;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

pub(crate) const KIND: &str = "image.mode.grayscale";

/// Whether `key` is the Bitmap › Grayscale Size Ratio dialog.
pub(crate) fn owns(key: &str) -> bool {
    key == KIND
}

/// The document whose Bitmap mode opened this dialog, so closing it cancels the dialog.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// Opens the Grayscale Size Ratio dialog when the active document is in Bitmap mode; returns `None`
/// for any other colour mode so the regular mode prompts/conversion proceed unchanged.
pub(crate) fn ask(app: &mut PhotocraftApp) -> Option<Result<DialogId, String>> {
    let state = app.session.active()?;
    if state.doc.mode != ColorMode::Bitmap {
        return None;
    }
    let doc_id = state.doc.id.0;
    let mut fields = DialogFields::new();
    fields.set("ratio", 1.0);
    let id = params::open_param_unsaved(app, KIND, fields, json!({ "document": doc_id }), |fields| {
        let rows = vec![Param::new("ratio", tl!("Size Ratio:"), ParamKind::int(Some(1), Some(16), 1))];
        ParamDialog::command(KIND, tl!("Grayscale"), rows).values(Bind::bound(fields))
    });
    Some(Ok(id))
}

/// OK: runs `image.mode.grayscale` with the chosen whole-number `ratio`.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let ratio = result.fields.number("ratio").map_or(1, |v| v.round().clamp(1.0, 16.0) as u64);
    let outcome = app.run(KIND, json!({ "ratio": ratio }));
    super::alerts::report(app, outcome);
}

#[cfg(test)]
mod tests {
    use craft::ui::dialog::DialogId;
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use photocraft_color::ColorMode;
    use photocraft_geom::Rect;
    use serde_json::json;

    use crate::PhotocraftApp;

    type H = Harness<'static, Box<PhotocraftApp>>;

    fn bitmap_app(width: u32, height: u32) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": width, "height": height, "resolution": 72.0, "background": "white"})).unwrap();
        app.run("image.mode.grayscale", json!({})).unwrap();
        app.run("image.mode.bitmap", json!({"method": "threshold", "resolution": 72.0})).unwrap();
        let doc = std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        let surf = doc.layers[0].surface_mut().unwrap();
        let ch = surf.format().channels();
        let mut px = vec![1.0f32; (width * height) as usize * ch];
        for y in 0..height {
            for x in 0..width {
                if x < 6 {
                    px[(y * width + x) as usize * ch] = 0.0;
                }
            }
        }
        surf.write_region(Rect::from_xywh(0, 0, width, height), &px);
        app
    }

    fn harness(app: Box<PhotocraftApp>) -> H {
        let h = Harness::builder()
            .with_size(egui::vec2(1200.0, 900.0))
            .with_step_dt(1.0 / 60.0)
            .with_context(app.ctx().clone())
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        h
    }

    fn open_via_menu(h: &mut H) -> DialogId {
        let ctx = h.ctx.clone();
        let reply = crate::menus::invoke(h.state_mut(), &ctx, super::KIND, json!({})).unwrap();
        let want = reply["dialog"].as_str().unwrap().to_owned();
        let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
        h.run_steps(4);
        id
    }

    fn field_ratio(h: &H, id: DialogId) -> f64 {
        let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Grayscale dialog is open");
        serde_json::to_value(form.fields()).unwrap()["ratio"].as_f64().expect("ratio field")
    }

    fn type_ratio_and_leave(h: &mut H, text: &str) {
        h.get_by_role_and_label(Role::SpinButton, "Size Ratio").click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.event(egui::Event::Text(text.to_owned()));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
    }

    fn dismiss_open_alert(h: &mut H, ratio_dialog: DialogId) {
        let alert_ids: Vec<DialogId> = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).filter(|&d| d != ratio_dialog).collect();
        assert!(!alert_ids.is_empty(), "expected out-of-range alert");
        let ctx = h.ctx.clone();
        for alert_id in alert_ids {
            crate::dialogs::cancel(h.state_mut(), &ctx, alert_id).unwrap();
        }
        h.run_steps(2);
    }

    #[test]
    fn bitmap_grayscale_dialog_defaults_to_one_clamps_range_with_alert_and_runs_ratio() {
        let mut h = harness(bitmap_app(200, 100));
        let id = open_via_menu(&mut h);
        assert_eq!(field_ratio(&h, id), 1.0);
        assert!(h.query_by_role_and_label(Role::Dialog, "Grayscale").is_some());

        // Out-of-range values clamp to nearest bound and surface the range alert.
        type_ratio_and_leave(&mut h, "0");
        assert_eq!(field_ratio(&h, id), 1.0);
        dismiss_open_alert(&mut h, id);

        type_ratio_and_leave(&mut h, "17");
        assert_eq!(field_ratio(&h, id), 16.0);
        dismiss_open_alert(&mut h, id);

        // Set 4 and confirm OK -> 50x25 Grayscale @ 72 ppi, 1 history step.
        type_ratio_and_leave(&mut h, "4");
        assert_eq!(field_ratio(&h, id), 4.0);
        let before_history = h.state().session.active().unwrap().history.entries().len();
        let ctx = h.ctx.clone();
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(2);

        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.mode, ColorMode::Grayscale);
        assert_eq!((st.doc.size.width, st.doc.size.height), (50, 25));
        assert!((st.doc.resolution_dpi - 72.0).abs() < 1e-6);
        assert_eq!(st.history.entries().len(), before_history + 1);
        assert_eq!(st.history.entries().last().map(String::as_str), Some("Grayscale"));
        let row = st.doc.layers[0].surface().unwrap().read_region(Rect::from_xywh(0, 0, 50, 1));
        let ch = st.doc.layers[0].surface().unwrap().format().channels();
        assert!(row[ch] > 0.25 && row[ch] < 0.75, "averaged edge block: {}", row[ch]);

        // Re-opening on another Bitmap document does NOT remember 4: always defaults to 1.
        h.state_mut().run("edit.undo", json!({})).unwrap();
        let id2 = open_via_menu(&mut h);
        assert_eq!(field_ratio(&h, id2), 1.0);
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, id2).unwrap();
        h.run_steps(2);
        let cancelled = h.state().session.active().unwrap();
        assert_eq!(cancelled.doc.mode, ColorMode::Bitmap);
        assert_eq!((cancelled.doc.size.width, cancelled.doc.size.height), (200, 100));
    }

    #[test]
    fn non_bitmap_grayscale_menu_does_not_open_size_ratio_dialog() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
        let mut h = harness(app);
        let ctx = h.ctx.clone();
        let reply = crate::menus::invoke(h.state_mut(), &ctx, super::KIND, json!({})).unwrap();
        assert!(
            h.state().framework.dialogs.open_dialogs().iter().all(|d| { h.state().framework.dialogs.get_by_id::<HostedParamDialog>(d.id).is_none() }),
            "unexpected Size Ratio param dialog for RGB: {reply}"
        );
    }
}
