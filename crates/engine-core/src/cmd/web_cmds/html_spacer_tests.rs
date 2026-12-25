//! #28224: the page of Save for Web has spacer images only where its table needs them.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;

/// The page and the names of the other files of a 200 x 150 px document with these slices.
fn export(slices: &[Value], params: Value) -> (String, Vec<String>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150, "background": "#336699"})).unwrap();
    for slice in slices {
        s.execute("slice.new", slice.clone()).unwrap();
    }
    let mut all = json!({"format": "gif", "dir": "out", "html": true});
    all.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    let mut files = BTreeMap::new();
    let reply = save_for_web_with_writer(&mut s, &all, &mut |path, bytes| {
        files.insert(path.to_string(), bytes.to_vec());
        Ok(())
    })
    .unwrap();
    let page = files.remove(reply["html"].as_str().unwrap()).unwrap();
    (String::from_utf8(page).unwrap(), files.into_keys().collect())
}

#[test]
fn a_grid_whose_images_hold_every_column_and_row_has_none() {
    let (page, files) = export(&[json!({"rect": [50, 25, 100, 100]})], json!({}));
    assert_eq!((page.matches("<tr>").count(), page.matches("<td").count(), files.len()), (3, 5, 5), "{page}");
    assert_eq!((page.matches("colspan=\"3\"").count(), page.matches("rowspan=\"2\"").count()), (1, 2));
    assert!(!page.contains("spacer") && !files.iter().any(|f| f.contains("spacer")), "{files:?}");
}

#[test]
fn a_slice_named_spacer_keeps_its_name_on_a_page_without_spacers() {
    let (page, files) = export(&[json!({"rect": [50, 25, 100, 100], "name": "spacer"})], json!({}));
    assert!(page.contains("/spacer.gif") && files.iter().any(|f| f.ends_with("/spacer.gif")), "{files:?}");
}

/// The second slice crosses the edge between two columns, and nothing else is as wide as the column between them.
#[test]
fn a_column_or_row_without_an_image_of_its_own_size_keeps_them() {
    let across = [json!({"rect": [0, 0, 80, 75]}), json!({"rect": [80, 0, 120, 75]}), json!({"rect": [0, 75, 120, 75]}), json!({"rect": [120, 75, 80, 75]})];
    let turned = [json!({"rect": [0, 0, 100, 60]}), json!({"rect": [0, 60, 100, 90]}), json!({"rect": [100, 0, 100, 90]}), json!({"rect": [100, 90, 100, 60]})];
    for slices in [across, turned] {
        let (page, files) = export(&slices, json!({}));
        assert_eq!(page.matches("spacer.gif").count(), 3 + 2, "one in each row and one in each column: {page}");
        assert_eq!(files.iter().filter(|f| f.ends_with("spacer.gif")).count(), 1, "{files:?}");
    }
}

/// Text cells and slices that are not exported were not measured: their pages stay as they were.
#[test]
fn a_page_with_a_cell_without_an_image_keeps_them() {
    let square = json!({"rect": [50, 25, 100, 100]});
    let text = json!({"rect": [50, 25, 100, 100], "kind": "noImage", "cellText": "Hello"});
    for (slices, params) in [(vec![text], json!({})), (vec![square], json!({"slices": "user"}))] {
        let (page, files) = export(&slices, params.clone());
        assert!(page.contains("spacer.gif") && files.iter().any(|f| f.ends_with("spacer.gif")), "{params}: {page}");
    }
}
