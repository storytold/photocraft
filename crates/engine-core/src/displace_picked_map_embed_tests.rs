//! Filter > Distort > Displace on a smart object with a map picked as a file (`mapPath`): the
//! filter embeds the map, so it is saved to PSD and outlives the file (#27272).

use std::path::Path;

use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value as D};
use photocraft_doc::{LayerContent, LayerId, SmartFilter};
use photocraft_io::smart_map::{displace_embedded_map, filter_from_item, item_for_filter};
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const DISPLACE: &str = "filter.distort.displace";
const SET: &str = "layer.smartFilter.setParams";

/// A `w`×`h` 8-bit PNG map whose pixel `(x, y)` is `rgb(x, y)`.
fn map(path: &Path, (w, h): (u32, u32), rgb: impl Fn(u32, u32) -> [u8; 3]) -> String {
    let px = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| rgb(x, y)).collect();
    let image = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
    std::fs::write(path, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// A 64×48 document whose active layer is a smart object of coloured stripes.
fn document() -> (Session, LayerId) {
    let mut s = crate::session();
    let id = add_document(&mut s);
    (s, id)
}

/// Adds the document of [`document`] to `s` → its smart object.
fn add_document(s: &mut Session) -> LayerId {
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("stripes", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for i in 0..8 {
            let c = i as f32 / 8.0;
            surf.fill_rect(photocraft_geom::Rect::new(i * 8, i * 6, i * 8 + 8, 48), &[c, 1.0 - c, 0.5, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

/// The only smart filter of the active document.
fn filter(s: &Session) -> SmartFilter {
    let doc = &s.active().unwrap().doc;
    let mut found: Vec<SmartFilter> = doc
        .walk()
        .into_iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Smart(sm) => Some(sm.smart_filters.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(found.len(), 1, "one smart filter");
    found.remove(0)
}

fn pixels(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).into_px()
}

/// Hides and shows the filter, so the pixels come from its params and not from a stored rendering.
fn re_rendered(s: &mut Session) -> Vec<[f32; 4]> {
    for visible in [false, true] {
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": visible})).unwrap();
    }
    pixels(s)
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Makes `params` the stored params of smart object `id`'s first filter, as an opened document has them.
fn store(s: &mut Session, id: LayerId, filter: SmartFilter) {
    s.edit("Stored filter", |doc, _| {
        let Some(LayerContent::Smart(sm)) = doc.layer_mut(id).map(|l| &mut l.content) else { panic!("a smart object") };
        sm.smart_filters = vec![filter];
        crate::smart_cmds::refresh(doc, id).map(|_| ())
    })
    .unwrap();
}

fn stored_path(params: Value) -> SmartFilter {
    SmartFilter { command: DISPLACE.into(), params, blend: photocraft_color::BlendMode::Normal, opacity: 1.0, visible: true }
}

#[test]
fn a_picked_map_survives_saving_as_psd_without_its_file() {
    let d = tempfile::tempdir().unwrap();
    for (fit, undefined) in [("stretch", "repeat"), ("tile", "wrap")] {
        // Different horizontal and vertical maps, so swapping or dropping one shows.
        let path = map(&d.path().join("map.png"), (16, 12), |x, y| [(x * 17) as u8, (255 - y * 20) as u8, 0]);
        let (mut s, id) = document();
        let plain = pixels(&s);
        s.execute(DISPLACE, json!({"layer": id.0, "mapPath": path, "horizontal": 25, "vertical": -10, "fit": fit, "undefinedAreas": undefined})).unwrap();
        let displaced = pixels(&s);
        assert_ne!(displaced, plain, "the map moves the pixels");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(re_rendered(&mut s), displaced, "the filter no longer needs the file");

        let psd = d.path().join("saved.psd").to_string_lossy().into_owned();
        let saved = s.execute("file.saveACopy", json!({"path": psd})).unwrap();
        assert_eq!(saved["warnings"], json!([]), "nothing is dropped");
        let before = filter(&s).params;
        let reopened = photocraft_io::import("saved.psd", &std::fs::read(&psd).unwrap()).unwrap();
        assert_eq!(reopened.warnings, Vec::<String>::new());
        s.add_document(reopened.document, Some(psd));
        let after = filter(&s);
        assert_eq!(after.command, DISPLACE);
        for (key, value) in [("horizontal", json!(25.0)), ("vertical", json!(-10.0)), ("fit", json!(fit)), ("undefinedAreas", json!(undefined))] {
            assert_eq!(after.params[key], value, "{key}");
        }
        assert_eq!(displace_embedded_map(&after.params), displace_embedded_map(&before), "the same map");
        assert_eq!(pixels(&s), displaced, "the reopened layer looks the same");
        assert_eq!(re_rendered(&mut s), displaced, "and renders the same");
    }
}

#[test]
fn a_filter_whose_map_file_is_gone_can_be_edited_and_undone() {
    let d = tempfile::tempdir().unwrap();
    let path = map(&d.path().join("map.png"), (8, 8), |_, _| [255, 128, 0]);
    let (mut s, _) = document();
    let plain = pixels(&s);
    let steps = past(&s);
    s.execute(DISPLACE, json!({"mapPath": path, "horizontal": 10, "vertical": 0})).unwrap();
    assert_eq!(past(&s), steps + 1);
    std::fs::remove_file(&path).unwrap();
    let (first, at_ten) = (filter(&s), pixels(&s));
    s.execute(SET, json!({"params": {"horizontal": 20}})).unwrap();
    let at_twenty = pixels(&s);
    assert!(at_twenty != at_ten && at_twenty != plain, "the new scale displaces further");
    assert_eq!(displace_embedded_map(&filter(&s).params), displace_embedded_map(&first.params), "the map stays");
    s.undo();
    assert_eq!((filter(&s), pixels(&s)), (first, at_ten));
    s.redo();
    assert_eq!(pixels(&s), at_twenty);
    s.undo();
    s.undo();
    assert_eq!(pixels(&s), plain, "undoing the filter removes it");
}

#[test]
fn a_new_map_replaces_the_embedded_one_and_an_unreadable_one_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let right = map(&d.path().join("right.png"), (8, 8), |_, _| [255, 128, 0]);
    let left = map(&d.path().join("left.png"), (8, 8), |_, _| [0, 128, 0]);
    let (mut s, _) = document();
    s.active_mut().unwrap().path = Some(d.path().join("doc.pcraft").to_string_lossy().into_owned());
    s.execute(DISPLACE, json!({"mapPath": right, "horizontal": 10, "vertical": 0})).unwrap();
    let (first, before, steps) = (filter(&s), pixels(&s), past(&s));

    let missing = d.path().join("missing.png").to_string_lossy().into_owned();
    let err = s.execute(SET, json!({"params": {"horizontal": 40, "mapPath": missing}})).unwrap_err().to_string();
    assert!(err.contains("displacement map") && err.contains("missing.png"), "{err}");
    assert_eq!((filter(&s), pixels(&s), past(&s)), (first, before.clone(), steps), "the filter is as it was");

    s.execute(SET, json!({"params": {"mapPath": left}})).unwrap();
    let (absolute, moved) = (filter(&s), pixels(&s));
    assert_eq!(past(&s), steps + 1, "one step");
    assert_ne!(moved, before);
    assert!(absolute.params.get("mapPath").is_none(), "embedded, not named: {:?}", absolute.params.get("mapPath"));
    std::fs::rename(&left, d.path().join("near.png")).unwrap();
    assert_eq!(re_rendered(&mut s), moved, "the new map is embedded too");

    // A relative path is taken from the document's folder, as a stored one is.
    s.execute(SET, json!({"params": {"mapPath": right}})).unwrap();
    s.execute(SET, json!({"params": {"mapPath": "near.png"}})).unwrap();
    assert_eq!((filter(&s), pixels(&s)), (absolute, moved));
}

/// The dialog passes every row back, the empty ones too: they are not stored, as PSD can't hold them.
#[test]
fn empty_map_rows_do_not_block_writing_the_filter_to_psd() {
    let d = tempfile::tempdir().unwrap();
    let path = map(&d.path().join("map.png"), (8, 8), |_, _| [255, 128, 0]);
    let (mut s, _) = document();
    s.execute(DISPLACE, json!({"mapPath": path, "horizontal": 10, "vertical": 0})).unwrap();
    s.execute(SET, json!({"params": {"horizontal": 20, "mapPath": "", "mapLayer": null, "mapDocument": -1}})).unwrap();
    let edited = filter(&s);
    assert!(displace_embedded_map(&edited.params).is_some());
    item_for_filter(&edited).unwrap();
}

/// `mapLayer` names a layer of the stored map's file. A new map too large to embed stays a file, which is read without it.
#[test]
fn a_new_linked_map_does_not_keep_the_layer_of_the_old_one() {
    let d = tempfile::tempdir().unwrap();
    let old = map(&d.path().join("old.png"), (8, 8), |_, _| [0, 128, 0]);
    let large = map(&d.path().join("large.png"), (4097, 4097), |_, _| [255, 128, 0]);
    let (mut s, id) = document();
    s.active_mut().unwrap().path = Some(d.path().join("doc.pcraft").to_string_lossy().into_owned());
    store(&mut s, id, stored_path(json!({"horizontal": 10, "vertical": 0, "mapPath": old, "mapLayer": 7})));
    s.execute(SET, json!({"params": {"mapPath": large}})).unwrap();
    let params = filter(&s).params;
    assert_eq!((params["mapPath"].as_str(), params.get("mapLayer")), (Some(large.as_str()), None));
}

/// A `filterFX` item as Photoshop writes a Displace that names its map (`DspF`) without embedding it.
fn path_only_item(path: &str) -> Descriptor {
    let units: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut pth = b"txtu".to_vec();
    pth.extend((12 + 2 * units.len() as u32).to_le_bytes());
    pth.extend((units.len() as u32).to_le_bytes());
    pth.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    let e = |t: &str, v: &str| D::Enumerated { type_id: Id::new(t), value: Id::new(v) };
    let displace = Descriptor::new("Dspl")
        .with("HrzS", D::Integer(10))
        .with("VrtS", D::Integer(0))
        .with("DspM", e("DspM", "StrF"))
        .with("UndA", e("UndA", "RptE"))
        .with("DspF", D::Path(pth));
    Descriptor::new("filterFX")
        .with("Nm  ", D::Text(UnicodeString::new_nul("Displace...")))
        .with("enab", D::Boolean(true))
        .with("hasoptions", D::Boolean(true))
        .with("Fltr", D::Descriptor(displace))
        .with("filterID", D::Integer(i32::from_be_bytes(*b"Dspl")))
}

#[test]
fn a_document_that_names_only_the_path_keeps_reading_the_file() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("map.png");
    let path = map(&file, (8, 8), |_, _| [255, 128, 0]);
    for from_psd in [false, true] {
        map(&file, (8, 8), |_, _| [255, 128, 0]);
        let (mut s, id) = document();
        let plain = pixels(&s);
        let stored = if from_psd { filter_from_item(&path_only_item(&path)) } else { stored_path(json!({"mapPath": path, "horizontal": 10, "vertical": 0})) };
        assert_eq!(stored.params["mapPath"], json!(path));
        store(&mut s, id, stored);
        let right = pixels(&s);
        assert_ne!(right, plain, "psd {from_psd}: the file is read");

        // The filter's dialog passes every setting back: the path, and the "None" (-1) of its
        // document picker, which is not kept because a PSD has no place for it.
        s.execute(SET, json!({"params": {"horizontal": 20, "vertical": 0, "mapPath": path, "mapDocument": -1}})).unwrap();
        let edited = filter(&s);
        assert_eq!(edited.params["mapPath"], json!(path));
        assert!(edited.params.get("mapDocument").is_none(), "psd {from_psd}: \"None\" is not stored");
        assert!(displace_embedded_map(&edited.params).is_none(), "psd {from_psd}: still a path");
        assert_ne!(pixels(&s), right, "psd {from_psd}: the new scale applies");
        assert_eq!(item_for_filter(&edited).is_ok(), from_psd, "a filter a PSD can hold stays one");

        // The file still decides, and without it the layer shows unfiltered, with no error.
        map(&file, (8, 8), |_, _| [0, 128, 0]);
        s.execute(SET, json!({"params": {"horizontal": 12}})).unwrap();
        let (mut applied, _) = document();
        applied.execute(DISPLACE, json!({"mapPath": path, "horizontal": 12, "vertical": 0})).unwrap();
        assert_eq!(pixels(&s), pixels(&applied), "psd {from_psd}: the changed file is read");
        std::fs::remove_file(&file).unwrap();
        s.execute(SET, json!({"params": {"horizontal": 15, "mapPath": path}})).unwrap();
        assert_eq!(pixels(&s), plain, "psd {from_psd}");
        assert_eq!(filter(&s).params["mapPath"], json!(path));
    }
}

/// `embedMap` says the path was picked again, not passed back: the file is embedded, from where a
/// document may name it.
#[test]
fn a_linked_map_picked_again_is_embedded() {
    let d = tempfile::tempdir().unwrap();
    let path = map(&d.path().join("map.png"), (8, 8), |_, _| [255, 128, 0]);
    let (mut s, id) = document();
    let edit = |path: &str| json!({"params": {"mapPath": path, "mapDocument": -1}, "embedMap": true});
    let refused = refused_alias(&path);
    store(&mut s, id, stored_path(json!({"mapPath": refused, "horizontal": 10, "vertical": 0})));
    let err = s.execute(SET, edit(&refused)).unwrap_err().to_string();
    assert!(err.contains("is not opened"), "{err}");
    store(&mut s, id, stored_path(json!({"mapPath": path, "horizontal": 10, "vertical": 0})));
    let linked = pixels(&s);
    s.execute(SET, edit(&path)).unwrap();
    assert!(filter(&s).params.get("mapPath").is_none() && displace_embedded_map(&filter(&s).params).is_some());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(re_rendered(&mut s), linked, "the same map, without its file");
}

/// A map with more than the 4096×4096 pixels a filter may embed.
fn large_map(path: &Path) -> String {
    let image = photocraft_codecs::Image::from_u8(4096, 4097, photocraft_codecs::ChannelLayout::Gray, vec![255; 4096 * 4097]).unwrap();
    std::fs::write(path, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// The filter reads a file too large to embed again on each render, and the reply says so.
#[test]
fn a_map_file_too_large_to_embed_stays_linked_with_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let small = map(&d.path().join("small.png"), (8, 8), |_, _| [0, 128, 0]);
    let large = large_map(&d.path().join("large.png"));
    let linked = |s: &Session, reply: &Value, path: &str| {
        let params = filter(s).params;
        assert_eq!(params["mapPath"], json!(path));
        assert!(displace_embedded_map(&params).is_none(), "no embedded map is left");
        let warnings = reply["warnings"].as_array().unwrap_or_else(|| panic!("a warning: {reply}"));
        assert!(warnings.len() == 1 && warnings[0].as_str().is_some_and(|w| w.contains("stays linked to its file") && w.contains(path)), "{warnings:?}");
    };
    let (mut s, id) = document();
    let plain = pixels(&s);
    let reply = s.execute(DISPLACE, json!({"layer": id.0, "mapPath": large, "horizontal": 10, "vertical": 0})).unwrap();
    linked(&s, &reply, &large);
    let displaced = pixels(&s);
    assert_ne!(displaced, plain, "the map moves the pixels");
    assert_eq!(re_rendered(&mut s), displaced);

    // Set through the filter's edit, it takes the place of the embedded map.
    let (mut s, id) = document();
    s.active_mut().unwrap().path = Some(d.path().join("doc.pcraft").to_string_lossy().into_owned());
    let reply = s.execute(DISPLACE, json!({"layer": id.0, "mapPath": small, "horizontal": 10, "vertical": 0})).unwrap();
    assert!(reply.get("warnings").is_none(), "{reply}");
    for path in [large.as_str(), "large.png"] {
        let reply = s.execute(SET, json!({"params": {"mapPath": path}})).unwrap();
        linked(&s, &reply, path);
        assert_eq!(re_rendered(&mut s), displaced, "{path}");
    }
    // Another setting keeps the file, and doesn't warn again.
    let reply = s.execute(SET, json!({"params": {"horizontal": 20, "mapPath": "large.png", "mapDocument": -1}})).unwrap();
    assert!(reply.get("warnings").is_none(), "{reply}");
    assert_eq!(filter(&s).params["mapPath"], json!("large.png"));
    assert_ne!(pixels(&s), displaced);
    // A small map is embedded again.
    s.execute(SET, json!({"params": {"mapPath": small}})).unwrap();
    assert!(filter(&s).params.get("mapPath").is_none() && displace_embedded_map(&filter(&s).params).is_some());
}

/// Neither an open document nor a path a document may not name could be read again on a render.
#[test]
fn a_map_too_large_to_embed_that_no_path_can_stand_for_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let small = map(&d.path().join("small.png"), (8, 8), |_, _| [255, 128, 0]);
    let large = large_map(&d.path().join("large.png"));
    let alias = refused_alias(&large);
    assert!(std::fs::metadata(&alias).is_ok(), "readable, but refused");
    let mut s = crate::session();
    s.add_document(photocraft_io::import("large.png", &std::fs::read(&large).unwrap()).unwrap().document, None);
    let id = add_document(&mut s);
    let refused = |s: &mut Session, command: &str, params: Value, why: &str| {
        let (doc, steps) = (s.active().unwrap().doc.clone(), past(s));
        let err = s.execute(command, params).unwrap_err().to_string();
        assert!(err.contains(why), "{err}");
        assert_eq!((s.active().unwrap().doc.as_ref(), past(s)), (doc.as_ref(), steps), "nothing changes");
    };
    refused(&mut s, DISPLACE, json!({"layer": id.0, "mapDocument": 0}), "too large to keep");
    // A small map there is not read either.
    for path in [&alias, &refused_alias(&small)] {
        refused(&mut s, DISPLACE, json!({"layer": id.0, "mapPath": path}), "is not opened");
    }
    for stored in [false, true] {
        if stored {
            store(&mut s, id, stored_path(json!({"mapPath": small, "horizontal": 10, "vertical": 0})));
        } else {
            s.execute(DISPLACE, json!({"layer": id.0, "mapPath": small})).unwrap();
        }
        // The dialog passes a stored path back next to the picked document: it isn't that map's file.
        let path = if stored { small.as_str() } else { "" };
        refused(&mut s, SET, json!({"params": {"mapDocument": 0, "mapPath": path}}), "too large to keep");
        refused(&mut s, SET, json!({"params": {"mapPath": alias}}), "is not opened");
    }
}

/// An action keeps the stored path a dialog passed back, so played on another document it names a
/// file no one picked: it is followed only where a document's own path is.
#[test]
fn a_recorded_edit_does_not_open_another_documents_refused_path() {
    let d = tempfile::tempdir().unwrap();
    let right = map(&d.path().join("right.png"), (8, 8), |_, _| [255, 128, 0]);
    let left = refused_alias(&map(&d.path().join("left.png"), (8, 8), |_, _| [0, 128, 0]));
    let (mut s, id) = document();
    store(&mut s, id, stored_path(json!({"mapPath": left, "horizontal": 10, "vertical": 0})));
    s.execute("actions.record", json!({"name": "Edit Displace"})).unwrap();
    s.execute(SET, json!({"index": 0, "params": {"horizontal": 20, "mapPath": left}})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let action = s.actions().list.actions().iter().find(|a| a.name == "Edit Displace").unwrap().clone();
    assert_eq!(action.steps[0].params["params"]["mapPath"], json!(left), "the step names the file");

    add_document(&mut s);
    s.execute(DISPLACE, json!({"mapPath": right, "horizontal": 10, "vertical": 0})).unwrap();
    let (before, shown) = (filter(&s), pixels(&s));
    let played = format!("{:?}", s.execute("actions.play", json!({"action": "Edit Displace"})));
    assert!(played.contains("is not opened"), "{played}");
    assert_eq!((filter(&s), pixels(&s)), (before, shown), "the filter keeps its map");
}

/// Playing the recorded steps embeds the same maps as running the commands.
#[test]
fn played_steps_embed_the_map_too() {
    let d = tempfile::tempdir().unwrap();
    let right = map(&d.path().join("right.png"), (8, 8), |_, _| [255, 128, 0]);
    let left = map(&d.path().join("left.png"), (8, 8), |_, _| [0, 128, 0]);
    let steps = [(DISPLACE, json!({"mapPath": right, "horizontal": 10, "vertical": 0})), (SET, json!({"index": 0, "params": {"mapPath": left}}))];
    let (mut run, _) = document();
    for (command, params) in &steps {
        run.execute(command, params.clone()).unwrap();
    }
    let (mut played, _) = document();
    let steps = steps.into_iter().map(|(command, params)| ActionStep::new(command, params)).collect();
    played.actions_mut().list.push(Action::new("Displace", steps)).unwrap();
    let result = played.execute("actions.play", json!({"action": "Displace"})).unwrap();
    assert!(result.get("failed").is_none_or(Value::is_null), "{result}");
    assert!(displace_embedded_map(&filter(&played).params).is_some());
    assert_eq!((filter(&played).params, pixels(&played)), (filter(&run).params, pixels(&run)));
}

fn deny_map_files(id: &str, params: &Value) -> crate::Result<()> {
    if id == DISPLACE && params.get("mapPath").is_some() { Err(crate::EngineError::Other("map files are denied".into())) } else { Ok(()) }
}

/// The gate answers before the file is looked at: a missing file gets the denial, not a read error.
#[test]
fn a_denied_map_is_not_read() {
    let d = tempfile::tempdir().unwrap();
    let path = map(&d.path().join("map.png"), (8, 8), |_, _| [255, 128, 0]);
    let (mut s, _) = document();
    s.execute(DISPLACE, json!({"mapPath": path, "horizontal": 10, "vertical": 0})).unwrap();
    let before = s.active().unwrap().doc.clone();
    s.authorize = Some(deny_map_files);
    for file in ["map.png", "missing.png"] {
        let edit = json!({"params": {"mapPath": d.path().join(file).to_string_lossy()}});
        let err = s.execute(SET, edit).unwrap_err().to_string();
        assert!(err.contains("map files are denied"), "{file}: {err}");
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
    }
    // The embedded map needs no file, so its other settings stay editable.
    s.execute(SET, json!({"params": {"horizontal": 20}})).unwrap();
}

/// A path to local file `p` that the resolver refuses as a network or device path but the OS opens:
/// a place that skipped the resolver would read the file.
fn refused_alias(p: &str) -> String {
    if cfg!(windows) { format!(r"\\.\{p}") } else { format!("/{p}") }
}

/// A crafted document can store both an embedded map and a path. An edit that passes the path back
/// names no new map: the stored path is not opened, whether its file is there or not.
#[test]
fn a_stored_path_next_to_an_embedded_map_is_never_opened() {
    let d = tempfile::tempdir().unwrap();
    let right = map(&d.path().join("right.png"), (8, 8), |_, _| [255, 128, 0]);
    let left = map(&d.path().join("left.png"), (8, 8), |_, _| [0, 128, 0]);
    let there = refused_alias(&left);
    assert!(std::fs::read(&there).is_ok() && crate::doc_path::resolve_in(&there, None).is_err(), "readable, but refused");
    let (mut s, id) = document();
    s.execute(DISPLACE, json!({"mapPath": right, "horizontal": 10, "vertical": 0})).unwrap();
    let own = filter(&s);
    let embedded = displace_embedded_map(&own.params);
    s.execute(SET, json!({"params": {"horizontal": 20}})).unwrap();
    let at_twenty = pixels(&s);
    for path in [there, refused_alias(&d.path().join("missing.png").to_string_lossy())] {
        for replace in [false, true] {
            let mut crafted = own.clone();
            crafted.params["mapPath"] = json!(path);
            store(&mut s, id, crafted.clone());
            // `replace` passes the whole filter back, the embedded map included.
            let mut edit = if replace { crafted.params } else { json!({"mapPath": path}) };
            edit["horizontal"] = json!(20);
            edit["mapDocument"] = json!(-1);
            s.execute(SET, json!({"params": edit, "replace": replace})).unwrap();
            assert_eq!(displace_embedded_map(&filter(&s).params), embedded, "{path}: the map stays");
            assert_eq!(pixels(&s), at_twenty, "{path}: the new scale applies to it");
        }
    }
}

/// The dialog passes the stored path back also when an open document is picked as the map: the
/// document is the new map, and the path is not opened.
#[test]
fn a_document_picked_over_a_stored_path_is_the_new_map() {
    let d = tempfile::tempdir().unwrap();
    let right = map(&d.path().join("right.png"), (8, 8), |_, _| [255, 128, 0]);
    let stored = refused_alias(&d.path().join("missing.png").to_string_lossy());
    for embedded in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": "black"})).unwrap();
        let id = add_document(&mut s);
        s.execute(DISPLACE, json!({"mapDocument": 0, "horizontal": 10, "vertical": 0})).unwrap();
        let expected = displace_embedded_map(&filter(&s).params);
        s.undo();
        let mut crafted = stored_path(json!({"horizontal": 10, "vertical": 0}));
        if embedded {
            s.execute(DISPLACE, json!({"mapPath": right, "horizontal": 10, "vertical": 0})).unwrap();
            crafted = filter(&s);
        }
        crafted.params["mapPath"] = json!(stored);
        store(&mut s, id, crafted);
        s.execute(SET, json!({"params": {"mapPath": stored, "mapDocument": 0}})).unwrap();
        let params = filter(&s).params;
        assert_eq!(displace_embedded_map(&params), expected, "embedded {embedded}");
        assert!(params.get("mapPath").is_none() && params.get("mapDocument").is_none(), "embedded {embedded}: only the map is kept");
        // A document that isn't open is the error, not the path.
        let err = s.execute(SET, json!({"params": {"mapPath": "", "mapDocument": 9}})).unwrap_err().to_string();
        assert!(err.contains("document not found"), "{err}");
    }
}
