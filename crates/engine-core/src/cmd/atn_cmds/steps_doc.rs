use super::convert::clip_name;
use super::descriptors::{
    PCT, PT, PX, Target, ang, boolean, class, color_desc, color_hex, desc, enm, enumerated, get_bool, get_enum, get_num, get_obj, get_ref, get_text, jbool,
    jnum, jstr, long, path_text, path_value, pct, px, target, target_ref, text, trimmed,
};
use super::fields::{Mapped, none, step, steps};
use super::tables::{ALIGN, EXTENSION, INTENT, INTERPOLATION, MODES, PROFILES, PURGE, SAVE_FORMATS, lookup, lookup_back};
use super::{D, Descriptor, Id, Map, ReferenceItem, STOP_MESSAGE, UnicodeString, Value, json};

#[cfg(test)]
#[path = "crop_angle_sign_tests.rs"]
mod crop_angle_sign_tests;

/// `placeEvent`: File › Place Embedded / Linked, with the file and the recorded scale.
pub(super) fn place_from(d: &Descriptor) -> Mapped {
    let Some(path) = d.get("null").and_then(path_text) else { return Mapped::Unsupported { harmless: false } };
    let mut p = json!({"path": path});
    if let Some(w) = get_num(d, "Wdth") {
        p["scale"] = json!(w);
    }
    step(if get_bool(d, "Lnkd") == Some(true) { "file.placeLinked" } else { "file.placeEmbedded" }, p)
}

pub(super) fn place_to(id: &str, p: &Value) -> Option<Descriptor> {
    let mut d = desc("null").with("null", path_value(jstr(p, "path")?)).with("FTcs", enm("QCSt", "Qcsa"));
    if let Some(s) = jnum(p, "scale") {
        d = d.with("Wdth", pct(s)).with("Hght", pct(s));
    }
    Some(d.with("Lnkd", D::Boolean(id == "file.placeLinked")).with("Antl", D::Boolean(true)))
}

const RSL: [u8; 4] = *b"#Rsl";

const SVG_OPEN_MODES: &[(&str, &str)] =
    &[("RGBC", "rgb"), ("Grys", "grayscale"), ("CMYC", "cmyk"), ("LbCl", "lab"), ("RGBM", "rgb"), ("Grsc", "grayscale"), ("CMYM", "cmyk"), ("LbCM", "lab")];

/// `open`: File › Open of a recorded path, optionally with `As: svgFormat` settings (#31733).
/// Photoshop CS6 gives the descriptor the event's class (`Opn `) and a localised name (#17196);
/// neither carries a setting.
pub(super) fn open_from(d: &Descriptor) -> Mapped {
    let unsupported = Mapped::Unsupported { harmless: false };
    if !(d.class_id.is("null") || d.class_id.is("Opn ")) {
        return unsupported;
    }
    let Some(path) = d.get("null").and_then(path_text) else {
        return unsupported;
    };
    if d.items.len() == 1 {
        return step("file.openAs", json!({"path": path}));
    }
    if d.items.len() != 2 {
        return unsupported;
    }
    let Some(fmt) = get_obj(d, "As  ").filter(|o| trimmed(&o.class_id) == "svgFormat") else {
        return unsupported;
    };
    let mut p = Map::new();
    p.insert("path".into(), json!(path));
    p.insert("as".into(), json!("svg"));
    let mut dim_unit: Option<[u8; 4]> = None;
    let mut has_size_or_resolution = false;
    for (key, value) in &fmt.items {
        let k = key.as_bytes();
        match k {
            b"Wdth" | b"Hght" => {
                let param = if k == b"Wdth" { "width" } else { "height" };
                if p.contains_key(param) {
                    return unsupported;
                }
                let D::UnitFloat { unit, value } = value else { return unsupported };
                if !(*unit == PX || *unit == PT || *unit == PCT) || !value.is_finite() || *value <= 0.0 {
                    return unsupported;
                }
                if dim_unit.is_some_and(|prev| prev != *unit) {
                    return unsupported;
                }
                dim_unit = Some(*unit);
                has_size_or_resolution = true;
                p.insert(param.into(), json!(value));
            }
            b"Rslt" => {
                if p.contains_key("resolution") {
                    return unsupported;
                }
                let D::UnitFloat { unit, value } = value else { return unsupported };
                if *unit != RSL || !value.is_finite() || *value <= 0.0 {
                    return unsupported;
                }
                has_size_or_resolution = true;
                p.insert("resolution".into(), json!(value));
            }
            b"Md  " => {
                if p.contains_key("mode") {
                    return unsupported;
                }
                let code = match value {
                    D::Enumerated { type_id, value } if type_id.is("ClrS") || type_id.is("Md  ") => trimmed(value),
                    D::Class(c) => trimmed(&c.class_id),
                    _ => return unsupported,
                };
                let Some(mode) = lookup(SVG_OPEN_MODES, &code) else { return unsupported };
                p.insert("mode".into(), json!(mode));
            }
            b"AntA" => {
                if p.contains_key("antiAlias") {
                    return unsupported;
                }
                let D::Boolean(b) = value else { return unsupported };
                p.insert("antiAlias".into(), json!(b));
            }
            b"CnsP" => {
                if p.contains_key("constrainProportions") {
                    return unsupported;
                }
                let D::Boolean(b) = value else { return unsupported };
                p.insert("constrainProportions".into(), json!(b));
            }
            _ => return unsupported,
        }
    }
    if (p.contains_key("mode") || p.contains_key("antiAlias")) && !has_size_or_resolution {
        return unsupported;
    }
    match dim_unit {
        Some(PT) => {
            p.insert("units".into(), json!("pt"));
        }
        Some(PCT) => {
            p.insert("units".into(), json!("percent"));
        }
        _ => {}
    }
    step("file.openAs", Value::Object(p))
}

/// Export the represented Open path and optional `svgFormat` settings; refuse settings without a
/// supported wire mapping.
pub(super) fn open_to(_: &str, p: &Value) -> Option<Descriptor> {
    let obj = p.as_object()?;
    let path = jstr(p, "path").filter(|path| !path.is_empty())?;
    if obj.len() == 1 {
        return Some(desc("null").with("null", path_value(path)));
    }
    const SVG_KEYS: &[&str] = &["path", "as", "width", "height", "units", "resolution", "mode", "antiAlias", "constrainProportions"];
    if obj.keys().any(|k| !SVG_KEYS.contains(&k.as_str())) {
        return None;
    }
    // ATN `As: svgFormat` forces the SVG importer on reload (`open_from` inserts `"as": "svg"`),
    // so only steps with an explicit SVG/SVGZ selector can export it faithfully; steps relying
    // on automatic format detection must not be rewritten into a forced SVG import.
    let has_as_svg = p.get("as").and_then(Value::as_str).is_some_and(|ext| {
        let ext = ext.trim_start_matches('.');
        ext.eq_ignore_ascii_case("svg") || ext.eq_ignore_ascii_case("svgz")
    });
    if !has_as_svg {
        return None;
    }
    let units_given = p.get("units").filter(|v| !v.is_null());
    let unit = match units_given {
        None => PX,
        Some(v) => match v.as_str()? {
            "px" => PX,
            "pt" => PT,
            "percent" => PCT,
            _ => return None,
        },
    };
    let mut svg = desc("svgFormat");
    let mut has_dim = false;
    for (param, key) in [("width", "Wdth"), ("height", "Hght")] {
        if let Some(v) = p.get(param).filter(|v| !v.is_null()) {
            let n = v.as_f64().filter(|n| n.is_finite() && *n > 0.0)?;
            svg = svg.with(key, D::UnitFloat { unit, value: n });
            has_dim = true;
        }
    }
    if units_given.is_some() && !has_dim {
        return None;
    }
    let mut has_resolution = false;
    if let Some(v) = p.get("resolution").filter(|v| !v.is_null()) {
        let r = v.as_f64().filter(|n| n.is_finite() && *n > 0.0)?;
        svg = svg.with("Rslt", D::UnitFloat { unit: RSL, value: r });
        has_resolution = true;
    }
    // `open_from` reads a descriptor with a mode or anti-alias setting but no size or resolution as a kept
    // Photoshop step, so one written for it would not play after a reload.
    let has_mode_or_anti_alias = ["mode", "antiAlias"].iter().any(|key| p.get(*key).is_some_and(|v| !v.is_null()));
    if has_mode_or_anti_alias && !has_dim && !has_resolution {
        return None;
    }
    if let Some(v) = p.get("mode").filter(|v| !v.is_null()) {
        let m = v.as_str()?.to_ascii_lowercase();
        let code = lookup_back(SVG_OPEN_MODES, &m)?;
        svg = svg.with("Md  ", enm("ClrS", code));
    }
    if let Some(v) = p.get("antiAlias").filter(|v| !v.is_null()) {
        svg = svg.with("AntA", D::Boolean(v.as_bool()?));
    }
    if let Some(v) = p.get("constrainProportions").filter(|v| !v.is_null()) {
        svg = svg.with("CnsP", D::Boolean(v.as_bool()?));
    }
    Some(desc("null").with("null", path_value(path)).with("As  ", D::Descriptor(svg)))
}

fn path_extension(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// `save`: a plain Save, or a Save As (`As` format, `In` destination, `Cpy` As a Copy).
/// A destination that is a file of the recorded format imports with its path. "Save in
/// directory" (`DIDr`, recorded when the suggested name was kept) imports as a folder step, so
/// playback saves each document under its own name in that folder (#5305). Photoshop CS6 writes
/// no `DIDr` there: its `In` is the folder ending with a path separator (#17197). Anything else (a
/// missing or unknown format, a mismatched extension, a copy into a folder) stays a kept
/// Photoshop step, so playback stops before writing rather than saving over the played file
/// (#7102).
pub(super) fn save_from(d: &Descriptor) -> Mapped {
    let unsupported = Mapped::Unsupported { harmless: false };
    if d.get("As  ").is_none() && d.get("In  ").is_none() {
        return step("file.save", json!({}));
    }
    // A Save As needs a format descriptor to check the destination against: without one (or
    // with a format that isn't a descriptor) the step is kept.
    let Some(format) = get_obj(d, "As  ") else { return unsupported };
    let Some(path) = d.get("In  ").and_then(path_text) else { return unsupported };
    let class = trimmed(&format.class_id);
    if get_bool(d, "DIDr") == Some(true) || (d.get("DIDr").is_none() && path.ends_with(['/', '\\'])) {
        // `In` is the folder alone; a Save a Copy keeps its folder form too (#17197).
        let Some(ext) = SAVE_FORMATS.iter().find(|(c, _)| *c == class).and_then(|(_, exts)| exts.first()) else { return unsupported };
        let id = if get_bool(d, "Cpy ") == Some(true) { "file.saveACopy" } else { "file.saveAs" };
        return step(id, json!({"folder": path, "extension": ext}));
    }
    let Some(ext) = path_extension(&path) else { return unsupported };
    let Some((_, exts)) = SAVE_FORMATS.iter().find(|(c, _)| *c == class) else { return unsupported };
    if !exts.contains(&ext.as_str()) {
        return unsupported;
    }
    step(if get_bool(d, "Cpy ") == Some(true) { "file.saveACopy" } else { "file.saveAs" }, json!({"path": path}))
}

pub(super) fn save_to(id: &str, p: &Value) -> Option<Descriptor> {
    if id == "file.save" {
        return Some(desc("null"));
    }
    let Some(path) = jstr(p, "path").filter(|v| !v.is_empty()) else {
        // A Save As recorded with the document's own name: "save in directory" (#5305).
        let (folder, ext) = (jstr(p, "folder")?, jstr(p, "extension")?.to_ascii_lowercase());
        if id != "file.saveAs" && id != "file.saveACopy" {
            return None;
        }
        // A Save a Copy's descriptor holds the folder and the format only: a copy with any other save option (a layered
        // TIFF, a quality) would play back without it, so it is not exported rather than exported wrong. Save As keeps
        // exporting as it did, with the options dropped like its path form (#17197).
        if id == "file.saveACopy" && p.as_object().is_some_and(|o| o.keys().any(|k| k != "folder" && k != "extension")) {
            return None;
        }
        let (class, exts) = SAVE_FORMATS.iter().find(|(_, exts)| exts.contains(&ext.as_str()))?;
        // The folder form's descriptor holds the format, not the suffix: it plays back with the format's first
        // extension, so a copy recorded with another (`tiff`, `JPG`) is not exported to come back changed.
        if id == "file.saveACopy" && jstr(p, "extension") != exts.first().copied() {
            return None;
        }
        let d = desc("null").with("As  ", D::Descriptor(desc(class))).with("In  ", path_value(folder)).with("DIDr", D::Boolean(true));
        return Some(if id == "file.saveACopy" { d.with("Cpy ", D::Boolean(true)) } else { d });
    };
    let ext = path_extension(path)?;
    let (class, _) = SAVE_FORMATS.iter().find(|(_, exts)| exts.contains(&ext.as_str()))?;
    let d = desc("null").with("As  ", D::Descriptor(desc(class))).with("In  ", path_value(path));
    Some(if id == "file.saveACopy" { d.with("Cpy ", D::Boolean(true)) } else { d })
}

/// Photoshop's four-character condition codes that differ from the string ids.
const CONDITION_CODES: &[(&str, &str)] = &[("Lyrs", "hasLayers")];

/// `conditional`: Insert Conditional, with its Then and Else actions by name.
pub(super) fn conditional_from(d: &Descriptor) -> Mapped {
    let Some(c) = get_enum(d, "null") else { return Mapped::Unsupported { harmless: false } };
    let condition = lookup(CONDITION_CODES, &c).unwrap_or(c.as_str());
    if !crate::actions_edit_cmds::CONDITIONS.contains(&condition) {
        return Mapped::Unsupported { harmless: false };
    }
    let branch = |key: &str| match get_ref(d, key).map(target) {
        // Clipped like the stored action names, so the load-time rename map finds it.
        Some(Target::Name(n)) => Some(clip_name(&n)),
        _ => None,
    };
    step("actions.conditional", json!({"if": condition, "then": branch("then"), "else": branch("else")}))
}

pub(super) fn conditional_to(_: &str, p: &Value) -> Option<Descriptor> {
    let condition = jstr(p, "if")?;
    let code = lookup_back(CONDITION_CODES, condition).unwrap_or(condition);
    let mut d = desc("null").with("null", enm("Cndt", code));
    for key in ["then", "else"] {
        if let Some(name) = jstr(p, key) {
            let mut items = vec![ReferenceItem::Name { class: class("Actn"), name: UnicodeString::new_nul(name) }];
            if let Some(scope) = crate::actions_edit_cmds::conditional_scope(p, key) {
                items.push(match scope {
                    Value::String(set) => ReferenceItem::Name { class: class("ASet"), name: UnicodeString::new_nul(set) },
                    Value::Number(index) => ReferenceItem::Index { class: class("ASet"), index: u32::try_from(index.as_u64()?).ok()? },
                    _ => return None,
                });
            }
            d = d.with(key, D::Reference(items));
        }
    }
    Some(d)
}

/// Import Close's save policy: absent asks, Yes saves first, and No explicitly discards.
pub(super) fn close_from(d: &Descriptor) -> Mapped {
    match d.get("Svng") {
        None => step("file.close", json!({"save": "ask"})),
        Some(D::Enumerated { value, .. }) if value.is("Ys  ") => steps(vec![("file.save", json!({})), ("file.close", json!({}))]),
        Some(D::Enumerated { value, .. }) if value.is("N   ") => none("file.close"),
        _ => Mapped::Unsupported { harmless: false },
    }
}

/// A Close of an explicit document has no mapping here: written as a plain Close it would
/// close the active document on playback, so it is left to `skipUnsupported`.
pub(super) fn close_to(_: &str, p: &Value) -> Option<Descriptor> {
    if p.get("document").is_some_and(|d| !d.is_null()) {
        return None;
    }
    match p.get("save").filter(|v| !v.is_null()) {
        Some(v) if v == "ask" => Some(desc("null")),
        Some(Value::Bool(false)) => Some(desc("null").with("Svng", enm("YsN ", "N   "))),
        Some(v) if v != "discard" => None,
        _ => Some(desc("null").with("Svng", enm("YsN ", "N   "))),
    }
}

const WEB_FORMATS: &[(&str, &str)] = &[("PN24", "png24"), ("PN8", "png8"), ("JPEG", "jpeg"), ("GIFf", "gif"), ("WBMP", "wbmp")];

/// `export` (Save for Web): needs the destination path (`In`), as the command writes a file.
pub(super) fn export_from(d: &Descriptor) -> Mapped {
    let unsupported = Mapped::Unsupported { harmless: false };
    let Some(u) = get_obj(d, "Usng") else { return unsupported };
    let Some(path) = d.get("In  ").and_then(path_text) else { return unsupported };
    // "Save in directory": `In` is only the folder, and each document saves under its own name.
    let mut p = if get_bool(u, "DIDr") == Some(true) { json!({"folder": path}) } else { json!({"path": path}) };
    if let Some(f) = get_enum(u, "Fmt ") {
        match lookup(WEB_FORMATS, &f) {
            Some(f) => p["format"] = json!(f),
            None => return unsupported,
        }
    }
    for (key, param) in [("Intr", "interlaced"), ("Trns", "transparency"), ("EICC", "embedIcc"), ("Prgr", "progressive"), ("Optm", "optimized")] {
        if let Some(b) = get_bool(u, key) {
            p[param] = json!(b);
        }
    }
    for (key, param) in [("Qlty", "quality"), ("NCol", "colors")] {
        if let Some(v) = get_num(u, key) {
            p[param] = json!(v);
        }
    }
    if get_bool(u, "Mtt ") == Some(false) {
        p["matte"] = json!("none");
    } else if let (Some(r), Some(g), Some(b)) = (get_num(u, "MttR"), get_num(u, "MttG"), get_num(u, "MttB")) {
        p["matte"] =
            json!(format!("#{:02x}{:02x}{:02x}", r.round().clamp(0.0, 255.0) as u8, g.round().clamp(0.0, 255.0) as u8, b.round().clamp(0.0, 255.0) as u8));
    }
    step("file.export.saveForWebLegacy", p)
}

pub(super) fn export_to(_: &str, p: &Value) -> Option<Descriptor> {
    // A step recorded with the document's own name keeps only its folder (#5305).
    let (path, in_folder) = match (jstr(p, "path").filter(|v| !v.is_empty()), jstr(p, "folder")) {
        (Some(path), _) => (path, false),
        (None, Some(folder)) => (folder, true),
        (None, None) => return None,
    };
    let mut u = desc("SaveForWeb").with("Op  ", enm("SWOp", "OpSa")).with("Fmt ", enm("IRFm", lookup_back(WEB_FORMATS, jstr(p, "format").unwrap_or("png24"))?));
    if in_folder {
        u = u.with("DIDr", D::Boolean(true));
    }
    for (key, param, default) in [
        ("Intr", "interlaced", false),
        ("Trns", "transparency", true),
        ("EICC", "embedIcc", false),
        ("Prgr", "progressive", false),
        ("Optm", "optimized", true),
    ] {
        u = u.with(key, D::Boolean(jbool(p, param).unwrap_or(default)));
    }
    if let Some(q) = jnum(p, "quality") {
        u = u.with("Qlty", long(q));
    }
    if let Some(c) = jnum(p, "colors") {
        u = u.with("NCol", long(c));
    }
    match jstr(p, "matte") {
        Some("none") => u = u.with("Mtt ", D::Boolean(false)),
        matte => {
            let c = color_desc(matte.unwrap_or("#ffffff"))?;
            u = u
                .with("Mtt ", D::Boolean(true))
                .with("MttR", get_num(&c, "Rd  ").map(long)?)
                .with("MttG", get_num(&c, "Grn ").map(long)?)
                .with("MttB", get_num(&c, "Bl  ").map(long)?);
        }
    }
    Some(desc("null").with("Usng", D::Descriptor(u)).with("In  ", path_value(path)))
}

/// The modes whose Image › Mode command flattens first when asked.
const FLATTENS: &[&str] = &["grayscale", "cmyk", "lab"];

/// Import layer-retaining conversions and the Flatten of Grayscale, CMYK and Lab; keep other destructive choices verbatim.
pub(super) fn convert_mode_from(d: &Descriptor) -> Mapped {
    let layer_options = d.get("Fltt").is_some() || d.get("Rstr").is_some();
    // Flatten on is checked once the mode is known: only the commands of [`FLATTENS`] take `flatten`.
    let flatten = matches!(d.get("Fltt"), Some(D::Boolean(true)));
    for key in ["Fltt", "Rstr"] {
        if !(matches!(d.get(key), None | Some(D::Boolean(false))) || (key == "Fltt" && flatten)) {
            return Mapped::Unsupported { harmless: false };
        }
    }
    if let Some(depth) = get_num(d, "Dpth") {
        if flatten {
            return Mapped::Unsupported { harmless: false };
        }
        return match depth as i64 {
            8 => none("image.mode.bits8"),
            16 => none("image.mode.bits16"),
            32 => none("image.mode.bits32"),
            _ => Mapped::Unsupported { harmless: false },
        };
    }
    // The mode as an enumeration (`ClrS.Grys`), a class (`Grys`), or an object of the mode's
    // class holding its options (`BtmM {Rslt, Mthd}`, `Grys {Rt}` from Bitmap).
    let (mode, options) = match d.get("T   ") {
        Some(D::Enumerated { value, .. }) => (trimmed(value), None),
        Some(D::Class(c)) => (trimmed(&c.class_id), None),
        Some(D::Descriptor(o)) => (trimmed(&o.class_id), Some(o)),
        _ => return Mapped::Unsupported { harmless: false },
    };
    if mode == "BtmM" {
        if layer_options {
            return Mapped::Unsupported { harmless: false };
        }
        return bitmap_from(options);
    }
    if mode == "Mltc" && layer_options {
        return Mapped::Unsupported { harmless: false };
    }
    // Bitmap to Grayscale records a size ratio, which no other mode takes; 1 keeps the pixels as they are.
    let ratio = match options.filter(|o| o.get("Rt  ").is_some()) {
        None => 1,
        Some(o) => match get_num(o, "Rt  ").and_then(|r| crate::color_cmds::size_ratio(&json!(r))) {
            Some(ratio) if ratio == 1 || mode == "Grys" => ratio,
            _ => return Mapped::Unsupported { harmless: false },
        },
    };
    match lookup(MODES, &mode) {
        Some(m) if flatten && !FLATTENS.contains(&m) => Mapped::Unsupported { harmless: false },
        Some(m) => {
            let id = format!("image.mode.{m}");
            let mut params = Map::new();
            if flatten {
                params.insert("flatten".into(), json!(true));
            }
            if ratio > 1 {
                params.insert("ratio".into(), json!(ratio));
            }
            if params.is_empty() { none(&id) } else { step(&id, Value::Object(params)) }
        }
        None => Mapped::Unsupported { harmless: false },
    }
}

const BITMAP_METHOD: &[(&str, &str)] = &[("Thrh", "threshold"), ("PtnD", "pattern"), ("DfnD", "diffusion")];

/// Image › Mode › Bitmap. Its Output resolution resamples the image, keeping the print size,
/// before the conversion; at the document's own resolution that is a no-op. Halftone screens
/// and custom patterns stay unsupported.
fn bitmap_from(options: Option<&Descriptor>) -> Mapped {
    let Some(o) = options else { return none("image.mode.bitmap") };
    let method = match get_enum(o, "Mthd") {
        None => "diffusion",
        Some(m) => match lookup(BITMAP_METHOD, &m) {
            Some(m) => m,
            None => return Mapped::Unsupported { harmless: false },
        },
    };
    let convert = ("image.mode.bitmap", json!({"method": method}));
    match get_num(o, "Rslt") {
        Some(r) => steps(vec![("image.imageSize", json!({"resolution": r, "resample": "bicubic", "keepPrintSize": true})), convert]),
        None => steps(vec![convert]),
    }
}

/// Whether the step `id` with `p` is a Bitmap conversion with Diffusion Dither and a chosen grain. The event has no
/// field for the grain: without it the step would draw other dots on each replay, so the step has no Photoshop
/// equivalent.
pub fn bitmap_seed_unsupported(id: &str, p: &Value) -> bool {
    id == "image.mode.bitmap" && jstr(p, "method").unwrap_or("diffusion") == "diffusion" && p.get("seed").is_some_and(|seed| !seed.is_null())
}

fn bitmap_to(p: &Value) -> Option<Descriptor> {
    let method = lookup_back(BITMAP_METHOD, jstr(p, "method").unwrap_or("diffusion"))?;
    if bitmap_seed_unsupported("image.mode.bitmap", p) {
        return None;
    }
    Some(desc("null").with("T   ", D::Descriptor(desc("BtmM").with("Mthd", enm("Mthd", method)))))
}

/// Write mode classes and the native CMS conversion's layer policy: Flatten for a flattening
/// step, layers kept otherwise.
pub(super) fn convert_mode_to(id: &str, p: &Value) -> Option<Descriptor> {
    Some(match id {
        "image.mode.bits8" => desc("null").with("Dpth", long(8.0)),
        "image.mode.bits16" => desc("null").with("Dpth", long(16.0)),
        // The event has no field for an explicit 32 Bits/Channel layer choice: neither "discard the layers it
        // cannot keep" (`"flatten": false`, which OK in the mode prompt sends) nor Flatten (`true`). `Dpth` alone
        // replays as the merge, so a step with either choice is refused.
        "image.mode.bits32" if p.get("flatten").is_some() => return None,
        "image.mode.bits32" => desc("null").with("Dpth", long(32.0)),
        "image.mode.bitmap" => bitmap_to(p)?,
        _ => {
            let mode = id.strip_prefix("image.mode.")?;
            let code = lookup_back(MODES, mode)?;
            // Grayscale's Size Ratio is an option of an object of the mode's class; one the command refuses has no form.
            let ratio = match p.get("ratio").filter(|v| mode == "grayscale" && !v.is_null()) {
                Some(v) => crate::color_cmds::size_ratio(v)?,
                None => 1,
            };
            let target = if ratio > 1 { D::Descriptor(desc(code).with("Rt  ", long(f64::from(ratio)))) } else { D::Class(class(code)) };
            let mut d = desc("null").with("T   ", target);
            if mode != "multichannel" {
                let flatten = FLATTENS.contains(&mode) && p.get("flatten").and_then(Value::as_bool).unwrap_or(false);
                d = d.with("Fltt", D::Boolean(flatten)).with("Rstr", D::Boolean(false));
            }
            d
        }
    })
}

/// Import canvas dimensions, anchors and explicit extension-colour choices.
pub(super) fn canvas_size_from(d: &Descriptor) -> Mapped {
    let mut p = Map::new();
    let mut units = None;
    // A relative percentage is a change, so zero and below (a shrink) are valid there.
    let relative = matches!(d.get("Rltv"), Some(D::Boolean(true)));
    for (k, param) in [("Wdth", "width"), ("Hght", "height")] {
        match d.get(k) {
            Some(D::UnitFloat { unit, value }) if (*unit == PX || *unit == PCT) && value.is_finite() => {
                if units.is_some_and(|previous| previous != *unit) || (*unit == PCT && !relative && *value <= 0.0) {
                    return Mapped::Unsupported { harmless: false };
                }
                units = Some(*unit);
                p.insert(param.into(), if *unit == PX { value.round() } else { *value }.into());
            }
            Some(_) => return Mapped::Unsupported { harmless: false },
            None => {}
        }
    }
    if units == Some(PCT) {
        if !matches!(d.get("Rltv"), None | Some(D::Boolean(_))) {
            return Mapped::Unsupported { harmless: false };
        }
        p.insert("units".into(), "percent".into());
    }
    if let Some(r) = get_bool(d, "Rltv") {
        p.insert("relative".into(), r.into());
    }
    let (v, h) = match (get_enum(d, "Vrtc"), get_enum(d, "Hrzn")) {
        // A step with neither anchor key anchors at the top left; with one, the other axis centres.
        (None, None) => ("Top".into(), "Left".into()),
        (v, h) => (v.unwrap_or_else(|| "Cntr".into()), h.unwrap_or_else(|| "Cntr".into())),
    };
    let anchor = match (v.as_str(), h.as_str()) {
        ("Top", "Left") => "topLeft",
        ("Top", "Cntr") => "top",
        ("Top", "Rght") => "topRight",
        ("Cntr", "Left") => "left",
        ("Cntr", "Cntr") => "center",
        ("Cntr", "Rght") => "right",
        ("Bttm", "Left") => "bottomLeft",
        ("Bttm", "Cntr") => "bottom",
        ("Bttm", "Rght") => "bottomRight",
        _ => return Mapped::Unsupported { harmless: false },
    };
    p.insert("anchor".into(), anchor.into());
    if d.get("canvasExtensionColorType").is_some() {
        let Some(c) = get_enum(d, "canvasExtensionColorType") else { return Mapped::Unsupported { harmless: false } };
        match lookup(EXTENSION, &c) {
            Some(c) => {
                p.insert("extensionColor".into(), c.into());
            }
            None if c == "Clr" || c == "Othr" => match get_obj(d, "canvasExtensionColor").and_then(color_hex) {
                Some(hex) => {
                    p.insert("extensionColor".into(), hex.into());
                }
                None => return Mapped::Unsupported { harmless: false },
            },
            None => return Mapped::Unsupported { harmless: false },
        }
    }
    step("image.canvasSize", Value::Object(p))
}

/// Write canvas geometry and canonical extension-colour identifiers.
pub(super) fn canvas_size_to(_: &str, p: &Value) -> Option<Descriptor> {
    let units = match p.get("units") {
        None => PX,
        Some(Value::String(unit)) if unit == "px" => PX,
        Some(Value::String(unit)) if unit == "percent" => PCT,
        _ => return None,
    };
    // A relative percentage may be zero or negative (a shrink); an absolute one is a size.
    let relative = jbool(p, "relative") == Some(true);
    if units == PCT {
        for key in ["width", "height"] {
            if p.get(key).is_some_and(|value| !value.is_null() && value.as_f64().is_none_or(|number| !number.is_finite() || (!relative && number <= 0.0))) {
                return None;
            }
        }
        if jnum(p, "width").is_none() && jnum(p, "height").is_none() {
            return None;
        }
    }
    let anchor = jstr(p, "anchor").unwrap_or("center");
    let v = if anchor.starts_with("top") {
        "Top "
    } else if anchor.starts_with("bottom") {
        "Bttm"
    } else {
        "Cntr"
    };
    let h = if anchor.to_ascii_lowercase().ends_with("left") {
        "Left"
    } else if anchor.to_ascii_lowercase().ends_with("right") {
        "Rght"
    } else {
        "Cntr"
    };
    let mut d = desc("null");
    if let Some(r) = jbool(p, "relative") {
        d = d.with("Rltv", D::Boolean(r));
    }
    if let Some(w) = jnum(p, "width") {
        if units == PCT && !relative && w <= 0.0 {
            return None;
        }
        d = d.with("Wdth", D::UnitFloat { unit: units, value: w });
    }
    if let Some(hh) = jnum(p, "height") {
        if units == PCT && !relative && hh <= 0.0 {
            return None;
        }
        d = d.with("Hght", D::UnitFloat { unit: units, value: hh });
    }
    d = d.with("Hrzn", enm("HrzL", h)).with("Vrtc", enm("VrtL", v));
    if let Some(c) = jstr(p, "extensionColor") {
        d = match lookup_back(EXTENSION, c) {
            Some(e) => d.with("canvasExtensionColorType", enm("canvasExtensionColorType", e)),
            None => d.with("canvasExtensionColorType", enm("canvasExtensionColorType", "Clr ")).with("canvasExtensionColor", D::Descriptor(color_desc(c)?)),
        };
    }
    Some(d)
}

/// Keep recorded physical dimensions until playback can use the current document's dpi.
/// Import pixel or percentage dimensions and their recorded style-scaling option.
pub(super) fn image_size_from(d: &Descriptor) -> Mapped {
    let mut p = Map::new();
    let mut percent: Option<f64> = None;
    let mut physical = false;
    for (k, param) in [("Wdth", "width"), ("Hght", "height")] {
        match d.get(k) {
            Some(D::UnitFloat { unit: PX, value }) => {
                if physical {
                    return Mapped::Unsupported { harmless: false };
                }
                p.insert(param.into(), value.round().into());
            }
            Some(D::UnitFloat { unit: PT, value }) if value.is_finite() && *value > 0.0 => {
                if percent.is_some() || (!physical && !p.is_empty()) {
                    return Mapped::Unsupported { harmless: false };
                }
                physical = true;
                p.insert(param.into(), (*value).into());
            }
            // Percent scales both sides; retain the existing pixel/percent precedence.
            Some(D::UnitFloat { unit: PCT, value }) if !physical => match percent {
                Some(other) if (other - value).abs() > 1e-9 => return Mapped::Unsupported { harmless: false },
                _ => percent = Some(*value),
            },
            Some(_) => return Mapped::Unsupported { harmless: false },
            None => {}
        }
    }
    if physical {
        // A simultaneous dpi change or an ambiguous aspect choice needs its own reference form.
        if d.get("Rslt").is_some()
            || !matches!(d.get("Intr"), Some(D::Enumerated { type_id, .. }) if type_id.is("Intp"))
            || !matches!(d.get("CnsP"), None | Some(D::Boolean(_)))
            || (get_bool(d, "CnsP") == Some(false) && (p.contains_key("width") != p.contains_key("height")))
            || (get_bool(d, "CnsP") == Some(true) && p.contains_key("width") && p.contains_key("height"))
        {
            return Mapped::Unsupported { harmless: false };
        }
        p.insert("units".into(), "pt".into());
    }
    if let Some(pc) = percent {
        p.insert("percent".into(), pc.into());
    }
    if let Some(r) = get_num(d, "Rslt") {
        p.insert("resolution".into(), r.into());
    }
    if let Some(i) = get_enum(d, "Intr") {
        match lookup(INTERPOLATION, &i) {
            Some(i) => {
                p.insert("resample".into(), i.into());
                // Resample on with only the resolution changed: Photoshop keeps the print size.
                if p.contains_key("resolution") && !p.contains_key("width") && !p.contains_key("height") && !p.contains_key("percent") {
                    p.insert("keepPrintSize".into(), true.into());
                }
            }
            None => return Mapped::Unsupported { harmless: false },
        }
    } else if p.contains_key("resolution") && !p.contains_key("width") && !p.contains_key("height") && !p.contains_key("percent") {
        p.insert("resample".into(), "none".into());
    }
    if p.is_empty() {
        return Mapped::Unsupported { harmless: false };
    }
    if let Some(noise) = d.get("Nose") {
        // The command accepts only whole percentages. Keep an unsupported step
        // intact instead of rounding it or silently playing it without smoothing.
        let D::UnitFloat { unit: PCT, value } = noise else {
            return Mapped::Unsupported { harmless: false };
        };
        if !(0.0..=100.0).contains(value) || value.fract() != 0.0 {
            return Mapped::Unsupported { harmless: false };
        }
        p.insert("noise".into(), (*value as u8).into());
    }
    // An omitted recorded flag preserves style sizes; native calls still default to scaling.
    let scale_styles = match d.get("scaleStyles") {
        None => false,
        Some(D::Boolean(value)) => *value,
        Some(_) => return Mapped::Unsupported { harmless: false },
    };
    p.insert("scaleStyles".into(), scale_styles.into());
    step("image.imageSize", Value::Object(p))
}

/// Export the recorded unit, avoiding sizes the native no-resample operation ignores.
/// Export effective style scaling with the existing Image Size dimensions.
pub(super) fn image_size_to(_: &str, p: &Value) -> Option<Descriptor> {
    let unit = match p.get("units") {
        None => PX,
        Some(Value::String(unit)) if unit == "px" => PX,
        Some(Value::String(unit)) if unit == "pt" => PT,
        _ => return None,
    };
    // Native playback validates a supplied percentage even when explicit sides override it.
    // Dropping an invalid percentage would turn a refused action into a different, valid edit.
    if p.get("percent").is_some_and(|value| !value.is_null() && value.as_f64().is_none_or(|pc| !pc.is_finite() || pc <= 0.0)) {
        return None;
    }
    // A resolution and nothing else: the one size change the descriptor cannot state on its own.
    let only_resolution = jnum(p, "resolution").is_some() && jnum(p, "width").is_none() && jnum(p, "height").is_none() && jnum(p, "percent").is_none();
    // Resolution only with Resample on imports as keep-print-size; a command without it cannot be told apart.
    if only_resolution && jstr(p, "resample").is_some_and(|r| r != "none") && jbool(p, "keepPrintSize") != Some(true) {
        return None;
    }
    let mut d = desc("null");
    // `resample: "none"` changes the resolution only and the command ignores any size then. The
    // descriptor has no "none" (it is the absence of `Intr`), so writing the ignored size would
    // turn the step into a pixel resize on playback (#7189).
    let resolution_only = jstr(p, "resample") == Some("none");
    if unit == PT && !resolution_only {
        for key in ["width", "height"] {
            if p.get(key).is_some_and(|value| !value.is_null() && value.as_f64().is_none_or(|number| !number.is_finite() || number <= 0.0)) {
                return None;
            }
        }
        if jnum(p, "width").is_none() && jnum(p, "height").is_none() {
            return None;
        }
    }
    if unit == PT && !resolution_only && ["resolution", "percent"].iter().any(|key| p.get(*key).is_some_and(|value| !value.is_null())) {
        return None;
    }
    if resolution_only && jnum(p, "resolution").is_none() {
        // Nothing left to record: the step changes nothing.
        return None;
    }
    if let Some(pc) = jnum(p, "percent").filter(|_| !resolution_only) {
        // An explicit side wins in the native command; never write duplicate dimension keys.
        let width_percent = jnum(p, "width").is_none();
        let height_percent = jnum(p, "height").is_none();
        if width_percent {
            d = d.with("Wdth", pct(pc));
        }
        if height_percent {
            d = d.with("Hght", pct(pc));
        }
        if width_percent || height_percent {
            d = d.with("CnsP", D::Boolean(width_percent && height_percent));
        }
    }
    if let Some(w) = jnum(p, "width").filter(|_| !resolution_only) {
        if unit == PT && w <= 0.0 {
            return None;
        }
        d = d.with("Wdth", D::UnitFloat { unit, value: w });
    }
    if let Some(h) = jnum(p, "height").filter(|_| !resolution_only) {
        if unit == PT && h <= 0.0 {
            return None;
        }
        d = d.with("Hght", D::UnitFloat { unit, value: h });
    }
    if unit == PT && !resolution_only {
        d = d.with("CnsP", D::Boolean(jnum(p, "width").is_none() || jnum(p, "height").is_none()));
    }
    if let Some(r) = jnum(p, "resolution") {
        d = d.with("Rslt", D::UnitFloat { unit: *b"#Rsl", value: r });
    }
    // Point sizes need an interpolation entry, and so does a resolution change that keeps the print
    // size: the descriptor has no keep-print-size flag, so a step carrying only `Rslt` reads back as
    // Resample off and silently loses the resize (#11515). Bicubic is the command's own default.
    let keep_print_size = only_resolution && jbool(p, "keepPrintSize") == Some(true);
    let resample = jstr(p, "resample").or_else(|| (unit == PT || keep_print_size).then_some("bicubic"));
    if let Some(i) = resample.filter(|r| *r != "none") {
        d = d.with("Intr", enm("Intp", lookup_back(INTERPOLATION, i)?));
    }
    // The playback document determines whether the resize enlarges pixels.
    if let Some(noise) = p.get("noise") {
        let amount = noise.as_u64().filter(|&amount| amount <= 100)?;
        d = d.with("Nose", pct(amount as f64));
    }
    // A recorded step without the key keeps style sizes, so only scaling needs the key: an
    // Image Size step recorded without it saves back unchanged.
    if jbool(p, "scaleStyles").unwrap_or(true) {
        d = d.with("scaleStyles", D::Boolean(true));
    }
    Some(d)
}

pub(super) fn crop_from(d: &Descriptor) -> Mapped {
    let mut p = Map::new();
    if let Some(t) = get_obj(d, "To  ") {
        // Pixels only, like Canvas Size: a side in percent or points needs the document's size
        // or resolution and must not be played as pixels.
        let side = |k: &str| match t.get(k) {
            Some(D::UnitFloat { unit: PX, value }) if value.is_finite() => Some(*value),
            _ => None,
        };
        let (Some(top), Some(left), Some(bottom), Some(right)) = (side("Top "), side("Left"), side("Btom"), side("Rght")) else {
            return Mapped::Unsupported { harmless: false };
        };
        p.insert("x".into(), left.round().into());
        p.insert("y".into(), top.round().into());
        p.insert("width".into(), (right - left).round().into());
        p.insert("height".into(), (bottom - top).round().into());
    }
    if let Some(a) = get_num(d, "Angl") {
        // ATN records the canvas turn. PhotoCraft's Crop angle describes the frame's turn.
        p.insert("angle".into(), (-a).into());
    }
    if let Some(del) = get_bool(d, "Dlt ") {
        p.insert("deleteCroppedPixels".into(), del.into());
    }
    step("image.crop", Value::Object(p))
}

pub(super) fn crop_to(_: &str, p: &Value) -> Option<Descriptor> {
    // The W x H x Resolution output options have no field here: refuse rather than export a plain
    // rectangle crop that keeps the old size and resolution on replay.
    if ["targetWidth", "targetHeight", "resolution"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null())) {
        return None;
    }
    let mut d = desc("null");
    if let (Some(x), Some(y), Some(w), Some(h)) = (jnum(p, "x"), jnum(p, "y"), jnum(p, "width"), jnum(p, "height")) {
        d = d.with("To  ", D::Descriptor(desc("Rctn").with("Top ", px(y)).with("Left", px(x)).with("Btom", px(y + h)).with("Rght", px(x + w))));
    }
    if let Some(a) = jnum(p, "angle") {
        d = d.with("Angl", ang(-a));
    }
    if let Some(del) = jbool(p, "deleteCroppedPixels") {
        d = d.with("Dlt ", D::Boolean(del));
    }
    Some(d)
}

pub(super) fn stop_from(d: &Descriptor) -> Mapped {
    step(STOP_MESSAGE, json!({"message": get_text(d, "Msge").unwrap_or_default(), "allowContinue": get_bool(d, "Cntn").unwrap_or(false)}))
}

pub(super) fn stop_to(_: &str, p: &Value) -> Option<Descriptor> {
    Some(desc("null").with("Msge", text(jstr(p, "message").unwrap_or(""))).with("Cntn", D::Boolean(jbool(p, "allowContinue").unwrap_or(false))))
}

pub(super) fn paste_from(d: &Descriptor) -> Mapped {
    // As is a class, not text or an enum; unknown forms must not fall back to raster paste.
    if let Some(value) = d.get("As  ") {
        // `Pxel` is what an ordinary Paste and Paste in Place record; it keeps the ordinary route
        // (layer recreation, mask and channel targets, in place). Only a vector form is explicit.
        let mode = match value {
            D::Class(value) if value.class_id.is("Pxel") => None,
            D::Class(value) if value.class_id.is("Path") => Some("path"),
            D::Class(value) if value.class_id.is("shapeClass") => Some("shape"),
            D::Class(value) if value.class_id.is("smartObject") => Some("smart"),
            _ => return Mapped::Unsupported { harmless: false },
        };
        let in_place = match d.get("inPlace") {
            None => false,
            Some(D::Boolean(value)) => *value,
            Some(_) => return Mapped::Unsupported { harmless: false },
        };
        if (in_place && mode.is_some()) || d.get("null").is_some() {
            return Mapped::Unsupported { harmless: false };
        }
        if d.get("AntA").is_some_and(|v| !matches!(v, D::Enumerated { type_id, value } if type_id.is("Annt") && value.is("Anno"))) {
            return Mapped::Unsupported { harmless: false };
        }
        if let Some(mode) = mode {
            return step("edit.paste", json!({"as": mode}));
        }
    }
    none(if get_bool(d, "inPlace") == Some(true) { "edit.pasteSpecial.pasteInPlace" } else { "edit.paste" })
}

/// Whether the step `id` with `p` is a Paste that keeps its origin (the Edit menu's, in a view of a part of the
/// canvas). The descriptor has no field for where the copy lands, so a plain Paste would replay centred.
pub fn paste_keeps_position(id: &str, p: &Value) -> bool {
    id == "edit.paste" && p.get("keepPosition").and_then(Value::as_bool) == Some(true)
}

pub(super) fn paste_to(id: &str, p: &Value) -> Option<Descriptor> {
    if paste_keeps_position(id, p) {
        return None;
    }
    let mut d = desc("null");
    if let Some(mode) = p.get("as") {
        if id != "edit.paste"
            || ["center", "inPlace", "clampToCanvas", "document", "layer", "layers", "path"].iter().any(|key| p.get(key).is_some())
            || p.get("target").is_some_and(|v| v.as_str() != Some("pixels"))
        {
            return None;
        }
        let id = match mode.as_str()? {
            "pixels" => "Pxel",
            "path" => "Path",
            "shape" => "shapeClass",
            "smart" => "smartObject",
            _ => return None,
        };
        d = d.with("As  ", D::Class(class(id)));
    }
    if id == "edit.pasteSpecial.pasteInPlace" {
        d = d.with("inPlace", D::Boolean(true));
    }
    Some(d.with("AntA", enm("Annt", "Anno")))
}

pub(super) fn merge_visible_from(d: &Descriptor) -> Mapped {
    none(if get_bool(d, "Dplc") == Some(true) { "layer.stampVisible" } else { "layer.mergeVisible" })
}

pub(super) fn merge_visible_to(id: &str, _: &Value) -> Option<Descriptor> {
    Some(if id == "layer.stampVisible" { desc("null").with("Dplc", D::Boolean(true)) } else { desc("null") })
}

/// The `Algn` step's `using` value for Edit › Auto-Align Layers (#14201).
const AUTO_ALIGN: &str = "ADSContent";

/// Auto-Align's `apply` (`projection` enum) ↔ `edit.autoAlignLayers` `projection`.
const PROJECTIONS: &[(&str, &str)] = &[
    ("auto", "auto"),
    ("perspective", "perspective"),
    ("sceneCollage", "collage"),
    ("cylindrical", "cylindrical"),
    ("spherical", "spherical"),
    ("translation", "reposition"),
];

pub(super) fn align_from(d: &Descriptor) -> Mapped {
    let using = get_enum(d, "Usng");
    if using.as_deref() == Some(AUTO_ALIGN) {
        return auto_align_from(d);
    }
    match using.and_then(|u| lookup(ALIGN, &u)) {
        Some(a) => step(&format!("layer.align.{a}"), if get_bool(d, "alignToCanvas") == Some(true) { json!({"to": "canvas"}) } else { json!({}) }),
        None => Mapped::Unsupported { harmless: false },
    }
}

/// An Auto-Align step: `apply` names the projection (Auto when absent), `radialDistort` is
/// Geometric Distortion and `vignette` Vignette Removal, both off when absent. PhotoCraft has no
/// Vignette Removal yet (#14197), so a step that turns it on is unsupported rather than played
/// without it; an unknown projection or a wrong-typed key is unsupported too. The command aligns
/// the selected layers, so a step that targets any other layers is unsupported.
fn auto_align_from(d: &Descriptor) -> Mapped {
    if d.get("null").is_some_and(|t| *t != target_ref("Lyr ")) {
        return Mapped::Unsupported { harmless: false };
    }
    let projection = match d.get("apply") {
        None => Some("auto"),
        Some(v) => enumerated(v).and_then(|a| lookup(PROJECTIONS, &a)),
    };
    let flag = |key: &str| match d.get(key) {
        None => Some(false),
        Some(v) => boolean(v),
    };
    match (projection, flag("radialDistort"), flag("vignette")) {
        (Some(projection), Some(geometric), Some(false)) => step("edit.autoAlignLayers", json!({"projection": projection, "geometricCorrection": geometric})),
        _ => Mapped::Unsupported { harmless: false },
    }
}

/// The `Algn` / `ADSContent` step of an Auto-Align run. `None` when the run used what the step
/// cannot hold: a chosen reference layer, or an interpolation or registration other than the
/// dialog's defaults.
fn auto_align_to(p: &Value) -> Option<Descriptor> {
    let default_or = |key: &str, default: &str| p.get(key).is_none_or(|v| v.is_null() || v.as_str() == Some(default));
    if !p.get("reference").is_none_or(Value::is_null) || !default_or("interpolation", "bicubic") || !default_or("registration", "auto") {
        return None;
    }
    let projection = match p.get("projection") {
        None | Some(Value::Null) => "auto",
        Some(v) => v.as_str()?,
    };
    let geometric = match p.get("geometricCorrection") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool()?,
    };
    Some(
        desc("null")
            .with("null", target_ref("Lyr "))
            .with("Usng", enm("ADSt", AUTO_ALIGN))
            .with("apply", enm("projection", lookup_back(PROJECTIONS, projection)?))
            .with("vignette", D::Boolean(false))
            .with("radialDistort", D::Boolean(geometric)),
    )
}

pub(super) fn align_to(id: &str, p: &Value) -> Option<Descriptor> {
    if id == "edit.autoAlignLayers" {
        return auto_align_to(p);
    }
    let a = lookup_back(ALIGN, id.strip_prefix("layer.align.")?)?;
    Some(desc("null").with("null", target_ref("Lyr ")).with("Usng", enm("ADSt", a)).with("alignToCanvas", D::Boolean(jstr(p, "to") == Some("canvas"))))
}

pub(super) fn purge_from(d: &Descriptor) -> Mapped {
    match get_enum(d, "null").and_then(|u| lookup(PURGE, &u)) {
        Some(p) => none(&format!("edit.purge.{p}")),
        None => Mapped::Unsupported { harmless: true },
    }
}

pub(super) fn purge_to(id: &str, _: &Value) -> Option<Descriptor> {
    Some(desc("null").with("null", enm("PrgI", lookup_back(PURGE, id.strip_prefix("edit.purge.")?)?)))
}

pub(super) fn reset_from(d: &Descriptor) -> Mapped {
    match get_ref(d, "null").map(target) {
        Some(Target::Property(p)) if p == "Clrs" => none("tools.defaultColors"),
        _ => Mapped::Unsupported { harmless: true },
    }
}

pub(super) fn reset_to(_: &str, _: &Value) -> Option<Descriptor> {
    Some(desc("null").with("null", D::Reference(vec![ReferenceItem::Property { class: class("Clr "), key: Id::new("Clrs") }])))
}

/// Resolve an assigned or converted profile, preserving a supported rendering intent.
/// Import represented RGB targets and strict profile flags; keep other destination modes intact.
pub(super) fn profile_from(d: &Descriptor, id: &str) -> Mapped {
    let name = get_text(d, "T   ").or_else(|| get_text(d, "profile"));
    let Some(profile) = name.as_deref().and_then(|n| lookup(PROFILES, n)) else { return Mapped::Unsupported { harmless: false } };
    let mut p = json!({"profile": profile});
    if id == "edit.convertToProfile" {
        // All mapped PROFILES are RGB; the reference application records -1 for these RGB
        // targets. Other values need their own target mapping.
        if !matches!(d.get("sdwM"), None | Some(D::Integer(-1))) {
            return Mapped::Unsupported { harmless: false };
        }
        for (key, param) in [("Dthr", "dither"), ("Fltt", "flatten"), ("rasterizePlaced", "rasterizePlaced")] {
            let value = match d.get(key) {
                None => false,
                Some(D::Boolean(value)) => *value,
                Some(_) => return Mapped::Unsupported { harmless: false },
            };
            p[param] = json!(value);
        }
        if d.get("Inte").is_some() {
            let Some(i) = get_enum(d, "Inte").and_then(|i| lookup(INTENT, &i)) else { return Mapped::Unsupported { harmless: false } };
            p["intent"] = json!(i);
        }
        if let Some(b) = get_bool(d, "MpBl") {
            p["bpc"] = json!(b);
        }
    }
    step(id, p)
}

/// Export the supported profile and canonical rendering-intent identifier.
/// Export effective native flags explicitly, with the `sdwM` value recorded for RGB targets.
pub(super) fn profile_to(id: &str, p: &Value) -> Option<Descriptor> {
    let name = lookup_back(PROFILES, jstr(p, "profile")?)?;
    let mut d = desc("null").with("null", target_ref("Dcmn"));
    if id == "edit.convertToProfile" {
        if p.get("sdwM").is_some() {
            return None;
        }
        d = d
            .with("T   ", text(name))
            .with("Inte", enm("Inte", lookup_back(INTENT, jstr(p, "intent").unwrap_or("relative"))?))
            .with("MpBl", D::Boolean(jbool(p, "bpc").unwrap_or(true)))
            .with("sdwM", D::Integer(-1));
        for (key, param) in [("Dthr", "dither"), ("Fltt", "flatten"), ("rasterizePlaced", "rasterizePlaced")] {
            let value = match p.get(param) {
                None | Some(Value::Null) => false,
                Some(Value::Bool(value)) => *value,
                Some(_) => return None,
            };
            d = d.with(key, D::Boolean(value));
        }
    } else {
        d = d.with("profile", text(name));
    }
    Some(d)
}

#[cfg(test)]
#[path = "auto_align_step_tests.rs"]
mod auto_align_step_tests;
