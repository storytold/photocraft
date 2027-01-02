//! Package also collects the linked files that sit inside embedded smart objects, at any depth, and points the
//! packaged copy's embedded contents at the copies (#14081).

use super::*;
use photocraft_doc::{Affine, Layer, SmartObject, SmartSource};
use std::sync::Arc;

fn temp_dir() -> (tempfile::TempDir, String) {
    let root = tempfile::Builder::new().prefix("photocraft-package-nested-").tempdir().unwrap();
    let path = root.path().to_string_lossy().replace('\\', "/");
    (root, path)
}

/// Writes a 4 x 4 solid PNG as `<dir>/src/<name>` and returns its path.
fn write_link(dir: &str, name: &str) -> String {
    std::fs::create_dir_all(format!("{dir}/src")).unwrap();
    let path = format!("{dir}/src/{name}");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 4, "height": 4, "background": "#cc2222"})).unwrap();
    crate::file_cmds::save_doc(&src.active().unwrap().doc, &path, None).unwrap();
    path
}

/// A document file's bytes whose one smart object is `source`, as the bytes of an embedded smart object.
fn contents_with(source: SmartSource) -> Vec<u8> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "#ffffff"})).unwrap();
    s.edit("Smart object", |doc, active| {
        let layer = Layer::new("Inner", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None)));
        doc.insert_above(*active, layer);
        Ok(())
    })
    .unwrap();
    crate::file_cmds::encode(&s.active().unwrap().doc, "inner.pcraft", None).unwrap().0
}

fn embedded(bytes: Vec<u8>) -> SmartSource {
    SmartSource::Embedded { file_name: "inner.pcraft".into(), bytes: Arc::new(bytes) }
}

/// A 120 x 90 document with `layers` (name, source) as smart objects.
fn session_with(layers: Vec<(&'static str, SmartSource)>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 90, "name": "Nested.psd", "background": "#3366cc"})).unwrap();
    s.edit("Smart objects", |doc, active| {
        let mut above = *active;
        for (name, source) in layers {
            let id = doc.insert_above(above, Layer::new(name, LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None))));
            above = Some(id);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn package(s: &mut Session, dir: &str) -> Value {
    s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap()
}

fn links(r: &Value) -> Vec<String> {
    r["links"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

/// The linked paths found at every depth of `doc`'s embedded smart objects, outermost first.
fn nested_links(doc: &Document) -> Vec<String> {
    let mut found = Vec::new();
    for (_, _, layer) in doc.walk() {
        let LayerContent::Smart(so) = &layer.content else { continue };
        match &so.source {
            SmartSource::Linked { path } => found.push(path.clone()),
            SmartSource::Embedded { file_name, bytes } => {
                if let Ok(inner) = crate::file_cmds::import(file_name, bytes) {
                    found.extend(nested_links(&inner));
                }
            }
        }
    }
    found
}

fn packaged(r: &Value) -> Document {
    let path = r["document"].as_str().unwrap();
    crate::file_cmds::import(path, &std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn package_preserves_the_decoded_layer_name_inside_embedded_contents() {
    let (_root, dir) = temp_dir();
    let path = write_link(&dir, "New Art.png").replace('%', "%25").replace(' ', "%20").replace('#', "%23");
    let link = SmartSource::Linked { path: format!("file:///{}", path.trim_start_matches('/')) };
    let inner = session_with(vec![("New Art", link)]);
    let bytes = crate::file_cmds::encode(&inner.active().unwrap().doc, "inner.pcraft", None).unwrap().0;
    let mut s = session_with(vec![("Outer", embedded(bytes))]);
    let result = package(&mut s, &dir);
    let outer = packaged(&result);
    assert_eq!(links(&result).len(), 1);
    assert_eq!(nested_links(&outer), links(&result));
    let inner = outer
        .walk()
        .into_iter()
        .find_map(|(_, _, l)| {
            let LayerContent::Smart(so) = &l.content else { return None };
            let SmartSource::Embedded { file_name, bytes } = &so.source else { return None };
            Some(crate::file_cmds::import(file_name, bytes).unwrap())
        })
        .unwrap();
    assert!(inner.walk().into_iter().any(|(_, _, l)| l.name == "New Art"));
}

#[test]
fn a_link_inside_an_embedded_smart_object_is_copied_and_repointed() {
    let (_root, dir) = temp_dir();
    let link = write_link(&dir, "link-red.png");
    let mut s = session_with(vec![("Outer", embedded(contents_with(SmartSource::Linked { path: link.clone() })))]);
    let before = (*s.active().unwrap().doc).clone();
    let result = package(&mut s, &dir);
    assert_eq!(result["missing"], json!([]));
    assert_eq!(links(&result).len(), 1, "the nested file is listed with the copies");
    let copy = links(&result)[0].clone();
    assert!(copy.ends_with("Links/link-red.png") && std::path::Path::new(&copy).is_file(), "copied into Links: {copy}");
    assert_eq!(nested_links(&packaged(&result)), vec![copy], "the packaged contents point at the copy");
    assert_eq!(nested_links(&s.active().unwrap().doc), vec![link], "the open document still points at the source");
    assert_eq!(*s.active().unwrap().doc, before, "the open document is unchanged");
}

#[test]
fn links_at_any_depth_are_collected() {
    let (_root, dir) = temp_dir();
    let link = write_link(&dir, "deep.png");
    let two = embedded(contents_with(embedded(contents_with(SmartSource::Linked { path: link }))));
    let mut s = session_with(vec![("Outer", two)]);
    let result = package(&mut s, &dir);
    assert_eq!(links(&result).len(), 1);
    assert_eq!(nested_links(&packaged(&result)), links(&result));
}

#[test]
fn a_file_linked_at_the_top_and_inside_is_copied_once_and_repointed_everywhere() {
    let (_root, dir) = temp_dir();
    let link = write_link(&dir, "shared.png");
    let mut s = session_with(vec![("Top", SmartSource::Linked { path: link.clone() }), ("Outer", embedded(contents_with(SmartSource::Linked { path: link })))]);
    let result = package(&mut s, &dir);
    assert_eq!(links(&result).len(), 1, "copied once");
    let copy = &links(&result)[0];
    let all = nested_links(&packaged(&result));
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|path| path == copy), "every use points at the copy: {all:?}");
}

#[test]
fn contents_that_cannot_be_read_stay_byte_for_byte() {
    let (_root, dir) = temp_dir();
    let junk = vec![0u8, 1, 2, 3, 4, 5];
    let mut s = session_with(vec![("Outer", embedded(junk.clone()))]);
    let result = package(&mut s, &dir);
    assert_eq!(links(&result).len(), 0);
    let kept: Vec<Vec<u8>> = packaged(&result)
        .walk()
        .iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Smart(so) => match &so.source {
                SmartSource::Embedded { bytes, .. } => Some(bytes.to_vec()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(kept, vec![junk]);
}

#[test]
fn contents_nested_past_the_depth_limit_are_left_as_they_are() {
    let (_root, dir) = temp_dir();
    let link = write_link(&dir, "far.png");
    let mut source = SmartSource::Linked { path: link.clone() };
    for _ in 0..20 {
        source = embedded(contents_with(source));
    }
    let mut s = session_with(vec![("Outer", source)]);
    // Neither a panic nor a loop; the file past the limit is not collected.
    let result = package(&mut s, &dir);
    assert_eq!(links(&result).len(), 0);
}
