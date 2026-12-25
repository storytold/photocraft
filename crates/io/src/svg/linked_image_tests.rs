//! #31739: a picture an SVG links to is not loaded, and the open says which one.

const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNg+M8AAAICAQB7CYF4AAAAAElFTkSuQmCC";

/// The warnings about pictures that are left out, when a red 4 x 4 drawing with `images` in it opens.
fn warnings(images: &str) -> Vec<String> {
    let text = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><rect id="r" width="4" height="4" fill="#ff0000"/>{images}</svg>"##
    );
    let mut imported = crate::import("drawing.svg", text.as_bytes()).unwrap();
    assert_eq!(photocraft_compose::flatten(&imported.document).get(3, 3), [1., 0., 0., 1.], "the rest of the drawing opens");
    imported.warnings.retain(|w| w != "SVG: embedded images are pixel layers");
    let (_, rendered) = super::rasterize_bounded_with_warnings(text.as_bytes(), 1., 1_000).unwrap();
    assert_eq!(imported.warnings, rendered, "a smart object drawn again says the same");
    imported.warnings
}

fn image(attributes: &str) -> String {
    format!(r#"<image width="2" height="2" {attributes}/>"#)
}

#[test]
fn linked_pictures_are_named_in_one_short_warning() {
    assert_eq!(warnings(&image(r#"xlink:href="ext.png""#)), ["SVG: 1 linked picture was not loaded, because linked files are not read: ext.png"]);
    // One picture used twice counts once.
    let many = ["../a/one.png", "../a/one.png", "two.jpg", "three.png", "four.png", "five.png"].map(|link| image(&format!(r#"href="{link}""#)));
    let expected = "SVG: 5 linked pictures were not loaded, because linked files are not read: one.png, two.jpg, three.png and 2 more";
    assert_eq!(warnings(&many.concat()), [expected]);
    // No name to show.
    let server = image(r#"href="https://user:secret@example.com/""#);
    assert_eq!(warnings(&server), ["SVG: 1 linked picture was not loaded, because linked files are not read"]);
}

#[test]
fn a_plain_href_counts_before_an_xlink_one() {
    let (data, link) = (format!(r#"href="{PNG}""#), r#"href="photo.png""#);
    for loaded in [format!(r#"{data} xlink:{link}"#), format!(r#"xlink:{link} {data}"#)] {
        assert_eq!(warnings(&image(&loaded)), [""; 0], "the embedded picture loads");
    }
    for linked in [format!(r#"{link} xlink:{data}"#), format!(r#"xlink:{data} {link}"#)] {
        assert!(warnings(&image(&linked)).iter().any(|w| w.ends_with(": photo.png")), "the linked picture is the one meant");
    }
}

#[test]
fn a_name_shows_only_the_file() {
    let name = |link: &str| super::linked_file_name(link);
    for (link, file) in [
        ("https://user:secret@example.com/a/two.jpg?size=2#x", "two.jpg"),
        ("//user:secret@example.com/two.jpg", "two.jpg"),
        ("file:///C:/a/three.png", "three.png"),
        (r"C:\b\three.png", "three.png"),
        ("photo@2x.png", "photo@2x.png"),
        ("a\u{202E}gnp\u{2066}.b\u{2028}\u{200F}\u{AD}\u{200B}\u{2060}\u{FEFF}.png", "agnp.b.png"),
    ] {
        assert_eq!(name(link).as_deref(), Some(file), "{link}");
    }
    assert_eq!(name(&"n".repeat(5_000)), Some(format!("{}…", "n".repeat(60))));
    let logins = ["https://user:secret@host", "https://user:secret@host/", r"https:\\user:secret@host", "https:user:secret@host", "ht\ttps://user:secret@host"];
    let nested = ["https://proxy/https://user:secret@host", "https://host/user:secret@host2", "///user:secret@host", "file:user:secret@host"];
    for link in logins.into_iter().chain(["//user:secret@host", "file://user:secret@host", "?a", "/", "\u{202E}"]).chain(nested) {
        assert_eq!(name(link), None, "{link}");
    }
}

#[test]
fn pictures_that_are_not_linked_files_give_no_such_warning() {
    assert_eq!(warnings(&format!("{}{}", image(""), image(r##"href="#r""##))), [""; 0]);
    let other = r#"<x:image xmlns:x="urn:other" href="a.png"/><image xmlns:x="urn:other" width="2" height="2" x:href="a.png"/>"#;
    assert_eq!(warnings(other), [""; 0], "not an SVG picture, not a link of one");
    let unreadable = warnings(&image(r#"href="data:image/png;base64,A""#));
    assert!(unreadable.len() == 1 && unreadable[0].contains("embedded"), "{unreadable:?}");
}
