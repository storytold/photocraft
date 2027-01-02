//! #29943: a photo found on a scan keeps its whole size.

use super::*;

/// A photo on the scan: centre, width, height, degrees clockwise and its grey level.
type Photo = ([f64; 2], f64, f64, f64, f32);

/// A `w` x `h` scan in the grey 240 of 255 with these photos. A pixel on an edge is mixed by how much of it is covered.
///
/// The search works on a copy of at most 800 px, and only the longer side sets how much smaller that is. So the scans here
/// are as long as a case needs (800 px: pixel for pixel, 2404 px: 4 x 4 px in one) and only as high as the photos need.
fn scan(w: usize, h: usize, photos: &[Photo]) -> Vec<[f32; 4]> {
    let mut px = vec![[240.0 / 255.0f32, 240.0 / 255.0, 240.0 / 255.0, 1.0]; w * h];
    for &(center, pw, ph, angle, level) in photos {
        let (s, c) = angle.to_radians().sin_cos();
        let r = pw.hypot(ph) / 2.0 + 2.0;
        let span = |c: f64, max: usize| (c - r).max(0.0) as usize..((c + r) as usize).min(max);
        for y in span(center[1], h) {
            for x in span(center[0], w) {
                // How far a point is outside of the photo, or less than 0 inside.
                let out = |x: f64, y: f64| {
                    let (dx, dy) = (x - center[0], y - center[1]);
                    ((c * dx + s * dy).abs() - pw / 2.0).max((c * dy - s * dx).abs() - ph / 2.0)
                };
                // No corner of a pixel is a whole pixel from its middle. On an edge: 8 x 8 points in the pixel.
                let middle = out(x as f64 + 0.5, y as f64 + 0.5);
                let covered = if middle.abs() > 1.0 {
                    f32::from(u8::from(middle < 0.0))
                } else {
                    let inside = |i: usize| out(x as f64 + ((i % 8) as f64 + 0.5) / 8.0, y as f64 + ((i / 8) as f64 + 0.5) / 8.0) < 0.0;
                    (0..64).filter(|i| inside(*i)).count() as f32 / 64.0
                };
                for v in &mut px[y * w + x][..3] {
                    *v += (level / 255.0 - *v) * covered;
                }
            }
        }
    }
    px
}

fn find(w: usize, h: usize, px: &[[f32; 4]]) -> Vec<FoundPhoto> {
    find_photos(w, h, px)
}

/// The photo is found alone, where it is and as it is turned, and each side is 0 to `more` px longer.
#[track_caller]
fn check(w: usize, h: usize, photo: Photo, more: f64) {
    check_all(w, h, &[photo], more);
}

/// The same for photos far apart on one scan.
#[track_caller]
fn check_all(w: usize, h: usize, photos: &[Photo], more: f64) {
    let found = find(w, h, &scan(w, h, photos));
    assert_eq!(found.len(), photos.len(), "{photos:?}: {found:?}");
    for photo in photos {
        let (center, pw, ph, angle, _) = *photo;
        let off = |f: &FoundPhoto| (f.center[0] - center[0]).hypot(f.center[1] - center[1]);
        let Some(f) = found.iter().find(|f| off(f) <= 0.75) else { panic!("{photo:?}: {found:?}") };
        assert!((f.angle - angle).abs() < 0.5, "{photo:?}: {f:?}");
        for (side, want) in [(f.width, pw), (f.height, ph)] {
            assert!((want..=want + more).contains(&side.round()), "{photo:?} on {w} x {h}: {f:?}");
        }
    }
}

#[test]
fn the_measured_photos_keep_their_size() {
    check(800, 600, ([140.0, 115.0], 200.0, 150.0, 0.0, 90.0), 0.0);
    for level in [30.0, 90.0, 180.0] {
        let turned = [([520.0, 150.0], 220.0, 160.0, 12.0), ([230.0, 420.0], 180.0, 240.0, -25.0), ([620.0, 465.0], 120.0, 90.0, 3.0)];
        check_all(800, 600, &turned.map(|(center, w, h, angle)| (center, w, h, angle, level)), 2.0);
    }
    // The smallest one alone.
    check(800, 600, ([620.0, 465.0], 120.0, 90.0, 3.0, 90.0), 2.0);
}

#[test]
fn a_photo_at_the_edge_of_the_scan_loses_nothing() {
    for center in [[100.0, 75.0], [700.0, 325.0], [100.0, 200.0], [400.0, 75.0]] {
        check(800, 400, (center, 200.0, 150.0, 0.0, 90.0), 0.0);
    }
    // Two pixels of background between the photo and the edge stay out of it.
    check(800, 400, ([102.0, 77.0], 200.0, 150.0, 0.0, 90.0), 0.0);
}

/// Above 800 px the search runs on a smaller copy, whose pixels these edges do not fall on.
#[test]
fn a_large_scan_loses_nothing_either() {
    for (x, y) in [(503.0, 102.0), (504.0, 101.0), (505.0, 104.0)] {
        check(2404, 600, ([x + 200.5, y + 150.5], 401.0, 301.0, 0.0, 90.0), 0.0);
    }
    check(2404, 600, ([1201.0, 303.0], 503.0, 302.0, 12.0, 90.0), 2.0);
    check(2404, 600, ([200.5, 150.5], 401.0, 301.0, 0.0, 90.0), 0.0);
}

/// Photos are often laid a millimetre or two from the edge of the glass.
#[test]
fn a_photo_a_little_away_from_the_edge_loses_nothing() {
    for gap in (9..25).step_by(3) {
        let gap = f64::from(gap);
        // One near the left edge and one near the bottom.
        check_all(2404, 600, &[([gap + 200.0, 202.0], 400.0, 200.0, 0.0, 90.0), ([1000.0, 500.0 - gap], 400.0, 200.0, 0.0, 90.0)], 0.0);
    }
}

/// A dark line along the edge of the scan is not part of a photo that touches it, and dust beside a photo on a large scan
/// is not either.
#[test]
fn lines_and_dust_beside_a_photo_stay_out_of_it() {
    let mut px = scan(800, 300, &[([100.0, 150.0], 200.0, 150.0, 0.0, 90.0)]);
    for y in 0..300 {
        px[y * 800] = [0.1, 0.1, 0.1, 1.0];
    }
    let found = find(800, 300, &px);
    assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(199.0, 150.0)], "{found:?}");
    let mut px = scan(2404, 600, &[([1300.5, 250.5], 401.0, 301.0, 0.0, 90.0)]);
    for (x, y) in (0..3).flat_map(|y| (0..3).map(move |x| (x, y))) {
        // The photo starts at x = 1100 and ends at y = 401.
        px[(200 + y) * 2404 + 1095 + x] = [0.0, 0.0, 0.0, 1.0];
        px[(403 + y) * 2404 + 1300 + x] = [0.0, 0.0, 0.0, 1.0];
    }
    let found = find(2404, 600, &px);
    let [f] = &found[..] else { panic!("{found:?}") };
    assert!((401.0..405.0).contains(&f.width) && (301.0..305.0).contains(&f.height), "{f:?}");
}

/// The shadow of the lid is a few pixels wide. It went before photos kept their whole size, and still has to, also where a
/// photo reaches it. A photo that hides it goes on to the edge.
#[test]
fn a_dark_band_along_the_edge_stays_out_of_a_photo_that_touches_it() {
    for (w, h, bands) in [(800, 200, vec![2, 3, 6]), (2404, 604, vec![4, 16])] {
        let (pw, ph) = (w as f64 / 4.0, h as f64 / 4.0);
        let from = |x: usize| ([(x as f64 + pw) / 2.0, h as f64 / 2.0], pw - x as f64, ph, 0.0, 90.0);
        let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
        for band in bands {
            for start in [band, 0] {
                let clean = scan(w, h, &[from(start)]);
                let mut px = clean.clone();
                for i in (0..h).flat_map(|y| y * w..y * w + band).filter(|i| clean[*i][0] > 0.9) {
                    px[i] = [0.1, 0.1, 0.1, 1.0];
                }
                assert_eq!(same(&find(w, h, &px)), same(&find(w, h, &clean)), "{band} px on {w} x {h}, the photo starts at {start}");
            }
        }
    }
}

/// The light half of a photo can be single dots beside a solid one.
#[test]
fn single_dots_beside_a_solid_half_belong_to_the_photo() {
    let mut px = scan(800, 600, &[([250.0, 175.0], 100.0, 150.0, 0.0, 30.0)]);
    for (x, y) in (100..250).step_by(3).flat_map(|y| (100..200).step_by(3).map(move |x| (x, y))) {
        px[y * 800 + x] = [0.1, 0.1, 0.1, 1.0];
    }
    let found = find(800, 600, &px);
    let [f] = &found[..] else { panic!("{found:?}") };
    assert_eq!((f.width, f.height), (200.0, 150.0), "{f:?}");
}

/// A photo printed in dots: no two dots touch, and the light side of the photo still belongs to it.
#[test]
fn a_photo_made_of_dots_is_found_whole() {
    let (w, h) = (1600, 700);
    let mut px = vec![[0.95f32, 0.95, 0.95, 1.0]; w * h];
    for (y, x) in (48..648).flat_map(|y| (400..1200).map(move |x| (y, x))) {
        // Dots of 3 px every 6 px on the left half, solid on the right half.
        if x >= 800 || (x % 6 < 3 && y % 6 < 3) {
            px[y * w + x] = [0.2, 0.2, 0.2, 1.0];
        }
    }
    let found = find(w, h, &px);
    let [f] = &found[..] else { panic!("{found:?}") };
    // The first dots are at x 402.
    assert_eq!((f.width, f.height), (798.0, 600.0), "{f:?}");
}

#[test]
fn dust_is_ignored_and_near_photos_stay_apart() {
    let (w, h) = (800, 600);
    let photos = [([200.0, 200.0], 200.0, 150.0, 0.0, 90.0), ([410.0, 200.0], 200.0, 150.0, 0.0, 60.0)];
    let mut px = scan(w, h, &photos);
    // Single dark pixels all over the background, some right beside a photo.
    for i in (0..w * h).step_by(1511).chain([(120 * w) + 150, (200 * w) + 98]) {
        if px[i][0] > 0.9 {
            px[i] = [0.0, 0.0, 0.0, 1.0];
        }
    }
    let found = find(w, h, &px);
    assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(200.0, 150.0); 2], "{found:?}");
}

/// The first whole working pixel of a photo that is a little away from the edge is `r + 1` or `r + 2` pixels in, and the one
/// before it holds only a part of the photo.
#[test]
fn a_photo_a_few_working_pixels_from_the_edge_keeps_its_width() {
    // k = 4 and r = 3 here.
    for x in [14.5, 15.25, 18.5, 19.25] {
        check(2404, 400, ([x + 200.0, 200.5], 400.0, 300.0, 0.0, 90.0), 1.0);
    }
}

/// A thin line at the edge with background between it and a photo is no part of the photo, however far from the edge.
#[test]
fn a_line_at_the_edge_and_a_gap_before_the_photo_stay_out_of_it() {
    for (w, h, lines, gaps) in [(800, 200, vec![1, 3, 6], vec![1, 5, 8]), (2404, 604, vec![1, 4, 20], vec![2, 24])] {
        for line in lines {
            for gap in &gaps {
                let (pw, ph) = (w as f64 / 4.0, h as f64 / 4.0);
                let photo = ([(line + gap) as f64 + pw / 2.0, h as f64 / 2.0], pw, ph, 0.0, 90.0);
                let mut px = scan(w, h, &[photo]);
                let clean = find(w, h, &px);
                for y in 0..h {
                    px[y * w..y * w + line].fill([0.1, 0.1, 0.1, 1.0]);
                }
                // The area is that of what the search joined, the line and the gap included.
                let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
                assert_eq!(same(&find(w, h, &px)), same(&clean), "{line} px, {gap} px away on {w} x {h}");
            }
        }
    }
}

/// The shadow of the lid need not reach both ends of the edge, may have holes, and can lie at any edge, with dust on the scan.
#[test]
fn a_part_of_a_line_at_any_edge_stays_out_of_a_photo_near_it() {
    let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
    // The lines lie within the whole edge at the left and the right, and 100 px from each corner at the top and the bottom.
    for (across, far) in [(false, false), (false, true), (true, false), (true, true)] {
        let (w, h) = if across { (800, 300) } else { (300, 800) };
        let deep = |deep: usize| if far { 299 - deep } else { deep };
        let center = if across { [400.0, if far { 216.0 } else { 84.0 }] } else { [if far { 191.0 } else { 109.0 }, 300.0] };
        let mut clean = scan(w, h, &[(center, 200.0, 150.0, 0.0, 90.0)]);
        for i in (0..w * h).step_by(1511) {
            clean[i] = [0.0, 0.0, 0.0, 1.0];
        }
        let found = same(&find(w, h, &clean));
        let (from, to) = if across { (100, 700) } else { (0, 800) };
        for (whole, hole) in [(from + 1..to, 0..0), (from..to, from + 250..from + 262), (from + 190..from + 500, 0..0)] {
            let mut px = clean.clone();
            for (along, from_edge) in whole.filter(|along| !hole.contains(along)).flat_map(|along| (0..3).map(move |from_edge| (along, from_edge))) {
                let (x, y) = if across { (along, deep(from_edge)) } else { (deep(from_edge), along) };
                px[y * w + x] = [0.1, 0.1, 0.1, 1.0];
            }
            assert_eq!(same(&find(w, h, &px)), found, "{center:?}");
        }
    }
}

/// A shadow that is too wide for a line is no photo either.
#[test]
fn a_wide_shadow_at_the_edge_is_no_photo() {
    let mut px = scan(800, 600, &[([400.0, 300.0], 200.0, 150.0, 0.0, 90.0)]);
    for y in 0..600 {
        px[y * 800..y * 800 + 10].fill([0.1, 0.1, 0.1, 1.0]);
    }
    let found = find(800, 600, &px);
    assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(200.0, 150.0)], "{found:?}");
}

/// Whatever else is on the scan, the shadow of the lid goes.
#[test]
fn a_line_at_the_edge_goes_whatever_lies_behind_it() {
    let (w, h) = (800, 300);
    let near = |y: f64, height: f64| ([108.0, y], 200.0, height, 0.0, 90.0);
    let touching = |y: f64| ([100.0, y], 200.0, 100.0, 0.0, 90.0);
    let far = ([600.0, 150.0], 300.0, 296.0, 0.0, 90.0);
    // The photos, how wide a shadow at the opposite edge is, and whether there is dust in every row.
    for (photos, shadow, dust) in [
        (vec![near(150.0, 100.0)], 10, false),
        (vec![near(150.0, 100.0)], 0, true),
        (vec![near(150.0, 100.0), far], 0, false),
        (vec![near(150.0, 280.0)], 0, false),
        (vec![touching(70.0), touching(230.0)], 0, false),
        (vec![touching(70.0), touching(230.0)], 10, false),
    ] {
        let mut clean = scan(w, h, &photos);
        for y in 0..h {
            clean[y * w + w - shadow..(y + 1) * w].fill([0.1, 0.1, 0.1, 1.0]);
            if dust {
                clean[y * w + 300 + y * 37 % 400] = [0.1, 0.1, 0.1, 1.0];
            }
        }
        let mut px = clean.clone();
        for i in (0..h).flat_map(|y| y * w..y * w + 3).filter(|i| clean[*i][0] > 0.9) {
            px[i] = [0.1, 0.1, 0.1, 1.0];
        }
        let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
        let found = same(&find(w, h, &px));
        assert_eq!(found.len(), photos.len(), "{photos:?}, {shadow} px, {dust}: {found:?}");
        assert_eq!(found, same(&find(w, h, &clean)), "{photos:?}, {shadow} px, {dust}");
    }
}

/// A shadow along a part of the edge goes too when it is a little longer than the photo beside it.
#[test]
fn a_short_line_at_the_edge_goes_when_it_reaches_past_the_photo() {
    for (w, h, band, past) in [(800, 300, 4, 10), (800, 300, 2, 7), (2390, 600, 14, 32)] {
        let (pw, ph) = (w as f64 / 2.0, h as f64 / 3.0);
        for gap in [0, 2] {
            let photo = ([(band + gap) as f64 + pw / 2.0, h as f64 / 2.0], pw, ph, 0.0, 90.0);
            let clean = scan(w, h, &[photo]);
            let mut px = clean.clone();
            for y in h / 3 - past..h * 2 / 3 + past {
                px[y * w..y * w + band].fill([0.1, 0.1, 0.1, 1.0]);
            }
            let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
            assert_eq!(same(&find(w, h, &px)), same(&find(w, h, &clean)), "{band} px on {w} x {h}, {past} px longer, gap {gap}");
        }
    }
}

/// The search works on a smaller copy. At the right and the bottom its last pixel is narrower on this scan, and the outermost
/// row of the photo lies in one that is mostly background.
#[test]
fn a_line_goes_at_each_edge_of_a_scan_of_any_size() {
    let (w, h, band) = (1601, 599, 10);
    let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
    let deep = band as f64 + 150.0;
    for (center, across) in [([deep, 300.4], false), ([w as f64 - deep, 300.4], false), ([800.4, deep], true), ([800.4, h as f64 - deep], true)] {
        let clean = scan(w, h, &[(center, 300.0, 300.0, 0.0, 160.0)]);
        let mut px = clean.clone();
        for (i, p) in px.iter_mut().enumerate().filter(|(_, p)| p[0] > 0.93) {
            let (at, size, place) = if across { (i / w, h, center[1]) } else { (i % w, w, center[0]) };
            let from_edge = if place > size as f64 / 2.0 { size - 1 - at } else { at };
            if from_edge < band {
                *p = [0.1, 0.1, 0.1, 1.0];
            }
        }
        assert_eq!(same(&find(w, h, &px)), same(&find(w, h, &clean)), "{center:?}");
    }
}

/// What a photo has at the edge of the scan is no line: the corner of a turned photo that is cut off there, or its frame.
#[test]
fn the_corner_or_the_frame_of_a_photo_at_the_edge_is_no_line() {
    let (w, h) = (800, 600);
    for angle in [-44.0, -30.0, 20.0, 40.0] {
        let px = scan(w, h, &[([90.0, 300.0], 300.0, 160.0, angle, 90.0)]);
        let found = find(w, h, &px);
        let [f] = &found[..] else { panic!("{angle}: {found:?}") };
        let (s, c) = f.angle.to_radians().sin_cos();
        for (i, _) in px.iter().enumerate().filter(|(_, p)| p[0] < 0.6) {
            let (dx, dy) = ((i % w) as f64 + 0.5 - f.center[0], (i / w) as f64 + 0.5 - f.center[1]);
            let out = ((c * dx + s * dy).abs() - f.width / 2.0).max((c * dy - s * dx).abs() - f.height / 2.0);
            assert!(out < 1.5, "{angle} degrees: the pixel {}, {} is {out} px outside of {f:?}", i % w, i / w);
        }
    }
    // At the left edge, and in the corner.
    for top in [150, 0] {
        let mut px = scan(w, h, &[([200.0, top as f64 + 150.0], 400.0, 300.0, 0.0, 90.0)]);
        let background = px[w * h - 1];
        for y in top + 5..top + 295 {
            px[y * w + 5..y * w + 395].fill(background);
        }
        let found = find(w, h, &px);
        assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(400.0, 300.0)], "{found:?}");
    }
}

/// The smallest photo that is found may lie anywhere.
#[test]
fn a_small_photo_at_the_edge_is_found_as_elsewhere() {
    for x in [0, 100] {
        check(800, 600, ([x as f64 + 40.0, 256.0], 80.0, 62.0, 0.0, 90.0), 0.0);
    }
}

/// A band a cell or more in from the edge, over a photo that touches it, adds nothing above or below the photo.
#[test]
fn a_band_in_from_the_edge_adds_nothing_to_a_photo_that_touches_the_edge() {
    let (w, h) = (2404, 600);
    let photo = ([200.0, 310.0], 400.0, 300.0, 0.0, 90.0);
    let clean = find(w, h, &scan(w, h, &[photo]));
    let mut px = scan(w, h, &[photo]);
    for y in 0..h {
        px[y * w + 4..y * w + 20].fill([0.1, 0.1, 0.1, 1.0]);
    }
    assert_eq!(find(w, h, &px), clean);
}

/// A few specks close together beside a photo are dust, unlike the field of dots of a print.
#[test]
fn a_few_specks_together_beside_a_photo_are_dust() {
    let (w, h) = (800, 600);
    let mut px = scan(w, h, &[([100.0, 300.0], 200.0, 150.0, 0.0, 90.0)]);
    for (x, y) in [(205, 300), (208, 300), (205, 303), (208, 303)] {
        px[y * w + x] = [0.0, 0.0, 0.0, 1.0];
    }
    let found = find(w, h, &px);
    assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(200.0, 150.0)], "{found:?}");
}

/// Nine specks in a grid, as many as the dots of the smallest print, still are dust beside a photo.
#[test]
fn a_grid_of_specks_beside_a_photo_is_dust() {
    let (w, h) = (800, 600);
    let mut px = scan(w, h, &[([100.0, 300.0], 200.0, 150.0, 0.0, 90.0)]);
    for (x, y) in (0..3).flat_map(|y| (0..3).map(move |x| (205 + 3 * x, 297 + 3 * y))) {
        px[y * w + x] = [0.0, 0.0, 0.0, 1.0];
    }
    let found = find(w, h, &px);
    assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(200.0, 150.0)], "{found:?}");
}

/// A light spot at the side of a photo makes the background between a line at the edge and the photo longer in its row,
/// and the closing still joins them there.
#[test]
fn a_light_spot_in_the_photo_does_not_let_the_line_at_the_edge_in() {
    let (w, h) = (800, 600);
    let photo = ([109.0, 300.0], 200.0, 150.0, 0.0, 90.0);
    let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
    for gap in [8, 5] {
        let photo = ([gap as f64 + 101.0, photo.0[1]], photo.1, photo.2, photo.3, photo.4);
        let mut clean = scan(w, h, &[photo]);
        let background = clean[0];
        // The gap is `gap` cells; the spot is the photo's first pixel in row 300, and a deeper one in the rows around it.
        for dy in 0..3 {
            for dx in 0..gap - 5 {
                clean[(300 + dy) * w + gap + 1 + dx] = background;
            }
        }
        let mut px = clean.clone();
        for y in 0..h {
            px[y * w] = [0.1, 0.1, 0.1, 1.0];
        }
        assert_eq!(same(&find(w, h, &px)), same(&find(w, h, &clean)), "gap {gap}");
    }
}

/// A light stripe in a photo that touches the corner of the scan leaves the dark strip before it in the photo.
#[test]
fn a_light_stripe_in_a_photo_at_the_edge_keeps_the_strip_before_it() {
    let (w, h) = (800, 600);
    let light = [230.0 / 255.0, 230.0 / 255.0, 230.0 / 255.0, 1.0];
    let mut px = scan(w, h, &[([100.0, 75.0], 200.0, 150.0, 0.0, 90.0)]);
    for y in 0..150 {
        px[y * w + 4..y * w + 9].fill(light);
    }
    let found = find(w, h, &px);
    assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(200.0, 150.0)], "{found:?}");
    // The same at the bottom edge, where the photo does not reach a corner.
    let mut px = scan(w, h, &[([400.0, 525.0], 200.0, 150.0, 0.0, 90.0)]);
    for y in h - 9..h - 4 {
        px[y * w + 300..y * w + 500].fill(light);
    }
    let found = find(w, h, &px);
    assert_eq!(found.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>(), [(200.0, 150.0)], "{found:?}");
}

/// A band of 3 to `r + 2` working pixels along the edge, which the closing used to take off, stays out of a photo that touches
/// it and of one 2 px from it, on the same scan.
#[test]
fn a_band_along_the_edge_stays_out_of_photos_touching_it_and_near_it() {
    let same = |f: &[FoundPhoto]| f.iter().map(|f| (f.center, f.width, f.height, f.angle)).collect::<Vec<_>>();
    // `r` is 4 on 800 px and 3 on 2404 px, where a working pixel is 4 px.
    for (w, h, bands) in [(800, 200, vec![3, 4, 5, 6]), (2404, 600, vec![12, 20])] {
        let (pw, ph) = (w as f64 / 5.0, h as f64 / 5.0);
        for band in bands {
            let touching = ([band as f64 + pw / 2.0, h as f64 * 0.25], pw, ph, 0.0, 90.0);
            let near = ([(band + 2) as f64 + pw / 2.0, h as f64 * 0.7], pw, ph, 0.0, 90.0);
            let clean = scan(w, h, &[touching, near]);
            let mut px = clean.clone();
            for i in (0..h).flat_map(|y| y * w..y * w + band).filter(|i| clean[*i][0] > 0.9) {
                px[i] = [0.1, 0.1, 0.1, 1.0];
            }
            let found = find(w, h, &px);
            assert_eq!(found.len(), 2, "{band} px on {w} x {h}: {found:?}");
            assert_eq!(same(&found), same(&find(w, h, &clean)), "{band} px on {w} x {h}");
            assert!(found.iter().all(|f| (f.width - pw).abs() <= 2.0 && (f.height - ph).abs() <= 2.0), "{band} px on {w} x {h}: {found:?}");
        }
    }
}
