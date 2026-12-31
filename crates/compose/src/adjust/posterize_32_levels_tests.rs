use super::*;

/// The 32-level byte ramp in #25892 repeats the top three bits after the five-bit bin.
#[test]
fn posterize_expands_five_bits_only_on_the_byte_ramp() {
    let mut ramp = Buffer { rect: Rect::new(0, 0, 256, 1), px: (0..=255).map(|x| [x as f32 / 255.0, 0.0, 1.0, 1.0]).collect() };
    apply_depth(&Adjustment::Posterize { levels: 32 }, &mut ramp, Transfer::Gamma(1.0), Some(SampleType::U8));
    let byte = |v: f32| (v * 255.0).round() as u32;
    for x in 0..=255u32 {
        let v = x as f32 / 255.0;
        let bin = x / 8;
        let expanded = bin * 8 + bin / 4;
        assert_eq!(byte(ramp.px[x as usize][0]), expanded, "byte {x}");
        assert_eq!(byte(posterize(v, 32)), expanded);
        assert_eq!(byte(posterize_in(v, 32, Some(SampleType::F32))), bin * 255 / 31, "float {x}");
        let step = bin * 32768 / 31;
        assert_eq!(byte(posterize_in(bin as f32 / 32.0, 32, Some(SampleType::U16))), (step * 255 + 16384) / 32768);
        for n in [16, 31, 33, 64] {
            assert_eq!(byte(posterize(v, n)), (x * n / 256) * 255 / (n - 1), "{n} levels, byte {x}");
        }
    }
}
