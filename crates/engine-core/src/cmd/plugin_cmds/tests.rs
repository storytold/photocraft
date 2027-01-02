use super::*;
use photocraft_geom::Rect;

/// The example Invert plug-in, built from `examples/plugins/invert-rs`.
const INVERT: &[u8] = include_bytes!("../../../../plugins/tests/fixtures/invert.wasm");
const INVERT_ID: &str = "org.photocraft.example.invert";

#[test]
fn plugin_base64_keeps_standard_urlsafe_and_mixed_alphabets() {
    for data in ["+/8=", "-_8=", "+_8=", "-/8=", "-_8"] {
        assert_eq!(b64_decode(data), Some(vec![251, 255]), "{data}");
    }
    assert_eq!(b64_decode("aGk="), Some(b"hi".to_vec()));
    assert_eq!(b64_decode("aGk"), Some(b"hi".to_vec()));
    assert_eq!(b64_decode("a"), None);
    assert_eq!(b64_decode("QQ==QUJD"), None);
}

fn b64(b: &[u8]) -> String {
    photocraft_paint::tile::b64_encode(b)
}

/// A WAT plug-in with its own `id` whose `pc_filter` body is `filter`.
fn wat_plugin(id: &str, params: &str, filter: &str) -> Vec<u8> {
    let manifest = format!(r#"{{"id":"{id}","name":"Test {id}","version":"1","kind":"filter","params":{params}}}"#);
    let src = format!(
        r#"(module
  (memory (export "memory") 1)
  (data (i32.const 16) "{data}")
  (func (export "pc_abi_version") (result i32) (i32.const 1))
  (func (export "pc_manifest") (result i64) (i64.or (i64.shl (i64.const {len}) (i64.const 32)) (i64.const 16)))
  (func (export "pc_alloc") (param $n i32) (result i32) (local $old i32)
    (local.set $old (memory.grow (i32.shr_u (i32.add (local.get $n) (i32.const 65535)) (i32.const 16))))
    (if (result i32) (i32.eq (local.get $old) (i32.const -1)) (then (i32.const 0)) (else (i32.mul (local.get $old) (i32.const 65536)))))
  (func (export "pc_filter") (param $buf i32) (param $len i32) (param $w i32) (param $h i32)
    (param $ch i32) (param $fmt i32) (param $pp i32) (param $pl i32) (result i32) {filter}))"#,
        data = manifest.replace('"', "\\\""),
        len = manifest.len()
    );
    wat::parse_str(src).unwrap()
}

/// Sets every sample to 0.5.
const GREY: &str = r#"(local $i i32)
  (block $done (loop $l
    (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
    (f32.store (i32.add (local.get $buf) (local.get $i)) (f32.const 0.5))
    (local.set $i (i32.add (local.get $i) (i32.const 4)))
    (br $l)))
  (i32.const 0)"#;

fn doc(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 28, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..28 {
            for x in 0..40 {
                let v = ((x * 5 + y * 3) % 17) as f32 / 16.0;
                let a = if (x * y) % 11 == 3 { 0.0 } else { 0.3 + (x % 3) as f32 * 0.35 };
                surf.write_pixel(x, y, &[v, 1.0 - v, (x % 4) as f32 / 3.0, a]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 40, 28))
}

fn select_partial(s: &mut Session) {
    s.edit("sel", |doc, _| {
        let mut sel = Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(4, 4, 30, 20), &[1.0]);
        sel.fill_rect(Rect::new(4, 4, 30, 9), &[0.4]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
}

#[test]
fn example_invert_matches_builtin_invert_and_round_trips_the_registry() {
    let _serial = serial();
    // One test owns the example plug-in's id (the registry is process-wide).
    let r = crate::session().execute("plugin.install", json!({"data": b64(INVERT)})).unwrap();
    assert_eq!(r["id"], INVERT_ID);
    assert_eq!(r["name"], "Invert (WebAssembly)");
    let list = crate::session().execute("plugin.list", json!({})).unwrap();
    assert!(list["plugins"].as_array().unwrap().iter().any(|p| p["id"] == INVERT_ID));

    for depth in [8, 16, 32] {
        for with_selection in [false, true] {
            let mut a = doc(depth);
            let mut b = doc(depth);
            if with_selection {
                select_partial(&mut a);
                select_partial(&mut b);
            }
            let before = pixels(&a);
            a.execute("image.adjustments.invert", json!({})).unwrap();
            let r = b.execute("plugin.run", json!({"id": INVERT_ID})).unwrap();
            assert_eq!(r["plugin"], INVERT_ID);
            assert_eq!(pixels(&a), pixels(&b), "depth {depth}, selection {with_selection}");
            assert_ne!(pixels(&b), before);
            // One undo step.
            b.execute("edit.undo", json!({})).unwrap();
            assert_eq!(pixels(&b), before, "depth {depth} undo");
        }
    }

    // Smart objects record a smart filter.
    let mut s = doc(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("plugin.run", json!({"id": INVERT_ID})).unwrap();
    let d = s.active().unwrap();
    let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("not a smart object") };
    assert_eq!(sm.smart_filters.len(), 1);
    assert_eq!(sm.smart_filters[0].command, RUN);
    assert_eq!(sm.smart_filters[0].params["id"], INVERT_ID);

    // Install from a path (native), then remove.
    let dir = std::env::temp_dir().join(format!("pc-plugin-cmds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("invert.wasm");
    std::fs::write(&path, INVERT).unwrap();
    let r = crate::session().execute("plugin.install", json!({"path": path.to_str().unwrap()})).unwrap();
    assert_eq!(r["source"], path.to_str().unwrap());
    assert!(crate::session().execute("plugin.install", json!({"path": path.to_str().unwrap(), "replace": false})).is_err());
    crate::session().execute("plugin.remove", json!({"id": INVERT_ID})).unwrap();
    assert!(doc(8).execute("plugin.run", json!({"id": INVERT_ID})).is_err(), "removed");
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installing_a_file_that_is_not_wasm_names_what_it_is() {
    let _serial = serial();
    // #10362: the Plug-ins > Install Plug-in dialog pointed at an old Photoshop plug-in (.8bt, a
    // native Windows module) failed with a message that said nothing about that file. `path` goes
    // through `registry::load_file`, so this is the exact user path.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Old Plug-in.8bt");
    std::fs::write(&path, b"MZ\x90\x00\x03\0").unwrap();
    let e = crate::session().execute("plugin.install", json!({"path": path.to_str().unwrap()})).unwrap_err();
    let msg = e.to_string();
    assert!(msg.contains("Windows") && msg.contains("8bf"), "{msg}");
    assert!(msg.contains("WebAssembly"), "{msg}");
    // The hint is static text: no path the person did not choose is added to the message.
    assert!(!msg.contains(dir.path().to_str().unwrap()), "{msg}");
}

#[test]
fn params_are_validated_and_passed() {
    let _serial = serial();
    let bytes = wat_plugin("test.cmds.grey", r#"{"amount":{"type":"number","min":0,"max":1,"default":1}}"#, GREY);
    crate::session().execute("plugin.install", json!({"data": b64(&bytes)})).unwrap();
    let list = crate::session().execute("plugin.list", json!({})).unwrap();
    let me = list["plugins"].as_array().unwrap().iter().find(|p| p["id"] == "test.cmds.grey").unwrap().clone();
    assert_eq!(me["params"], r#"{"amount":0..1=1}"#);
    let mut s = doc(16);
    let before = pixels(&s);
    let undo_before = s.active().unwrap().history.can_undo();
    // Wrong type: refused before any edit (no undo step).
    assert!(matches!(s.execute("plugin.run", json!({"id": "test.cmds.grey", "amount": "x"})), Err(EngineError::BadParams { .. })));
    assert!(s.execute("plugin.run", json!({"id": "test.cmds.grey", "params": {"amount": true}})).is_err());
    assert_eq!(pixels(&s), before);
    assert_eq!(s.active().unwrap().history.can_undo(), undo_before);
    // Flat and nested params both work.
    s.execute("plugin.run", json!({"id": "test.cmds.grey", "amount": 0.5})).unwrap();
    s.execute("plugin.run", json!({"id": "test.cmds.grey", "params": {"amount": 0.25}})).unwrap();
    assert!((pixels(&s)[0] - 0.5).abs() < 1e-4);
    crate::session().execute("plugin.remove", json!({"id": "test.cmds.grey"})).unwrap();
}

/// #7524: a reduced live preview divides the plug-in's `"unit": "px"` params by the reduction, in
/// both param shapes, and leaves unitless params (even ones named like built-in pixel params) and
/// the command's own keys alone.
#[test]
fn preview_scales_the_plugin_pixel_params() {
    let _serial = serial();
    let id = "test.cmds.px";
    let params = concat!(
        r#"{"amount":{"type":"number","min":0,"max":100,"default":12,"unit":"px"},"#,
        r#""radius":{"type":"int","min":2,"max":50,"default":10,"unit":"px"},"#,
        r#""size":{"type":"number","min":0,"max":100,"default":50}}"#
    );
    crate::session().execute("plugin.install", json!({"data": b64(&wat_plugin(id, params, GREY))})).unwrap();
    let list = crate::session().execute("plugin.list", json!({})).unwrap();
    let me = list["plugins"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone();
    assert_eq!(me["paramsSchema"]["amount"]["unit"], "px");

    // Top level (the dialog's shape): px params scaled, `size` and the command's keys untouched.
    let mut p = json!({"id": id, "amount": 12, "radius": 10, "size": 40, "channel": 1, "__preview": true});
    scale_for_preview(&mut p, 4);
    assert_eq!(p, json!({"id": id, "amount": 3.0, "radius": 3, "size": 40, "channel": 1, "__preview": true}));
    // Nested: scaled inside `params`, missing ones from their defaults.
    let mut p = json!({"id": id, "params": {"size": 40}});
    scale_for_preview(&mut p, 2);
    assert_eq!(p, json!({"id": id, "params": {"amount": 6.0, "radius": 5, "size": 40}}));
    let mut p = json!({"id": id, "params": null});
    scale_for_preview(&mut p, 2);
    assert_eq!(p["params"], json!({"amount": 6.0, "radius": 5}));
    // The scaled params still run.
    doc(8).execute("plugin.run", p).unwrap();
    // Full resolution, an unknown plug-in or bad shapes change nothing and never panic.
    for (mut p, k) in [
        (json!({"id": id, "amount": 12}), 1),
        (json!({"id": "test.cmds.none", "amount": 12}), 4),
        (json!({"amount": 12}), 4),
        (json!({"id": id, "params": [1]}), 4),
        (json!([1, 2]), 4),
    ] {
        let before = p.clone();
        scale_for_preview(&mut p, k);
        assert_eq!(p, before);
    }
    // A value of the wrong type is kept for the run to reject.
    let mut p = json!({"id": id, "amount": "lots", "radius": 10});
    scale_for_preview(&mut p, 4);
    assert_eq!(p, json!({"id": id, "amount": "lots", "radius": 3}));
    assert!(doc(8).execute("plugin.run", p).is_err());

    // The factor: radius (min 2) 10 allows 4, 5 allows 2; unitless and missing plug-ins don't limit it.
    assert_eq!(preview_factor(&json!({"id": id, "radius": 10}), 4), 4);
    assert_eq!(preview_factor(&json!({"id": id, "radius": 5, "size": 0.5}), 4), 2);
    assert_eq!(preview_factor(&json!({"id": id, "params": {"radius": 3}}), 4), 1);
    assert_eq!(preview_factor(&json!({"id": id}), 8), 5, "the default radius");
    assert_eq!(preview_factor(&json!({"id": "test.cmds.none", "radius": 3}), 4), 4);
    crate::session().execute("plugin.remove", json!({"id": id})).unwrap();
}

#[test]
fn locked_layers_refuse_plugin_filters() {
    let _serial = serial();
    // Like built-in filters: locked pixels (or Lock All) refuse the run with no undo step.
    let id = "test.cmds.locks";
    crate::session().execute("plugin.install", json!({"data": b64(&wat_plugin(id, "{}", GREY))})).unwrap();
    for lock_all in [false, true] {
        let mut s = doc(16);
        let layer = s.active().unwrap().active_layer.unwrap();
        s.edit("lock", |doc, _| {
            let l = doc.layer_mut(layer).unwrap();
            if lock_all {
                l.locks.all = true;
            } else {
                l.locks.pixels = true;
            }
            Ok(())
        })
        .unwrap();
        let before = pixels(&s);
        let r = s.execute("plugin.run", json!({"id": id}));
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("is locked")), "lock_all {lock_all}: {r:?}");
        assert_eq!(pixels(&s), before, "lock_all {lock_all}");
        s.execute("edit.undo", json!({})).unwrap();
        let l = s.active().unwrap().doc.layer(layer).unwrap();
        assert!(!l.locks.pixels && !l.locks.all, "the refused run left no undo step");
        // Unlocked, the plug-in runs.
        s.execute("plugin.run", json!({"id": id})).unwrap();
        assert_ne!(pixels(&s), before);
    }
    // Lock Transparency: the run changes colour but keeps every pixel's alpha (GREY sets alpha too).
    let mut s = doc(16);
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("lock", |doc, _| {
        doc.layer_mut(layer).unwrap().locks.transparency = true;
        Ok(())
    })
    .unwrap();
    let before = pixels(&s);
    s.execute("plugin.run", json!({"id": id})).unwrap();
    let after = pixels(&s);
    assert_ne!(after, before);
    for (a, b) in after.as_chunks::<4>().0.iter().zip(before.as_chunks::<4>().0) {
        assert_eq!(a[3], b[3], "alpha kept");
        if b[3] > 0.0 {
            assert!((a[0] - 0.5).abs() < 1e-3, "colour changed: {a:?}");
        }
    }
    crate::session().execute("plugin.remove", json!({"id": id})).unwrap();
}

#[test]
fn hostile_plugins_fail_without_touching_the_document() {
    let _serial = serial();
    for (id, body) in [
        ("test.cmds.trap", "unreachable"),
        ("test.cmds.spin", "(loop $l (br $l)) (i32.const 0)"),
        ("test.cmds.oob", "(i32.store (i32.const -4) (i32.const 1)) (i32.const 0)"),
    ] {
        crate::session().execute("plugin.install", json!({"data": b64(&wat_plugin(id, "{}", body))})).unwrap();
        let mut s = doc(8);
        let before = pixels(&s);
        let undo_before = s.active().unwrap().history.can_undo();
        let t = std::time::Instant::now();
        assert!(s.execute("plugin.run", json!({"id": id})).is_err(), "{id}");
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{id} took {:?}", t.elapsed());
        assert_eq!(pixels(&s), before, "{id}");
        assert_eq!(s.active().unwrap().history.can_undo(), undo_before, "{id}: no undo step");
        crate::session().execute("plugin.remove", json!({"id": id})).unwrap();
    }
}

#[test]
fn bad_params_are_errors_not_panics() {
    let _serial = serial();
    let mut s = doc(8);
    for (cmd, p) in [
        ("plugin.install", json!({})),
        ("plugin.install", json!({"data": 5})),
        ("plugin.install", json!({"data": "!!!not base64"})),
        ("plugin.install", json!({"data": "QUJD"})),
        ("plugin.install", json!({"data": b64(b"\0asm\x01\0\0\0junk")})),
        ("plugin.install", json!({"path": ""})),
        ("plugin.install", json!({"path": 3})),
        ("plugin.install", json!({"path": "/definitely/not/here.wasm"})),
        ("plugin.install", json!({"path": "/"})),
        ("plugin.remove", json!({})),
        ("plugin.remove", json!({"id": "no.such.plugin"})),
        ("plugin.run", json!({})),
        ("plugin.run", json!({"id": 7})),
        ("plugin.run", json!({"id": "no.such.plugin"})),
        ("plugin.reload", json!({"path": 1})),
        ("plugin.reload", json!({"path": ""})),
        ("plugin.reload", json!({"path": "/definitely/not/here"})),
    ] {
        assert!(s.execute(cmd, p.clone()).is_err(), "{cmd} {p}");
    }
    // No document: running is disabled.
    assert!(crate::session().execute("plugin.run", json!({"id": "x"})).is_err());
}

/// Runs the calling test in a process of its own: the folder load is process-wide and follows the preferences applied
/// last, which other tests' sessions apply too. True in that process.
#[cfg(not(target_arch = "wasm32"))]
fn isolated(test: &str) -> bool {
    const CHILD: &str = "PHOTOCRAFT_PLUGIN_FOLDER_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let name = format!("{}::{test}", module_path!().split_once("::").unwrap().1);
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &name]).env(CHILD, "1").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
    false
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn preference_folder_is_loaded() {
    if !isolated("preference_folder_is_loaded") {
        return;
    }
    let dir = std::env::temp_dir().join(format!("pc-plugin-prefs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("grey.wasm"), wat_plugin("test.cmds.folder", "{}", GREY)).unwrap();
    std::fs::write(dir.join("broken.wasm"), b"nope").unwrap();
    let mut s = crate::session();
    // Off by default: setting the folder alone loads nothing.
    s.execute("prefs.set", json!({"path": "plugIns.additionalPluginsFolder", "value": dir.to_str().unwrap()})).unwrap();
    assert!(registry::get("test.cmds.folder").is_none());
    s.execute("prefs.set", json!({"path": "plugIns.useAdditionalPluginsFolder", "value": true})).unwrap();
    assert!(registry::get("test.cmds.folder").is_some());
    let list = s.execute("plugin.list", json!({})).unwrap();
    assert_eq!(list["folder"]["failed"].as_array().map(Vec::len), Some(1));
    registry::remove("test.cmds.folder");
    let r = s.execute("plugin.reload", json!({})).unwrap();
    assert_eq!(r["loaded"], json!(["test.cmds.folder"]));
    registry::remove("test.cmds.folder");
    std::fs::remove_dir_all(&dir).ok();
}

/// #33076: a folder on a slow server ends loading after the start went on. What was chosen meanwhile stands.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_late_folder_load_yields_to_what_was_chosen_meanwhile() {
    if !isolated("a_late_folder_load_yields_to_what_was_chosen_meanwhile") {
        return;
    }
    let [replaced, removed, other] = ["test.late.replaced", "test.late.removed", "test.late.other"];
    let dir = tempfile::tempdir().unwrap();
    for id in [replaced, removed, other] {
        std::fs::write(dir.path().join(format!("{id}.wasm")), wat_plugin(id, "{}", GREY)).unwrap();
    }
    let folder = dir.path().to_str().unwrap();
    let mut s = crate::session();

    // The setting is off by the time the folder was read.
    let late = folder_load().begin(folder);
    sync_prefs(&s);
    finish(folder, late, read(folder, &|| true));
    assert!(registry::get(other).is_none(), "the folder is no longer wanted");
    assert_eq!(s.execute("plugin.list", json!({})).unwrap()["folder"], Value::Null);

    // One plug-in is replaced and one removed while the folder is read.
    s.execute("plugin.install", json!({"data": b64(&wat_plugin(removed, "{}", GREY))})).unwrap();
    let late = folder_load().begin(folder);
    s.execute("plugin.install", json!({"data": b64(&wat_plugin(replaced, "{}", GREY))})).unwrap();
    s.execute("plugin.remove", json!({"id": removed})).unwrap();
    finish(folder, late, read(folder, &|| true));
    assert!(registry::get(replaced).unwrap().source().is_none(), "the installed one, not the folder's");
    assert!(registry::get(removed).is_none());
    assert!(registry::get(other).is_some());
    for id in [replaced, other] {
        registry::remove(id);
    }

    // An install that must not replace, made while the folder is read, waits for what the folder brings.
    let late = folder_load().begin(folder);
    let read_later = folder.to_string();
    // The interface thread's preview planning neither waits nor scales by a manifest it does not have yet.
    assert_eq!(preview_factor(&json!({"id": other, "radius": 10}), 4), 1, "full resolution while the folder may bring the plug-in");
    let loader = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        finish(&read_later, late, read(&read_later, &|| true));
    });
    let refused = s.execute("plugin.install", json!({"data": b64(&wat_plugin(other, "{}", GREY)), "replace": false}));
    assert!(refused.is_err(), "the folder's plug-in is there first");
    loader.join().unwrap();
    assert_eq!(preview_factor(&json!({"id": "test.late.never", "radius": 10}), 4), 4, "a plug-in no load may bring keeps the proxy");
    for id in [replaced, removed, other] {
        registry::remove(id);
    }

    // A dialog reading the pixels below a smart filter does not wait on a folder that stays silent for good.
    let gone = "test.late.gone";
    let mut d = doc(8);
    d.execute("plugin.install", json!({"data": b64(&wat_plugin(gone, "{}", GREY))})).unwrap();
    d.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    d.execute("plugin.run", json!({"id": gone})).unwrap();
    d.execute("plugin.remove", json!({"id": gone})).unwrap();
    let late = folder_load().begin(folder);
    let started = std::time::Instant::now();
    {
        let st = d.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("not a smart object") };
        assert!(crate::smart_cmds::render_below_filter(&st.doc, sm, 1).unwrap().is_some());
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(15), "gave up on the folder after {:?}", started.elapsed());
    assert!(folder_load().running, "the folder is still loading");
    finish(folder, late, read(folder, &|| true));
    for id in [gone, replaced, removed, other] {
        registry::remove(id);
    }
}

/// A smart filter whose plug-in is missing leaves the pixels alone, which must not outlast the plug-in's arrival.
#[test]
fn a_smart_filter_runs_once_its_plugin_arrives() {
    let _serial = serial();
    let id = "test.late.smart";
    let bytes = b64(&wat_plugin(id, "{}", GREY));
    let mut s = doc(8);
    s.execute("plugin.install", json!({"data": bytes})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("plugin.run", json!({"id": id})).unwrap();
    let rerender = |s: &mut Session| {
        for visible in [false, true] {
            s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
        }
        pixels(s)
    };
    s.execute("plugin.remove", json!({"id": id})).unwrap();
    let without = rerender(&mut s);
    s.execute("plugin.install", json!({"data": bytes})).unwrap();
    assert_ne!(rerender(&mut s), without);
    s.execute("plugin.remove", json!({"id": id})).unwrap();
}

/// An installed plug-in that fails while a smart object is redrawn for a new profile cancels the edit, rather than
/// leaving cached pixels without its effect.
#[test]
fn a_failing_plugin_filter_blocks_the_profile_redraw() {
    let _serial = serial();
    let id = "test.cmds.redraw-fails";
    let bytes = wat_plugin(id, r#"{"amount":{"type":"number","min":0,"max":1,"default":1}}"#, GREY);
    crate::session().execute("plugin.install", json!({"data": b64(&bytes)})).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 3, "height": 1, "mode": "gray", "depth": 8})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "sgray"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("image.adjustments.exposure", json!({"exposure": 1.0})).unwrap();
    s.execute("plugin.run", json!({"id": id})).unwrap();
    let region = Rect::new(0, 0, 3, 1);
    let cache = |s: &Session| {
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("not a smart object") };
        sm.cache.as_ref().unwrap().read_region(region)
    };
    // The manifest rejects the recorded params, as after an update of the plug-in.
    s.edit("Spoil plug-in params", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("not a smart object") };
        let filter = sm.smart_filters.iter_mut().find(|f| f.command == RUN).unwrap();
        filter.params = json!({"id": id, "params": {"amount": "x"}});
        Ok(())
    })
    .unwrap();
    let profile = s.active().unwrap().doc.icc_profile.clone();
    let before = cache(&s);
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).is_err());
    assert_eq!(s.active().unwrap().doc.icc_profile, profile);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(cache(&s), before);
    crate::session().execute("plugin.remove", json!({"id": id})).unwrap();
}

#[test]
fn bitmap_documents_refuse_plugin_filters_but_keep_plugin_management() {
    let _serial = serial();
    // #10484: Photoshop 2025 refuses its filter plug-in modules (Solarize, Clouds, Average) on a
    // Bitmap document and runs them on a Grayscale one. Installing, listing and removing stay.
    let id = "test.cmds.bitmap";
    crate::session().execute("plugin.install", json!({"data": b64(&wat_plugin(id, "{}", GREY))})).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 28, "mode": "grayscale", "background": "white"})).unwrap();
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let before = pixels(&s);
    let steps = s.active().unwrap().history.past_len();
    assert!(!s.is_enabled(RUN), "Filter › Plug-ins is greyed out");
    let e = s.execute(RUN, json!({"id": id})).unwrap_err().to_string();
    assert!(e.contains("Bitmap mode"), "{e}");
    assert_eq!(pixels(&s), before);
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no undo step");
    for cmd in ["plugin.list", "plugin.install", "plugin.remove", "plugin.reload"] {
        assert!(s.is_enabled(cmd), "{cmd}");
    }
    let list = s.execute("plugin.list", json!({})).unwrap();
    assert!(list["plugins"].as_array().unwrap().iter().any(|p| p["id"] == id));
    s.execute("plugin.remove", json!({"id": id})).unwrap();
}

/// Plug-in tests that install or remove share the process-wide registry and `USER_DIR`: one at a time.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(not(target_arch = "wasm32"))]
fn with_user_dir(ids: &[&str], body: impl FnOnce(&std::path::Path)) {
    let _guard = serial();
    let dir = tempfile::tempdir().unwrap();
    let plugins_dir = dir.path().join("Plugins");
    set_user_dir(Some(plugins_dir.clone()));
    struct Reset<'a>(&'a [&'a str]);
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            set_user_dir(None);
            for id in self.0 {
                registry::remove(id);
            }
        }
    }
    let _reset = Reset(ids);
    body(&plugins_dir);
}

/// #24159: plug-ins installed via `plugin.install` (by file path or base64 `data`) are saved in
/// the user plug-in folder, survive removing the original file and restarting, update on replace,
/// and stop reloading once removed with `plugin.remove`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installed_plugins_persist_in_user_dir_and_reload_after_restart() {
    let from_path_id = "test.persist.from_path";
    let from_data_id = "test.persist.from_data";
    with_user_dir(&[from_path_id, from_data_id], |plugins_dir| {
        // Empty / missing Plugins folder is a quiet no-op and does not create the folder.
        let missing_dir = plugins_dir.with_file_name("MissingPlugins");
        let initial = load_dir(&missing_dir);
        assert!(initial.loaded.is_empty() && initial.failed.is_empty());
        assert!(!missing_dir.exists());

        let src_dir = tempfile::tempdir().unwrap();
        let src_path = src_dir.path().join("sample.wasm");
        let v1_bytes = wat_plugin(from_path_id, "{}", GREY);
        std::fs::write(&src_path, &v1_bytes).unwrap();
        let data_bytes = wat_plugin(from_data_id, "{}", GREY);

        let mut s = crate::session();
        let r = s.execute("plugin.install", json!({"path": src_path.to_str().unwrap()})).unwrap();
        assert_eq!(r["source"], src_path.to_str().unwrap());
        s.execute("plugin.install", json!({"data": b64(&data_bytes)})).unwrap();
        assert!(stored_path(plugins_dir, from_path_id).is_file());
        assert!(stored_path(plugins_dir, from_data_id).is_file());

        // Delete the original source file and clear the in-memory registry to simulate a restart.
        drop(src_dir);
        assert!(registry::remove(from_path_id));
        assert!(registry::remove(from_data_id));
        assert!(registry::get(from_path_id).is_none());
        assert!(registry::get(from_data_id).is_none());

        let reloaded = load_user_dir();
        assert!(reloaded.loaded.iter().any(|id| id == from_path_id), "{reloaded:?}");
        assert!(reloaded.loaded.iter().any(|id| id == from_data_id), "{reloaded:?}");
        assert!(registry::get(from_path_id).is_some());
        assert!(registry::get(from_data_id).is_some());

        // Reloaded plug-ins actually run on a document.
        let mut d = doc(16);
        d.execute("plugin.run", json!({"id": from_path_id})).unwrap();
        assert!((pixels(&d)[0] - 0.5).abs() < 1e-4);

        // `replace: false` fails without overwriting the persisted module.
        let v2_bytes = wat_plugin(from_path_id, r#"{"amount":{"type":"number","min":0,"max":1,"default":1}}"#, GREY);
        assert!(s.execute("plugin.install", json!({"data": b64(&v2_bytes), "replace": false})).is_err());
        assert_eq!(std::fs::read(stored_path(plugins_dir, from_path_id)).unwrap(), v1_bytes);

        // `replace: true` updates the persisted module so the next launch loads the new version.
        s.execute("plugin.install", json!({"data": b64(&v2_bytes)})).unwrap();
        assert_eq!(std::fs::read(stored_path(plugins_dir, from_path_id)).unwrap(), v2_bytes);
        registry::remove(from_path_id);
        load_user_dir();
        assert!(!registry::get(from_path_id).unwrap().manifest().params.is_empty());

        // Removing a plug-in deletes its persisted file so it does not come back on restart.
        s.execute("plugin.remove", json!({"id": from_path_id})).unwrap();
        assert!(!stored_path(plugins_dir, from_path_id).exists());
        registry::remove(from_data_id);
        let after_remove = load_user_dir();
        assert!(!after_remove.loaded.iter().any(|id| id == from_path_id));
        assert!(after_remove.loaded.iter().any(|id| id == from_data_id));
        assert!(registry::get(from_path_id).is_none());
        assert!(registry::get(from_data_id).is_some());
    });
}

/// #24159: reserved Windows device names and case-differing IDs get safe, distinct stored names,
/// and a corrupt `.wasm` file in the folder does not block valid plug-ins from reloading.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn user_dir_handles_reserved_ids_case_collisions_and_corrupt_files() {
    let ids = ["CON", "test.Persist.Case", "test.persist.case"];
    with_user_dir(&ids, |plugins_dir| {
        let mut s = crate::session();
        for id in ids {
            s.execute("plugin.install", json!({"data": b64(&wat_plugin(id, "{}", GREY))})).unwrap();
        }
        let con_path = stored_path(plugins_dir, "CON");
        let upper_path = stored_path(plugins_dir, "test.Persist.Case");
        let lower_path = stored_path(plugins_dir, "test.persist.case");
        assert!(con_path.file_name().unwrap().to_string_lossy().starts_with("plugin-"));
        assert_ne!(
            upper_path.file_name().unwrap().to_string_lossy().to_ascii_lowercase(),
            lower_path.file_name().unwrap().to_string_lossy().to_ascii_lowercase(),
            "case-differing IDs must not collide on case-insensitive filesystems"
        );
        std::fs::write(plugins_dir.join("broken.wasm"), b"not wasm").unwrap();

        for id in ids {
            registry::remove(id);
        }
        let report = load_user_dir();
        assert!(report.failed.iter().any(|(f, _)| f.ends_with("broken.wasm")), "{report:?}");
        for id in ids {
            assert!(registry::get(id).is_some(), "{id} should still reload");
        }
    });
}
