//! The colour index is built on every core: it holds each selected colour once, whatever the parts.

use super::{ColorMatcher, ColorNode, ColorSink};

fn colors(n: usize, levels: u64) -> Vec<[f32; 4]> {
    let mut seed = 11;
    (0..n)
        .map(|_| std::array::from_fn(|c| if c == 3 { 1.0 } else { (crate::photo_util::splitmix64(&mut seed) % levels) as f32 / (levels - 1) as f32 }))
        .collect()
}

fn sorted(mut v: Vec<[f32; 4]>) -> Vec<[u32; 4]> {
    let mut v: Vec<_> = v.drain(..).map(|c| c.map(f32::to_bits)).collect();
    v.sort_unstable();
    v
}

#[test]
fn the_index_holds_each_selected_color_once() {
    // Few colours repeated across many parts, and many colours seen about once.
    for (n, levels) in [(300_000, 8), (200_000, 1 << 20)] {
        let px = colors(n, levels);
        let part = 1000;
        let read = |i: usize, sink: &mut ColorSink| {
            px[i * part..(i + 1) * part].iter().for_each(|c| sink.add(*c));
            Ok(())
        };
        let matcher = ColorMatcher::from_parts(n / part, read, 0.0).unwrap();
        let mut want = sorted(px.clone());
        want.dedup();
        assert_eq!(sorted(matcher.tree.points.clone()), want);
        assert!(px.iter().step_by(37).all(|c| matcher.matches(*c)));
    }
}

#[test]
fn every_color_is_under_exactly_one_leaf_inside_its_branches() {
    // Past the size at which halves are built side by side.
    let matcher = ColorMatcher::new(colors(120_000, 1 << 20), 0.0).unwrap();
    let tree = &matcher.tree;
    let mut covered = vec![0u8; tree.points.len()];
    let mut stack = vec![(tree.nodes.len() - 1, [f32::MIN; 4], [f32::MAX; 4])];
    let mut visited = 0;
    while let Some((at, lo, hi)) = stack.pop() {
        visited += 1;
        match &tree.nodes[at] {
            ColorNode::Leaf { start, end } => {
                for i in *start..*end {
                    covered[i] += 1;
                    assert!((0..4).all(|c| lo[c] <= tree.points[i][c] && tree.points[i][c] <= hi[c]));
                }
            }
            ColorNode::Branch { min, max, left, right } => stack.extend([(*left, *min, *max), (*right, *min, *max)]),
        }
    }
    assert_eq!(visited, tree.nodes.len());
    assert!(covered.iter().all(|n| *n == 1));
}

/// The iterator is read a block at a time: one with too many colours is refused long before its
/// end, and the colours of every block are in the index.
#[test]
fn a_long_iterator_is_not_collected() {
    let color = |i: u32| [i as f32, 0.0, 0.0, 1.0];
    let mut taken = 0u32;
    let endless = std::iter::from_fn(|| {
        taken += 1;
        assert!(taken < 5_000_000, "still reading");
        Some(color(taken))
    });
    assert!(ColorMatcher::with_budget(endless, 0.0, 1000 * super::COLOR_INDEX_BYTES).is_err());

    let matcher = ColorMatcher::new((0..2_500_000).map(|i| color(i % 1_200_000)), 0.0).unwrap();
    assert_eq!(matcher.tree.points.len(), 1_200_000);
    assert!([0, 1_048_575, 1_048_576, 1_199_999].iter().all(|i| matcher.matches(color(*i))));
}

#[test]
fn both_zeros_are_one_color_and_a_part_that_fails_is_reported() {
    let matcher = ColorMatcher::new([[0.0, 0.5, 0.5, 1.0], [-0.0, 0.5, 0.5, 1.0]], 0.0).unwrap();
    assert_eq!(matcher.tree.points.len(), 1);
    assert!(matcher.matches([-0.0, 0.5, 0.5, 1.0]));
    let error = ColorMatcher::from_parts(200, |i, _| if i == 150 { Err("unreadable".into()) } else { Ok(()) }, 0.0).unwrap_err();
    assert_eq!(error, "unreadable");
}
