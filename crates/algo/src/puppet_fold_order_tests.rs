use super::*;
use photocraft_color::PixelFormat;

#[test]
fn folded_end_covers_the_crossing_until_the_last_pin_moves_back() {
    let bounds = Rect::new(100, 330, 900, 370);
    let mut src = Surface::new(PixelFormat::RGBA8);
    for (i, color) in [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0, 1.0],
        [1.0, 0.0, 1.0, 1.0],
        [0.0, 1.0, 1.0, 1.0],
        [0.5, 0.5, 0.5, 1.0],
        [1.0, 0.5, 0.0, 1.0],
    ]
    .iter()
    .enumerate()
    {
        let x = 100 + i as i32 * 100;
        src.fill_rect(Rect::new(x, 330, x + 100, 370), color);
    }
    let pins = [(120.0, [120.0, 350.0]), (300.0, [300.0, 350.0]), (500.0, [500.0, 350.0]), (700.0, [600.0, 500.0]), (880.0, [250.0, 250.0])]
        .into_iter()
        .map(|(x, dst)| PuppetPin { src: [x, 350.0], dst, rotate: None, depth: 0 })
        .collect();
    let mut warp = PuppetWarp { pins, mode: PuppetMode::Normal, density: PuppetDensity::Normal, expansion: 2.0 };
    let [default, behind, front] = [0, -1, 1].map(|depth| {
        warp.pins.last_mut().unwrap().depth = depth;
        puppet_warp(&src, bounds, &warp, Interp::Bilinear).unwrap()
    });
    // Locate the crossing independently of its exact position in the solved mesh.
    let mut crossed = false;
    for (back, top, actual) in behind
        .read_region(bounds)
        .chunks_exact(4)
        .zip(front.read_region(bounds).chunks_exact(4))
        .zip(default.read_region(bounds).chunks_exact(4))
        .map(|((back, top), actual)| (back, top, actual))
    {
        if back[2] > 0.99 && back[0] < 0.01 && top[0] > 0.99 && top[2] < 0.01 {
            crossed = true;
            assert!(actual[2] < 0.01 && actual[0] > 0.99, "blue shows through the orange end: {actual:?}");
        }
    }
    assert!(crossed);
}

#[test]
fn an_unfolded_quad_keeps_its_shared_edge_sampling_order() {
    // The two triangles stretch by different amounts. Sorting them by pin would
    // change the sampling footprint on their common diagonal.
    let mesh = PuppetMesh {
        verts: vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]],
        tris: vec![[0, 1, 2], [0, 2, 3]],
        spacing: 4.0,
    };
    let pins = [[0.0, 4.0], [4.0, 0.0]];
    let solver = PuppetSolver::new(mesh, &pins, &[false; 2]);
    let deformed = [[0.0, 0.0], [2.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
    let order = solver.deformed_draw_order(&[0, 0], &pins, &deformed);
    assert_eq!(order, solver.draw_order(&[0, 0], &pins));
    assert_eq!(order, [0, 1]);
}
