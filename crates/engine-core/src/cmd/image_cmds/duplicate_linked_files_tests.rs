//! #32581: a copy made with Image > Duplicate has no file, so a link stored relative to the original's
//! folder must lead to its file by itself.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use photocraft_doc::{LayerContent, LayerId, SmartSource};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::link_watch::LinkWatchExt;

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, rgb.repeat(64)).unwrap();
    photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

/// The path or id each linked smart object of the active document stores, bottom first.
fn links(s: &Session) -> Vec<String> {
    let doc = &s.active().unwrap().doc;
    let link = |content: &LayerContent| match content {
        LayerContent::Smart(sm) => match &sm.source {
            SmartSource::Linked { path } => Some(path.clone()),
            SmartSource::Embedded { .. } => None,
        },
        _ => None,
    };
    doc.walk().iter().filter_map(|(_, _, l)| link(&l.content)).collect()
}

fn set_link(s: &mut Session, layer: LayerId, to: &str) {
    s.edit("link", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(layer).unwrap().content else { panic!("a smart object") };
        sm.source = SmartSource::Linked { path: to.into() };
        Ok(())
    })
    .unwrap();
}

/// A document at `folder/poster.pcraft` that links `art.png` beside it by a relative path.
fn poster(folder: &Path) -> Session {
    std::fs::write(folder.join("art.png"), png([255, 0, 0])).unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("file.placeLinked", json!({"path": folder.join("art.png").to_string_lossy()})).unwrap();
    s.saved_to(folder.join("poster.pcraft").to_string_lossy().into_owned());
    s.execute("layer.smartObjects.relinkToFile", json!({"path": "art.png"})).unwrap();
    assert_eq!(links(&s), ["art.png"]);
    s
}

#[test]
fn a_copy_still_updates_from_a_file_linked_by_a_relative_path() {
    let folder = tempfile::tempdir().unwrap();
    let mut s = poster(folder.path());
    let stamp = s.active().unwrap().doc.metadata.linked_stamps.get("art.png").copied();
    s.execute("image.duplicate", json!({})).unwrap();
    let copy = s.active().unwrap();
    assert!(copy.path.is_none(), "saving the copy cannot overwrite the original");
    let file = folder.path().join("art.png").to_string_lossy().into_owned();
    assert_eq!(links(&s), std::slice::from_ref(&file));
    assert_eq!(copy.doc.metadata.linked_stamps.get(&file).copied(), stamp, "the copy knows which version it shows");

    std::fs::write(folder.path().join("art.png"), png([0, 0, 255])).unwrap();
    s.execute("layer.smartObjects.updateModifiedContent", json!({})).unwrap();
    let shown = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(4, 4, 5, 5)).px[0];
    assert!(shown[2] > 0.9 && shown[0] < 0.1, "the copy shows the changed file: {shown:?}");

    s.set_active(0);
    assert_eq!(links(&s), ["art.png"], "the original keeps its relative link");
}

#[test]
fn a_copy_of_two_links_to_one_file_remembers_the_older_version_read() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("art.png").to_string_lossy().into_owned();
    let (older, newer) = ((90, 1_000), (80, 2_000));
    // Whichever of the two layers, the relative or the absolute link, read the file last.
    for (relative, absolute) in [(older, newer), (newer, older)] {
        let mut s = poster(folder.path());
        s.execute("file.placeLinked", json!({"path": file})).unwrap();
        s.edit("stamps", |doc, _| {
            doc.metadata.linked_stamps.insert("art.png".into(), relative);
            doc.metadata.linked_stamps.insert(file.clone(), absolute);
            Ok(())
        })
        .unwrap();
        s.execute("image.duplicate", json!({})).unwrap();
        assert_eq!(links(&s), [file.clone(), file.clone()]);
        let kept = s.active().unwrap().doc.metadata.linked_stamps.get(&file).copied();
        // The older version is not kept as it was, though the copy does remember that one layer is behind: a record of
        // either version could come to match the file later and hide the layer that read the other.
        assert_eq!(kept, Some(crate::link_watch::MIXED_VERSIONS), "the copy still knows that one of its layers is out of date");
        assert_ne!(kept, Some(older));
        assert_eq!(s.out_of_date_links(), [file.clone()].into());
    }
}

#[test]
fn a_copy_of_two_links_that_read_different_versions_shows_the_file_out_of_date() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("art.png").to_string_lossy().into_owned();
    // The version the other layer read has an older time than the file's, or a newer one (the file was since replaced by
    // a copy that kept an old time), and either the relative or the absolute link is the one that is behind.
    for (earlier, relative_is_behind) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut s = poster(folder.path());
        s.execute("file.placeLinked", json!({"path": file})).unwrap();
        let now = s.active().unwrap().doc.metadata.linked_stamps[&file];
        let other = (now.0, if earlier { now.1 - 1 } else { now.1 + 1 });
        let (relative, absolute) = if relative_is_behind { (other, now) } else { (now, other) };
        s.edit("stamps", |doc, _| {
            doc.metadata.linked_stamps.insert("art.png".into(), relative);
            doc.metadata.linked_stamps.insert(file.clone(), absolute);
            Ok(())
        })
        .unwrap();
        s.execute("image.duplicate", json!({})).unwrap();
        assert_eq!(links(&s), [file.clone(), file.clone()]);
        assert_eq!(s.out_of_date_links(), [file.clone()].into(), "one of the copy's layers is out of date");
    }
}

#[test]
fn a_copy_of_two_versions_stays_out_of_date_when_the_file_comes_to_match_the_newer_one() {
    let folder = tempfile::tempdir().unwrap();
    let art = folder.path().join("art.png");
    let file = art.to_string_lossy().into_owned();
    let saved = folder.path().join("copy.pcraft");
    let mut s = poster(folder.path());
    s.execute("file.placeLinked", json!({"path": file})).unwrap();
    let now = s.active().unwrap().doc.metadata.linked_stamps[&file];
    // One layer read the file as it is, the other a version five seconds later.
    let later = Duration::from_secs(5);
    let newer = (now.0, now.1 + later.as_nanos());
    s.edit("stamps", |doc, _| {
        doc.metadata.linked_stamps.insert("art.png".into(), now);
        doc.metadata.linked_stamps.insert(file.clone(), newer);
        Ok(())
    })
    .unwrap();
    s.execute("image.duplicate", json!({})).unwrap();
    s.execute("file.saveACopy", json!({"path": saved.to_string_lossy()})).unwrap();
    s.close(1);
    // The newer version is back before the copy is opened again.
    let handle = std::fs::File::options().write(true).open(&art).unwrap();
    let modified = handle.metadata().unwrap().modified().unwrap();
    handle.set_modified(modified + later).unwrap();
    drop(handle);
    let bytes = std::fs::read(&saved).unwrap();
    crate::file_cmds::open_bytes_as(&mut s, "copy.pcraft", &bytes, None, Some(saved.to_string_lossy().into_owned())).unwrap();
    assert_eq!(s.out_of_date_links(), [file].into(), "one layer still holds the other version");
}

#[test]
fn a_restricted_copy_does_not_take_a_relative_document_path_from_the_working_directory() {
    let folder = tempfile::tempdir().unwrap();
    let mut s = poster(folder.path());
    // Automation sessions name a document by its path inside their folders.
    s.saved_to("poster.pcraft".into());
    s.authorize = Some(|_, _| Ok(()));
    s.execute("image.duplicate", json!({})).unwrap();
    assert_eq!(links(&s), ["art.png"]);
}

#[test]
fn a_copy_takes_no_version_from_a_path_no_layer_links_any_more() {
    let folder = tempfile::tempdir().unwrap();
    // Placed by its absolute path, whose record stays behind after the relink to the relative one.
    let mut s = poster(folder.path());
    // Long enough for the modification time to move on coarse file systems.
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(folder.path().join("art.png"), png([0, 0, 255])).unwrap();
    s.execute("layer.smartObjects.updateModifiedContent", json!({})).unwrap();
    s.execute("image.duplicate", json!({})).unwrap();
    assert!(s.out_of_date_links().is_empty(), "the copy shows the file as it is now");
}

/// A smart object as a PSD import leaves it when the file has no record in the linked-layer blocks (the source is
/// missing, or the block is cut short): linked by the id its own `SoLd` data names.
fn add_placed_without_record(s: &mut Session, id: &str) -> LayerId {
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: id,
        placed: "placed-instance",
        transform: photocraft_geom::Affine::IDENTITY,
        perspective: None,
        size: (8.0, 8.0),
        dpi: 72.0,
        page: None,
        warp: None,
        filter_fx: None,
    };
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut Vec::new());
    let mut sm = photocraft_doc::SmartObject::new(SmartSource::Linked { path: id.into() }, photocraft_geom::Affine::IDENTITY, None);
    sm.psd_raw = Some(Arc::new(sold));
    let layer = photocraft_doc::Layer::new("Missing source", LayerContent::Smart(sm));
    let layer_id = layer.id;
    s.edit("placed", |doc, _| {
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    layer_id
}

/// The ids the smart objects of a PSD export of the active document are placed from.
fn exported_ids(s: &Session) -> Vec<String> {
    let exported = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap();
    let psd = craft_psd::PsdFile::from_bytes(&exported.bytes).unwrap();
    let blocks = psd.layers().iter().filter_map(|rec| rec.block(b"SoLd").map(|b| b.data.clone()));
    blocks.filter_map(|data| photocraft_io::smart_map::parse_sold(&data)).map(|placed| placed.idnt).collect()
}

#[test]
fn a_copy_keeps_the_id_a_smart_object_without_a_linked_record_is_placed_from() {
    let folder = tempfile::tempdir().unwrap();
    let mut s = poster(folder.path());
    add_placed_without_record(&mut s, "source-not-in-the-psd");
    assert!(exported_ids(&s).contains(&"source-not-in-the-psd".to_string()), "the original keeps its smart object on a PSD round trip");
    s.execute("image.duplicate", json!({})).unwrap();
    assert_eq!(links(&s), [folder.path().join("art.png").to_string_lossy().into_owned(), "source-not-in-the-psd".into()]);
    assert!(exported_ids(&s).contains(&"source-not-in-the-psd".to_string()), "so does the copy");
}

#[test]
fn a_copy_resolves_a_link_that_no_longer_matches_its_placed_id() {
    let folder = tempfile::tempdir().unwrap();
    let mut s = poster(folder.path());
    let layer = add_placed_without_record(&mut s, "source-not-in-the-psd");
    // Relinked to a file beside the original: the id is only where it came from.
    set_link(&mut s, layer, "art.png");
    s.execute("image.duplicate", json!({})).unwrap();
    let file = folder.path().join("art.png").to_string_lossy().into_owned();
    assert_eq!(links(&s), [file.clone(), file]);
}

#[test]
fn a_copy_keeps_links_that_name_no_file_beside_the_original() {
    let folder = tempfile::tempdir().unwrap();
    let mut s = poster(folder.path());
    let layer = s.active().unwrap().active_layer.unwrap();
    // A file a PSD holds itself is linked by its id, and a refused path is not followed.
    let held = photocraft_io::linked::LinkedFile { uuid: "held-by-the-psd".into(), file_name: "art.png".into(), bytes: png([0, 255, 0]) };
    let block = Arc::new(photocraft_io::linked::encode_linked_file(&held));
    s.edit("linked block", |doc, _| {
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", block));
        Ok(())
    })
    .unwrap();
    for stored in ["held-by-the-psd", "https://example.com/art.png"] {
        s.set_active(0);
        set_link(&mut s, layer, stored);
        s.execute("image.duplicate", json!({})).unwrap();
        assert_eq!(links(&s), [stored]);
    }
}
