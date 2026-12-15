//! Original ICC fixtures generated with craft-cms. The 2³ tables reduce one channel so applying a
//! real profile differs from copying the source pixels, even at 8 bits.

use super::cms::pipeline::{Pipeline, Stage};
use super::cms::profile::{Lut, LutKind};
use super::cms::{Builtin, Clut, ColorSpace, Curve, Intent, Pcs, Profile, ProfileClass};

pub(super) fn fixture(class: ProfileClass) -> Vec<u8> {
    let mut profile = Builtin::Srgb.profile().clone();
    profile.class = class;
    profile.color_space = if class == ProfileClass::Abstract { ColorSpace::Xyz } else { ColorSpace::Rgb };
    profile.pcs = Pcs::Xyz;
    profile.matrix = None;
    profile.trc = None;
    let grid = Clut::sample(vec![2; 3], 3, |input, out| {
        out.copy_from_slice(&[input[0] * 0.6, input[1], input[2]]);
    })
    .unwrap();
    profile.a2b = [
        Some(Lut {
            kind: LutKind::Ab,
            inputs: 3,
            outputs: 3,
            stages: vec![Stage::Curves(vec![Curve::Identity; 3]), Stage::Clut(grid), Stage::Curves(vec![Curve::Identity; 3])],
        }),
        None,
        None,
    ];
    let mut bytes = profile.with_encoded_bytes().to_bytes().to_vec();
    if class == ProfileClass::DeviceLink {
        // ICC.1 §7.2.7: for a device link, this field names the output device space.
        bytes[20..24].copy_from_slice(b"RGB ");
        let id = super::cms::profile_id(&bytes).unwrap();
        bytes[84..100].copy_from_slice(&id);
    }
    bytes
}

pub(super) fn expected(bytes: &[u8], rgb: [f32; 3]) -> [f32; 3] {
    let profile = Profile::parse(bytes).unwrap();
    let srgb = Builtin::Srgb.profile();
    let mut out = [0.0; 3];
    let lut = profile.a2b[0].as_ref().unwrap();
    let encoded = Pipeline::new(3, lut.stages.clone()).unwrap();
    if profile.class == ProfileClass::DeviceLink {
        encoded.eval(&rgb, &mut out).unwrap();
    } else {
        let (mut to_xyz, _) = srgb.device_to_pcs(Intent::RelativeColorimetric).unwrap();
        to_xyz.push(Stage::EncodeXyz);
        let mut pcs = [0.0; 3];
        Pipeline::new(3, to_xyz).unwrap().eval(&rgb, &mut pcs).unwrap();
        let mut filtered = [0.0; 3];
        encoded.eval(&pcs, &mut filtered).unwrap();
        let (from_xyz, _) = srgb.pcs_to_device(Intent::RelativeColorimetric).unwrap();
        let stages = std::iter::once(Stage::DecodeXyz).chain(from_xyz).collect();
        Pipeline::new(3, stages).unwrap().eval(&filtered, &mut out).unwrap();
    }
    out.map(|v| v.clamp(0.0, 1.0))
}
