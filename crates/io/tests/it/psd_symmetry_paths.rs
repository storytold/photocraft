//! Painting symmetry paths ⇄ PSD (#17386): the `pths` global block names which saved paths are
//! symmetry paths, their mode and count, and the active one.

use craft_psd::PsdFile;
use craft_psd::descriptor::{Id, UnicodeString, Value, VersionedDescriptor};
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, NamedPath, Path, PathSymmetry, Size, Subpath};
use photocraft_io::*;

/// The `pths` block the reference application wrote for an 800x600 document with the paths
/// "Vertical Symmetry 1" (Vertical, the active symmetry), "Radial Symmetry 1" (Radial, Segment
/// Count 5) and "Plain One" (a plain path): saved by us in the reference application on
/// 2026-12-14 (symmetry menu Vertical, then Radial with OK, a pen path added by script, Make
/// Symmetry Path on Vertical Symmetry 1).
const REFERENCE_PTHS: &[&str] = &[
    "000000100000000100000000000e706174687344617461436c6173730000000200000008706174684c697374566c4c73",
    "000000034f626a630000000100000000000d70617468496e666f436c617373000000020000000f70617468556e69636f",
    "64654e616d6554455854000000140056006500720074006900630061006c002000530079006d006d0065007400720079",
    "002000310000000000117061746853796d6d65747279436c6173734f626a63000000010000000000117061746853796d",
    "6d65747279436c61737300000001000000107061746853796d6d657472794d6f6465656e756d00000014706174685379",
    "6d6d657472794d6f6465456e756d000000197061746853796d6d657472794d6f64654261736963506174684f626a6300",
    "00000100000000000d70617468496e666f436c617373000000020000000f70617468556e69636f64654e616d65544558",
    "540000001200520061006400690061006c002000530079006d006d006500740072007900200031000000000011706174",
    "6853796d6d65747279436c6173734f626a63000000010000000000117061746853796d6d65747279436c617373000000",
    "02000000107061746853796d6d657472794d6f6465656e756d000000147061746853796d6d657472794d6f6465456e75",
    "6d000000167061746853796d6d657472794d6f646552616469616c000000117061746853796d6d65747279436f756e74",
    "6c6f6e67000000054f626a630000000100000000000d70617468496e666f436c617373000000010000000f7061746855",
    "6e69636f64654e616d65544558540000000a0050006c00610069006e0020004f006e0065000000000018706174685379",
    "6d6d6574727953656c6563746564506174686c6f6e6700000000",
];

fn reference_pths() -> Vec<u8> {
    let hex: String = REFERENCE_PTHS.concat();
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

fn doc() -> Document {
    Document::with_background("sym", Size::new(800, 600), ColorMode::Rgb, SampleType::U8, Color::WHITE)
}

fn line(a: (f64, f64), b: (f64, f64)) -> Subpath {
    Subpath::polyline(&[a, b])
}

/// The reference application's Vertical symmetry path on 800x600.
fn vertical() -> Path {
    Path::new(vec![line((400.0, 75.0), (400.0, 525.0))])
}

/// `n` spokes from the centre, the first straight up, as the reference application draws Radial.
fn spokes(n: usize) -> Path {
    Path::new(
        (0..n)
            .map(|k| {
                let a = (-90.0 + 360.0 * k as f64 / n as f64).to_radians();
                line((400.0, 300.0), (400.0 + 225.0 * a.cos(), 300.0 + 225.0 * a.sin()))
            })
            .collect(),
    )
}

fn plain() -> Path {
    Path::new(vec![Subpath::polyline(&[(10.0, 10.0), (100.0, 50.0), (200.0, 10.0)])])
}

fn named(name: &str, path: Path, symmetry: Option<PathSymmetry>) -> NamedPath {
    NamedPath { name: name.into(), path, psd_raw: None, symmetry }
}

fn sym(preset: Option<&str>, active: bool) -> Option<PathSymmetry> {
    Some(PathSymmetry { preset: preset.map(str::to_owned), stored_count: None, active })
}

fn counted(preset: &str, count: i32, active: bool) -> Option<PathSymmetry> {
    Some(PathSymmetry { preset: Some(preset.to_owned()), stored_count: Some(count), active })
}

fn save(d: &Document) -> Vec<u8> {
    export(d, "x.psd", &ExportOptions::default()).unwrap().bytes
}

fn open(bytes: &[u8]) -> Document {
    import("x.psd", bytes).unwrap().document
}

fn pths_of(bytes: &[u8]) -> Option<Vec<u8>> {
    PsdFile::from_bytes(bytes).unwrap().global_block(b"pths").map(|b| b.data.clone())
}

/// A file with the reference application's three paths (written without a symmetry), carrying
/// `pths` as its paths block.
fn reference_file(pths: Vec<u8>, first_name: &str) -> Vec<u8> {
    let mut d = doc();
    d.paths = vec![named(first_name, vertical(), None), named("Radial Symmetry 1", spokes(5), None), named("Plain One", plain(), None)];
    let mut file = PsdFile::from_bytes(&save(&d)).unwrap();
    let tb = file.global_blocks.iter_mut().find(|b| b.key == *b"pths").expect("plain paths get a names-only block");
    let names = VersionedDescriptor::from_bytes(&tb.data).unwrap().descriptor;
    assert!(names.get("pathSymmetrySelectedPath").is_none());
    let Some(Value::List(list)) = names.get("pathList") else { panic!("no pathList") };
    assert_eq!(list.len(), d.paths.len());
    assert!(list.iter().all(|item| matches!(item, Value::Descriptor(e) if e.get("pathSymmetryClass").is_none())));
    tb.padding = Some(vec![0; (4 - pths.len() % 4) % 4]);
    tb.data = pths;
    file.to_bytes().unwrap()
}

fn with_top(pths: &[u8], edit: impl FnOnce(&mut craft_psd::descriptor::Descriptor)) -> Vec<u8> {
    let mut v = VersionedDescriptor::from_bytes(pths).unwrap();
    edit(&mut v.descriptor);
    v.to_bytes()
}

fn symmetries(d: &Document) -> Vec<(String, Option<PathSymmetry>)> {
    d.paths.iter().map(|p| (p.name.clone(), p.symmetry.clone())).collect()
}

#[test]
fn a_reference_file_opens_with_its_symmetry_paths_and_the_active_one() {
    let opened = open(&reference_file(reference_pths(), "Vertical Symmetry 1"));
    assert_eq!(
        symmetries(&opened),
        vec![
            ("Vertical Symmetry 1".into(), sym(Some("vertical"), true)),
            ("Radial Symmetry 1".into(), counted("radial", 5, false)),
            ("Plain One".into(), None),
        ]
    );
    // The selected index moves the active symmetry; with Symmetry Off (no index) none is active.
    let second = with_top(&reference_pths(), |d| {
        for (k, v) in &mut d.items {
            if k.is("pathSymmetrySelectedPath") {
                *v = Value::Integer(1);
            }
        }
    });
    let opened = open(&reference_file(second, "Vertical Symmetry 1"));
    assert_eq!(opened.paths[0].symmetry, sym(Some("vertical"), false));
    assert_eq!(opened.paths[1].symmetry, counted("radial", 5, true));
    let off = with_top(&reference_pths(), |d| d.items.retain(|(k, _)| !k.is("pathSymmetrySelectedPath")));
    let opened = open(&reference_file(off, "Vertical Symmetry 1"));
    assert!(opened.paths.iter().all(|p| !p.symmetry.as_ref().is_some_and(|s| s.active)), "{:?}", symmetries(&opened));
    assert!(opened.paths[0].symmetry.is_some() && opened.paths[1].symmetry.is_some());
}

#[test]
fn a_reference_file_saves_its_paths_block_unchanged() {
    let opened = open(&reference_file(reference_pths(), "Vertical Symmetry 1"));
    assert_eq!(pths_of(&save(&opened)), Some(reference_pths()));
}

#[test]
fn paths_take_their_unicode_names_from_the_paths_block() {
    // The legacy resource name holds no "ä"; the block's Unicode name does.
    let pths = with_top(&reference_pths(), |d| {
        if let Some((_, Value::List(list))) = d.items.iter_mut().find(|(k, _)| k.is("pathList"))
            && let Some(Value::Descriptor(entry)) = list.first_mut()
            && let Some((_, name)) = entry.items.iter_mut().find(|(k, _)| k.is("pathUnicodeName"))
        {
            *name = Value::Text(UnicodeString::new_nul("Spiegel ä"));
        }
    });
    let opened = open(&reference_file(pths, "Spiegel ?"));
    assert_eq!(opened.paths[0].name, "Spiegel ä");
    assert_eq!(opened.paths[0].symmetry, sym(Some("vertical"), true));
}

#[test]
fn symmetry_paths_survive_save_and_reopen() {
    let mut d = doc();
    d.paths = vec![
        named("Plain", plain(), None),
        named("Horizontal Symmetry 1", Path::new(vec![line((100.0, 300.0), (700.0, 300.0))]), sym(Some("horizontal"), false)),
        named("Dual Axis Symmetry 1", Path::new(vec![line((400.0, 75.0), (400.0, 525.0)), line((100.0, 300.0), (700.0, 300.0))]), sym(Some("dual"), false)),
        named("Diagonal Symmetry 1", Path::new(vec![line((100.0, 75.0), (700.0, 525.0))]), sym(Some("diagonal"), false)),
        named("Radial Symmetry 1", spokes(6), counted("radial", 6, true)),
        named("Mandala Symmetry 1", spokes(4), counted("mandala", 4, false)),
        named("Custom", plain(), sym(None, false)),
    ];
    let bytes = save(&d);
    let back = open(&bytes);
    assert_eq!(symmetries(&back), symmetries(&d));
    // Radial and Mandala carry their segment count, as the reference application writes it.
    let pths = VersionedDescriptor::from_bytes(&pths_of(&bytes).unwrap()).unwrap().descriptor;
    let Some(Value::List(list)) = pths.get("pathList") else { panic!("no pathList") };
    let count = |i: usize| match &list[i] {
        Value::Descriptor(e) => match e.get("pathSymmetryClass") {
            Some(Value::Descriptor(s)) => s.get("pathSymmetryCount").cloned(),
            _ => None,
        },
        _ => None,
    };
    assert_eq!((count(4), count(5), count(1)), (Some(Value::Integer(6)), Some(Value::Integer(4)), None));
    assert_eq!(pths.get("pathSymmetrySelectedPath"), Some(&Value::Integer(4)));

    // Symmetry Off: no path is active after reopening.
    let mut off = back.clone();
    for p in &mut off.paths {
        if let Some(s) = &mut p.symmetry {
            s.active = false;
        }
    }
    let reopened = open(&save(&off));
    assert_eq!(symmetries(&reopened), symmetries(&off));
    // A path made plain again drops its symmetry.
    let mut plain_again = back;
    plain_again.paths[4].symmetry = None;
    assert_eq!(open(&save(&plain_again)).paths[4].symmetry, None);
}

#[test]
fn unknown_paths_block_fields_are_kept_verbatim() {
    let extra = |d: &mut craft_psd::descriptor::Descriptor| d.items.push((Id::new("futureKey"), Value::Integer(42)));
    let pths = with_top(&reference_pths(), |d| {
        extra(d);
        if let Some((_, Value::List(list))) = d.items.iter_mut().find(|(k, _)| k.is("pathList")) {
            for v in list.iter_mut() {
                if let Value::Descriptor(entry) = v {
                    extra(entry);
                    if let Some((_, Value::Descriptor(s))) = entry.items.iter_mut().find(|(k, _)| k.is("pathSymmetryClass")) {
                        extra(s);
                    }
                }
            }
        }
    });
    let mut opened = open(&reference_file(pths.clone(), "Vertical Symmetry 1"));
    // Unchanged: the block is written back as it was.
    assert_eq!(pths_of(&save(&opened)), Some(pths.clone()));
    // Edited (Symmetry Off): the unknown keys stay, only the active index goes.
    for p in &mut opened.paths {
        if let Some(s) = &mut p.symmetry {
            s.active = false;
        }
    }
    let written = VersionedDescriptor::from_bytes(&pths_of(&save(&opened)).unwrap()).unwrap().descriptor;
    let expected = VersionedDescriptor::from_bytes(&with_top(&pths, |d| d.items.retain(|(k, _)| !k.is("pathSymmetrySelectedPath")))).unwrap().descriptor;
    assert_eq!(written, expected);
}
