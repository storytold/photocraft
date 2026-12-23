//! The reference application's measured rim of the aliased (Pencil) round tip in RGB documents
//! (#17698, #17699): which pixels on the edge of the disc a one-dab click paints.
//!
//! The reference's rim is not a plain disc: from 100 px up its edge strays up to half a pixel in
//! and out along the rim, and in 8-bit documents a hardness below 100 drops single rim pixels
//! from 17 px up. No radius, area-coverage or polygon rule we tried reproduces the measured pixels,
//! so each measured size keeps the measured set: a squared radius plus the few pixels on the other
//! side of it. Sizes not listed here (and 1 to 13, 20, 25 and 60, which the plain disc already
//! matches) keep the disc of [`super::RoundTip`].
//!
//! Offsets are doubled, so they are whole numbers for both pixel-centred (odd) and corner-centred
//! (even) tips: a pixel whose centre lies `dx`, `dy` from the dab's centre is `(2dx, 2dy)`. The rim
//! is the same in all eight octants, so `flipped` lists only offsets with `a >= b >= 0`.

/// The tip's depth class the rim was measured in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RimDepth {
    /// 8-bit RGB: hardness matters.
    Rgb8,
    /// 16-bit RGB: hardness changes nothing.
    Rgb16,
}

/// One size's rim at hardness `from` (in percent) and above, down to the next band.
#[derive(Debug)]
pub(crate) struct RimBand {
    from: f32,
    /// Squared doubled radius: a pixel is painted when `a² + b² <= limit`, unless flipped.
    limit: u32,
    /// Pixels on the other side of `limit`, sorted.
    flipped: &'static [(u16, u16)],
}

struct RimSize {
    size: u16,
    bands: &'static [RimBand],
}

impl RimBand {
    /// Whether the pixel at doubled offset (`a`, `b`) from the dab's centre is painted.
    pub(crate) fn covers(&self, a: i32, b: i32) -> bool {
        let (a, b) = (a.unsigned_abs(), b.unsigned_abs());
        let (a, b) = if a >= b { (a, b) } else { (b, a) };
        let inside = a.saturating_mul(a).saturating_add(b.saturating_mul(b)) <= self.limit;
        let flipped = u16::try_from(a).ok().zip(u16::try_from(b).ok()).is_some_and(|k| self.flipped.binary_search(&k).is_ok());
        inside != flipped
    }
}

/// The measured rim for a tip `diameter` pixels across at `hardness` (0 to 1), or `None` where
/// the reference wasn't measured. A hardness between two measured values takes the nearer one.
pub(crate) fn measured_rim(depth: RimDepth, diameter: f32, hardness: f32) -> Option<&'static RimBand> {
    let table = match depth {
        RimDepth::Rgb8 => RGB8,
        RimDepth::Rgb16 => RGB16,
    };
    if !diameter.is_finite() || !hardness.is_finite() {
        return None;
    }
    let size = table.iter().find(|s| (f32::from(s.size) - diameter).abs() < 1e-3)?;
    let percent = hardness.clamp(0.0, 1.0) * 100.0;
    size.bands.iter().find(|b| percent >= b.from)
}

static RGB8: &[RimSize] = &[
    RimSize { size: 17, bands: &[RimBand { from: 82.5, limit: 288, flipped: &[] }, RimBand { from: 0.0, limit: 272, flipped: &[] }] },
    RimSize { size: 30, bands: &[RimBand { from: 62.5, limit: 898, flipped: &[] }, RimBand { from: 0.0, limit: 890, flipped: &[] }] },
    RimSize {
        size: 35,
        bands: &[
            RimBand { from: 62.5, limit: 1224, flipped: &[] },
            RimBand { from: 37.5, limit: 1220, flipped: &[] },
            RimBand { from: 13.0, limit: 1220, flipped: &[(34, 8)] },
            RimBand { from: 0.0, limit: 1192, flipped: &[] },
        ],
    },
    RimSize { size: 40, bands: &[RimBand { from: 37.5, limit: 1594, flipped: &[] }, RimBand { from: 0.0, limit: 1586, flipped: &[] }] },
    RimSize {
        size: 45,
        bands: &[
            RimBand { from: 62.5, limit: 2020, flipped: &[] },
            RimBand { from: 37.5, limit: 2020, flipped: &[(42, 16)] },
            RimBand { from: 0.0, limit: 2000, flipped: &[] },
        ],
    },
    RimSize {
        size: 50,
        bands: &[
            RimBand { from: 82.5, limit: 2498, flipped: &[] },
            RimBand { from: 13.0, limit: 2482, flipped: &[] },
            RimBand { from: 0.0, limit: 2482, flipped: &[(49, 9)] },
        ],
    },
    RimSize {
        size: 75,
        bands: &[
            RimBand { from: 82.5, limit: 5620, flipped: &[] },
            RimBand { from: 62.5, limit: 5620, flipped: &[(74, 12)] },
            RimBand { from: 37.5, limit: 5608, flipped: &[] },
            RimBand { from: 13.0, limit: 5584, flipped: &[] },
            RimBand { from: 0.0, limit: 5576, flipped: &[] },
        ],
    },
    RimSize {
        size: 100,
        bands: &[
            RimBand { from: 75.0, limit: 10018, flipped: &[] },
            RimBand { from: 25.0, limit: 9962, flipped: &[] },
            RimBand { from: 0.0, limit: 9922, flipped: &[] },
        ],
    },
    RimSize {
        size: 150,
        bands: &[
            RimBand { from: 75.0, limit: 22522, flipped: &[] },
            RimBand { from: 25.0, limit: 22442, flipped: &[(133, 69), (149, 15)] },
            RimBand { from: 0.0, limit: 22354, flipped: &[(139, 55), (147, 27)] },
        ],
    },
    RimSize {
        size: 200,
        bands: &[
            RimBand { from: 75.0, limit: 39994, flipped: &[(153, 129), (175, 97), (187, 71)] },
            RimBand { from: 25.0, limit: 39850, flipped: &[(149, 133), (159, 121)] },
            RimBand { from: 0.0, limit: 39730, flipped: &[(143, 139), (145, 137), (191, 57), (199, 11)] },
        ],
    },
    RimSize {
        size: 300,
        bands: &[
            RimBand { from: 75.0, limit: 90082, flipped: &[(221, 203), (223, 201), (235, 187), (279, 111), (297, 43), (299, 25)] },
            RimBand { from: 25.0, limit: 89690, flipped: &[(215, 209), (231, 191), (239, 181), (253, 161), (275, 119), (289, 79), (299, 17)] },
            RimBand { from: 0.0, limit: 89330, flipped: &[(227, 195), (235, 185)] },
        ],
    },
    RimSize {
        size: 500,
        bands: &[
            RimBand {
                from: 75.0,
                limit: 250282,
                flipped: &[
                    (357, 351),
                    (359, 349),
                    (377, 329),
                    (379, 327),
                    (391, 313),
                    (445, 229),
                    (447, 225),
                    (465, 185),
                    (467, 179),
                    (471, 169),
                    (485, 123),
                    (493, 85),
                    (497, 57),
                    (499, 35),
                ],
            },
            RimBand {
                from: 25.0,
                limit: 249202,
                flipped: &[
                    (357, 349),
                    (359, 347),
                    (361, 345),
                    (363, 343),
                    (369, 337),
                    (379, 325),
                    (389, 313),
                    (417, 275),
                    (447, 223),
                    (449, 219),
                    (457, 201),
                    (459, 197),
                    (489, 101),
                    (499, 7),
                    (499, 9),
                    (499, 11),
                    (499, 13),
                ],
            },
            RimBand {
                from: 0.0,
                limit: 248202,
                flipped: &[
                    (369, 335),
                    (371, 333),
                    (385, 317),
                    (393, 307),
                    (399, 299),
                    (405, 291),
                    (413, 279),
                    (417, 273),
                    (437, 239),
                    (461, 189),
                    (465, 179),
                    (473, 157),
                    (487, 105),
                ],
            },
        ],
    },
];

static RGB16: &[RimSize] = &[
    RimSize { size: 75, bands: &[RimBand { from: 0.0, limit: 5636, flipped: &[] }] },
    RimSize { size: 100, bands: &[RimBand { from: 0.0, limit: 10018, flipped: &[] }] },
];
