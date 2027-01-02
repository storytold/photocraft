//! TIFFs with old-style JPEG compression (Compression 6) open with the colours of the JPEG data, in each layout
//! writers used for it, tiled or in strips; damaged ones are refused or opened, never a panic.

use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType, encode};

const W: u32 = 80;
const H: u32 = 56;

/// Colour bars over a brightness ramp, `w` x `h` pixels from `(x0, y0)` of the picture.
fn picture(x0: u32, y0: u32, w: u32, h: u32) -> Vec<u8> {
    let bars = [[220, 40, 30], [30, 190, 60], [40, 60, 210], [230, 200, 40], [128, 128, 128]];
    (y0..y0 + h).flat_map(|y| (x0..x0 + w).flat_map(move |x| bars[(x / 16) as usize % 5].map(|c: u32| (c * (100 + y) / 160) as u8))).collect()
}

fn jpeg(x0: u32, y0: u32, w: u32, h: u32, subsampled: bool) -> Vec<u8> {
    let image = Image::from_raw(w, h, ChannelLayout::Rgb, SampleType::U8, picture(x0, y0, w, h)).unwrap();
    encode(&image, Format::Jpeg, &EncodeOptions { jpeg_quality: 95, jpeg_chroma_subsampling: subsampled, ..Default::default() }).unwrap()
}

/// The payloads of the segments with `marker` before the scan, and the entropy-coded data without its EOI.
fn segments(jpeg: &[u8], marker: u8) -> (Vec<&[u8]>, &[u8]) {
    let (mut at, mut found) = (2, Vec::new());
    loop {
        let len = usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        if jpeg[at + 1] == marker {
            found.push(&jpeg[at + 4..at + 2 + len]);
        }
        at += 2 + len;
        if jpeg[at - len - 1] == 0xDA {
            return (found, &jpeg[at..jpeg.len() - 2]);
        }
    }
}

/// A TIFF being put together: its bytes so far and the directory's entries (LONG values).
struct File {
    bytes: Vec<u8>,
    big_endian: bool,
    entries: Vec<(u16, Vec<u32>)>,
}

impl File {
    fn new(big_endian: bool) -> File {
        let bytes = if big_endian { b"MM\0*\0\0\0\0".to_vec() } else { b"II*\0\0\0\0\0".to_vec() };
        let entries = [(256, W), (257, H), (259, 6), (262, 6), (277, 3), (284, 1)].map(|(t, v)| (t, vec![v])).to_vec();
        File { bytes, big_endian, entries: [entries, vec![(258, vec![8, 8, 8])]].concat() }
    }

    fn long(&self, v: u32) -> [u8; 4] {
        if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() }
    }

    fn short(&self, v: u16) -> [u8; 2] {
        if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() }
    }

    fn put(&mut self, data: &[u8]) -> u32 {
        self.bytes.resize(self.bytes.len().next_multiple_of(2), 0);
        self.bytes.extend_from_slice(data);
        (self.bytes.len() - data.len()) as u32
    }

    fn set(&mut self, tag: u16, values: &[u32]) {
        self.entries.push((tag, values.to_vec()));
    }

    /// Adds `chunks` as strips of `side` rows, or as tiles of `side` pixels.
    fn chunks(&mut self, chunks: &[Vec<u8>], side: u32, tiled: bool) {
        let at: Vec<u32> = chunks.iter().map(|c| self.put(c)).collect();
        let len: Vec<u32> = chunks.iter().map(|c| c.len() as u32).collect();
        let (offsets, counts) = if tiled { (324, 325) } else { (273, 279) };
        self.set(offsets, &at);
        self.set(counts, &len);
        if tiled {
            self.set(322, &[side]);
            self.set(323, &[side]);
        } else {
            self.set(278, &[side]);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.entries.sort();
        let mut dir = self.short(self.entries.len() as u16).to_vec();
        for (tag, values) in self.entries.clone() {
            let data: Vec<u8> = values.iter().flat_map(|v| self.long(*v)).collect();
            let value = if values.len() == 1 {
                data
            } else {
                let at = self.put(&data);
                self.long(at).to_vec()
            };
            dir.extend([&self.short(tag)[..], &self.short(4), &self.long(values.len() as u32), &value].concat());
        }
        dir.extend([0; 4]);
        let at = self.put(&dir);
        let at = self.long(at);
        self.bytes[4..8].copy_from_slice(&at);
        self.bytes
    }
}

/// The strips (rows of `side`) or tiles of the picture as JPEG streams.
fn streams(side: u32, tiled: bool, subsampled: bool) -> Vec<Vec<u8>> {
    let columns = if tiled { W.div_ceil(side) } else { 1 };
    (0..H.div_ceil(side))
        .flat_map(|r| (0..columns).map(move |c| (r, c)))
        .map(|(r, c)| if tiled { jpeg(c * side, r * side, side, side, subsampled) } else { jpeg(0, r * side, W, side.min(H - r * side), subsampled) })
        .collect()
}

/// Every strip or tile a complete JPEG stream.
fn complete_streams(side: u32, tiled: bool, big_endian: bool) -> Vec<u8> {
    let mut f = File::new(big_endian);
    f.chunks(&streams(side, tiled, true), side, tiled);
    f.finish()
}

/// JPEGInterchangeFormat points at the whole stream, the one strip at the entropy-coded data in it.
fn interchange_format() -> Vec<u8> {
    let stream = jpeg(0, 0, W, H, true);
    let data = segments(&stream, 0).1.len() as u32;
    let mut f = File::new(false);
    let at = f.put(&stream);
    f.set(513, &[at]);
    f.set(514, &[stream.len() as u32]);
    f.set(273, &[at + stream.len() as u32 - 2 - data]);
    f.set(279, &[data]);
    f.set(278, &[H]);
    f.finish()
}

/// The tables in tags 519 to 521, the strips or tiles entropy-coded data only.
fn tables_in_tags(side: u32, tiled: bool, subsampled: bool, big_endian: bool) -> Vec<u8> {
    let streams = streams(side, tiled, subsampled);
    let mut f = tag_tables(&streams, subsampled, big_endian);
    let data: Vec<Vec<u8>> = streams.iter().map(|s| segments(s, 0).1.to_vec()).collect();
    f.chunks(&data, side, tiled);
    f.finish()
}

/// A file with the tables of `streams` in tags 519 to 521.
fn tag_tables(streams: &[Vec<u8>], subsampled: bool, big_endian: bool) -> File {
    let mut f = File::new(big_endian);
    let sampling = if subsampled { 2 } else { 1 };
    f.set(530, &[sampling, sampling]);
    f.set(512, &[1]);
    let q = segments(&streams[0], 0xDB).0.concat();
    let huffman = segments(&streams[0], 0xC4).0.concat();
    let q: Vec<u32> = q.as_chunks::<65>().0.iter().map(|t| f.put(&t[1..])).collect();
    let (mut dc, mut ac, mut rest) = (Vec::new(), Vec::new(), &huffman[..]);
    while !rest.is_empty() {
        let len = 17 + rest[1..17].iter().map(|n| usize::from(*n)).sum::<usize>();
        let at = f.put(&rest[1..len]);
        if rest[0] >> 4 == 0 {
            dc.push(at)
        } else {
            ac.push(at)
        }
        rest = &rest[len..];
    }
    for (tag, tables) in [(519, q), (520, dc), (521, ac)] {
        f.set(tag, &[tables[0], tables[1], tables[1]]);
    }
    f
}

/// The whole picture as one strip of entropy-coded data with a restart marker after each row of blocks, whose interval
/// is in tag 515.
fn restart_intervals_in_a_tag() -> Vec<u8> {
    let rows = streams(16, false, true);
    let mut data = segments(&rows[0], 0).1.to_vec();
    for (i, row) in rows.iter().enumerate().skip(1) {
        data.extend([0xFF, 0xD0 + (i as u8 - 1) % 8]);
        data.extend_from_slice(segments(row, 0).1);
    }
    let mut f = tag_tables(&rows, true, false);
    f.set(515, &[W / 16]);
    f.chunks(&[data], H, false);
    f.finish()
}

/// One strip, or one tile larger than the picture, that is a complete stream but lacks its byte count, or whose rows
/// per strip would cut the picture into more strips.
fn one_stream(tiled: bool, counted: bool) -> Vec<u8> {
    let mut f = File::new(false);
    if tiled {
        f.chunks(&streams(96, true, true), 96, true);
    } else {
        f.chunks(&[jpeg(0, 0, W, H, true)], if counted { 16 } else { H }, false);
    }
    if !counted {
        f.entries.retain(|(tag, _)| !matches!(tag, 279 | 325));
    }
    f.finish()
}

/// JPEGInterchangeFormat points at the whole stream, the one strip at a stream of the first rows only.
fn interchange_format_and_a_partial_strip() -> Vec<u8> {
    let stream = jpeg(0, 0, W, H, true);
    let mut f = File::new(false);
    let at = f.put(&stream);
    f.set(513, &[at]);
    f.set(514, &[stream.len() as u32]);
    f.chunks(&[jpeg(0, 0, W, 16, true)], 16, false);
    f.finish()
}

fn files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("one stream of the whole image beside a partial strip", interchange_format_and_a_partial_strip()),
        ("one strip without a byte count", one_stream(false, false)),
        ("one tile without a byte count", one_stream(true, false)),
        ("one stream with rows for more strips", one_stream(false, true)),
        ("tables in tags, restart intervals", restart_intervals_in_a_tag()),
        ("strips of complete streams", complete_streams(16, false, false)),
        ("tiles of complete streams, big-endian", complete_streams(32, true, true)),
        ("one stream of the whole image", interchange_format()),
        ("tables in tags, strips", tables_in_tags(16, false, true, false)),
        ("tables in tags, strips, big-endian", tables_in_tags(16, false, false, true)),
        ("tables in tags, tiles", tables_in_tags(32, true, true, false)),
    ]
}

#[test]
fn every_layout_opens_with_the_pictures_colours() {
    let want = picture(0, 0, W, H);
    for (name, file) in files() {
        let doc = photocraft_io::import("scan.tif", &file).unwrap_or_else(|e| panic!("{name}: {e}")).document;
        assert_eq!((doc.size.width, doc.size.height), (W, H), "{name}");
        let mut got = vec![[0u8; 4]; (W * H) as usize];
        doc.layers[0].surface().unwrap().read_rgba8_into(doc.bounds(), &mut got);
        // Away from the bars' edges, where subsampled chroma mixes two bars.
        for (i, (got, want)) in got.iter().zip(want.as_chunks::<3>().0).enumerate().filter(|(i, _)| (4..12).contains(&(i % W as usize % 16))) {
            let near = got[..3].iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 12);
            assert!(near, "{name}: pixel {}, {} is {got:?}, not {want:?}", i % W as usize, i / W as usize);
        }
    }
}

#[test]
fn damaged_files_never_panic() {
    for (_, file) in files() {
        for len in (0..file.len()).step_by(401) {
            let _ = photocraft_io::import("scan.tif", &file[..len]);
        }
        // Bytes of the directory (the end of the file) and of the JPEG headers at its start, set to an extreme.
        for at in (8..600.min(file.len())).step_by(37).chain((file.len().saturating_sub(260)..file.len()).step_by(5)) {
            let mut bad = file.clone();
            bad[at] = if bad[at] == 0 { 0xFF } else { 0 };
            let _ = photocraft_io::import("scan.tif", &bad);
        }
    }
}
