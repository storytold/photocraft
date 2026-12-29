//! #30539: Layer > Matting > Color Decontaminate opens at Amount 50 % when nothing is remembered, as in the reference
//! application. The command run without an amount uses 50 too, and its parameter list says so. OK remembers the
//! value; Cancel doesn't.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::Session;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DECONTAMINATE: &str = "layer.matting.colorDecontaminate";

/// A normal layer with an enabled layer mask: the command is refused on the Background (#30578) and without an
/// enabled mask (#27198). Adding the mask targets it, so the colours are targeted again.
fn new_app_on_a_masked_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    app
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = super::filter_dialog::open(app, DECONTAMINATE).unwrap();
    passes(app, 2);
    id
}

fn amount(app: &PhotocraftApp, id: DialogId) -> Option<f64> {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields();
    fields.number("amount").or_else(|| fields.int("amount").map(|i| i as f64))
}

fn set_amount(app: &mut PhotocraftApp, id: DialogId, value: f64) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "amount", json!(value)).unwrap();
}

fn ok(app: &mut PhotocraftApp, id: DialogId) -> Value {
    let ctx = app.ctx().clone();
    let before = app.session.journal.len();
    let _ = crate::dialogs::confirm(app, &ctx, id);
    passes(app, 3);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closed the dialog");
    assert_eq!(app.session.journal.len(), before + 1, "OK added exactly one journal entry");
    let (name, applied) = app.session.journal.last().expect("a journal entry");
    assert_eq!(name, DECONTAMINATE, "OK ran the command");
    applied.clone()
}

fn cancel(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    passes(app, 2);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "Cancel closed the dialog");
}

#[test]
fn the_dialog_opens_at_amount_50_with_nothing_remembered() {
    let mut app = new_app_on_a_masked_layer();
    let id = open(&mut app);
    assert_eq!(amount(&app, id), Some(50.0));
}

#[test]
fn ok_remembers_the_amount_and_cancel_does_not() {
    let mut app = new_app_on_a_masked_layer();
    let id = open(&mut app);
    set_amount(&mut app, id, 37.0);
    let applied = ok(&mut app, id);
    assert_eq!(applied["amount"].as_f64(), Some(37.0), "OK applied the amount typed");

    let again = open(&mut app);
    assert_eq!(amount(&app, again), Some(37.0), "the next opening after OK at 37");
    set_amount(&mut app, again, 100.0);
    cancel(&mut app, again);

    let last = open(&mut app);
    assert_eq!(amount(&app, last), Some(37.0), "Cancel at 100 did not change the remembered amount");
}

#[test]
fn the_parameter_list_gives_50_as_the_default_amount() {
    let spec = photocraft_engine::commands::find(DECONTAMINATE).unwrap();
    assert!(spec.params.contains(r#""amount":0..100=50"#), "{}", spec.params);
}

/// A layer of red, green and blue bars cut out with a feathered layer mask, so the Amount changes the result.
fn masked_bars(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("bars", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, rgb) in [(0, [1.0, 0.0, 0.0]), (22, [0.0, 1.0, 0.0]), (44, [0.0, 0.0, 1.0])] {
            let px = photocraft_raster::from_rgba(&surf.format(), [rgb[0], rgb[1], rgb[2], 1.0]);
            surf.fill_rect(photocraft_geom::Rect::new(x, 0, 64, 64), &px);
        }
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 18, "y": 12, "width": 28, "height": 40})).unwrap();
    s.execute("select.modify.feather", json!({"radius": 4})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s
}

fn decontaminated(depth: u32, params: Value) -> Surface {
    let mut s = masked_bars(depth);
    s.execute(DECONTAMINATE, params).unwrap();
    let st = s.active().unwrap();
    st.active_layer.and_then(|id| st.doc.layer(id)).unwrap().surface().unwrap().clone()
}

#[test]
fn the_command_without_an_amount_uses_50_at_8_and_16_bit() {
    for depth in [8, 16] {
        let default = decontaminated(depth, json!({}));
        assert!(default == decontaminated(depth, json!({"amount": 50})), "{depth} bit: no amount is Amount 50");
        assert!(default != decontaminated(depth, json!({"amount": 100})), "{depth} bit: no amount is not Amount 100");
    }
}
