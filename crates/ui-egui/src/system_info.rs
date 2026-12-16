//! The machine facts Help › System Info adds to its report (OS version, processor, memory). The
//! report itself is `gpu_status::system_info_ui`; the dialog is the craft framework's `HostedReport`.

/// Facts about the machine that don't change while PhotoCraft runs, read once.
#[derive(Debug, Default)]
pub struct Host {
    /// Operating system name and version ("macOS 26.5.1"), `None` where the platform doesn't
    /// report a version (the report then names just the OS family).
    pub os: Option<String>,
    /// Processor name as the OS reports it ("Apple M5 Pro").
    pub cpu: Option<String>,
    /// Logical processors (hardware threads) available to PhotoCraft.
    pub threads: Option<usize>,
}

/// The machine facts, read on first use.
pub fn host() -> &'static Host {
    static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();
    HOST.get_or_init(|| Host {
        os: os_version().filter(|s| !s.is_empty()),
        cpu: cpu_name().filter(|s| !s.is_empty()),
        threads: if cfg!(target_arch = "wasm32") { None } else { std::thread::available_parallelism().ok().map(|n| n.get()) },
    })
}

/// Everything the report says about the machine: the fixed [`Host`] facts plus memory, which
/// [`machine`] reads at the moment it is called. Tests build one by hand for a fixed report.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machine {
    /// See [`Host::os`].
    pub os: Option<String>,
    /// See [`Host::cpu`].
    pub cpu: Option<String>,
    /// See [`Host::threads`].
    pub threads: Option<usize>,
    /// Installed RAM in bytes ([`crate::gpu_canvas::physical_memory`]).
    pub installed_memory: Option<u64>,
    /// Memory PhotoCraft's process is using (resident set), in bytes.
    pub process_memory: Option<u64>,
}

/// The machine as it is now.
pub fn machine() -> Machine {
    let h = host();
    Machine {
        os: h.os.clone(),
        cpu: h.cpu.clone(),
        threads: h.threads,
        installed_memory: crate::gpu_canvas::physical_memory(),
        process_memory: process_memory(),
    }
}

/// Memory PhotoCraft's process is using right now (resident set), in bytes.
#[cfg(not(target_arch = "wasm32"))]
pub fn process_memory() -> Option<u64> {
    memory_stats::memory_stats().and_then(|s| u64::try_from(s.physical_mem).ok())
}

/// Memory PhotoCraft's process is using right now: the browser doesn't say.
#[cfg(target_arch = "wasm32")]
pub fn process_memory() -> Option<u64> {
    None
}

/// The first line of a command's output, trimmed; `None` when it can't run or prints nothing.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
fn command_line(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    Some(text.lines().next()?.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(target_os = "macos")]
fn os_version() -> Option<String> {
    command_line("/usr/sbin/sysctl", &["-n", "kern.osproductversion"]).map(|v| format!("macOS {v}"))
}

#[cfg(target_os = "macos")]
fn cpu_name() -> Option<String> {
    command_line("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"])
}

#[cfg(target_os = "linux")]
fn os_version() -> Option<String> {
    let release = std::fs::read_to_string("/etc/os-release").ok()?;
    os_release_name(&release)
}

/// `PRETTY_NAME` from an os-release file ("Ubuntu 24.04.1 LTS"), unquoted. os-release(5) uses shell
/// quoting: inside double quotes a backslash escapes `"`, `\`, `$` and `` ` ``; inside single quotes
/// everything is literal.
#[cfg(any(target_os = "linux", test))]
fn os_release_name(release: &str) -> Option<String> {
    let value = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?.trim();
    let name = if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        unescape_double_quoted(inner)
    } else if let Some(inner) = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        inner.to_string()
    } else {
        value.to_string()
    };
    Some(name).filter(|s| !s.is_empty())
}

/// Shell double-quote unescaping: `\"`, `\\`, `\$` and `` \` `` lose their backslash; any other
/// backslash stays.
#[cfg(any(target_os = "linux", test))]
fn unescape_double_quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek().filter(|n| matches!(n, '"' | '\\' | '$' | '`'))
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(target_os = "linux")]
fn cpu_name() -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    cpuinfo_name(&info)
}

/// The processor name in /proc/cpuinfo: x86's `model name`, else ARM's `Model` (Raspberry Pi).
#[cfg(any(target_os = "linux", test))]
fn cpuinfo_name(info: &str) -> Option<String> {
    let field = |key: &str| {
        info.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == key).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
        })
    };
    field("model name").or_else(|| field("Model"))
}

#[cfg(target_os = "freebsd")]
fn os_version() -> Option<String> {
    command_line("/usr/bin/uname", &["-r"]).map(|v| format!("FreeBSD {v}"))
}

#[cfg(target_os = "freebsd")]
fn cpu_name() -> Option<String> {
    command_line("/sbin/sysctl", &["-n", "hw.model"])
}

/// A text or number value under `HKEY_LOCAL_MACHINE\key`.
#[cfg(windows)]
fn registry(key: &str, name: &str) -> Option<winsafe::RegistryValue> {
    winsafe::HKEY::LOCAL_MACHINE.RegGetValue(Some(key), Some(name), winsafe::co::RRF::RT_REG_SZ | winsafe::co::RRF::RT_REG_DWORD).ok()
}

#[cfg(windows)]
fn os_version() -> Option<String> {
    use winsafe::RegistryValue;
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let text = |name| match registry(KEY, name)? {
        RegistryValue::Sz(s) => Some(s),
        _ => None,
    };
    let update = match registry(KEY, "UBR") {
        Some(RegistryValue::Dword(n)) => Some(n),
        _ => None,
    };
    let edition = WindowsEdition { installation_type: text("InstallationType"), product_name: text("ProductName") };
    Some(windows_name(&text("CurrentBuildNumber")?, text("DisplayVersion").as_deref(), update, &edition))
}

/// The CurrentVersion values that tell a server from a desktop: Windows Server shares its build
/// numbers with Windows 10 and 11 (Server 2022 is build 20348, Server 2025 is 26100).
#[cfg(any(windows, test))]
#[derive(Debug, Default)]
struct WindowsEdition {
    /// `Client`, `Server` or `Server Core`.
    installation_type: Option<String>,
    /// "Windows Server 2022 Datacenter"; on a desktop it still says Windows 10 on Windows 11.
    product_name: Option<String>,
}

#[cfg(any(windows, test))]
impl WindowsEdition {
    fn is_server(&self) -> bool {
        let installation = self.installation_type.as_deref().map(str::trim).unwrap_or("");
        installation.to_ascii_lowercase().starts_with("server") || self.server_product().is_some()
    }

    /// The product name when it names a server edition.
    fn server_product(&self) -> Option<&str> {
        self.product_name.as_deref().map(str::trim).filter(|p| p.to_ascii_lowercase().contains("server"))
    }
}

/// "Windows 11 24H2 (build 26100.2894)" from the CurrentVersion registry values: the build number,
/// the feature update and the update revision. A desktop's `ProductName` still says Windows 10 on
/// Windows 11, so there the build decides: 22000 and later is Windows 11. Windows Server shares
/// those build numbers, so a server is named from its `ProductName` ("Windows Server 2025
/// Datacenter"), or just "Windows Server" when that doesn't say which.
#[cfg(any(windows, test))]
fn windows_name(build: &str, display_version: Option<&str>, update: Option<u32>, edition: &WindowsEdition) -> String {
    let build = build.trim();
    let mut s = if edition.is_server() {
        edition.server_product().unwrap_or("Windows Server").to_string()
    } else {
        match build.parse::<u32>() {
            Ok(n) if n >= 22000 => "Windows 11",
            Ok(n) if n >= 10240 => "Windows 10",
            _ => "Windows",
        }
        .to_string()
    };
    if let Some(v) = display_version.map(str::trim).filter(|v| !v.is_empty()) {
        s.push(' ');
        s.push_str(v);
    }
    match update {
        Some(u) => s.push_str(&format!(" (build {build}.{u})")),
        None => s.push_str(&format!(" (build {build})")),
    }
    s
}

/// The processor's marketing name ("Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz"), or the vaguer
/// family/model/stepping line Windows keeps in the environment.
#[cfg(windows)]
fn cpu_name() -> Option<String> {
    match registry(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString") {
        Some(winsafe::RegistryValue::Sz(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => std::env::var("PROCESSOR_IDENTIFIER").ok().map(|s| s.trim().to_string()),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "freebsd", windows)))]
fn os_version() -> Option<String> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "freebsd", windows)))]
fn cpu_name() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desktop: what Windows sets on Windows 10 and 11.
    fn client() -> WindowsEdition {
        WindowsEdition { installation_type: Some("Client".into()), product_name: Some("Windows 10 Pro".into()) }
    }

    #[test]
    fn windows_name_from_the_build_number() {
        let c = client();
        assert_eq!(windows_name("26100", Some("24H2"), Some(2894), &c), "Windows 11 24H2 (build 26100.2894)");
        assert_eq!(windows_name("19045", Some("22H2"), Some(5011), &c), "Windows 10 22H2 (build 19045.5011)");
        assert_eq!(windows_name("22000", None, None, &c), "Windows 11 (build 22000)");
        assert_eq!(windows_name(" 17763 ", Some(" "), None, &c), "Windows 10 (build 17763)");
        assert_eq!(windows_name("9600", None, Some(1), &c), "Windows (build 9600.1)");
        assert_eq!(windows_name("abc", None, None, &c), "Windows (build abc)");
        assert_eq!(windows_name("26100", None, None, &WindowsEdition::default()), "Windows 11 (build 26100)", "nothing says server");
    }

    /// Windows Server shares the desktop build numbers (Server 2025 is 26100, like Windows 11 24H2),
    /// so the build alone would call it Windows 11.
    #[test]
    fn windows_server_is_not_named_as_a_desktop() {
        let server = |kind: &str, product: Option<&str>| WindowsEdition { installation_type: Some(kind.into()), product_name: product.map(Into::into) };
        let s2025 = server("Server", Some("Windows Server 2025 Datacenter"));
        assert_eq!(windows_name("26100", Some("24H2"), Some(2894), &s2025), "Windows Server 2025 Datacenter 24H2 (build 26100.2894)");
        let s2022 = server("Server Core", Some("Windows Server 2022 Standard"));
        assert_eq!(windows_name("20348", Some("21H2"), Some(3091), &s2022), "Windows Server 2022 Standard 21H2 (build 20348.3091)");
        let s2019 = server("Server", Some(" Windows Server 2019 Standard "));
        assert_eq!(windows_name("17763", None, Some(6893), &s2019), "Windows Server 2019 Standard (build 17763.6893)");
        // A server whose product name doesn't say which edition.
        assert_eq!(windows_name("26100", None, None, &server("Server", None)), "Windows Server (build 26100)");
        assert_eq!(windows_name("26100", None, None, &server("server", Some("Windows 10 Pro"))), "Windows Server (build 26100)");
        // The product name alone is enough when InstallationType is missing.
        let named = WindowsEdition { installation_type: None, product_name: Some("Windows Server 2022 Datacenter".into()) };
        assert_eq!(windows_name("20348", None, None, &named), "Windows Server 2022 Datacenter (build 20348)");
    }

    #[test]
    fn os_release_pretty_name_without_quotes() {
        let release = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nID=ubuntu\n";
        assert_eq!(os_release_name(release).as_deref(), Some("Ubuntu 24.04.1 LTS"));
        assert_eq!(os_release_name("PRETTY_NAME='Arch Linux'").as_deref(), Some("Arch Linux"));
        assert_eq!(os_release_name("PRETTY_NAME=\"\"\n"), None);
        assert_eq!(os_release_name("NAME=Debian\n"), None);
        assert_eq!(os_release_name("PRETTY_NAME=Fedora\n").as_deref(), Some("Fedora"), "unquoted");
    }

    /// os-release(5) escapes in double quotes: `\"`, `\\`, `\$`, `` \` ``. Single quotes are literal.
    #[test]
    fn os_release_pretty_name_decodes_escapes() {
        let quoted = r#"PRETTY_NAME="Example \"Studio\" Linux""#;
        assert_eq!(os_release_name(quoted).as_deref(), Some(r#"Example "Studio" Linux"#));
        let all = r#"PRETTY_NAME="a\\b \$HOME \`x\` c\d""#;
        assert_eq!(os_release_name(all).as_deref(), Some(r"a\b $HOME `x` c\d"), "other backslashes stay");
        assert_eq!(os_release_name(r#"PRETTY_NAME="trailing\""#).as_deref(), Some(r"trailing\"));
        let single = r"PRETTY_NAME='It\'s raw \$'";
        assert_eq!(os_release_name(single).as_deref(), Some(r"It\'s raw \$"), "single quotes are literal");
        assert_eq!(os_release_name("PRETTY_NAME=\"No escapes\"").as_deref(), Some("No escapes"));
    }

    #[test]
    fn cpuinfo_name_on_x86_and_arm() {
        let x86 = "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz\n";
        assert_eq!(cpuinfo_name(x86).as_deref(), Some("Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz"));
        let pi = "processor\t: 0\nBogoMIPS\t: 108.00\nModel\t\t: Raspberry Pi 5 Model B Rev 1.0\n";
        assert_eq!(cpuinfo_name(pi).as_deref(), Some("Raspberry Pi 5 Model B Rev 1.0"));
        assert_eq!(cpuinfo_name("garbage without fields"), None);
        assert_eq!(cpuinfo_name("model name\t:\n"), None);
    }

    #[test]
    fn host_names_an_os_and_counts_processors() {
        let h = host();
        if cfg!(any(target_os = "macos", windows)) {
            assert!(h.os.as_ref().is_some_and(|s| !s.is_empty()), "{h:?}");
        }
        if cfg!(not(target_arch = "wasm32")) {
            assert!(h.threads.is_some_and(|n| n >= 1));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn samples_this_process_memory() {
        if cfg!(any(target_os = "macos", target_os = "linux", windows)) {
            assert!(process_memory().is_some_and(|b| b > 1 << 20), "a running test uses more than 1 MB");
        }
    }
}
