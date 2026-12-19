//! Reads a PSD through JavaScript, so a file of several hundred megabytes is never copied into
//! wasm memory, and hides the pixels of layers that are never shown.

use std::cell::RefCell;

use craft_psd::tagged::uses_long_length;
use craft_psd::{LayerInfoPlacement, LayerNode, PsdError, PsdFile, ReadAt, Source};
use wasm_bindgen::prelude::*;

/// Photoshop uses ids from -3 up, so no reader looks for this one.
const UNUSED_CHANNEL_ID: &[u8] = &i16::MIN.to_be_bytes();

/// A layer with bounds but no channels counts as damaged, so its bounds go too.
const EMPTY_BOUNDS: &[u8] = &[0; 16];

/// A place in the file, and the bytes to read there instead.
type Patch = (u64, &'static [u8]);

#[wasm_bindgen(typescript_custom_section)]
const PSD_READER: &str = "
/** Random access to a PSD's bytes. */
export interface PsdReader {
	readonly size: number;
	/** Fills all of `into` with the bytes at `offset`. */
	read(offset: number, into: Uint8Array): void;
}
";

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "PsdReader")]
    pub type PsdReader;
    #[wasm_bindgen(method, getter)]
    fn size(this: &PsdReader) -> f64;
    #[wasm_bindgen(method, catch)]
    fn read(this: &PsdReader, offset: f64, into: &mut [u8]) -> Result<(), JsValue>;
}

thread_local! {
    /// A source must be shareable between threads, which a JavaScript object is not, so the one
    /// being opened waits here. Opening is synchronous, so there is only ever one.
    static READER: RefCell<Option<PsdReader>> = const { RefCell::new(None) };
}

struct JsSource {
    size: u64,
}

impl ReadAt for JsSource {
    fn len(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> craft_psd::Result<()> {
        if offset.checked_add(buf.len() as u64).is_none_or(|end| end > self.size) {
            return Err(PsdError::Read(format!("{} bytes at {offset} are past the end of the file", buf.len())));
        }
        READER.with_borrow(|reader| {
            let reader = reader.as_ref().ok_or_else(|| PsdError::Read("the file is closed".into()))?;
            reader.read(offset as f64, buf).map_err(|error| PsdError::Read(format!("{error:?}")))
        })
    }
}

struct Patched {
    source: Source,
    /// In file order, without overlaps.
    patches: Vec<Patch>,
}

impl ReadAt for Patched {
    fn len(&self) -> u64 {
        self.source.get().len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> craft_psd::Result<()> {
        self.source.get().read_at(offset, buf)?;
        let end = offset + buf.len() as u64;
        let first = self.patches.partition_point(|(at, bytes)| at + bytes.len() as u64 <= offset);
        for &(start, bytes) in self.patches.iter().skip(first).take_while(|(at, _)| *at < end) {
            for (at, &byte) in (start..).zip(bytes) {
                if let Some(out) = at.checked_sub(offset).and_then(|i| buf.get_mut(i as usize)) {
                    *out = byte;
                }
            }
        }
        Ok(())
    }
}

/// Runs `open` with the bytes behind `reader`, which can only be read until it returns.
pub fn with_source<T>(reader: PsdReader, open: impl FnOnce(Source) -> T) -> Result<T, JsValue> {
    let size = reader.size();
    if !size.is_finite() || size < 0.0 || size > 9_007_199_254_740_991.0 || size.fract() != 0.0 {
        return Err(JsError::new("PSD reader size must be a nonnegative safe integer").into());
    }
    READER.with(|slot| -> Result<(), JsValue> {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return Err(JsError::new("a PSD is already being opened").into());
        };
        if slot.is_some() {
            return Err(JsError::new("a PSD is already being opened").into());
        }
        *slot = Some(reader);
        Ok(())
    })?;
    let opened = open(Source::new(JsSource { size: size as u64 }));
    READER.set(None);
    Ok(opened)
}

/// Leave the pixels of hidden layers empty while retaining the layer records.
pub fn without_hidden_pixels(source: Source) -> Source {
    match empty_hidden_layers(&source) {
        Ok(patches) if !patches.is_empty() => Source::new(Patched { source, patches }),
        // The importer reports what is wrong with a file it cannot read.
        _ => source,
    }
}

fn empty_hidden_layers(source: &Source) -> craft_psd::Result<Vec<Patch>> {
    let (file, _) = PsdFile::from_source_deferring(source.clone(), |_, _| true, |_| Ok(false), |_| false)?;
    let mut hidden = vec![false; file.layers().len()];
    for node in file.layer_tree() {
        mark_hidden(&file, &node, false, &mut hidden);
    }
    if !hidden.iter().any(|&layer| layer) {
        return Ok(Vec::new());
    }
    let wide = file.header.version.is_psb();
    let mut records = Records { source, at: craft_psd::Head::from_source(source)?.layer_section_offset, wide };
    // The lengths of the whole section and of the layer information in it.
    records.length()?;
    let layers = records.length()?;
    if let LayerInfoPlacement::GlobalBlock { index, key, .. } = file.layer_info_placement {
        // A deferred block retains its exact file offset, including any preceding padding.
        if let Some(previous) = index.checked_sub(1).and_then(|i| file.global_blocks.get(i)) {
            let stored = previous.stored.as_ref().ok_or_else(|| PsdError::Read("missing global block location".into()))?;
            let padding = previous.padding.as_ref().map_or_else(|| stored.len.next_multiple_of(4) - stored.len, |bytes| bytes.len() as u64);
            records.at = stored.offset + stored.len + padding;
        } else {
            records.at += layers;
            let mask = u32::from_be_bytes(records.bytes()?);
            records.at += u64::from(mask);
        }
        // The signature, key and length precede the layer records.
        records.at += if uses_long_length(file.header.version, &key) { 16 } else { 12 };
    }
    // The number of layers, already known.
    records.at += 2;
    let mut patches = Vec::new();
    for hidden in hidden {
        records.next(|patch| {
            if hidden {
                patches.push(patch);
            }
        })?;
    }
    Ok(patches)
}

fn mark_hidden(file: &PsdFile, node: &LayerNode, parent_hidden: bool, hidden: &mut [bool]) {
    let is_hidden = parent_hidden || file.layers().get(node.index()).is_some_and(|record| record.flags.hidden());
    if let Some(mark) = hidden.get_mut(node.index()) {
        *mark = is_hidden;
    }
    for child in node.children() {
        mark_hidden(file, child, is_hidden, hidden);
    }
}

/// Steps through the layer records, whose positions the parser does not keep.
struct Records<'a> {
    source: &'a Source,
    at: u64,
    /// Large documents use 8-byte lengths.
    wide: bool,
}

impl Records<'_> {
    fn bytes<const N: usize>(&mut self) -> craft_psd::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.source.get().read_at(self.at, &mut bytes)?;
        self.at += N as u64;
        Ok(bytes)
    }

    fn length(&mut self) -> craft_psd::Result<u64> {
        if self.wide { self.bytes().map(u64::from_be_bytes) } else { self.bytes().map(|bytes| u64::from(u32::from_be_bytes(bytes))) }
    }

    /// Passes what would empty the next layer to `patch`.
    fn next(&mut self, mut patch: impl FnMut(Patch)) -> craft_psd::Result<()> {
        const BLENDING: u64 = 12;
        patch((self.at, EMPTY_BOUNDS));
        self.at += EMPTY_BOUNDS.len() as u64;
        let channels = u16::from_be_bytes(self.bytes()?);
        let channel_size = if self.wide { 10 } else { 6 };
        for _ in 0..channels {
            patch((self.at, UNUSED_CHANNEL_ID));
            self.at += channel_size;
        }
        self.at += BLENDING;
        let extra = u32::from_be_bytes(self.bytes()?);
        self.at += u64::from(extra);
        Ok(())
    }
}
