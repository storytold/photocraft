//! A strict reader for the PSD and PSB files we write, from Adobe's public "Photoshop File Formats
//! Specification" alone: it shares no code with the exporter, the importer or craft-psd, so a
//! mistake they have in common still shows. The rules for the text block (`Txt2`), which the
//! specification leaves out, are what the authors of #11296 and #29964 report that Photoshop needs.

use std::collections::{HashMap, HashSet};

type Res<T> = Result<T, String>;

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, at: 0 }
    }

    fn left(&self) -> usize {
        self.data.len() - self.at
    }

    fn take(&mut self, n: u64) -> Res<&'a [u8]> {
        let n = usize::try_from(n).map_err(|e| e.to_string())?;
        if n > self.left() {
            return Err(format!("{n} bytes read at {} of {}", self.at, self.data.len()));
        }
        self.at += n;
        Ok(&self.data[self.at - n..self.at])
    }

    fn uint(&mut self, bytes: u64) -> Res<u64> {
        Ok(self.take(bytes)?.iter().fold(0, |n, b| n << 8 | u64::from(*b)))
    }

    fn i16(&mut self) -> Res<i16> {
        Ok(self.uint(2)? as u16 as i16)
    }

    fn i32(&mut self) -> Res<i32> {
        Ok(self.uint(4)? as u32 as i32)
    }

    fn key(&mut self) -> Res<[u8; 4]> {
        self.take(4)?.try_into().map_err(|_| "short key".to_string())
    }

    /// A length and that many bytes, as a reader of its own.
    fn section(&mut self, length_bytes: u64) -> Res<Reader<'a>> {
        let n = self.uint(length_bytes)?;
        Ok(Reader::new(self.take(n)?))
    }

    /// Unicode string: a count of UTF-16 units, then the units.
    fn unicode(&mut self) -> Res<String> {
        let n = self.uint(4)?;
        let units: Vec<u16> = self.take(n * 2)?.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16(&units).map_err(|e| e.to_string())
    }

    /// Descriptor key: a length and the name, or length 0 and four characters.
    fn id(&mut self) -> Res<String> {
        let n = self.uint(4)?;
        Ok(self.take(if n == 0 { 4 } else { n })?.iter().map(|b| char::from(*b)).collect())
    }
}

/// The descriptor values the checks look at.
enum Value {
    Int(i32),
    Raw(Vec<u8>),
    Text(String),
    Other,
}

type Items = HashMap<String, Value>;

fn descriptor(r: &mut Reader<'_>, depth: usize) -> Res<Items> {
    if depth > 64 {
        return Err("descriptor nested too deep".into());
    }
    r.unicode()?;
    r.id()?;
    let mut items = Items::new();
    for _ in 0..r.uint(4)? {
        let key = r.id()?;
        let value = value(r, depth)?;
        if items.insert(key.clone(), value).is_some() {
            return Err(format!("descriptor key {key:?} twice"));
        }
    }
    Ok(items)
}

fn value(r: &mut Reader<'_>, depth: usize) -> Res<Value> {
    let kind = r.key()?;
    match &kind {
        b"Objc" | b"GlbO" => descriptor(r, depth + 1).map(|_| Value::Other),
        b"VlLs" => {
            for _ in 0..r.uint(4)? {
                value(r, depth + 1)?;
            }
            Ok(Value::Other)
        }
        b"doub" | b"comp" => r.take(8).map(|_| Value::Other),
        b"UntF" => {
            let unit = r.key()?;
            if ![b"#Ang", b"#Rsl", b"#Rlt", b"#Nne", b"#Prc", b"#Pxl", b"#Pnt", b"#Mlm"].contains(&&unit) {
                return Err(format!("unit {}", unit.escape_ascii()));
            }
            r.take(8).map(|_| Value::Other)
        }
        b"TEXT" => r.unicode().map(Value::Text),
        b"enum" => {
            r.id()?;
            r.id().map(|_| Value::Other)
        }
        b"long" => r.i32().map(Value::Int),
        b"bool" => match r.uint(1)? {
            0 | 1 => Ok(Value::Other),
            n => Err(format!("boolean {n}")),
        },
        b"tdta" | b"alis" => {
            let n = r.uint(4)?;
            Ok(Value::Raw(r.take(n)?.to_vec()))
        }
        _ => Err(format!("descriptor type {}", kind.escape_ascii())),
    }
}

/// A versioned descriptor filling `r` but for alignment.
fn whole_descriptor(r: &mut Reader<'_>) -> Res<Items> {
    match r.uint(4)? {
        16 => {}
        n => return Err(format!("descriptor version {n}")),
    }
    let items = descriptor(r, 0)?;
    let rest = r.take(r.left() as u64)?;
    if rest.len() > 3 || rest.iter().any(|b| *b != 0) {
        return Err(format!("{} bytes after the descriptor", rest.len()));
    }
    Ok(items)
}

/// The notation of `EngineData` and `Txt2`.
#[derive(Debug, PartialEq)]
enum Engine {
    Dict(Vec<(String, Engine)>),
    List(Vec<Engine>),
    Text(String),
    Number(f64),
    Word(String),
}

impl Engine {
    fn get(&self, path: &[&str]) -> Option<&Engine> {
        path.iter().try_fold(self, |v, key| match v {
            Engine::Dict(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        })
    }

    fn list(&self, path: &[&str]) -> Option<&[Engine]> {
        match self.get(path) {
            Some(Engine::List(v)) => Some(v),
            _ => None,
        }
    }

    fn number(&self, path: &[&str]) -> Option<f64> {
        match self.get(path) {
            Some(Engine::Number(n)) => Some(*n),
            _ => None,
        }
    }

    fn text(&self, path: &[&str]) -> Option<&str> {
        match self.get(path) {
            Some(Engine::Text(t)) => Some(t),
            _ => None,
        }
    }
}

const SPACE: &[u8] = b" \t\r\n\0";

struct EngineReader<'a> {
    data: &'a [u8],
    at: usize,
}

impl EngineReader<'_> {
    fn space(&mut self) {
        while self.data.get(self.at).is_some_and(|b| SPACE.contains(b)) {
            self.at += 1;
        }
    }

    fn eat(&mut self, token: &[u8]) -> bool {
        self.space();
        let found = self.data[self.at..].starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn word(&mut self) -> String {
        let from = self.at;
        while self.data.get(self.at).is_some_and(|b| !SPACE.contains(b) && !b"[]<>()/".contains(b)) {
            self.at += 1;
        }
        self.data[from..self.at].iter().map(|b| char::from(*b)).collect()
    }

    /// Entries up to `>>`, or up to the end of the data at the top level.
    fn entries(&mut self, top: bool) -> Res<Engine> {
        let mut items: Vec<(String, Engine)> = Vec::new();
        loop {
            self.space();
            if top && self.at == self.data.len() || !top && self.eat(b">>") {
                return Ok(Engine::Dict(items));
            }
            if !self.eat(b"/") {
                return Err(format!("no key at byte {}", self.at));
            }
            let key = self.word();
            if items.iter().any(|(k, _)| *k == key) {
                return Err(format!("key /{key} twice"));
            }
            let value = self.value()?;
            items.push((key, value));
        }
    }

    fn value(&mut self) -> Res<Engine> {
        if self.eat(b"<<") {
            return self.entries(false);
        }
        if self.eat(b"[") {
            let mut items = Vec::new();
            while !self.eat(b"]") {
                items.push(self.value()?);
            }
            return Ok(Engine::List(items));
        }
        if self.eat(b"(") {
            let mut bytes = Vec::new();
            loop {
                let byte = *self.data.get(self.at).ok_or("text not closed")?;
                self.at += 1;
                match byte {
                    b')' => break,
                    b'\\' => {
                        bytes.push(*self.data.get(self.at).ok_or("text not closed")?);
                        self.at += 1;
                    }
                    b => bytes.push(b),
                }
            }
            let utf16 = bytes.strip_prefix(b"\xfe\xff").ok_or("text without a byte order mark")?;
            if utf16.len() % 2 != 0 {
                return Err("half a UTF-16 unit".into());
            }
            let units: Vec<u16> = utf16.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            return String::from_utf16(&units).map(Engine::Text).map_err(|e| e.to_string());
        }
        if self.eat(b"/") {
            return Ok(Engine::Word(self.word()));
        }
        let word = self.word();
        match word.as_str() {
            "true" | "false" => Ok(Engine::Word(word)),
            _ => word.parse().map(Engine::Number).map_err(|_| format!("{word:?} at byte {}", self.at)),
        }
    }
}

fn engine(data: &[u8]) -> Res<Engine> {
    let mut r = EngineReader { data, at: 0 };
    if !r.eat(b"<<") {
        return r.entries(true);
    }
    let value = r.entries(false)?;
    r.space();
    if r.at == data.len() { Ok(value) } else { Err(format!("{} bytes after the end", data.len() - r.at)) }
}

/// Blend modes as the specification lists them.
const BLEND: &[u8] =
    b"pass norm diss dark mul  idiv lbrn dkCl lite scrn div  lddg lgCl over sLit hLit vLit lLit pLit hMix diff smud fsub fdiv hue  sat  colr lum ";
/// Additional layer information with an eight byte length in a PSB file.
const LONG: [&[u8; 4]; 13] = [b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph", b"FMsk", b"lnk2", b"FEid", b"FXid", b"PxSD"];

type Blocks<'a> = Vec<([u8; 4], &'a [u8])>;

struct Layer<'a> {
    name: String,
    blocks: Blocks<'a>,
}

impl Layer<'_> {
    fn block(&self, key: &[u8; 4]) -> Option<&[u8]> {
        self.blocks.iter().find(|(k, _)| k == key).map(|(_, d)| *d)
    }
}

struct Checker {
    psb: bool,
    depth: usize,
    /// Colour channels of the mode.
    colours: usize,
    errors: Vec<String>,
}

/// What is wrong with the PSD or PSB file `data`; nothing for one that keeps every rule here.
pub fn psd_errors(data: &[u8]) -> Vec<String> {
    let mut check = Checker { psb: false, depth: 8, colours: 3, errors: Vec::new() };
    if let Err(e) = check.file(data) {
        check.errors.push(e);
    }
    check.errors
}

impl Checker {
    fn expect(&mut self, ok: bool, message: impl FnOnce() -> String) {
        if !ok {
            self.errors.push(message());
        }
    }

    fn long(&self) -> u64 {
        if self.psb { 8 } else { 4 }
    }

    fn file(&mut self, data: &[u8]) -> Res<()> {
        let mut r = Reader::new(data);
        if r.take(4)? != b"8BPS" {
            return Err("not a PSD file".into());
        }
        self.psb = match r.uint(2)? {
            1 => false,
            2 => true,
            n => return Err(format!("version {n}")),
        };
        let reserved = r.uint(6)?;
        self.expect(reserved == 0, || "reserved header bytes".into());
        let (channels, height, width) = (r.uint(2)? as usize, r.uint(4)?, r.uint(4)?);
        self.depth = r.uint(2)? as usize;
        let mode = r.uint(2)?;
        self.colours = match mode {
            0 | 1 | 2 | 7 | 8 => 1,
            3 | 9 => 3,
            4 => 4,
            n => return Err(format!("colour mode {n}")),
        };
        let max = if self.psb { 300_000 } else { 30_000 };
        self.expect((1..=max).contains(&height) && (1..=max).contains(&width), || format!("size {width} x {height}"));
        self.expect((self.colours..=56).contains(&channels), || format!("{channels} channels in mode {mode}"));
        let colour_data = r.section(4)?.left();
        self.expect(mode != 2 || colour_data == 768, || format!("colour table of {colour_data} bytes"));
        let resources = self.resources(&mut r.section(4)?)?;
        let mut section = r.section(self.long())?;
        let (layers, blocks) = self.layer_section(&mut section)?;
        self.merged_image(&mut r, channels as u64 * height, (width as usize * self.depth).div_ceil(8) as u64)?;
        for (id, each) in [(1026, 2), (1072, 1)] {
            if let Some(d) = resources.get(&id) {
                self.expect(d.len() == each * layers.len(), || format!("resource {id}: {} bytes for {} layers", d.len(), layers.len()));
            }
        }
        self.layer_list(&layers)?;
        self.type_layers(&layers, blocks.iter().find(|(k, _)| k == b"Txt2").map(|(_, d)| *d))
    }

    fn resources<'a>(&mut self, r: &mut Reader<'a>) -> Res<HashMap<u64, &'a [u8]>> {
        let mut found = HashMap::new();
        while r.left() > 0 {
            if r.key()? != *b"8BIM" {
                return Err(format!("image resource signature at {}", r.at));
            }
            let id = r.uint(2)?;
            let name = r.uint(1)?;
            r.take(name + (name + 1) % 2)?;
            let size = r.uint(4)?;
            let data = r.take(size)?;
            r.take(size % 2)?;
            self.expect(found.insert(id, data).is_none(), || format!("resource {id} twice"));
        }
        Ok(found)
    }

    fn layer_section<'a>(&mut self, r: &mut Reader<'a>) -> Res<(Vec<Layer<'a>>, Blocks<'a>)> {
        let (mut layers, mut blocks) = (Vec::new(), Blocks::new());
        if r.left() == 0 {
            return Ok((layers, blocks));
        }
        let mut info = r.section(self.long())?;
        self.expect(info.left() % 2 == 0, || "odd layer info length".into());
        if info.left() > 0 {
            layers = self.layer_info(&mut info)?;
        }
        if r.left() > 0 {
            r.section(4)?;
        }
        while r.left() > 0 {
            let (key, data) = self.block(r)?;
            r.take(((4 - data.len() % 4) % 4).min(r.left()) as u64)?;
            self.expect(blocks.iter().all(|(k, _)| *k != key), || format!("global block {} twice", key.escape_ascii()));
            if [b"Lr16", b"Lr32", b"Layr"].contains(&&key) {
                self.expect(layers.is_empty(), || "two layer lists".into());
                layers = self.layer_info(&mut Reader::new(data))?;
            }
            blocks.push((key, data));
        }
        Ok((layers, blocks))
    }

    fn block<'a>(&mut self, r: &mut Reader<'a>) -> Res<([u8; 4], &'a [u8])> {
        let signature = r.key()?;
        if ![b"8BIM", b"8B64"].contains(&&signature) {
            return Err(format!("block signature {}", signature.escape_ascii()));
        }
        let key = r.key()?;
        let n = r.uint(if self.psb && LONG.contains(&&key) { 8 } else { 4 })?;
        Ok((key, r.take(n)?))
    }

    fn layer_info<'a>(&mut self, r: &mut Reader<'a>) -> Res<Vec<Layer<'a>>> {
        let count = r.i16()?.unsigned_abs();
        let (mut layers, mut planes) = (Vec::new(), Vec::new());
        for i in 0..count {
            let rect = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
            let mut channels = Vec::new();
            for _ in 0..r.uint(2)? {
                channels.push((r.i16()?, r.uint(self.long())?));
            }
            let ids: HashSet<i16> = channels.iter().map(|(id, _)| *id).collect();
            self.expect(ids.len() == channels.len(), || format!("layer {i}: a channel twice"));
            self.expect((0..self.colours as i16).all(|c| ids.contains(&c)), || format!("layer {i}: a colour channel is missing"));
            if r.key()? != *b"8BIM" {
                return Err(format!("layer {i}: blend signature"));
            }
            let blend = r.key()?;
            self.expect(BLEND.chunks(5).any(|m| m.starts_with(&blend)), || format!("layer {i}: blend mode {}", blend.escape_ascii()));
            let [_, clipping, _, filler] = r.key()?;
            self.expect(clipping < 2 && filler == 0, || format!("layer {i}: clipping {clipping}, filler {filler}"));
            let mut extra = r.section(4)?;
            let mut mask = extra.section(4)?;
            let mask_rect = if mask.left() > 0 { Some([mask.i32()?, mask.i32()?, mask.i32()?, mask.i32()?]) } else { None };
            self.expect(ids.contains(&-2) == mask_rect.is_some(), || format!("layer {i}: mask data and mask channel disagree"));
            extra.section(4)?;
            let name = extra.uint(1)?;
            extra.take(name + (4 - (name + 1) % 4) % 4)?;
            let mut blocks = Blocks::new();
            while extra.left() > 0 {
                let (key, data) = self.block(&mut extra)?;
                self.expect(data.len() % 2 == 0, || format!("layer {i}: odd length of {}", key.escape_ascii()));
                self.expect(blocks.iter().all(|(k, _)| *k != key), || format!("layer {i}: block {} twice", key.escape_ascii()));
                blocks.push((key, data));
            }
            planes.push((i, rect, mask_rect, channels));
            layers.push(Layer { name: format!("layer {i}"), blocks });
        }
        for (i, rect, mask, channels) in planes {
            for (id, length) in channels {
                let mut data = Reader::new(r.take(length)?);
                let [top, left, bottom, right] = match id {
                    -3 => continue,
                    -2 => mask.unwrap_or_default(),
                    _ => rect,
                };
                if bottom < top || right < left {
                    return Err(format!("layer {i}: channel {id} rectangle"));
                }
                let (rows, columns) = ((bottom - top) as u64, (right - left) as usize);
                let row = (columns * self.depth).div_ceil(8) as u64;
                self.plane(&mut data, rows, row).map_err(|e| format!("layer {i}: channel {id}: {e}"))?;
            }
        }
        let rest = r.left();
        self.expect(rest < 4, || format!("{rest} bytes after the layers"));
        Ok(layers)
    }

    /// Image data filling `r`: its compression, then `rows` rows of `row` bytes.
    fn plane(&mut self, r: &mut Reader<'_>, rows: u64, row: u64) -> Res<()> {
        let need = match r.uint(2)? {
            0 => rows * row,
            1 if row == 0 => 0,
            1 => {
                let mut sum = 0;
                for _ in 0..rows {
                    sum += r.uint(self.long() / 2)?;
                }
                sum
            }
            2 | 3 => return Ok(()),
            n => return Err(format!("compression {n}")),
        };
        if r.left() as u64 == need { Ok(()) } else { Err(format!("{} bytes of image data, not {need}", r.left())) }
    }

    fn merged_image(&mut self, r: &mut Reader<'_>, rows: u64, row: u64) -> Res<()> {
        let left = r.left() as u64;
        self.plane(&mut Reader::new(r.take(left)?), rows, row).map_err(|e| format!("merged image: {e}"))
    }

    /// Layer ids, names and the nesting of groups.
    fn layer_list(&mut self, layers: &[Layer<'_>]) -> Res<()> {
        let (mut ids, mut open) = (HashSet::new(), 0i32);
        for layer in layers {
            let name = &layer.name;
            match layer.block(b"lyid") {
                Some(d) => {
                    let id = Reader::new(d).uint(4)?;
                    self.expect(ids.insert(id), || format!("{name}: layer id {id} twice"));
                }
                None => self.errors.push(format!("{name}: no layer id")),
            }
            match layer.block(b"luni") {
                Some(d) => drop(Reader::new(d).unicode()?),
                None => self.errors.push(format!("{name}: no Unicode name")),
            }
            if let Some(d) = layer.block(b"lsct") {
                match Reader::new(d).uint(4)? {
                    3 => open += 1,
                    1 | 2 => open -= 1,
                    _ => {}
                }
                self.expect(open >= 0, || format!("{name}: group without its end"));
            }
        }
        self.expect(open == 0, || format!("{open} groups not closed"));
        Ok(())
    }

    fn type_layers(&mut self, layers: &[Layer<'_>], txt2: Option<&[u8]>) -> Res<()> {
        let txt2 = txt2.map(engine).transpose().map_err(|e| format!("Txt2: {e}"))?;
        let objects = txt2.as_ref().map(|block| self.text_block(block));
        let mut numbers = HashSet::new();
        for layer in layers {
            let Some(data) = layer.block(b"TySh") else { continue };
            let name = &layer.name;
            let (number, text) = self.type_layer(name, data).map_err(|e| format!("{name}: TySh: {e}"))?;
            self.expect(numbers.insert(number), || format!("{name}: text object {number} belongs to two layers"));
            if let Some(objects) = &objects {
                let object = usize::try_from(number).ok().and_then(|n| objects.get(n));
                self.expect(object == Some(&text), || format!("{name}: its text is not that of text object {number}: {object:?}"));
            }
        }
        Ok(())
    }

    /// Checks the document's text block; the text of each of its objects.
    fn text_block(&mut self, block: &Engine) -> Vec<String> {
        for (path, what) in [
            (&["0", "1", "0"][..], "font list"),
            (&["0", "5", "0"], "character style sheets"),
            (&["0", "6", "0"], "paragraph style sheets"),
            (&["0", "8", "0"], "frames"),
            (&["1", "0"], "document settings"),
            (&["1", "1"], "text objects"),
        ] {
            self.expect(block.get(path).is_some(), || format!("Txt2: no {what}"));
        }
        let frames = block.list(&["0", "8", "0"]).map_or(0, <[_]>::len);
        let fonts = block.list(&["0", "1", "0"]).map_or(0, <[_]>::len);
        let mut texts = Vec::new();
        for (i, object) in block.list(&["1", "1"]).unwrap_or_default().iter().enumerate() {
            let text = object.text(&["0", "0"]).unwrap_or_default().to_string();
            let units = text.encode_utf16().count() as f64;
            self.expect(units > 0.0, || format!("Txt2: text object {i} is empty"));
            for (key, style) in [("5", "5"), ("6", "6")] {
                let runs = object.list(&["0", key, "0"]).unwrap_or_default();
                let length: f64 = runs.iter().filter_map(|r| r.number(&["1"])).sum();
                self.expect(length == units, || format!("Txt2: text object {i}: runs /{key} cover {length} of {units} units"));
                self.expect(runs.iter().all(|r| r.get(&["0", "0", style]).is_some()), || format!("Txt2: text object {i}: a run /{key} without a style"));
                let known = |r: &Engine| key != "6" || r.number(&["0", "0", "6", "0"]).is_some_and(|f| (f as usize) < fonts);
                self.expect(runs.iter().all(known), || format!("Txt2: text object {i}: a font not in the list"));
            }
            let views = object.list(&["1", "0"]).unwrap_or_default();
            let frame = views.first().and_then(|v| v.number(&["0"]));
            self.expect(frame.is_some_and(|f| (f as usize) < frames), || format!("Txt2: text object {i} is drawn in frame {frame:?} of {frames}"));
            texts.push(text);
        }
        texts
    }

    /// Checks one type layer; its text object's number and its text.
    fn type_layer(&mut self, name: &str, data: &[u8]) -> Res<(i32, String)> {
        let mut r = Reader::new(data);
        if r.uint(2)? != 1 {
            return Err("version".into());
        }
        r.take(48)?;
        if (r.uint(2)?, r.uint(4)?) != (50, 16) {
            return Err("text version".into());
        }
        let text = descriptor(&mut r, 0)?;
        if (r.uint(2)?, r.uint(4)?) != (1, 16) {
            return Err("warp version".into());
        }
        let warp = descriptor(&mut r, 0)?;
        r.take(16)?;
        let rest = r.left();
        self.expect(rest < 4, || format!("{name}: {rest} bytes after the type data"));
        self.expect(warp.contains_key("warpStyle"), || format!("{name}: no warp style"));
        for key in ["textGridding", "Ornt", "AntA", "bounds", "boundingBox"] {
            self.expect(text.contains_key(key), || format!("{name}: no {key}"));
        }
        let (Some(Value::Int(number)), Some(Value::Text(shown)), Some(Value::Raw(data))) = (text.get("TextIndex"), text.get("Txt "), text.get("EngineData"))
        else {
            return Err("no TextIndex, Txt or EngineData".into());
        };
        let data = engine(data).map_err(|e| format!("EngineData: {e}"))?;
        let typed = data.text(&["EngineDict", "Editor", "Text"]).unwrap_or_default().to_string();
        self.expect(typed == format!("{}\r", shown.trim_end_matches('\0')), || format!("{name}: two different texts"));
        let units = typed.encode_utf16().count() as f64;
        for key in ["ParagraphRun", "StyleRun"] {
            let count = data.list(&["EngineDict", key, "RunArray"]).map_or(0, <[_]>::len);
            let lengths = data.list(&["EngineDict", key, "RunLengthArray"]).unwrap_or_default();
            let sum: f64 = lengths.iter().filter_map(|n| n.number(&[])).sum();
            self.expect(count == lengths.len() && sum == units, || format!("{name}: {key} covers {sum} of {units} units in {count} runs"));
        }
        for resources in ["ResourceDict", "DocumentResources"] {
            for key in ["SuperscriptSize", "SuperscriptPosition", "SubscriptSize", "SubscriptPosition", "SmallCapSize"] {
                self.expect(data.number(&[resources, key]).is_some(), || format!("{name}: {resources} without {key}"));
            }
            let fonts = data.list(&[resources, "FontSet"]).map_or(0, <[_]>::len);
            let runs = data.list(&["EngineDict", "StyleRun", "RunArray"]).unwrap_or_default();
            let known = |r: &Engine| r.number(&["StyleSheet", "StyleSheetData", "Font"]).is_some_and(|f| (f as usize) < fonts);
            self.expect(runs.iter().all(known), || format!("{name}: a font not in {resources}"));
        }
        Ok((*number, typed))
    }
}
