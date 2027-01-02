//! ICC profiles installed in the operating system, as Photoshop lists them in Print › Printer
//! Profile, View › Proof Setup › Custom and Edit › Convert to Profile: printer and paper profiles
//! a user installs (Windows › Install Profile, macOS ColorSync, Linux `~/.local/share/icc`) appear
//! by their description, and the commands take the file's path.
//!
//! `edit.importProfile` copies a loose `.icc`/`.icm` (a RIP or printer profile, for example) into
//! the app's `Profiles` folder so it stays available as a working space, a proof profile and, when
//! it is an output profile, a printer profile. `edit.installedProfiles` lists everything the
//! dialogs offer; they call [`installed`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use craft_cms::{ColorSpace, Profile, ProfileClass};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// One installed profile.
#[derive(Clone, Debug, PartialEq)]
pub struct InstalledProfile {
    /// The file, as the profile commands take it.
    pub path: String,
    pub description: String,
    pub class: ProfileClass,
    pub color_space: ColorSpace,
}

impl InstalledProfile {
    /// Whether a document can be assigned, converted or proofed to it (device and colour space
    /// profiles in RGB, CMYK or Gray; device links, abstract and named colour profiles are not).
    pub fn is_destination(&self) -> bool {
        matches!(self.class, ProfileClass::Input | ProfileClass::Display | ProfileClass::Output | ProfileClass::ColorSpace)
            && matches!(self.color_space, ColorSpace::Rgb | ColorSpace::Cmyk | ColorSpace::Gray)
    }

    /// Whether it is a device link: the profiles Convert to Profile's Device Link row lists when
    /// they fit the document ([`links_for`]), and no other list (#27657).
    pub fn is_device_link(&self) -> bool {
        self.class == ProfileClass::DeviceLink
    }

    /// Whether it is an output profile with an n-colour data space (`2CLR` to `FCLR`): the profiles
    /// Convert to Profile's Multichannel row lists, and nothing else (#27660).
    pub fn is_n_colour_output(&self) -> bool {
        self.class == ProfileClass::Output && matches!(self.color_space, ColorSpace::Color(_))
    }
}

/// The colour space a device link ends in. A link's header names it where other profiles name
/// their connection space (ICC.1:2010 §7.2.7). `None` for a profile that is not a device link.
pub fn link_output(profile: &Profile) -> Option<ColorSpace> {
    if profile.class != ProfileClass::DeviceLink {
        return None;
    }
    let bytes = profile.to_bytes();
    let signature: [u8; 4] = bytes.get(20..24)?.try_into().ok()?;
    Some(ColorSpace::from_sig(u32::from_be_bytes(signature)))
}

/// The input and output colour spaces of the device link in the file at `path`; `None` when the
/// file cannot be read or is not a device link.
pub fn link_spaces(path: &Path) -> Option<(ColorSpace, ColorSpace)> {
    let bytes = photocraft_format::read_file_limited(path, MAX_BYTES).ok()?;
    let profile = Profile::parse(&bytes).ok()?;
    Some((profile.color_space, link_output(&profile)?))
}

/// The device links among `profiles` that Convert to Profile can run on a document of `mode`:
/// those that take the mode's colours and give them back, for RGB and CMYK documents (#27657).
/// In the order of `profiles` ([`scan`] sorts by description); none for the other modes.
/// Each candidate's header is read from its file, so a caller that draws every frame keeps the
/// result while [`changes`] stays the same.
pub fn links_for(profiles: &[InstalledProfile], mode: photocraft_color::ColorMode) -> Vec<InstalledProfile> {
    let space = match mode {
        photocraft_color::ColorMode::Rgb => ColorSpace::Rgb,
        photocraft_color::ColorMode::Cmyk => ColorSpace::Cmyk,
        _ => return Vec::new(),
    };
    profiles.iter().filter(|p| p.is_device_link() && p.color_space == space && link_spaces(Path::new(&p.path)) == Some((space, space))).cloned().collect()
}

/// The file of the installed device link whose description is `name`, as an action step names
/// it (the first by description order when several share it).
pub fn device_link_named(name: &str) -> Option<String> {
    let name = name.trim();
    installed().into_iter().find(|p| p.is_device_link() && p.description == name).map(|p| p.path)
}

/// The description of the device link in the file at `path`, as [`scan`] lists it.
pub fn device_link_description(path: &Path) -> Option<String> {
    read_one(path).filter(InstalledProfile::is_device_link).map(|p| p.description)
}

/// [`links_for`] over the installed profiles: what Convert to Profile's Device Link row lists
/// for a document of `mode`.
pub fn device_links_for(mode: photocraft_color::ColorMode) -> Vec<InstalledProfile> {
    links_for(&installed(), mode)
}

/// The installed n-colour output profiles on their own, sorted by description as [`scan`] sorts.
pub fn n_colour_outputs() -> Vec<InstalledProfile> {
    installed().into_iter().filter(InstalledProfile::is_n_colour_output).collect()
}

/// Folders scanned at most this deep (macOS keeps profiles in vendor subfolders).
const MAX_DEPTH: usize = 3;
/// At most this many files are parsed per scan.
const MAX_FILES: usize = 1000;
/// Larger files are not profiles anyone prints with.
const MAX_BYTES: u64 = 32 << 20;

/// The operating system's colour profile folders.
pub fn profile_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        v.push(root.join(r"System32\spool\drivers\color"));
    } else if cfg!(target_os = "macos") {
        v.push(PathBuf::from("/System/Library/ColorSync/Profiles"));
        v.push(PathBuf::from("/Library/ColorSync/Profiles"));
        if let Some(h) = &home {
            v.push(h.join("Library/ColorSync/Profiles"));
        }
    } else {
        v.push(PathBuf::from("/usr/share/color/icc"));
        v.push(PathBuf::from("/usr/local/share/color/icc"));
        if let Some(h) = &home {
            v.push(h.join(".local/share/icc"));
            v.push(h.join(".color/icc"));
        }
    }
    if let Some(dir) = user_dir() {
        // The system catalog can consume the entire scan budget. Keep imported profiles discoverable.
        v.insert(0, dir);
    }
    v
}

/// An explicit folder from [`set_user_dir`], otherwise `PHOTOCRAFT_CONFIG_DIR/Profiles` when that
/// variable is set. `None` until the app (or a test) chooses one and the variable is unset.
static USER_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Store imported profiles in `path` (the desktop app passes its settings directory's `Profiles`
/// folder). `None` forgets that override. The next [`installed`] scan sees the change.
pub fn set_user_dir(path: Option<PathBuf>) {
    *USER_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = path;
    invalidate_cache();
}

/// The folder [`import_bytes`] writes to.
pub fn user_dir() -> Option<PathBuf> {
    if let Some(dir) = USER_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        return Some(dir);
    }
    std::env::var_os("PHOTOCRAFT_CONFIG_DIR").filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("Profiles"))
}

/// Every profile under `dirs` that parses, sorted by description; unreadable or malformed files
/// are skipped.
pub fn scan(dirs: &[PathBuf]) -> Vec<InstalledProfile> {
    let mut files = Vec::new();
    for d in dirs {
        collect(d, 0, &mut files);
    }
    let mut out: Vec<InstalledProfile> = files.iter().filter_map(|f| read_one(f)).collect();
    out.sort_by(|a, b| a.description.to_lowercase().cmp(&b.description.to_lowercase()).then_with(|| a.path.cmp(&b.path)));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

fn collect(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || files.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if files.len() >= MAX_FILES {
            return;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            collect(&path, depth + 1, files);
        } else if path.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("icc") || x.eq_ignore_ascii_case("icm")) {
            files.push(path);
        }
    }
}

fn read_one(path: &Path) -> Option<InstalledProfile> {
    // Regular files only, read no further than the limit: a `.icc` link to a device or a named
    // pipe must not hang the scan the dialogs run.
    let bytes = photocraft_format::read_file_limited(path, MAX_BYTES).ok()?;
    let p = Profile::parse(&bytes).ok()?;
    let path = path.to_string_lossy().into_owned();
    let description = if p.description.trim().is_empty() {
        Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone())
    } else {
        p.description.trim().to_string()
    };
    Some(InstalledProfile { path, description, class: p.class, color_space: p.color_space })
}

/// How long a scan is reused: dialogs ask every frame, and a newly installed profile shows up
/// within this long.
const FRESH: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Default)]
struct Cache {
    entry: Mutex<Option<(std::time::Instant, Vec<InstalledProfile>)>>,
    changes: AtomicU64,
}

impl Cache {
    fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    fn invalidate(&self) {
        // Counted under the lock, so a scan that started before this change cannot publish its listing after it.
        let mut cached = self.entry.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *cached = None;
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    fn get_or_scan(&self, mut scan: impl FnMut() -> Vec<InstalledProfile>) -> Vec<InstalledProfile> {
        if let Some((at, list)) = self.entry.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
            && at.elapsed() < FRESH
        {
            return list.clone();
        }
        // A change during the scan may have missed the new profile: scan again rather than keep the old listing.
        for _ in 0..3 {
            let before = self.changes();
            let list = scan();
            let mut cached = self.entry.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.changes() == before {
                *cached = Some((std::time::Instant::now(), list.clone()));
                return list;
            }
        }
        scan()
    }
}

static CACHE: OnceLock<Cache> = OnceLock::new();

fn cache() -> &'static Cache {
    CACHE.get_or_init(Default::default)
}

/// A number that changes when this process imports a profile or moves the Profiles folder, so an
/// open dialog can list the new profile without scanning the folders every frame.
pub fn changes() -> u64 {
    cache().changes()
}

fn invalidate_cache() {
    cache().invalidate();
}

/// The installed profiles (cached; see [`FRESH`]). Empty on the web.
pub fn installed() -> Vec<InstalledProfile> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    cache().get_or_scan(|| scan(&profile_dirs()))
}

/// Copy `bytes` into [`user_dir`] under a single-component `.icc` name and return the listing
/// entry. Bytes already in one of the [`profile_dirs`] are not written again. A file that does
/// not parse, or is neither an RGB, CMYK or Gray input, display, output or colour-space profile nor an n-colour output one, is
/// refused and nothing is written.
pub fn import_bytes(bytes: &[u8], name: Option<&str>) -> Result<InstalledProfile> {
    if cfg!(target_arch = "wasm32") {
        return Err(import_err("importing an ICC profile is not available in the web build"));
    }
    if bytes.is_empty() {
        return Err(import_err("the file is empty"));
    }
    if bytes.len() > MAX_BYTES as usize {
        return Err(import_err(format!("the file is larger than {} MiB", MAX_BYTES >> 20)));
    }
    let parsed = Profile::parse(bytes).map_err(|e| import_err(e.to_string()))?;
    let listed = InstalledProfile { path: String::new(), description: String::new(), class: parsed.class, color_space: parsed.color_space };
    if !listed.is_destination() && !listed.is_n_colour_output() {
        return Err(import_err(format!(
            "only RGB, CMYK and Gray input, display, output or color-space profiles and n-colour output profiles can be imported (this one is {} {})",
            class_id(parsed.class),
            space_id(parsed.color_space)
        )));
    }
    // A profile with no transform in either direction for any intent cannot be used in any role.
    let usable = craft_cms::Intent::ALL.iter().any(|&i| parsed.device_to_pcs(i).is_ok() || parsed.pcs_to_device(i).is_ok());
    if !usable {
        return Err(import_err("the profile has no colour transform PhotoCraft can use"));
    }
    let dir = user_dir().ok_or_else(|| {
        import_err("no profile folder is configured; PhotoCraft stores imported profiles in the Profiles folder under its settings directory")
    })?;
    let stem_src = name.filter(|s| !s.trim().is_empty()).unwrap_or(parsed.description.as_str());
    let stem = sanitize_stem(stem_src);
    let path = store_profile(&dir, &profile_dirs(), &stem, bytes)?;
    invalidate_cache();
    let path = path.to_string_lossy().into_owned();
    // Without a description the listing labels a file by its own stem, which differs from `stem`
    // when an identical profile was reused under another name.
    let description = if parsed.description.trim().is_empty() {
        Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(stem)
    } else {
        parsed.description.trim().to_string()
    };
    Ok(InstalledProfile { path, description, class: parsed.class, color_space: parsed.color_space })
}

fn import_err(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "edit.importProfile".into(), msg: msg.into() }
}

/// A single path component: no separators, no `..`, and not a Windows device name.
fn sanitize_stem(raw: &str) -> String {
    let base = raw.trim().rsplit(['/', '\\']).next().unwrap_or(raw);
    let stem = Path::new(base).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let mut out = String::new();
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.') {
            out.push(c);
        } else if !c.is_control() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches(|c: char| c == '.' || c == ' ' || c == '_');
    let mut out: String = trimmed.chars().take(80).collect();
    while out.ends_with(' ') || out.ends_with('.') || out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() || reserved_device_name(&out) { "profile".to_string() } else { out }
}

fn reserved_device_name(stem: &str) -> bool {
    // Windows reserves the name before the first dot, with any extension ("con.v2.icc").
    let head = stem.split('.').next().unwrap_or(stem).trim_end();
    matches!(
        head.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

/// A profile file under `installed` with these exact bytes, under any name; otherwise `stem.icc` in
/// `dir`, or `stem 2.icc` when that name already holds different bytes. The name is one component,
/// so the write cannot leave `dir`.
fn store_profile(dir: &Path, installed: &[PathBuf], stem: &str, bytes: &[u8]) -> Result<PathBuf> {
    let mut files = Vec::new();
    for d in installed {
        collect(d, 0, &mut files);
    }
    // Sizes first, so only possible matches are read. An unreadable file is passed over, and so is
    // one whose path is not valid Unicode: the reply names the path as text, which would then
    // name another file.
    let same = files.into_iter().find(|f| {
        f.to_str().is_some()
            && std::fs::metadata(f).is_ok_and(|m| m.len() == bytes.len() as u64)
            && photocraft_format::read_file_limited(f, MAX_BYTES).is_ok_and(|existing| existing == bytes)
    });
    if let Some(path) = same {
        return Ok(path);
    }
    std::fs::create_dir_all(dir).map_err(|e| import_err(format!("{}: {e}", dir.display())))?;
    for n in 0..100u32 {
        let name = if n == 0 { format!("{stem}.icc") } else { format!("{stem} {}.icc", n + 1) };
        let path = dir.join(&name);
        match photocraft_format::read_file_limited(&path, MAX_BYTES) {
            Ok(existing) if existing == bytes => return Ok(path),
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(import_err(format!("{}: {e}", path.display()))),
        }
        match photocraft_format::write_noreplace(&path, bytes) {
            Ok(()) => return Ok(path),
            Err(e) if !e.published && e.error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            // The complete profile is in place; only the cleanup or the folder flush after it failed.
            Err(e) if e.published => return Ok(path),
            Err(e) => return Err(import_err(format!("{}: {e}", path.display()))),
        }
    }
    Err(import_err(format!("too many profiles named {stem}")))
}

fn import_cmd(_: &mut Session, p: &Value) -> Result<Value> {
    let bad = |msg: String| EngineError::BadParams { cmd: "edit.importProfile".into(), msg };
    if let Some(n) = p.get("name")
        && !n.is_null()
        && !n.is_string()
    {
        return Err(bad(format!("`name` must be a string, not {n}")));
    }
    let name = p.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
    let bytes = profile_bytes(p)?;
    let imported = import_bytes(&bytes, name.as_deref())?;
    Ok(json!({
        "path": imported.path,
        "description": imported.description,
        "class": class_id(imported.class),
        "colorSpace": space_id(imported.color_space),
    }))
}

/// Base64 `data`, or the bytes at `path`. `data` wins when both are present. The file's size is
/// checked before it is read.
fn profile_bytes(p: &Value) -> Result<Vec<u8>> {
    let bad = |msg: String| EngineError::BadParams { cmd: "edit.importProfile".into(), msg };
    if let Some(data) = p.get("data").filter(|v| !v.is_null()) {
        let s = data.as_str().ok_or_else(|| bad(format!("`data` must be a base64 string, not {data}")))?;
        let max_b64 = MAX_BYTES.saturating_mul(4) / 3 + 4;
        if s.len() as u64 > max_b64 {
            return Err(bad(format!("`data` is larger than {} MiB", MAX_BYTES >> 20)));
        }
        return photocraft_paint::tile::b64_decode(s).ok_or_else(|| bad("`data` is not valid base64".into()));
    }
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("give `path` (an .icc or .icm file) or `data` (base64)".into()))?;
    photocraft_format::read_file_limited(Path::new(path), MAX_BYTES).map_err(|e| bad(format!("{path}: {e}")))
}

fn class_id(c: ProfileClass) -> &'static str {
    match c {
        ProfileClass::Input => "input",
        ProfileClass::Display => "display",
        ProfileClass::Output => "output",
        ProfileClass::DeviceLink => "deviceLink",
        ProfileClass::ColorSpace => "colorSpace",
        ProfileClass::Abstract => "abstract",
        ProfileClass::NamedColor => "namedColor",
        ProfileClass::Unknown(_) => "unknown",
    }
}

fn space_id(c: ColorSpace) -> String {
    format!("{c:?}").to_lowercase()
}

fn list(_: &mut Session, p: &Value) -> Result<Value> {
    let bad = |msg: String| EngineError::BadParams { cmd: "edit.installedProfiles".into(), msg };
    let class = match p.get("class") {
        None | Some(Value::Null) => "any",
        Some(Value::String(s)) if ["any", "input", "display", "output", "deviceLink", "colorSpace", "abstract", "namedColor"].contains(&s.as_str()) => s,
        Some(v) => return Err(bad(format!("class is any|input|display|output|deviceLink|colorSpace|abstract|namedColor, not {v}"))),
    };
    let space = match p.get("colorSpace") {
        None | Some(Value::Null) => "any",
        Some(Value::String(s)) if ["any", "rgb", "cmyk", "gray", "ncolor"].contains(&s.as_str()) => s,
        Some(v) => return Err(bad(format!("colorSpace is any|rgb|cmyk|gray|ncolor, not {v}"))),
    };
    let output = match p.get("output") {
        None | Some(Value::Null) => "any",
        Some(Value::String(s)) if ["any", "rgb", "cmyk", "gray", "lab"].contains(&s.as_str()) => s,
        Some(v) => return Err(bad(format!("output is any|rgb|cmyk|gray|lab, not {v}"))),
    };
    // Only a device link has an output colour space; it is read from the file's header.
    let link_output = |i: &InstalledProfile| i.is_device_link().then(|| link_spaces(Path::new(&i.path))).flatten().map(|(_, to)| space_id(to));
    let profiles: Vec<Value> = installed()
        .into_iter()
        .filter(|i| class == "any" || class_id(i.class) == class)
        .filter(|i| match space {
            "any" => true,
            // Any colorant count: `colorSpace` in the reply says which, e.g. `color(5)`.
            "ncolor" => matches!(i.color_space, ColorSpace::Color(_)),
            _ => space_id(i.color_space) == space,
        })
        .filter_map(|i| {
            let to = link_output(&i);
            if output != "any" && to.as_deref() != Some(output) {
                return None;
            }
            let mut entry = json!({"path": i.path, "description": i.description, "class": class_id(i.class), "colorSpace": space_id(i.color_space)});
            if let Some(to) = to {
                entry["output"] = json!(to);
            }
            Some(entry)
        })
        .collect();
    let dirs: Vec<String> = profile_dirs().iter().map(|d| d.to_string_lossy().into_owned()).collect();
    Ok(json!({"profiles": profiles, "dirs": dirs}))
}

/// `edit.installedProfiles` and `edit.importProfile`.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "edit.installedProfiles",
            label: "Installed Profiles",
            menu: &[],
            shortcut: None,
            params: r##"{"class":"any|input|display|output|deviceLink|colorSpace|abstract|namedColor"="any","colorSpace":"any|rgb|cmyk|gray|ncolor"="any","output":"any|rgb|cmyk|gray|lab"="any"} → {profiles: [{path, description, class, colorSpace, output}], dirs} (`output` is the colour space a device link ends in, and only device links have one: `{"class":"deviceLink","colorSpace":"rgb","output":"rgb"}` lists the links of Convert to Profile's Device Link row for an RGB document; `ncolor` is every n-colour data space, 2CLR to FCLR; with `"class":"output"` these are the profiles of Convert to Profile's Multichannel row, and also n-colour profiles it refuses for now (a colorant count other than five, ink names, tables in one direction only); the OS profile folders and the app's Profiles folder; pass a path as any command's "profile")"##,
            enabled: |_| Ok(()),
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "edit.importProfile",
            label: "Import Profile",
            menu: &[],
            shortcut: None,
            params: r##"{"path":"<file.icc>","data":"<base64>","name":"<file name>"} → {path, description, class, colorSpace} (`data` wins when both are set). Copies an RGB, CMYK or Gray input, display, output or color-space .icc/.icm, or an n-colour (2CLR to FCLR) output one (listed by edit.installedProfiles with colorSpace ncolor, reported as color(5) and so on), into the app's Profiles folder (the settings directory, or PHOTOCRAFT_CONFIG_DIR/Profiles). Proof and print menus then list an RGB, CMYK or Gray one, and a display or colour-space profile is also offered as a working space; an n-colour profile is only listed by edit.installedProfiles, and Convert to Profile takes only a five-colour output profile with tables in both directions and no ink names for now; a bad file is refused and nothing is written."##,
            enabled: |_| Ok(()),
            run: import_cmd,
            journal: false,
        },
    ]
}

#[cfg(test)]
#[path = "installed_profiles_identical_tests.rs"]
mod identical_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::color_cmds::ColorExt as _;
    use craft_cms::Builtin;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pc-installed-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("vendor")).unwrap();
        d
    }

    #[test]
    fn scan_lists_parsable_profiles_by_description_and_skips_junk() {
        let d = temp_dir("scan");
        std::fs::write(d.join("b.icc"), Builtin::Srgb.profile().to_bytes().as_slice()).unwrap();
        std::fs::write(d.join("vendor").join("a.ICM"), Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
        std::fs::write(d.join("broken.icc"), b"not a profile").unwrap();
        std::fs::write(d.join("empty.icc"), b"").unwrap();
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        let found = scan(&[d.clone(), d.join("missing")]);
        let names: Vec<&str> = found.iter().map(|p| p.description.as_str()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].to_lowercase() <= names[1].to_lowercase());
        let cmyk = found.iter().find(|p| p.color_space == ColorSpace::Cmyk).unwrap();
        assert!(cmyk.path.ends_with("a.ICM"));
        assert!(cmyk.is_destination());
        // The listed path is what the profile commands accept.
        assert!(crate::color_cmds::resolve_profile(&cmyk.path, None, None).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn scan_of_nothing_is_empty() {
        assert!(scan(&[]).is_empty());
        assert!(scan(&[PathBuf::from("/definitely/not/a/folder")]).is_empty());
    }

    #[test]
    fn a_scan_overlapping_invalidation_does_not_restore_the_old_profile_list() {
        let profile = |path: &str| InstalledProfile { path: path.into(), description: path.into(), class: ProfileClass::Display, color_space: ColorSpace::Rgb };
        let original = vec![profile("Original.icc")];
        let refreshed = vec![profile("Original.icc"), profile("Imported.icc")];

        for refill_in_race in [false, true] {
            let cache = Cache::default();
            let mut first_scan = true;
            let listing = cache.get_or_scan(|| {
                if !std::mem::take(&mut first_scan) {
                    return refreshed.clone();
                }
                cache.invalidate();
                if refill_in_race {
                    assert_eq!(cache.get_or_scan(|| refreshed.clone()), refreshed);
                }
                original.clone()
            });
            assert_eq!(listing, refreshed, "the in-flight caller sees the refreshed listing");
            assert_eq!(cache.get_or_scan(|| panic!("the refreshed listing should remain cached")), refreshed);
        }
    }

    #[test]
    fn command_filters_and_rejects_bad_params() {
        let mut s = crate::session();
        let r = s.execute("edit.installedProfiles", json!({})).unwrap();
        assert!(r["profiles"].is_array() && r["dirs"].is_array());
        let r = s.execute("edit.installedProfiles", json!({"class": "output", "colorSpace": "cmyk"})).unwrap();
        for p in r["profiles"].as_array().unwrap() {
            assert_eq!((p["class"].as_str(), p["colorSpace"].as_str()), (Some("output"), Some("cmyk")));
        }
        for bad in [json!({"class": 3}), json!({"class": "printer"}), json!({"colorSpace": "lab"}), json!({"colorSpace": []})] {
            assert!(s.execute("edit.installedProfiles", bad).is_err());
        }
    }

    /// #27660: the n-colour output profiles can be listed on their own, for Convert to Profile's Multichannel row.
    #[test]
    fn the_command_lists_n_colour_output_profiles_on_their_own() {
        use crate::color_cmds::convert_profile_multichannel_tests::{FIVE, Spec, five_colour_profile, profile};
        with_user_dir("ncolor", |dir| {
            std::fs::write(dir.join("five.icc"), five_colour_profile()).unwrap();
            std::fs::write(dir.join("space.icc"), profile(Spec { class: b"spac", ..FIVE }, "A five-colour space")).unwrap();
            std::fs::write(dir.join("cmyk.icc"), Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
            let ours = |p: &&Value| p["path"].as_str().is_some_and(|path| Path::new(path).starts_with(dir));
            let mut s = crate::session();
            let r = s.execute("edit.installedProfiles", json!({"class": "output", "colorSpace": "ncolor"})).unwrap();
            let all = r["profiles"].as_array().unwrap();
            assert!(all.iter().all(|p| p["class"] == "output" && p["colorSpace"].as_str().is_some_and(|c| c.starts_with("color("))), "{all:?}");
            let listed: Vec<&Value> = all.iter().filter(ours).collect();
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert_eq!((listed[0]["description"].as_str(), listed[0]["colorSpace"].as_str()), (Some("PhotoCraft test 5CLR"), Some("color(5)")));
            // Without the class, the colour space profile is an n-colour profile too.
            let r = s.execute("edit.installedProfiles", json!({"colorSpace": "ncolor"})).unwrap();
            assert_eq!(r["profiles"].as_array().unwrap().iter().filter(ours).count(), 2);
            // As before, `output` alone mixes them with the other output profiles.
            let r = s.execute("edit.installedProfiles", json!({"class": "output"})).unwrap();
            assert_eq!(r["profiles"].as_array().unwrap().iter().filter(ours).count(), 2);
            let own: Vec<String> = n_colour_outputs().into_iter().filter(|p| Path::new(&p.path).starts_with(dir)).map(|p| p.description).collect();
            assert_eq!(own, ["PhotoCraft test 5CLR"]);
        });
    }

    fn dir_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Keep imported-profile tests from pointing the process-wide folder at two places at once.
    pub(crate) fn with_user_dir(tag: &str, body: impl FnOnce(&Path)) {
        let _guard = dir_lock();
        let d = temp_dir(tag);
        set_user_dir(Some(d.clone()));
        struct Reset(PathBuf);
        impl Drop for Reset {
            fn drop(&mut self) {
                set_user_dir(None);
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _reset = Reset(d.clone());
        body(&d);
    }

    fn b64(bytes: &[u8]) -> String {
        photocraft_paint::tile::b64_encode(bytes)
    }

    #[test]
    fn import_stores_a_profile_rejects_bad_files_and_can_be_selected() {
        with_user_dir("import", |dir| {
            let mut s = crate::session();
            assert!(s.execute("edit.importProfile", json!({})).is_err());
            for bad in [
                json!({"path": 1}),
                json!({"data": "@@@@"}),
                json!({"data": ""}),
                json!({"name": 3}),
                json!({"path": dir.join("missing.icc")}),
                json!({"data": b64(b"not a profile")}),
                json!({"data": b64(b"")}),
            ] {
                assert!(s.execute("edit.importProfile", bad).is_err(), "accepted a bad profile");
            }
            // A class or colour space the working-space menus cannot use is refused before a write.
            let mut abstract_rgb = Builtin::Srgb.profile().to_bytes().as_ref().clone();
            abstract_rgb[12..16].copy_from_slice(b"abst");
            assert!(import_bytes(&abstract_rgb, Some("abstract")).is_err());
            // A display profile that parses but has no transform in either direction is refused too.
            let mut bare = Builtin::Srgb.profile().clone();
            (bare.matrix, bare.trc, bare.a2b, bare.b2a) = (None, None, Default::default(), Default::default());
            let bare = bare.with_encoded_bytes().to_bytes();
            assert!(Profile::parse(bare.as_ref()).is_ok());
            assert!(import_bytes(bare.as_ref(), Some("bare")).is_err());
            assert!(import_bytes(&vec![0u8; MAX_BYTES as usize + 1], Some("huge")).is_err());
            let big = dir.join("big.icc");
            std::fs::File::create(&big).unwrap().set_len(MAX_BYTES + 1).unwrap();
            assert!(s.execute("edit.importProfile", json!({"path": big})).is_err());
            let names: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            assert!(names.iter().all(|n| n == "vendor" || n == "big.icc" || n.starts_with('.')), "a rejected profile was written: {names:?}");

            let cmyk = Builtin::CoatedCmyk.profile().to_bytes();
            let imported = s.execute("edit.importProfile", json!({"data": b64(cmyk.as_ref()), "name": "../../Press CMYK"})).unwrap();
            let path = imported["path"].as_str().unwrap();
            let stored = Path::new(path);
            assert_eq!(stored.parent(), Some(dir));
            assert!(stored.file_name().unwrap().to_string_lossy().ends_with(".icc"));
            assert!(!path.contains(".."));
            assert_eq!(imported["colorSpace"], "cmyk");
            assert_eq!(std::fs::read(stored).unwrap(), cmyk.as_ref().as_slice());
            // The same bytes are not copied again, and the menus can resolve the stored path.
            let again = s.execute("edit.importProfile", json!({"data": b64(cmyk.as_ref()), "name": "Press CMYK"})).unwrap();
            assert_eq!(again["path"], path);
            assert!(installed().iter().any(|p| p.path == path && p.color_space == ColorSpace::Cmyk));
            s.execute("edit.colorSettings", json!({"workingCmyk": path, "monitorProfile": "auto"})).unwrap();
            assert_eq!(s.color().settings.working_cmyk, path);
            s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            s.execute("view.proofSetup", json!({"profile": path})).unwrap();

            let rgb = Builtin::Srgb.profile().to_bytes();
            let screen = s.execute("edit.importProfile", json!({"data": b64(rgb.as_ref()), "name": "Press CMYK"})).unwrap();
            let screen_path = screen["path"].as_str().unwrap();
            assert_ne!(screen_path, path);
            assert!(screen_path.ends_with("Press CMYK 2.icc") || Path::new(screen_path).file_name() != stored.file_name());
            assert!(s.execute("edit.colorSettings", json!({"workingCmyk": screen_path})).is_err());
            s.execute("edit.colorSettings", json!({"workingRgb": screen_path, "monitorProfile": screen_path})).unwrap();
            assert_eq!(s.color().settings.working_rgb, screen_path);
            assert_eq!(s.color().settings.monitor_profile, screen_path);
        });
    }

    /// #27660: the list of n-colour output profiles can be filled through the app's own import; other n-colour classes stay refused.
    #[test]
    fn import_takes_an_n_colour_output_profile_and_the_list_shows_it() {
        use crate::color_cmds::convert_profile_multichannel_tests::{FIVE, Spec, five_colour_profile, profile};
        with_user_dir("import-ncolor", |dir| {
            let mut s = crate::session();
            let imported = s.execute("edit.importProfile", json!({"data": b64(&five_colour_profile())})).unwrap();
            assert_eq!((imported["class"].as_str(), imported["colorSpace"].as_str()), (Some("output"), Some("color(5)")));
            assert!(Path::new(imported["path"].as_str().unwrap()).starts_with(dir));
            let listed = s.execute("edit.installedProfiles", json!({"class": "output", "colorSpace": "ncolor"})).unwrap();
            assert!(listed["profiles"].as_array().unwrap().iter().any(|p| p["path"] == imported["path"]), "{listed}");
            let space = profile(Spec { class: b"spac", ..FIVE }, "A five-colour space");
            assert!(s.execute("edit.importProfile", json!({"data": b64(&space)})).is_err(), "only output n-colour profiles");
        });
    }

    #[test]
    fn a_windows_device_name_before_the_first_dot_is_not_used_as_a_file_name() {
        assert_eq!(sanitize_stem("CON.v2.icc"), "profile");
        assert_eq!(sanitize_stem("con.v2"), "profile");
        assert_eq!(sanitize_stem("LPT1.backup.icc"), "profile");
        assert_eq!(sanitize_stem("NUL"), "profile");
        assert_eq!(sanitize_stem("Press CMYK"), "Press CMYK");
        assert_eq!(sanitize_stem("studio.display"), "studio");
    }

    #[test]
    fn import_without_a_profile_folder_fails() {
        let _guard = dir_lock();
        if std::env::var_os("PHOTOCRAFT_CONFIG_DIR").is_some() {
            return;
        }
        set_user_dir(None);
        let err = import_bytes(Builtin::Srgb.profile().to_bytes().as_ref(), None).unwrap_err();
        assert!(err.to_string().contains("Profiles"), "{err}");
    }
}
