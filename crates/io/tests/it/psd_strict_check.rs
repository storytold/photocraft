//! Files we write, read by the strict checker in `common/psd_check.rs`.

use crate::common::psd_check::psd_errors;
use crate::common::{Features, gen_doc};
use photocraft_color::{ColorMode, SampleType};
use photocraft_io::{ExportOptions, export};

#[test]
fn every_mode_and_depth_is_written_to_the_specification() {
    let colour = [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale].map(|m| [(m, SampleType::U8), (m, SampleType::U16)]);
    let float = [(ColorMode::Rgb, SampleType::F32), (ColorMode::Grayscale, SampleType::F32)];
    for (mode, depth) in colour.into_iter().flatten().chain(float) {
        for force_psb in [false, true] {
            let doc = gen_doc(mode, depth, if depth == SampleType::F32 { Features::PIXELS } else { Features::ALL });
            let name = if force_psb { "x.psb" } else { "x.psd" };
            let bytes = export(&doc, name, &ExportOptions { force_psb, ..Default::default() }).unwrap().bytes;
            assert_eq!(psd_errors(&bytes), Vec::<String>::new(), "{mode:?} {depth:?} {name}");
        }
    }
}

/// The checker is only worth something if it notices: one byte more or less in any length of the
/// file's sections, layer records and their blocks is reported.
#[test]
fn a_wrong_length_is_noticed() {
    let doc = gen_doc(ColorMode::Rgb, SampleType::U8, Features { all_blends: false, ..Features::ALL });
    let bytes = export(&doc, "x.psd", &Default::default()).unwrap().bytes;
    let field = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let resources = 26 + 4 + field(26);
    let layers = resources + 4 + field(resources);
    let mut lengths = vec![26, resources, layers, layers + 4];
    // The length after the signature and key of every tagged block and blend mode's extra data.
    let section = &bytes[layers..layers + 4 + field(layers)];
    let blocks =
        section.windows(8).enumerate().filter(|(_, w)| w.starts_with(b"8BIM") && [&b"luni"[..], b"lyid", b"lsct", b"infx", b"curv"].contains(&&w[4..]));
    lengths.extend(blocks.map(|(i, _)| layers + i + 8));
    assert!(lengths.len() > 40, "{}", lengths.len());
    for at in lengths {
        for change in [1u32, u32::MAX] {
            let mut bad = bytes.clone();
            let n = u32::from_be_bytes(bad[at..at + 4].try_into().unwrap()).wrapping_add(change);
            bad[at..at + 4].copy_from_slice(&n.to_be_bytes());
            assert!(!psd_errors(&bad).is_empty(), "length at {at} changed by {}", change as i32);
        }
    }
}
