use crate::{Session, file_cmds::open_bytes_as};
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::json;

#[test]
fn open_bytes_applies_the_configured_raw_preset_without_batch_state() {
    let (w, h) = (48, 32);
    let raw = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build();
    let mut session = crate::session();
    let open_and_sample = |session: &mut Session| {
        open_bytes_as(session, "studio.dng", &raw, None, None).unwrap();
        let state = session.active().unwrap();
        let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
        (8..32).map(|x| surface.rgba(x, 16)[0]).sum::<f32>()
    };
    let factory = open_and_sample(&mut session);
    session
        .execute(
            "prefs.set",
            json!({"values": {
                "rawDefaults.openingDefault": "preset:Bright",
                "rawDefaults.developPresets": [{"name": "Bright", "settings": {"exposure": 0.75}}]
            }}),
        )
        .unwrap();
    assert!(open_and_sample(&mut session) > factory);
}
