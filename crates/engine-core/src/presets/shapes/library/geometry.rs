//! Geometry in the 100-unit shape box.

pub(super) const SHAPES: &[(&str, &str)] = &[
    ("Pentagon", "M 50 2 L 98 37 80 94 20 94 2 37 Z"),
    ("Hexagon", "M 25 7 L 75 7 100 50 75 93 25 93 0 50 Z"),
    ("Octagon", "M 30 2 L 70 2 98 30 98 70 70 98 30 98 2 70 2 30 Z"),
    ("Trapezoid", "M 23 14 L 77 14 100 86 0 86 Z"),
    ("Parallelogram", "M 28 14 L 100 14 72 86 0 86 Z"),
    ("Right Triangle", "M 4 4 L 96 96 4 96 Z"),
    ("Semicircle", "M 0 75 C 0 47.386 22.386 25 50 25 C 77.614 25 100 47.386 100 75 Z"),
    ("Quarter Circle", "M 4 4 C 55 4 96 45 96 96 L 4 96 Z"),
    ("Arch", "M 8 96 L 8 46 C 8 23 27 4 50 4 C 73 4 92 23 92 46 L 92 96 72 96 72 46 C 72 17 28 17 28 46 L 28 96 Z"),
    ("Hourglass", "M 12 4 L 88 4 88 17 60 50 88 83 88 96 12 96 12 83 40 50 12 17 Z"),
];
