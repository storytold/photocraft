use super::*;

#[test]
fn every_builtin_resolves_to_the_stored_outline_by_name_and_position() {
    let s = crate::session();
    for (gi, group) in s.presets().shapes.iter().enumerate() {
        for (ii, item) in group.items.iter().enumerate() {
            for query in [json!({"preset": item.name}), json!({"group": group.name, "position": ii, "preset": item.name})] {
                let at = locate(&s, &query, "shape.presets.place").unwrap().unwrap();
                assert_eq!(at, (gi, ii), "{}", item.name);
                let (name, path) = shape_at(&s, at).unwrap();
                assert_eq!(name, item.name);
                assert!(std::ptr::eq(path, &item.path));
            }
            assert_eq!(selected_preset(&s, &item.name, None).as_ref(), Some(item));
            assert_eq!(selected_preset(&s, &item.name, Some((&group.name, ii))).as_ref(), Some(item));
        }
    }
}

/// Measure only name resolution and fitting the outline. No rendering, history or layer creation.
#[test]
#[ignore = "local timing comparison"]
fn shape_lookup_bench() {
    use std::hint::black_box;
    use std::time::Instant;
    let mut s = crate::session();
    let rect = [0.0, 0.0, 64.0, 64.0];
    let full = s.presets().shapes.len();
    for (group_count, preset) in [(5, "Heart"), (full, "Heart"), (5, "Rabbit"), (full, "Rabbit"), (full, "Summation")] {
        let query = json!({"preset": preset});
        s.presets_mut().shapes = builtin().into_iter().take(group_count).collect();
        let count: usize = s.presets().shapes.iter().map(|g| g.items.len()).sum();
        let old = || {
            let name = preset_name(black_box(&query)).unwrap();
            let (gi, ii) = find(&all_groups(black_box(&s)), name, None).unwrap();
            let shape = all_groups(&s).swap_remove(gi).items.swap_remove(ii);
            fit(&shape.path, rect, true)
        };
        let new = || {
            let at = locate(black_box(&s), black_box(&query), "shape.presets.place").unwrap().unwrap();
            fit(shape_at(&s, at).unwrap().1, rect, true)
        };
        assert_eq!(old(), new());
        for (label, run) in [("original", &old as &dyn Fn() -> Path), ("borrowed", &new)] {
            let mut samples = [0_u128; 7];
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..200 {
                    black_box(run());
                }
                *sample = start.elapsed().as_nanos() / 200;
            }
            samples.sort_unstable();
            println!("shape lookup and fit, {count} shapes, {preset}, {label}, median {} ns/op", samples[3]);
        }
    }
}
