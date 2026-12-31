//! The file types the Open and Save pickers offer, as [`PickRequest`] builders. Extensions are
//! listed in lower case; the file service adds the case variants a case-sensitive picker needs.

use std::path::{Path, PathBuf};

use craft::host::PickRequest;
use photocraft_color::{ColorMode, SampleType};

/// Everything File › Open reads: PhotoCraft, Photoshop, OpenRaster, Krita and Affinity documents, PDFs, flat images,
/// EPS, and Photoshop brushes (.abr), gradients (.grd), layer styles (.asl), patterns (.pat), swatches (.aco, .act, .ase) and
/// keyboard shortcut sets (.kys), which go to the preset libraries and Edit › Keyboard Shortcuts.
pub(super) const OPEN_EXTS: &[&str] = &[
    "pcraft", "pdn", "ora", "xcf", "xcfgz", "gz", "kra", "krz", "psd", "psb", "psdt", "png", "jpg", "jpeg", "tif", "tiff", "tx", "webp", "gif", "bmp", "dib",
    "tga", "ico", "qoi", "exr", "hdr", "pbm", "pgm", "ppm", "pnm", "pam", "pfm", "pcx", "dds", "xpm", "fits", "fit", "fts", "dpx", "cin", "dcm", "dicom",
    "dc3", "iff", "lbm", "ilbm", "heic", "heif", "hif", "dng", "cr2", "cr3", "nef", "nrw", "arw", "pef", "orf", "rw2", "raf", "abr", "grd", "asl", "svg",
    "svgz", "aco", "act", "ase", "kys", "af", "afdesign", "afphoto", "afpub", "raw", "eps", "apng", "jpe", "jfif", "icb", "vda", "vst", "sr2", "3fr", "fff",
    "pat", "jp2", "j2k", "j2c", "jpf", "jpx", "jls", "pdf",
];
const SVG_EXTS: &[&str] = &["svg", "svgz"];

/// File › Open's file types after All Formats, as Photoshop lists them: one per format, so a folder
/// of mixed files can be narrowed to one kind (#6337). The document formats, the rest by name as in
/// [`SAVE_FILTERS`], then the app's own resources. Together they cover every extension of
/// [`OPEN_EXTS`]. An explicit SVG filter also keeps vector artwork discoverable when a native
/// picker defaults to another filter.
pub(super) const OPEN_FILTERS: &[(&str, &[&str])] = &[
    ("Photoshop", &["psd", "psdt"]),
    ("Large Document Format", &["psb"]),
    ("PhotoCraft", &["pcraft"]),
    ("Affinity", &["af", "afdesign", "afphoto", "afpub"]),
    ("Amiga IFF", &["iff", "lbm", "ilbm"]),
    ("BMP", &["bmp", "dib"]),
    ("DDS", &["dds"]),
    ("DICOM", &["dcm", "dicom", "dc3"]),
    ("DPX and Cineon", &["dpx", "cin"]),
    ("EPS", &["eps"]),
    ("FITS", &["fits", "fit", "fts"]),
    ("GIF", &["gif"]),
    ("GIMP", &["xcf", "xcfgz", "gz"]),
    ("HEIF", &["heic", "heif", "hif"]),
    ("ICO", &["ico"]),
    ("JPEG", &["jpg", "jpeg", "jpe", "jfif"]),
    ("JPEG 2000", &["jp2", "j2k", "j2c", "jpf", "jpx"]),
    ("JPEG-LS", &["jls"]),
    ("Krita", &["kra", "krz"]),
    ("OpenEXR", &["exr"]),
    ("OpenRaster", &["ora"]),
    ("Paint.NET", &["pdn"]),
    ("PCX", &["pcx"]),
    // Dropped PDFs always opened; the picker hid them (#15532).
    ("PDF", &["pdf"]),
    // Any file read as pixel bytes after Raw Options says how (#14051).
    ("Photoshop Raw", &["raw"]),
    ("PNG", &["png", "apng"]),
    ("Portable Bitmap", &["pbm", "pgm", "ppm", "pnm", "pam", "pfm"]),
    ("QOI", &["qoi"]),
    ("Radiance HDR", &["hdr"]),
    ("RAW images", &["dng", "cr2", "cr3", "nef", "nrw", "arw", "sr2", "pef", "orf", "rw2", "raf", "3fr", "fff"]),
    ("SVG", SVG_EXTS),
    ("Targa", &["tga", "icb", "vda", "vst"]),
    ("TIFF", &["tif", "tiff"]),
    // maketx render textures (tiled, MIP-mapped TIFF); they open read-only.
    ("TX Texture", &["tx"]),
    ("WebP", &["webp"]),
    ("XPM", &["xpm"]),
    ("Brushes", &["abr"]),
    ("Gradients", &["grd"]),
    ("Styles", &["asl"]),
    ("Patterns", &["pat"]),
    ("Swatches", &["aco", "act", "ase"]),
    ("Keyboard Shortcuts", &["kys"]),
];

pub(super) use photocraft_engine::prefs::save_formats::SAVE_FILTERS;
use photocraft_engine::prefs::save_formats::SaveFormats;

/// One mode and depth of [`SAVE_COPY_ROWS`]: the types Save a Copy offers besides PSD, PSB and
/// PhotoCraft's own format, which every row offers.
pub(super) struct SaveCopyRow {
    mode: ColorMode,
    /// `None` for a mode with one depth (Indexed Color, Bitmap).
    depth: Option<SampleType>,
    /// The types the reference application offers that PhotoCraft can write (#30987).
    measured: &'static [&'static str],
    /// PhotoCraft's own types the reference application doesn't have (DDS, DPX, FITS, ICO,
    /// OpenRaster), where they hold the mode and depth without conversion.
    own: &'static [&'static str],
}

/// Save a Copy's lists for the modes and depths #30987 measured, by save-type ID. Cineon is only
/// for RGB/16. JPEG XL is left out of Grayscale/32, as it is of RGB/32: its writer reduces float
/// samples to integers. Multichannel isn't here: the measured list is for a Multichannel document
/// made from RGB, and the document doesn't record where it came from, so every Multichannel
/// document keeps today's list, as Duotone does. CMYK/32 and Lab/32 weren't measured and keep it
/// too.
///
/// The own types follow their writers' capabilities. FITS stores floats as 0..1: values outside
/// are clipped, and the fidelity warning says so. DDS holds gray only uncompressed or with BC4;
/// BC1-BC3 write RGBA.
const SAVE_COPY_ROWS: &[SaveCopyRow] = &[
    SaveCopyRow {
        mode: ColorMode::Rgb,
        depth: Some(SampleType::U16),
        measured: &["cin", "iff", "jpg", "jxl", "pdf", "png", "pnm", "tif", "webp"],
        own: &["dpx", "fits", "ora"],
    },
    SaveCopyRow {
        mode: ColorMode::Grayscale,
        depth: Some(SampleType::U8),
        measured: &["bmp", "gif", "iff", "jpg", "jxl", "pdf", "png", "pnm", "tga", "tif"],
        own: &["dds", "dpx", "fits"],
    },
    SaveCopyRow {
        mode: ColorMode::Grayscale,
        depth: Some(SampleType::U16),
        measured: &["gif", "jpg", "jxl", "pdf", "png", "pnm", "tif"],
        own: &["dpx", "fits"],
    },
    SaveCopyRow { mode: ColorMode::Grayscale, depth: Some(SampleType::F32), measured: &["gif", "pnm", "tif"], own: &["fits"] },
    SaveCopyRow { mode: ColorMode::Cmyk, depth: Some(SampleType::U16), measured: &["jpg", "pdf", "tif"], own: &[] },
    SaveCopyRow { mode: ColorMode::Lab, depth: Some(SampleType::U8), measured: &["pdf", "tif"], own: &[] },
    SaveCopyRow { mode: ColorMode::Lab, depth: Some(SampleType::U16), measured: &["pdf", "tif"], own: &[] },
    SaveCopyRow { mode: ColorMode::Indexed, depth: None, measured: &["bmp", "gif", "iff", "pdf", "png", "tga", "tif"], own: &[] },
    SaveCopyRow { mode: ColorMode::Bitmap, depth: None, measured: &["bmp", "gif", "iff", "pdf", "png", "pnm", "tif", "wbmp"], own: &[] },
];

/// Save a Copy has measured type lists for these mode/depth combinations.
#[derive(Clone, Copy)]
pub(super) enum SaveCopyFormats {
    Rgb8,
    Rgb32,
    Cmyk8,
    /// A row of [`SAVE_COPY_ROWS`].
    Row(&'static SaveCopyRow),
}

impl SaveCopyFormats {
    pub(super) fn for_document(mode: ColorMode, depth: SampleType) -> Option<Self> {
        match (mode, depth) {
            (ColorMode::Rgb, SampleType::U8) => Some(Self::Rgb8),
            (ColorMode::Rgb, SampleType::F32) => Some(Self::Rgb32),
            (ColorMode::Cmyk, SampleType::U8) => Some(Self::Cmyk8),
            _ => SAVE_COPY_ROWS.iter().find(|row| row.mode == mode && row.depth.is_none_or(|d| d == depth)).map(Self::Row),
        }
    }

    fn includes(self, ext: &str) -> bool {
        match self {
            Self::Rgb8 => !matches!(ext, "cin" | "exr" | "hdr" | "wbmp"),
            // JPEG XL can read floats, but its writer reduces them to integer samples.
            Self::Rgb32 => {
                matches!(ext, "psd" | "psb" | "pcraft")
                    || photocraft_codecs::from_extension(ext).is_some_and(|format| {
                        let caps = format.caps();
                        caps.write && caps.depths.contains(&photocraft_codecs::SampleType::F32) && caps.layouts.iter().any(|layout| layout.is_rgb())
                    })
            }
            Self::Cmyk8 => matches!(ext, "psd" | "psb" | "pcraft" | "jpg" | "pdf" | "tif"),
            Self::Row(row) => matches!(ext, "psd" | "psb" | "pcraft") || row.measured.contains(&ext) || row.own.contains(&ext),
        }
    }

    fn lists_extension(self, ext: &str) -> bool {
        SAVE_FILTERS.iter().any(|(_, exts)| self.includes(exts[0]) && exts.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed)))
    }

    pub(super) fn allows_path(self, path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else { return false };
        // A typed extension can also name a supported codec via an alias, such as .fts for FITS.
        self.lists_extension(ext) || photocraft_codecs::from_extension(ext).is_some_and(|format| format.caps().write && self.includes(format.extensions()[0]))
    }
}

/// Non-document files the shell saves (Swatches panel exports, toolbar presets, a menu set's `.mnu` file,
/// Shadows/Highlights settings): offered alone, so the dialog never swaps their extension for a document
/// format's. The menu-set type is the one the reference application's Save dialog shows for a menu set (#14450).
const OTHER_SAVE_FILTERS: &[(&str, &[&str])] = &[
    ("Color Swatches", &["aco"]),
    ("Color Table", &["act"]),
    ("Swatch Exchange", &["ase"]),
    ("Custom toolbar", &["tbr"]),
    ("Menu Customization", &["mnu"]),
    ("Shadow Highlight Settings", &["shh"]),
];

/// The extensions a Netpbm subtype's name carries; the save types offer only the neutral `.pnm`.
const NETPBM_SUBTYPES: &[&str] = &["pbm", "pgm", "ppm", "pam", "pfm"];

/// The name File › Open gives the format of a file with extension `ext` ("TIFF" for `tif`), in any case; `None` for an
/// extension it does not read.
pub(crate) fn format_name(ext: &str) -> Option<&'static str> {
    OPEN_FILTERS.iter().find(|(_, exts)| exts.iter().any(|known| ext.eq_ignore_ascii_case(known))).map(|(name, _)| *name)
}

/// `req` with the Open picker's types: All Formats then one type per format, or, for a command
/// that reads one kind of file (`extensions` given), only those as "Supported Files", so it does
/// not inherit the image formats.
pub(super) fn open_filters(req: PickRequest, extensions: &[&str]) -> PickRequest {
    open_filters_named(req, extensions, "Supported Files")
}

/// [`open_filters`] with the one `extensions` filter named `name` (File › Scripts › Browse…'s
/// "Script Files", #13846); `name` is not used when `extensions` is empty.
pub(super) fn open_filters_named(req: PickRequest, extensions: &[&str], name: &str) -> PickRequest {
    if !extensions.is_empty() {
        return req.filter(name, extensions);
    }
    OPEN_FILTERS.iter().fold(req.filter("All Formats", OPEN_EXTS), |req, (name, exts)| req.filter(*name, exts))
}

/// `suggested` with a Netpbm subtype's extension (an opened .pgm) as the neutral .pnm, the name
/// every save dialog starts from: the encoder picks P5, P6, P7 or PFM from the image, so the old
/// suffix could name other data, and macOS keeps the suggested name as it is.
fn netpbm_as_pnm(suggested: &str) -> String {
    let path = Path::new(suggested);
    let subtype = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).is_some_and(|e| NETPBM_SUBTYPES.contains(&e.as_str()));
    if subtype { path.with_extension("pnm").to_string_lossy().into_owned() } else { suggested.to_string() }
}

/// The save type `ext` names, by its ID (first extension): the type it is first for (`.psb` is
/// PSB, not PSD's second extension), else any type that lists it (`.jpeg` is JPEG), else the type
/// of the writable codec it is an alias of (`.fts` is FITS, which lists only `.fits` and `.fit`).
pub(super) fn save_type(ext: &str) -> Option<&'static str> {
    let ext = ext.to_ascii_lowercase();
    let own = SAVE_FILTERS.iter().find(|(_, exts)| exts[0] == ext);
    let listed = own.or_else(|| SAVE_FILTERS.iter().find(|(_, exts)| exts.contains(&ext.as_str()))).map(|(_, exts)| exts[0]);
    listed.or_else(|| {
        let format = photocraft_codecs::from_extension(&ext).filter(|format| format.caps().write)?;
        let id = format.extensions().first()?;
        SAVE_FILTERS.iter().find(|(_, exts)| exts[0] == *id).map(|(_, exts)| exts[0])
    })
}

/// Lists the save dialog's file types with the `suggested` type first (added if unlisted), so the dialog keeps that extension instead of .psd.
/// With `formats` (Save As and Save a Copy), only the types it enables, in its order (#18241).
fn save_filters(suggested: &Path, copy: Option<SaveCopyFormats>, formats: Option<&SaveFormats>) -> Vec<(String, Vec<String>)> {
    let ext = suggested.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    // A Netpbm subtype's name (an opened .pgm) starts on the Netpbm type as .pnm: the encoder picks
    // the subtype from the image, so the old name could describe other data (CodeRabbit on #9775).
    let ext = if NETPBM_SUBTYPES.contains(&ext.as_str()) { "pnm".to_string() } else { ext };
    if let Some((name, exts)) = OTHER_SAVE_FILTERS.iter().find(|(_, exts)| exts.contains(&ext.as_str())) {
        return vec![(name.to_string(), exts.iter().map(|e| e.to_string()).collect())];
    }
    let types: Vec<&(&str, &[&str])> = match formats {
        Some(formats) => formats.enabled.iter().filter_map(|id| SAVE_FILTERS.iter().find(|(_, exts)| exts[0] == id.as_str())).collect(),
        None => SAVE_FILTERS.iter().collect(),
    };
    let mut v: Vec<(String, Vec<String>)> = types
        .into_iter()
        // Wireless Bitmap is Bitmap mode's alone: only that mode's Save a Copy list offers it (#30977).
        .filter(|(_, exts)| copy.map_or(exts[0] != "wbmp", |formats| formats.includes(exts[0])))
        .map(|(name, exts)| (name.to_string(), exts.iter().map(|e| e.to_string()).collect()))
        .collect();
    // The type the extension is first for (`.psb` starts on PSB, not on PSD's second extension),
    // else any type that lists it.
    let own = v.iter().position(|(_, exts)| exts.first() == Some(&ext));
    let listed = own.or_else(|| v.iter().position(|(_, exts)| exts.contains(&ext)));
    // An alias only the codec knows (`.fts`) starts on its type, not on a type of its own.
    let alias = || save_type(&ext).and_then(|id| v.iter().position(|(_, exts)| exts.first().is_some_and(|first| first == id)));
    match listed.or_else(alias) {
        Some(i) => {
            let (name, mut exts) = v.remove(i);
            // Windows adds the first type's first extension to a bare name: `cat.jpeg` stays
            // `.jpeg`, and `sky.fit` stays `.fit`.
            exts.retain(|e| *e != ext);
            exts.insert(0, ext);
            v.insert(0, (name, exts));
        }
        None if !ext.is_empty() => v.insert(0, (ext.to_ascii_uppercase(), vec![ext])),
        None => {}
    }
    v
}

/// The Save picker for `purpose`, suggesting the file `suggested` (a name, or a path whose folder
/// the picker starts in) with the types of [`save_filters`]. A name with an extension suggests it
/// for an answer typed without one. A suggested type that `formats` does not enable becomes PSD,
/// or the first type it does list when PSD is not listed; the name is kept.
pub(super) fn save_request(purpose: &str, suggested: &str, copy: Option<SaveCopyFormats>, formats: Option<&SaveFormats>) -> PickRequest {
    let suggested = netpbm_as_pnm(suggested);
    let mut path = PathBuf::from(suggested);
    if let Some(formats) = copy
        && !path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| formats.lists_extension(ext))
    {
        path.set_extension("psd");
    }
    // A PSD that Save As left out must not come back through the suggestion (#29163). With nothing
    // listed the suggestion stays.
    if let Some(formats) = formats
        && path.extension().and_then(|ext| ext.to_str()).and_then(save_type).is_some_and(|id| !formats.enabled.iter().any(|on| on == id))
        && let Some(id) = formats.enabled.iter().find(|id| *id == "psd").or_else(|| formats.enabled.first())
    {
        path.set_extension(id);
    }
    let mut req = PickRequest::save(purpose);
    if let Some(name) = path.file_name() {
        req = req.file_name(name.to_string_lossy());
    }
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        req = req.suggested_extension(ext);
    }
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        req = req.directory(dir);
    }
    for (name, exts) in save_filters(&path, copy, formats) {
        let exts: Vec<&str> = exts.iter().map(String::as_str).collect();
        req = req.filter(name, &exts);
    }
    req
}
