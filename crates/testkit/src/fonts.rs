//! Test fonts made from a bundled face: a new family name and renamed OpenType feature tags, so a
//! test can have a font that offers a feature (`hkna`, `ital`, …) no bundled face has.

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let b: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(b)).ok()
}

/// The table-directory record of `tag` in an sfnt.
fn table_record(bytes: &[u8], tag: &[u8; 4]) -> Option<usize> {
    let count = u16_at(bytes, 4)?;
    (0..count).map(|i| 12 + i * 16).find(|r| bytes.get(*r..*r + 4) == Some(tag.as_slice()))
}

/// `source` (one TrueType/OpenType face) with the family name `family` and, in its GSUB feature
/// list, every feature tag `from` renamed to `to` for each `(from, to)` of `renames`. `None` when
/// the face has no `name` or `GSUB` table, or no feature tagged one of the `from` tags.
pub fn face_with_features(source: &[u8], family: &str, renames: &[(&[u8; 4], &[u8; 4])]) -> Option<Vec<u8>> {
    let mut bytes = source.to_vec();
    // GSUB: header (version 4 bytes, ScriptList, FeatureList, LookupList offsets), then the
    // FeatureList: a count and 6-byte records (tag, offset).
    let gsub = u32_at(&bytes, table_record(&bytes, b"GSUB")? + 8)?;
    let features = gsub + u16_at(&bytes, gsub + 6)?;
    let count = u16_at(&bytes, features)?;
    for (from, to) in renames {
        let mut found = false;
        for record in (0..count).map(|i| features + 2 + i * 6) {
            let tag = bytes.get_mut(record..record + 4)?;
            if tag == from.as_slice() {
                tag.copy_from_slice(to.as_slice());
                found = true;
            }
        }
        if !found {
            return None;
        }
    }
    // A new `name` table at the end of the file: family, subfamily, PostScript and typographic names.
    let record = table_record(&bytes, b"name")?;
    let ps: String = family.chars().filter(char::is_ascii_alphanumeric).collect();
    let names = [(1u16, family), (2, "Regular"), (6, ps.as_str()), (16, family), (17, "Regular")];
    let header_len = u16::try_from(6 + names.len() * 12).ok()?;
    let mut table: Vec<u8> = [0u16, u16::try_from(names.len()).ok()?, header_len].iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut strings = Vec::new();
    for (id, value) in names {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, u16::try_from(encoded.len()).ok()?, u16::try_from(strings.len()).ok()?] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let offset = u32::try_from(bytes.len()).ok()?;
    let len = u32::try_from(table.len()).ok()?;
    bytes.get_mut(record + 8..record + 12)?.copy_from_slice(&offset.to_be_bytes());
    bytes.get_mut(record + 12..record + 16)?.copy_from_slice(&len.to_be_bytes());
    bytes.extend(table);
    Some(bytes)
}
