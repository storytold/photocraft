//! #14808: Layer › Export As with several files to write asks for a folder and writes one
//! `<layer name>.<ext>` per layer there: illegal characters become `_`, equal names are numbered
//! from the upper layer down, existing files are replaced (a planted link too, never followed).
//! One file keeps the save dialog with the layer's name.

use super::*;
use photocraft_doc::{Color, Size};

fn named(name: &str) -> Document {
    Document::with_background(name, Size::new(4, 4), ColorMode::Rgb, photocraft_doc::SampleType::U8, Color::WHITE)
}

#[test]
fn names_keep_spaces_replace_illegal_characters_and_number_duplicates_downwards() {
    assert_eq!(layer_file_stem("a/b:c*?"), "a_b_c__");
    assert_eq!(layer_file_stem("Artboard 1"), "Artboard 1");
    assert_eq!(layer_file_stem(r#"q<u>o"t|e\s"#), "q_u_o_t_e_s");
    // Bottom to top: three `Dup`s under `Top`. The upper `Dup` keeps the name.
    let docs = [named("Dup"), named("Dup"), named("Dup"), named("Top")];
    assert_eq!(layer_file_names(&docs, "png"), ["Dup-2.png", "Dup-1.png", "Dup.png", "Top.png"]);
    // Names that differ only in case are one file on a case-insensitive destination: the upper layer
    // keeps its name, the lower one is numbered.
    let docs = [named("Logo"), named("logo")];
    assert_eq!(layer_file_names(&docs, "png"), ["Logo-1.png", "logo.png"]);
    let docs = [named("logo"), named("LOGO"), named("Logo")];
    assert_eq!(layer_file_names(&docs, "png"), ["logo-2.png", "LOGO-1.png", "Logo.png"]);
    // Windows folds names by upper-casing: a final sigma and a sigma are one file there.
    let docs = [named("ς"), named("σ")];
    assert_eq!(layer_file_names(&docs, "png"), ["ς-1.png", "σ.png"]);
    // `K` and the Kelvin sign are one name on a volume that normalises (APFS); upper-casing alone keeps them apart.
    let docs = [named("K"), named("\u{212A}")];
    assert_eq!(layer_file_names(&docs, "png"), ["K-1.png", "\u{212A}.png"]);
    // A layer already called `Dup-1` keeps its name; the numbering skips it.
    let docs = [named("Dup"), named("Dup-1"), named("Dup")];
    assert_eq!(layer_file_names(&docs, "jpg"), ["Dup-2.jpg", "Dup-1.jpg", "Dup.jpg"]);
}

#[test]
fn repeated_layers_probe_each_numbered_candidate_only_once() {
    let docs = vec![named("Dup"); 1024];
    let mut probes = 0;
    let names = layer_file_names_with(&docs, "png", |stem, ext, number| {
        probes += 1;
        generated_export_name(stem, ext, number)
    });
    assert_eq!(probes, docs.len() * 2 - 1, "one plain probe per layer and one per numbered file");
    for (i, name) in names.iter().rev().enumerate() {
        assert_eq!(*name, if i == 0 { "Dup.png".to_owned() } else { format!("Dup-{i}.png") });
    }
}

#[test]
fn distinct_long_stems_share_numbered_probes_after_truncation() {
    let prefix = "é".repeat(100);
    let docs: Vec<_> = (0..1024).map(|i| named(&format!("{prefix}{i}"))).collect();
    let mut probes = 0;
    let names = layer_file_names_with(&docs, "png", |stem, ext, number| {
        probes += 1;
        generated_export_name(stem, ext, number)
    });
    assert_eq!(probes, docs.len() * 2 - 1);
    for (i, name) in names.iter().rev().enumerate() {
        assert_eq!(*name, generated_export_name(&prefix, "png", (i > 0).then_some(i as u64)));
    }
}

#[test]
fn distinct_stems_share_probes_when_wider_suffixes_drop_their_last_character() {
    let prefix = "x".repeat(191);
    let groups = 128;
    let mut docs = vec![named(&format!("{prefix}-10"))];
    let mut expected = vec![format!("{prefix}-10.png")];
    for i in 0..groups {
        let tail = char::from_u32(0x4e00 + i).unwrap();
        let stem = format!("{prefix}{tail}");
        docs.extend((0..11).map(|_| named(&stem)));
        expected.push(format!("{stem}.png"));
        expected.extend((1..10).map(|n| format!("{stem}-{n}.png")));
        expected.push(format!("{prefix}-{}.png", 11 + i));
    }
    docs.reverse();
    expected.reverse();

    let mut probes = 0;
    let names = layer_file_names_with(&docs, "png", |stem, ext, number| {
        probes += 1;
        generated_export_name(stem, ext, number)
    });
    assert_eq!(names, expected);
    // Every layer gets a plain probe, ten per group also need a suffix, and literal -10 is tried once.
    assert_eq!(probes, docs.len() + 10 * groups as usize + 1);
}

#[test]
fn ascii_case_variants_share_probes_and_keep_their_spelling() {
    let docs: Vec<_> = (0..1024)
        .map(|mask| {
            let spelling: String = b"exportname"
                .iter()
                .enumerate()
                .map(|(bit, &byte)| char::from(if mask & (1 << bit) == 0 { byte } else { byte.to_ascii_uppercase() }))
                .collect();
            named(&spelling)
        })
        .collect();
    let mut probes = 0;
    let names = layer_file_names_with(&docs, "png", |stem, ext, number| {
        probes += 1;
        generated_export_name(stem, ext, number)
    });
    assert_eq!(probes, docs.len() * 2 - 1);
    for (i, (name, doc)) in names.iter().zip(&docs).rev().enumerate() {
        assert_eq!(*name, if i == 0 { format!("{}.png", doc.name) } else { format!("{}-{i}.png", doc.name) });
    }
}

#[test]
fn canonically_equivalent_short_stems_share_numbered_probes() {
    let docs: Vec<_> = (0..1024)
        .map(|mask| {
            let spelling: String = (0..10).map(|bit| if mask & (1 << bit) == 0 { "é" } else { "e\u{301}" }).collect();
            named(&spelling)
        })
        .collect();
    let mut probes = 0;
    let names = layer_file_names_with(&docs, "png", |stem, ext, number| {
        probes += 1;
        generated_export_name(stem, ext, number)
    });
    assert_eq!(probes, docs.len() * 2 - 1);
    for (i, (doc, name)) in docs.iter().zip(names).rev().enumerate() {
        assert_eq!(name, generated_export_name(&doc.name, "png", (i > 0).then_some(i as u64)));
    }
}

#[test]
fn remembered_suffixes_keep_the_first_available_name_across_literal_gaps_and_aliases() {
    // Top first. The slash and colon produce the same stem; literals take 1 and 3, then 5 after 2 was chosen.
    let layers = ["a/b", "A_B-1", "a_b-3", "a:b", "a_b-5", "a/b", "a:b", "CON", "CON_", "CON", "...", "layer", " . ", "ς", "σ", "ς", "K", "K", "K"];
    let mut docs: Vec<_> = layers.into_iter().map(named).collect();
    // At two digits a 193-byte cut keeps the composed é but separates the combining mark from e.
    let prefix = "x".repeat(191);
    let composed = named(&format!("{prefix}é"));
    docs.extend(vec![composed; 12]);
    docs.push(named(&format!("{prefix}e\u{301}")));
    docs.reverse();

    // The original first-free search, restarting at 1 for each layer.
    let mut used = std::collections::HashSet::new();
    let mut expected = Vec::new();
    for doc in docs.iter().rev() {
        let stem = layer_file_stem(&doc.name);
        let mut name = generated_export_name(&stem, "png", None);
        let mut n = 1;
        while export_name_keys(&name).iter().any(|key| used.contains(key)) {
            name = generated_export_name(&stem, "png", Some(n));
            n += 1;
        }
        used.extend(export_name_keys(&name));
        expected.push(name);
    }
    expected.reverse();
    let names = layer_file_names(&docs, "png");
    assert_eq!(names, expected);
    assert_eq!(&names[names.len() - 7..], ["a_b-6.png", "a_b-4.png", "a_b-5.png", "a_b-2.png", "a_b-3.png", "A_B-1.png", "a_b.png"]);
    assert_eq!(names[0], format!("{prefix}e-10.png"));
}

#[test]
fn equivalent_unicode_layer_names_are_numbered_without_changing_their_spelling() {
    let docs = [named("Café"), named("Cafe\u{301}"), named("CAFE\u{301}-1"), named("Cafè")];
    assert_eq!(layer_file_names(&docs, "png"), ["Café-2.png", "Cafe\u{301}.png", "CAFE\u{301}-1.png", "Cafè.png"]);

    let long = "界".repeat(70);
    let docs = [named(&format!("{long}a")), named(&format!("{long}b"))];
    assert_eq!(layer_file_names(&docs, "jpg"), [format!("{}-1.jpg", "界".repeat(64)), format!("{}.jpg", "界".repeat(65))]);
}

/// A planted link at the destination: the test needs Unix symlinks, and so do its helpers.
#[cfg(unix)]
mod planted_link {
    use super::*;
    use craft::host::{Picked, ScriptedFiles};
    use std::{cell::RefCell, rc::Rc};

    type Written = Rc<RefCell<Vec<String>>>;

    /// A document with filled layers `a/b:c*?`, `Dup` and `Dup` (bottom to top), plus an empty layer. Its file dialogs
    /// stay open until the test answers them.
    fn app() -> (Box<PhotocraftApp>, Vec<LayerId>, LayerId, Written, Arc<ScriptedFiles>) {
        let written = Written::default();
        let capture = written.clone();
        let files = Arc::new(ScriptedFiles::held());
        let services = crate::Services {
            files: Some(files.clone()),
            export: Some(Box::new(|doc, path, settings| {
                photocraft_io::export(doc, path, &settings.io_options()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
            })),
            write: Some(Box::new(move |path, _| {
                capture.borrow_mut().push(path.to_string());
                Ok(())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
        app.run("layer.new.layer", json!({"name": "Blank"})).unwrap();
        let empty = app.session.active().unwrap().active_layer.unwrap();
        let mut ids = Vec::new();
        for (name, color) in [("a/b:c*?", "#ff0000"), ("Dup", "#00ff00"), ("Dup", "#0000ff")] {
            app.run("layer.new.layer", json!({"name": name})).unwrap();
            app.run("paint.bucket", json!({"x": 0, "y": 0, "color": color})).unwrap();
            ids.push(app.session.active().unwrap().active_layer.unwrap());
        }
        (app, ids, empty, written, files)
    }

    /// Layer › Export As on `ids` as PNG: Export asks for a destination, which the user answers with `path`. Returns the
    /// destination request.
    fn export_layers_to(app: &mut PhotocraftApp, files: &ScriptedFiles, ids: &[LayerId], path: &std::path::Path) -> craft::host::PickRequest {
        let ctx = app.ctx().clone();
        let id = open_layers(app, ids).unwrap();
        app.framework.dialogs.set_json_field(&ctx, id, "format", json!("png")).unwrap();
        crate::dialogs::confirm(app, &ctx, id).unwrap();
        let request = files.requests().last().cloned().expect("Export asks for a destination");
        files.answer(Picked::Paths(vec![path.to_path_buf()])).expect("the destination dialog is open");
        app.poll_file_dialog();
        // The dialog's next pass takes the answered path and exports.
        crate::dialogs::confirm(app, &ctx, id).unwrap();
        request
    }

    #[test]
    fn quick_export_uses_one_folder_and_names_each_file_after_its_layer() {
        let out = tempfile::tempdir().unwrap();
        let (mut app, ids, _, written, files) = app();
        app.services.write_new = app.services.write.take();
        app.session.restore_layer_selection(Some(ids[0]), &ids, None).unwrap();
        quick_export_selected_layers_png(&mut app).unwrap();
        assert_eq!(files.requests().last().unwrap().kind, craft::host::PickKind::Folder);
        files.answer(Picked::Paths(vec![out.path().to_path_buf()])).unwrap();
        app.poll_file_dialog();
        let written = written.borrow();
        let actual: Vec<_> = written.iter().map(|p| std::path::Path::new(p).file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(actual, ["a_b_c__.png", "Dup-1.png", "Dup.png"]);
    }

    #[test]
    fn a_planted_link_is_replaced_not_followed() {
        let guard = tempfile::tempdir().unwrap();
        let dir = guard.path().to_path_buf();
        let link = dir.join("Dup.png");
        std::os::unix::fs::symlink(dir.join("victim"), &link).unwrap();
        let (mut app, ids, _, written, files) = app();
        export_layers_to(&mut app, &files, &ids, &dir);
        assert!(link.symlink_metadata().is_err(), "the link is gone before the write");
        assert!(written.borrow().contains(&link.to_string_lossy().into_owned()));
        assert!(!dir.join("victim").exists(), "nothing was written through the link");
    }
}
