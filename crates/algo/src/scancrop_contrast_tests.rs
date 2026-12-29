//! Crop and Straighten Photos on scans with different contrasts (#29945).

use crate::scancrop::{FoundPhoto, find_photos};

fn scan(background: u8, light: u8, widths: [usize; 2]) -> Vec<FoundPhoto> {
    let grey = |level: u8| {
        let v = f32::from(level) / 255.0;
        [v, v, v, 1.0]
    };
    let [a, b] = widths;
    let mut px = vec![grey(background); 240 * 100];
    for y in 20..80 {
        let row = &mut px[y * 240..][..240];
        row[10..10 + a].fill(grey(light));
        if b > 0 {
            // A soft edge on the dark print, well above the minimum contrast.
            row[129..131 + b].fill(grey(216));
            row[130..130 + b].fill(grey(72));
        }
    }
    find_photos(240, 100, &px)
}

#[test]
fn each_print_keeps_its_own_edges_beside_one_of_another_contrast() {
    for [a, b] in [[40, 90], [90, 40]] {
        for level in [185, 196] {
            let light = scan(236, level, [a, 0]);
            let dark = scan(236, level, [0, b]);
            assert_eq!((light.len(), dark.len()), (1, 1));
            assert_eq!(dark[0].width, b as f64, "the fringe is outside the photo");
            let together = scan(236, level, [a, b]);
            assert_eq!(together.len(), 2, "{a} and {b}: {together:?}");
            for (photo, alone) in together.iter().zip([light[0], dark[0]]) {
                assert_eq!((photo.center, photo.width, photo.height), (alone.center, alone.width, alone.height));
            }
        }
    }
    assert!(scan(240, 235, [90, 0]).is_empty());
    assert_eq!(scan(240, 235, [90, 40]), scan(240, 235, [0, 40]));
}
