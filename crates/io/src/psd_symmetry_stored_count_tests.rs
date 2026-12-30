//! Synthetic descriptors and outlines for PSD symmetry counts (#25447).

use super::*;
use photocraft_doc::Subpath;

#[test]
fn saved_count_survives_an_outline_with_a_different_spoke_count() {
    let path = Path::new((1..=7).map(|x| Subpath::polyline(&[(0.0, 0.0), (f64::from(x), 1.0)])).collect());
    for mode in [RADIAL, MANDALA] {
        let mut sym = fresh(SYMMETRY);
        set(&mut sym, MODE, Value::Enumerated { type_id: Id::new(MODE_ENUM), value: Id::new(mode) });
        for count in [None, Some(0), Some(5), Some(100)] {
            if let Some(n) = count {
                set(&mut sym, COUNT, Value::Integer(n));
            }
            let symmetry = symmetry_of(&sym, &path, true);
            // Write a fresh descriptor so retaining the input bytes cannot mask a lost count.
            let named = NamedPath { path: path.clone(), symmetry: Some(symmetry), ..Default::default() };
            let written = entry(&named, None);
            let saved = written.get(SYMMETRY).and_then(object).unwrap();
            let expected = count.unwrap_or(path.subpaths.len() as i32);
            assert_eq!(saved.get(COUNT), Some(&Value::Integer(expected)), "{mode}, stored {count:?}");
        }
    }
}
