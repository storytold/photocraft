//! The machine: its system, processor and memory. Best effort: what a platform does not say is null.

use serde_json::{Value, json};

/// The machine's section of the report.
pub fn describe() -> Value {
    let memory = photocraft_raster::memory::measure();
    let mb = |bytes: u64| (bytes > 0).then_some(bytes >> 20);
    json!({
        "system": system(),
        "processor": processor(),
        "threads": std::thread::available_parallelism().map(std::num::NonZero::get).ok(),
        "workerThreads": rayon::current_num_threads(),
        "memoryMb": crate::memory::detect_physical_memory().and_then(mb),
        "availableMemoryMb": mb(memory.available_bytes),
        "photocraftMemoryMb": mb(memory.process_resident_bytes),
    })
}

/// The scratch disk, where tiles go once memory is short: a full or busy one slows every edit. Its
/// folder and its last error, which names the folder, stay out.
pub fn scratch() -> Value {
    let stats = photocraft_raster::spill::stats();
    json!({
        "tilesInMemoryMb": stats.resident_bytes >> 20,
        "memoryBudgetMb": stats.budget_bytes >> 20,
        "fileMb": stats.scratch_bytes >> 20,
        "sizeLimitMb": stats.size_cap_bytes.map(|bytes| bytes >> 20),
        "tilesWritten": stats.evictions,
        "tilesReadBack": stats.reloads,
        "paused": stats.paused,
        "freeSpaceUnknown": stats.free_space_unmeasured,
    })
}

/// The value after `key` on the first line of `text` that starts with it, without quotes.
#[cfg(any(target_os = "linux", test))]
fn field(text: &str, key: &str) -> Option<String> {
    let line = text.lines().find_map(|line| line.strip_prefix(key))?;
    let value = line.trim_start_matches([' ', '\t', ':', '=']).trim().trim_matches('"');
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(target_os = "linux")]
fn system() -> Option<String> {
    let release = std::fs::read_to_string("/etc/os-release").ok().and_then(|t| field(&t, "PRETTY_NAME"));
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok().map(|t| t.trim().to_owned());
    let session = std::env::var("XDG_SESSION_TYPE").ok().filter(|s| matches!(s.as_str(), "x11" | "wayland" | "tty"));
    let parts: Vec<String> = [release, kernel.map(|k| format!("kernel {k}")), session].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(target_os = "linux")]
fn processor() -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    field(&info, "model name").or_else(|| field(&info, "Model"))
}

#[cfg(windows)]
fn registry(path: &str, value: &str) -> Option<String> {
    use winsafe::{HKEY, RegistryValue, co};
    let key = HKEY::LOCAL_MACHINE.RegOpenKeyEx(Some(path), co::REG_OPTION::default(), co::KEY::READ).ok()?;
    match key.RegQueryValueEx(Some(value)).ok()? {
        RegistryValue::Sz(text) => Some(text.trim().to_owned()).filter(|t| !t.is_empty()),
        _ => None,
    }
}

#[cfg(windows)]
fn system() -> Option<String> {
    const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = registry(VERSION, "CurrentBuildNumber")?;
    // The registry's product name still says 10 on Windows 11, which starts at build 22000.
    let name = if build.parse::<u32>().is_ok_and(|b| b >= 22000) { "Windows 11" } else { "Windows 10 or older" };
    let release = registry(VERSION, "DisplayVersion").map(|r| format!(" {r}")).unwrap_or_default();
    Some(format!("{name}{release} (build {build})"))
}

#[cfg(windows)]
fn processor() -> Option<String> {
    registry(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
}

#[cfg(target_os = "macos")]
fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

#[cfg(target_os = "macos")]
fn system() -> Option<String> {
    output("/usr/bin/sw_vers", &["-productVersion"]).map(|v| format!("macOS {v}"))
}

#[cfg(target_os = "macos")]
fn processor() -> Option<String> {
    output("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"])
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn system() -> Option<String> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn processor() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::field;

    #[test]
    fn fields_are_read_from_both_linux_formats() {
        assert_eq!(field("NAME=x\nPRETTY_NAME=\"Ubuntu 24.04 LTS\"\n", "PRETTY_NAME").as_deref(), Some("Ubuntu 24.04 LTS"));
        assert_eq!(field("processor\t: 0\nmodel name\t: Ryzen 7\n", "model name").as_deref(), Some("Ryzen 7"));
        assert_eq!(field("model name\t:\n", "model name"), None);
    }
}
