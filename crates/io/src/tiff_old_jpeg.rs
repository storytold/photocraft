//! TIFFs with the JPEG compression of TIFF 6.0 (Compression 6, "old-style"), as scanners and fax
//! software wrote them before Technical Note 2 replaced it with Compression 7. The TIFF decoder
//! reads only the latter, so [`modernised`] hands it the same file with each such directory
//! rewritten as Compression 7: the JPEG data itself is kept, never decoded and encoded again.
//!
//! Three layouts are read:
//! - every strip or tile is a complete JPEG stream;
//! - JPEGInterchangeFormat (513) points at one JPEG stream of the whole image, or at its headers
//!   while the strips hold the entropy-coded data;
//! - the quantization and Huffman tables are in tags 519 to 521 and each strip or tile holds
//!   entropy-coded data only.

use craft_tiff::classic::{Ifd, Tiff};

/// Compression, and its values for old-style and new-style JPEG.
const COMPRESSION: u16 = 259;
const OLD_JPEG: u64 = 6;
const NEW_JPEG: u16 = 7;
const PHOTOMETRIC: u16 = 262;
const YCBCR: u16 = 6;
const STRIP_OFFSETS: u16 = 273;
const SAMPLES_PER_PIXEL: u16 = 277;
const ROWS_PER_STRIP: u16 = 278;
const STRIP_BYTE_COUNTS: u16 = 279;
const PLANAR_CONFIGURATION: u16 = 284;
const TILE_WIDTH: u16 = 322;
const TILE_LENGTH: u16 = 323;
const TILE_OFFSETS: u16 = 324;
const TILE_BYTE_COUNTS: u16 = 325;
const JPEG_TABLES: u16 = 347;
/// The tags of old-style JPEG (512 to 521); a rewritten directory leaves them out.
const OLD_JPEG_TAGS: std::ops::RangeInclusive<u16> = 512..=521;
const JPEG_PROC: u16 = 512;
const INTERCHANGE_FORMAT: u16 = 513;
const INTERCHANGE_FORMAT_LENGTH: u16 = 514;
const JPEG_RESTART_INTERVAL: u16 = 515;
const JPEG_Q_TABLES: u16 = 519;
const JPEG_DC_TABLES: u16 = 520;
const JPEG_AC_TABLES: u16 = 521;
const YCBCR_SUB_SAMPLING: u16 = 530;

const SHORT: u16 = 3;
const LONG: u16 = 4;
const UNDEFINED: u16 = 7;

/// Most directories of the main chain that are looked at.
const MAX_PAGES: usize = 1024;

/// `bytes` with every old-style JPEG directory of the main chain rewritten as Compression 7, in
/// the same place of the chain, so page numbers stay. The original bytes stay in front, so every
/// other offset in the file stays valid. `None` when there is nothing to rewrite, or nothing that
/// can be (the decoder then reports the compression as unsupported).
pub(crate) fn modernised(bytes: &[u8]) -> Option<Vec<u8>> {
    let (tiff, first) = Tiff::new(bytes).ok()?;
    // Strips may overlap in a hostile file: what is added is bounded by the file's own size.
    let mut out = Out { data: Vec::new(), base: bytes.len(), limit: bytes.len().saturating_mul(4).saturating_add(1 << 20), big_endian: tiff.big_endian };
    // Where the offset of the directory at hand is stored, and what each rewritten one becomes.
    let (mut link, mut at) = (4usize, first);
    let mut links: Vec<(usize, u32)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while at != 0 && seen.len() < MAX_PAGES && seen.insert(at) {
        let Ok((dir, next)) = tiff.read_ifd(at, 0) else { break };
        let start = usize::try_from(at).ok()?;
        let entries = usize::from(tiff.u16_of(bytes.get(start..start + 2)?.try_into().ok()?));
        let next_link = start + 2 + entries * 12;
        if uint(&tiff, &dir, COMPRESSION) == Some(OLD_JPEG)
            && let Some(page) = Page::read(&tiff, &dir)
            && let Some(new) = page.converted(&mut out)
        {
            let old = bytes.get(start + 2..next_link)?;
            let to = out.directory(old, new, u32::try_from(next).ok()?)?;
            links.push((link, to.offset));
            link = to.next_link;
        } else {
            link = next_link;
        }
        at = next;
    }
    if links.is_empty() {
        return None;
    }
    // Reserved fallibly: a copy that doesn't fit is the decoder's error, not an abort.
    let mut fixed = Vec::new();
    fixed.try_reserve_exact(bytes.len().checked_add(out.data.len())?).ok()?;
    fixed.extend_from_slice(bytes);
    fixed.extend_from_slice(&out.data);
    for (link, to) in links {
        fixed.get_mut(link..link + 4)?.copy_from_slice(&out.long(to));
    }
    Some(fixed)
}

fn uint(tiff: &Tiff<'_>, dir: &Ifd, tag: u16) -> Option<u64> {
    tiff.uint(dir.get(tag)?).ok()
}

fn uints(tiff: &Tiff<'_>, dir: &Ifd, tag: u16) -> Option<Vec<u64>> {
    tiff.uints(dir.get(tag)?).ok()
}

/// `data` from `at`, at most `len` bytes and never past the end of the file.
fn span(data: &[u8], at: u64, len: u64) -> Option<&[u8]> {
    let from = usize::try_from(at).ok()?;
    let rest = data.get(from..)?;
    rest.get(..usize::try_from(len).unwrap_or(usize::MAX).min(rest.len()))
}

/// What is appended to the file.
struct Out {
    data: Vec<u8>,
    /// The size of the original file: where `data` starts.
    base: usize,
    limit: usize,
    big_endian: bool,
}

/// A directory written by [`Out::directory`].
struct Written {
    offset: u32,
    /// Where it stores the offset of the next one.
    next_link: usize,
}

/// A directory entry: its tag, type, count and value bytes.
type NewEntry = (u16, u16, u32, Vec<u8>);

impl Out {
    fn short(&self, v: u16) -> [u8; 2] {
        if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() }
    }

    fn long(&self, v: u32) -> [u8; 4] {
        if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() }
    }

    fn shorts(&self, tag: u16, values: &[u16]) -> Option<NewEntry> {
        Some((tag, SHORT, u32::try_from(values.len()).ok()?, values.iter().flat_map(|v| self.short(*v)).collect()))
    }

    fn longs(&self, tag: u16, values: &[u32]) -> Option<NewEntry> {
        Some((tag, LONG, u32::try_from(values.len()).ok()?, values.iter().flat_map(|v| self.long(*v)).collect()))
    }

    /// Appends the pieces at an even offset; `None` past the limit. The file offset and length.
    fn push(&mut self, pieces: &[&[u8]]) -> Option<(u32, u32)> {
        let len: usize = pieces.iter().map(|p| p.len()).sum();
        if self.data.len().checked_add(len)? > self.limit {
            return None;
        }
        self.data.try_reserve(len + 1).ok()?;
        if !(self.base + self.data.len()).is_multiple_of(2) {
            self.data.push(0);
        }
        let at = u32::try_from(self.base + self.data.len()).ok()?;
        pieces.iter().for_each(|p| self.data.extend_from_slice(p));
        Some((at, u32::try_from(len).ok()?))
    }

    /// Appends the directory of the raw entries `old` without the old-style JPEG tags, with the
    /// entries `new` in place of theirs.
    fn directory(&mut self, old: &[u8], new: Vec<NewEntry>, next: u32) -> Option<Written> {
        let big_endian = self.big_endian;
        let tag_of = |e: &[u8]| if big_endian { u16::from_be_bytes([e[0], e[1]]) } else { u16::from_le_bytes([e[0], e[1]]) };
        let mut entries: Vec<(u16, Vec<u8>)> = old
            .as_chunks::<12>()
            .0
            .iter()
            .map(|e| (tag_of(e), e.to_vec()))
            .filter(|(tag, _)| !OLD_JPEG_TAGS.contains(tag) && new.iter().all(|n| n.0 != *tag))
            .collect();
        for (tag, ty, count, mut value) in new {
            if value.len() > 4 {
                let (at, _) = self.push(&[&value])?;
                value = self.long(at).to_vec();
            }
            value.resize(4, 0);
            let entry = [&self.short(tag)[..], &self.short(ty), &self.long(count), &value].concat();
            entries.push((tag, entry));
        }
        entries.sort_by_key(|e| e.0);
        let mut dir = self.short(u16::try_from(entries.len()).ok()?).to_vec();
        entries.iter().for_each(|(_, e)| dir.extend_from_slice(e));
        dir.extend_from_slice(&self.long(next));
        let (offset, len) = self.push(&[&dir])?;
        Some(Written { offset, next_link: usize::try_from(offset.checked_add(len)?).ok()? - 4 })
    }
}

/// An old-style JPEG directory.
struct Page<'a> {
    data: &'a [u8],
    size: [u32; 2],
    samples: u8,
    photometric: u16,
    tiled: bool,
    /// The strips or tiles, and the size each one's JPEG frame declares.
    chunks: Vec<&'a [u8]>,
    chunk_size: [u32; 2],
    /// JPEGInterchangeFormat's stream.
    stream: Option<&'a [u8]>,
    /// The tables of tags 519 to 521 as JPEG segments, with the frame and scan headers' parts.
    tables: Option<Headers>,
}

/// The parts of a JPEG stream before its entropy-coded data.
#[derive(Clone)]
struct Headers {
    /// DQT, DHT and DRI segments.
    tables: Vec<u8>,
    /// The SOF segment, marker included, with the frame's size at [`Headers::SIZE_AT`].
    frame: Vec<u8>,
    /// The SOS segment, marker included.
    scan: Vec<u8>,
    /// The stream has a JFIF marker, so three components are YCbCr whatever the TIFF says.
    jfif: bool,
}

impl Headers {
    /// Where the height and width are in [`Headers::frame`].
    const SIZE_AT: usize = 5;

    /// Reads the segments of the JPEG stream `s` up to its first scan; the length of what was read
    /// too. `None` without a frame or a scan header.
    fn parse(s: &[u8]) -> Option<(Headers, usize)> {
        let mut at = 2;
        if s.get(..2)? != [0xFF, 0xD8] {
            return None;
        }
        let mut h = Headers { tables: Vec::new(), frame: Vec::new(), scan: Vec::new(), jfif: false };
        loop {
            // Fill bytes before a marker.
            while s.get(at..at + 2)? == [0xFF, 0xFF] {
                at += 1;
            }
            let &[0xFF, marker] = s.get(at..at + 2)? else { return None };
            let len = usize::from(u16::from_be_bytes(s.get(at + 2..at + 4)?.try_into().ok()?));
            let segment = s.get(at..at + 2 + len).filter(|_| len >= 2)?;
            at += segment.len();
            match marker {
                0xDB | 0xC4 | 0xDD => h.tables.extend_from_slice(segment),
                0xC0..=0xCF if marker != 0xC8 && marker != 0xCC => h.frame = segment.to_vec(),
                0xE0 if segment.get(4..9) == Some(b"JFIF\0") => h.jfif = true,
                0xDA => {
                    h.scan = segment.to_vec();
                    return (h.frame.len() >= Self::SIZE_AT + 5).then_some((h, at));
                }
                _ => {}
            }
        }
    }

    fn size(&self) -> Option<[u32; 2]> {
        let f = self.frame.get(Self::SIZE_AT..Self::SIZE_AT + 4)?;
        Some([u32::from(u16::from_be_bytes([f[2], f[3]])), u32::from(u16::from_be_bytes([f[0], f[1]]))])
    }

    /// The frame segment for an image `size` pixels large.
    fn frame_of(&self, size: [u32; 2]) -> Option<Vec<u8>> {
        let mut frame = self.frame.clone();
        let [w, h] = [u16::try_from(size[0]).ok()?.to_be_bytes(), u16::try_from(size[1]).ok()?.to_be_bytes()];
        frame.get_mut(Self::SIZE_AT..Self::SIZE_AT + 4)?.copy_from_slice(&[h[0], h[1], w[0], w[1]]);
        Some(frame)
    }

    /// The first component's sampling factors, which are YCbCrSubSampling when the others are 1.
    fn sub_sampling(&self) -> Option<[u16; 2]> {
        let v = *self.frame.get(Self::SIZE_AT + 6)?;
        Some([u16::from(v >> 4), u16::from(v & 15)])
    }
}

impl<'a> Page<'a> {
    fn read(tiff: &Tiff<'a>, dir: &Ifd) -> Option<Page<'a>> {
        let data = tiff.data;
        let get = |tag| uint(tiff, dir, tag);
        let side = |tag| get(tag).and_then(|v| u32::try_from(v).ok()).filter(|v| *v > 0);
        let size = [side(256)?, side(257)?];
        let samples = u8::try_from(get(SAMPLES_PER_PIXEL).unwrap_or(1)).ok().filter(|n| (1..=4).contains(n))?;
        // 14 is the lossless process; planes would each need a frame of their own.
        if get(JPEG_PROC).is_some_and(|p| p != 1) || (samples > 1 && get(PLANAR_CONFIGURATION) == Some(2)) {
            return None;
        }
        let photometric = u16::try_from(get(PHOTOMETRIC)?).ok()?;
        let tiled = dir.get(TILE_OFFSETS).is_some();
        let (offsets, counts) = if tiled { (TILE_OFFSETS, TILE_BYTE_COUNTS) } else { (STRIP_OFFSETS, STRIP_BYTE_COUNTS) };
        let offsets = uints(tiff, dir, offsets).unwrap_or_default();
        // Without byte counts (some old writers) one strip runs to the end of the file.
        let counts = uints(tiff, dir, counts).unwrap_or_else(|| vec![u64::MAX; usize::from(offsets.len() == 1)]);
        let chunks = offsets.iter().zip(&counts).map_while(|(at, len)| span(data, *at, *len)).collect();
        let chunk_size = if tiled { [side(TILE_WIDTH)?, side(TILE_LENGTH)?] } else { [size[0], side(ROWS_PER_STRIP).unwrap_or(size[1]).min(size[1])] };
        let stream = get(INTERCHANGE_FORMAT).and_then(|at| span(data, at, get(INTERCHANGE_FORMAT_LENGTH).filter(|n| *n > 0).unwrap_or(u64::MAX)));
        let mut page = Page { data, size, samples, photometric, tiled, chunks, chunk_size, stream, tables: None };
        page.tables = page.tag_tables(tiff, dir);
        Some(page)
    }

    /// The headers of the stream that tags 519 to 521 describe.
    fn tag_tables(&self, tiff: &Tiff<'_>, dir: &Ifd) -> Option<Headers> {
        let n = usize::from(self.samples);
        let mut tables = Vec::new();
        // Components often share a table: each one is written once, and named by its number.
        let mut define = |tag: u16, marker: u8, class: u8| -> Option<Vec<u8>> {
            let mut known: Vec<&[u8]> = Vec::new();
            let mut ids = Vec::new();
            for at in uints(tiff, dir, tag)?.into_iter().take(n) {
                let table = match marker {
                    0xDB => span(self.data, at, 64).filter(|t| t.len() == 64)?,
                    _ => {
                        let values: usize = span(self.data, at, 16).filter(|t| t.len() == 16)?.iter().map(|c| usize::from(*c)).sum();
                        span(self.data, at, 16 + values as u64).filter(|t| values <= 256 && t.len() == 16 + values)?
                    }
                };
                let id = known.iter().position(|k| *k == table).unwrap_or(known.len());
                if id == known.len() {
                    known.push(table);
                    tables.extend_from_slice(&[0xFF, marker]);
                    tables.extend_from_slice(&u16::try_from(table.len() + 3).ok()?.to_be_bytes());
                    tables.push(class << 4 | id as u8);
                    tables.extend_from_slice(table);
                }
                ids.push(id as u8);
            }
            (ids.len() == n).then_some(ids)
        };
        let q = define(JPEG_Q_TABLES, 0xDB, 0)?;
        let dc = define(JPEG_DC_TABLES, 0xC4, 0)?;
        let ac = define(JPEG_AC_TABLES, 0xC4, 1)?;
        if let Some(interval) = uint(tiff, dir, JPEG_RESTART_INTERVAL).and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0) {
            tables.extend_from_slice(&[0xFF, 0xDD, 0, 4]);
            tables.extend_from_slice(&interval.to_be_bytes());
        }
        let factor = |v: u64| u8::try_from(v).ok().filter(|v| matches!(v, 1 | 2 | 4));
        let sub = match uints(tiff, dir, YCBCR_SUB_SAMPLING).as_deref() {
            _ if self.photometric != YCBCR => [1, 1],
            Some(&[h, v, ..]) => [factor(h)?, factor(v)?],
            _ => [2, 2],
        };
        // Baseline allows two Huffman tables of a class, extended sequential four.
        let baseline = dc.iter().chain(&ac).all(|id| *id < 2);
        let mut frame = vec![0xFF, if baseline { 0xC0 } else { 0xC1 }, 0, 8 + 3 * self.samples, 8, 0, 0, 0, 0, self.samples];
        let mut scan = vec![0xFF, 0xDA, 0, 6 + 2 * self.samples, self.samples];
        for i in 0..n {
            let id = i as u8 + 1;
            frame.extend_from_slice(&[id, if i == 0 { sub[0] << 4 | sub[1] } else { 0x11 }, q[i]]);
            scan.extend_from_slice(&[id, dc[i] << 4 | ac[i]]);
        }
        scan.extend_from_slice(&[0, 63, 0]);
        Some(Headers { tables, frame, scan, jfif: false })
    }

    /// Whether `h` describes this page: 8 bits, its number of samples.
    fn matches(&self, h: &Headers) -> bool {
        h.frame.get(4) == Some(&8) && h.frame.get(Headers::SIZE_AT + 4) == Some(&self.samples)
    }

    /// [`Self::rewrite`], which leaves nothing in `out` when it fails: what is added has a limit, and
    /// the pages after this one need it.
    fn converted(&self, out: &mut Out) -> Option<Vec<NewEntry>> {
        let before = out.data.len();
        let new = self.rewrite(out);
        if new.is_none() {
            out.data.truncate(before);
        }
        new
    }

    /// The entries that replace this page's, after its JPEG data was added to `out` where it had
    /// to be put together.
    fn rewrite(&self, out: &mut Out) -> Option<Vec<NewEntry>> {
        let mut new = vec![out.shorts(COMPRESSION, &[NEW_JPEG])?];
        let headers = if let Some((h, _)) = self.chunks.first().and_then(|c| Headers::parse(c)).filter(|(h, _)| self.fits_chunks(h)) {
            // Complete streams already: the strips or tiles stay where they are. A single one is the
            // whole image whatever its strip's rows say, and may come without its byte count.
            if let &[chunk] = &self.chunks[..] {
                let counts = if self.tiled { TILE_BYTE_COUNTS } else { STRIP_BYTE_COUNTS };
                new.push(out.longs(counts, &[u32::try_from(chunk.len()).ok()?])?);
                if !self.tiled {
                    new.push(out.longs(ROWS_PER_STRIP, &[self.size[1]])?);
                }
            }
            h
        } else if let Some((h, _)) = self.stream.and_then(|s| Headers::parse(s).filter(|(h, at)| self.is_whole(h, s, *at))) {
            // One stream of the whole image, whatever the strip tags say.
            let (at, len) = out.push(&[self.stream?])?;
            new.extend([out.longs(STRIP_OFFSETS, &[at])?, out.longs(STRIP_BYTE_COUNTS, &[len])?, out.longs(ROWS_PER_STRIP, &[self.size[1]])?]);
            h
        } else {
            let h = self.stream.and_then(Headers::parse).map(|(h, _)| h).or_else(|| self.tables.clone())?;
            new.extend(self.entropy_chunks(&h, out)?);
            h
        };
        if !self.matches(&headers) {
            return None;
        }
        let ycbcr = self.samples == 3 && (self.photometric == YCBCR || headers.jfif);
        if ycbcr {
            // The frame decides; the tag is often missing or wrong in these files.
            new.extend([out.shorts(PHOTOMETRIC, &[YCBCR])?, out.shorts(YCBCR_SUB_SAMPLING, &headers.sub_sampling()?)?]);
        }
        Some(new)
    }

    /// Whether the first strip or tile's own headers `h` are those of one strip or tile, not of an
    /// image the strips cut up. A single one has to cover the image.
    fn fits_chunks(&self, h: &Headers) -> bool {
        let covers = || h.size().is_some_and(|[w, rows]| w >= self.size[0] && rows >= self.size[1]);
        self.matches(h) && if self.chunks.len() == 1 { covers() } else { self.chunks.iter().all(|c| c.starts_with(&[0xFF, 0xD8])) }
    }

    /// Whether the stream `s` with headers `h` holds the whole image: its size, and entropy-coded
    /// data to its end-of-image marker.
    fn is_whole(&self, h: &Headers, s: &[u8], data_at: usize) -> bool {
        let entropy = s.get(data_at..).unwrap_or_default();
        !self.tiled && h.size() == Some(self.size) && entropy.array_windows::<2>().any(|w| *w == [0xFF, 0xD9])
    }

    /// Strips or tiles of entropy-coded data only, each made a JPEG stream of its own with the
    /// frame and scan of `h`, whose tables they share (JPEGTables).
    fn entropy_chunks(&self, h: &Headers, out: &mut Out) -> Option<Vec<NewEntry>> {
        let [w, rows] = self.chunk_size;
        let count = if self.tiled { self.size[0].div_ceil(w).checked_mul(self.size[1].div_ceil(rows))? } else { self.size[1].div_ceil(rows) };
        if self.chunks.is_empty() || self.chunks.len() < usize::try_from(count).ok()? {
            return None;
        }
        let (mut offsets, mut lengths) = (Vec::new(), Vec::new());
        for (i, chunk) in (0..count).zip(&self.chunks) {
            let height = if self.tiled { rows } else { rows.min(self.size[1] - i * rows) };
            // The restart or end marker that closes a strip cut out of a longer stream.
            let data = match chunk {
                [data @ .., 0xFF, 0xD0..=0xD7 | 0xD9] => data,
                data => data,
            };
            let (at, len) = out.push(&[&[0xFF, 0xD8], &h.frame_of([w, height])?, &h.scan, data, &[0xFF, 0xD9]])?;
            offsets.push(at);
            lengths.push(len);
        }
        let tables = [&[0xFF, 0xD8][..], &h.tables, &[0xFF, 0xD9]].concat();
        let (offsets_tag, lengths_tag) = if self.tiled { (TILE_OFFSETS, TILE_BYTE_COUNTS) } else { (STRIP_OFFSETS, STRIP_BYTE_COUNTS) };
        Some(vec![out.longs(offsets_tag, &offsets)?, out.longs(lengths_tag, &lengths)?, (JPEG_TABLES, UNDEFINED, u32::try_from(tables.len()).ok()?, tables)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that can't be converted gives back what it added, so the pages after it have the room.
    #[test]
    fn a_page_that_fails_leaves_nothing_behind() {
        // The headers of a stream with three components, in a page of one sample.
        let mut stream = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, 0, 8, 0, 8, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0];
        stream.extend([0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 63, 0, 0x55, 0xFF, 0xD9]);
        let page = |samples| Page {
            data: &stream,
            size: [8, 8],
            samples,
            photometric: YCBCR,
            tiled: false,
            chunks: Vec::new(),
            chunk_size: [8, 8],
            stream: Some(&stream),
            tables: None,
        };
        let mut out = Out { data: Vec::new(), base: 0, limit: 1 << 10, big_endian: false };
        assert!(page(1).converted(&mut out).is_none());
        assert!(out.data.is_empty());
        assert!(page(3).converted(&mut out).is_some());
        assert_eq!(out.data, stream);
    }
}
