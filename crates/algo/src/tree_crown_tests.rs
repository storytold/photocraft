use super::render2::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

fn draw(base_tree_type: u32, leaves_amount: f32) -> Surface {
    let spec = TreeSpec { base_tree_type, leaves_amount, ..Default::default() };
    let area = Rect::new(0, 0, 400, 300);
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &tree(&spec, area), area, None);
    surface
}

/// Fraction of pixels covered in the upper `share` of the tree's bounding box.
fn upper_coverage(surface: &Surface, share: f32) -> f32 {
    let b = surface.content_bounds();
    if b.is_empty() {
        return 0.0;
    }
    let h = ((b.height() as f32) * share).round().max(1.0) as i32;
    let y_end = (b.y0 + h).min(b.y1);
    let mut hit = 0usize;
    let mut total = 0usize;
    for y in b.y0..y_end {
        for x in b.x0..b.x1 {
            total += 1;
            if surface.rgba(x, y)[3] > 0.1 {
                hit += 1;
            }
        }
    }
    hit as f32 / total.max(1) as f32
}

/// Fraction of pixels covered in the inner crown band (`y0 + 25%..65%`, middle 60% width).
fn inner_crown_coverage(surface: &Surface) -> f32 {
    let b = surface.content_bounds();
    if b.is_empty() {
        return 0.0;
    }
    let y0 = b.y0 + ((b.height() as f32) * 0.25).round() as i32;
    let y1 = b.y0 + ((b.height() as f32) * 0.65).round() as i32;
    let x0 = b.x0 + ((b.width() as f32) * 0.20).round() as i32;
    let x1 = b.x1 - ((b.width() as f32) * 0.20).round() as i32;
    let mut hit = 0usize;
    let mut total = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            total += 1;
            if surface.rgba(x, y)[3] > 0.1 {
                hit += 1;
            }
        }
    }
    hit as f32 / total.max(1) as f32
}

#[test]
fn oak_crown_is_dense_at_70_and_fills_inner_branches() {
    let bare = draw(1, 0.0);
    let cov70 = upper_coverage(&draw(1, 70.0), 0.60);
    assert!(cov70 > 0.56, "expected oak upper 60% coverage > 0.56 at leavesAmount=70, got {cov70:.3}");
    let inner_bare = inner_crown_coverage(&bare);
    let inner_70 = inner_crown_coverage(&draw(1, 70.0));
    assert!(inner_70 > inner_bare + 0.35, "expected leaves along inner branches: bare={inner_bare:.3}, 70={inner_70:.3}");
}

#[test]
fn leaves_amount_grows_from_bare_branches_to_closed_crown() {
    let area = Rect::new(0, 0, 400, 300);
    let bare_prims = tree(&TreeSpec { base_tree_type: 1, leaves_amount: 0.0, ..Default::default() }, area);
    assert!(!bare_prims.is_empty());
    assert!(bare_prims.iter().all(|p| matches!(p.shape, Shape::Capsule { .. })), "bare oak has no leaf ellipses");

    let mut prev = upper_coverage(&draw(1, 0.0), 0.60);
    for amount in [30.0, 70.0, 100.0] {
        let cov = upper_coverage(&draw(1, amount), 0.60);
        assert!(cov > prev, "coverage did not grow at leavesAmount={amount}: prev={prev:.3}, cov={cov:.3}");
        prev = cov;
    }
    assert!(prev > 0.64, "expected closed crown at leavesAmount=100, got {prev:.3}");
}

#[test]
fn bare_trees_stay_bare_and_palms_and_bamboo_keep_their_form() {
    let area = Rect::new(0, 0, 400, 300);
    // Bare Winter Tree (13) and Dead Tree (30) stay bare even at leavesAmount=100.
    for kind in [13, 30] {
        let at0 = tree(&TreeSpec { base_tree_type: kind, leaves_amount: 0.0, ..Default::default() }, area);
        let at100 = tree(&TreeSpec { base_tree_type: kind, leaves_amount: 100.0, ..Default::default() }, area);
        assert_eq!(at0, at100, "bare tree {kind} must stay bare");
    }
    // Palms (4, 19, 31) and Bamboo (8) keep their form and respond to leavesAmount.
    for kind in [4, 8, 19, 31] {
        let at0 = tree(&TreeSpec { base_tree_type: kind, leaves_amount: 0.0, ..Default::default() }, area);
        let at70 = tree(&TreeSpec { base_tree_type: kind, leaves_amount: 70.0, ..Default::default() }, area);
        assert!(at70.len() > at0.len(), "palm/bamboo {kind} should still grow foliage");
    }
}

#[test]
fn a_higher_leaves_amount_only_adds_leaves_and_moves_nothing() {
    let area = Rect::new(0, 0, 400, 300);
    for seed in [0, 7] {
        let oak = |leaves_amount| tree(&TreeSpec { base_tree_type: 1, leaves_amount, seed, ..Default::default() }, area);
        let branches = |p: &[Prim]| p.iter().copied().filter(|p| matches!(p.shape, Shape::Capsule { .. })).collect::<Vec<_>>();
        let mut prev = oak(0.0);
        let bare = branches(&prev);
        for amount in [10.0, 30.0, 50.0, 70.0, 100.0] {
            let next = oak(amount);
            assert_eq!(branches(&next), bare, "seed {seed}: branches moved at {amount}");
            let mut rest = next.iter();
            assert!(prev.iter().all(|leaf| rest.any(|p| p == leaf)), "seed {seed}: a leaf moved or vanished at {amount}");
            assert!(next.len() > prev.len(), "seed {seed}: no new leaves at {amount}");
            prev = next;
        }
    }
}

#[test]
fn other_trees_keep_their_foliage() {
    // Counted before the Oak got its own crown: a Young Sapling (29, branching) and a Pine (3, conifer). Any change to
    // where their leaves go, or to the order of their random draws, changes these.
    for (kind, amount, prims) in [(29, 0.0, 82), (29, 50.0, 124), (29, 100.0, 162), (3, 0.0, 274), (3, 50.0, 2591), (3, 100.0, 4656)] {
        let spec = TreeSpec { base_tree_type: kind, leaves_amount: amount, ..Default::default() };
        assert_eq!(tree(&spec, Rect::new(0, 0, 400, 300)).len(), prims, "tree {kind} at {amount}");
    }
}

#[test]
#[ignore]
fn measure_oak_and_24mp() {
    for amt in [0.0, 50.0, 70.0, 100.0] {
        let s = draw(1, amt);
        let u = upper_coverage(&s, 0.60);
        let inn = inner_crown_coverage(&s);
        let prims = tree(&TreeSpec { base_tree_type: 1, leaves_amount: amt, ..Default::default() }, Rect::new(0, 0, 400, 300)).len();
        println!("400x300 oak amt={amt}: upper60={u:.3} inner={inn:.3} prims={prims}");
    }
    let area = Rect::new(0, 0, 6000, 4000);
    for (name, kind) in [("oak", 1), ("willow", 6)] {
        let mut s = Surface::new(PixelFormat::RGBA8);
        let spec = TreeSpec { base_tree_type: kind, leaves_amount: 100.0, ..Default::default() };
        let t = std::time::Instant::now();
        let prims = tree(&spec, area);
        let n = prims.len();
        composite(&mut s, &prims, area, None);
        println!("6000x4000 {name} amt=100: {:?} ({n} prims)", t.elapsed());
    }
}
