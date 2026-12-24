//! #28225: the HTML page Save for Web writes is titled after the document, whatever file name is
//! typed; the page's file and the generated image files follow the typed name.

use super::*;

/// The files a sliced HTML export of a document called `name` writes, by path.
fn export(name: &str, params: Value) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.edit("rename", |doc, _| {
        doc.name = name.into();
        Ok(())
    })
    .unwrap();
    s.execute("slice.new", json!({"rect": [0, 0, 64, 24]})).unwrap();
    let mut files = std::collections::BTreeMap::new();
    save_for_web_with_writer(&mut s, &params, &mut |path, bytes| {
        files.insert(path.to_string(), bytes.to_vec());
        Ok(())
    })
    .unwrap();
    files
}

#[test]
fn the_page_is_titled_after_the_document_not_the_typed_file_name() {
    // The last three: characters a file name can't hold, a Windows device name, and no name.
    for (name, title) in [("sfw-test.psd", "sfw-test"), ("a<b>&c.psd", "a_b__c"), ("aux.psd", "aux_"), ("", "Untitled")] {
        let typed = export(name, json!({"path": "out/t-table.html", "dir": "out", "slices": "all", "format": "gif", "html": true}));
        let untyped = export(name, json!({"dir": "out", "format": "gif", "html": true}));
        assert!(typed.contains_key("out/images/t-table_01.gif"), "{name:?}: {:?}", typed.keys());
        for (files, page) in [(&typed, "out/t-table.html".to_string()), (&untyped, format!("out/{title}.html"))] {
            let html = std::str::from_utf8(files.get(&page).unwrap_or_else(|| panic!("{name:?}: no {page} in {:?}", files.keys()))).unwrap();
            assert!(html.contains(&format!("<title>{title}</title>")), "{name:?}, {page}: {html}");
            assert!(html.contains(&format!("<!-- Save for Web Slices ({title}) -->")), "{name:?}, {page}: {html}");
        }
    }
}
