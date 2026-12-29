//! Crash-safe GPU startup (#4).
//!
//! A graphics driver that segfaults while the window's wgpu device is created (the Intel Vulkan
//! driver `igvk64.dll` on Windows) can't be caught in-process. So before the device exists the app
//! writes a *marker* (`gpu-starting.json` in the config directory: backend and, once chosen, the
//! adapter) and holds an OS file lock on it; it clears the marker once the first frames have
//! rendered. If the next launch finds a marker that no running process holds, the previous start
//! died inside the driver, and this one retries with the next safer backend (while the app's own code
//! keeps the window waiting, the marker is taken back: [`AppWork`]):
//!
//! - Windows: Vulkan → DX12 → CPU
//! - Linux and other Unix: Vulkan → GL → CPU
//! - macOS: Metal → CPU
//!
//! The choice that worked is remembered in `performance.gpuBackend` (Preferences › Performance,
//! where it can be reset). With `auto`, Intel and Qualcomm (Windows on ARM) adapters on Windows
//! use DX12. A complete DXGI scan without Intel skips the temporary DX12 probe; finding Intel
//! or a scan error retains wgpu's capability-filtered probe. When that probe lists Intel, the
//! instance leaves Vulkan out, so the first start doesn't load the Intel Vulkan driver either.
//! On Windows `auto` also leaves OpenGL out whenever DXGI lists an adapter: wgpu's OpenGL backend
//! hides a window on a thread that pumps no messages, and a keyboard-layout hotkey then freezes
//! the app (#9219, #15304).
//! An NVIDIA card that wins with Vulkan anyway leaves DX12 out, so no device is opened on the other
//! adapters ([`nvidia_vulkan_wins`]).
//! `WGPU_BACKEND` still overrides everything, and `--safe-gpu` forces the CPU path for one launch.
//!
//! "CPU" composites on the CPU and draws the window with a software adapter where the platform
//! has one (WARP on Windows, llvmpipe over GL elsewhere). On Linux a GL adapter that can't present
//! (NVIDIA's EGL, which also hides llvmpipe) falls back to a Vulkan adapter for the window only
//! (#1337); before, CPU mode then couldn't start at all.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::{egui_wgpu, wgpu};
use photocraft_engine::prefs::{GpuBackend, RenderingMode};
use serde_json::{Value, json};

/// The marker's file name in the config directory.
pub const MARKER_FILE: &str = "gpu-starting.json";
/// PCI vendor id of Intel.
pub const INTEL: u32 = 0x8086;
/// PCI vendor id of AMD.
pub const AMD: u32 = 0x1002;
/// PCI vendor id of Microsoft: its software adapter, WARP.
const MICROSOFT: u32 = 0x1414;
/// PCI vendor id of NVIDIA.
pub const NVIDIA: u32 = 0x10de;
/// Qualcomm's vendor id as its Vulkan driver reports it.
pub const QUALCOMM: u32 = 0x5143;
/// Qualcomm's vendor id as DXGI (DX12) reports it: "QCOM".
pub const QUALCOMM_DXGI: u32 = 0x4D4F_4351;
/// Largest marker read (a marker is a few hundred bytes).
const MARKER_MAX: u64 = 64 << 10;

/// Platform families with different backend chains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    /// Linux, the BSDs and other Unix.
    Other,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Other
        }
    }
}

/// What a start records before touching the driver.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marker {
    /// The plan's backend (`auto`, `dx12`, …), or `env:<value>` under `WGPU_BACKEND`.
    pub backend: String,
    /// The chosen adapter's name, backend and driver (empty until the adapter is chosen).
    pub adapter: String,
    pub adapter_backend: String,
    pub driver: String,
    pub version: String,
}

impl Marker {
    pub fn to_json(&self) -> String {
        json!({
            "backend": self.backend,
            "adapter": self.adapter,
            "adapterBackend": self.adapter_backend,
            "driver": self.driver,
            "version": self.version,
        })
        .to_string()
    }

    /// Parse a marker leniently: anything unreadable is a marker of an unknown backend.
    pub fn parse(text: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").chars().take(256).collect::<String>();
        Marker { backend: s("backend"), adapter: s("adapter"), adapter_backend: s("adapterBackend"), driver: s("driver"), version: s("version") }
    }

    /// The backend the crashed start was using: the adapter's when it got that far with `auto`,
    /// else the plan's. `None` for a start under `WGPU_BACKEND` (the user's own override).
    pub fn tried(&self) -> Option<GpuBackend> {
        let planned = if self.backend.is_empty() { Some(GpuBackend::Auto) } else { GpuBackend::parse(&self.backend) }?;
        match (planned, GpuBackend::parse(&self.adapter_backend)) {
            (GpuBackend::Auto, Some(actual)) => Some(actual),
            _ => Some(planned),
        }
    }
}

/// The backend this launch uses and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub backend: GpuBackend,
    /// `WGPU_BACKEND`, which picks the backends itself.
    pub env: Option<String>,
    /// Why this isn't simply the preference.
    pub reason: Option<String>,
    /// Store `backend` in the preferences once the start succeeded (a crash fallback).
    pub remember: bool,
}

/// A backend the platform has (others fall back to `auto`).
pub fn sanitize(pref: GpuBackend, os: Os) -> GpuBackend {
    use GpuBackend::*;
    match (os, pref) {
        (Os::Windows, Metal) | (Os::Mac, Vulkan | Dx12 | Gl) | (Os::Other, Dx12 | Metal) => Auto,
        (_, b) => b,
    }
}

/// The next safer backend after a start on `tried` crashed.
pub fn next_safer(tried: GpuBackend, os: Os) -> GpuBackend {
    use GpuBackend::*;
    match (os, tried) {
        (Os::Windows, Auto | Vulkan | Gl | Metal) => Dx12,
        (Os::Windows, Dx12 | Cpu) => Cpu,
        (Os::Mac, _) => Cpu,
        (Os::Other, Auto | Vulkan | Dx12 | Metal) => Gl,
        (Os::Other, Gl | Cpu) => Cpu,
    }
}

/// Whether a start that returned an error (so it didn't crash in the driver) keeps its marker, so
/// the next start tries a safer backend. Not when there is none: the CPU path is the end of every
/// chain, and a marker left there pinned every later start to the same failing path. Not under
/// `WGPU_BACKEND` either (no plan reads that marker).
pub fn keep_marker_after_error(plan: &Plan, os: Os) -> bool {
    plan.env.is_none() && next_safer(plan.backend, os) != plan.backend
}

/// Decide this launch's backend from the preference, a marker left by a start that crashed,
/// `WGPU_BACKEND` and `--safe-gpu`.
pub fn plan(pref: GpuBackend, crashed: Option<&Marker>, env: Option<&str>, safe_gpu: bool, os: Os) -> Plan {
    if let Some(v) = env.map(str::trim).filter(|v| !v.is_empty()) {
        let backend = if safe_gpu { GpuBackend::Cpu } else { GpuBackend::Auto };
        return Plan { backend, env: Some(v.to_string()), reason: Some(format!("WGPU_BACKEND={v} overrides the backend")), remember: false };
    }
    if safe_gpu {
        return Plan { backend: GpuBackend::Cpu, env: None, reason: Some("--safe-gpu: CPU renderer for this launch".into()), remember: false };
    }
    let pref = sanitize(pref, os);
    if let Some((m, tried)) = crashed.and_then(|m| Some((m, m.tried()?))) {
        let next = next_safer(tried, os);
        let on = if m.adapter.is_empty() { String::new() } else { format!(" ({})", m.adapter) };
        return Plan {
            backend: next,
            env: None,
            reason: Some(format!("the previous start didn't finish on {}{on}; using {}", tried.name(), next.name())),
            remember: next != pref,
        };
    }
    Plan { backend: pref, env: None, reason: None, remember: false }
}

/// Resolve the rendering policy before the window exists. Explicit GPU/Automatic selections
/// reset a legacy CPU backend to automatic; CPU keeps software-preferred window presentation.
pub fn plan_with_mode(pref: GpuBackend, mode: RenderingMode, crashed: Option<&Marker>, env: Option<&str>, safe_gpu: bool, os: Os) -> Plan {
    let backend = match mode {
        RenderingMode::Cpu => GpuBackend::Cpu,
        RenderingMode::Auto | RenderingMode::Gpu if pref == GpuBackend::Cpu => GpuBackend::Auto,
        _ => pref,
    };
    let env = if safe_gpu || mode == RenderingMode::Cpu { None } else { env };
    let crashed = if mode == RenderingMode::Cpu { None } else { crashed };
    plan(backend, crashed, env, safe_gpu, os)
}

/// Persist successful hardware fallbacks, but never silently pin CPU mode.
/// The recovery dialog explicitly stores CPU mode when the user chooses it.
pub fn backend_to_remember(plan: &Plan) -> Option<GpuBackend> {
    (plan.remember && plan.backend != GpuBackend::Cpu).then_some(plan.backend)
}

/// Instance backends for `plan` (`None`: egui's default, which honours `WGPU_BACKEND`).
pub fn backends(plan: &Plan, os: Os) -> Option<wgpu::Backends> {
    if plan.env.is_some() {
        return None;
    }
    Some(match plan.backend {
        GpuBackend::Auto => return None,
        GpuBackend::Vulkan => wgpu::Backends::VULKAN,
        GpuBackend::Dx12 => wgpu::Backends::DX12,
        GpuBackend::Metal => wgpu::Backends::METAL,
        GpuBackend::Gl => wgpu::Backends::GL,
        GpuBackend::Cpu => match os {
            Os::Windows => wgpu::Backends::DX12,
            Os::Mac => wgpu::Backends::METAL,
            // Vulkan only for the window when no GL adapter can present (`rank`): with NVIDIA's
            // EGL the GL adapter can't, and CPU mode failed every start (#1337).
            Os::Other => wgpu::Backends::GL | wgpu::Backends::VULKAN,
        },
    })
}

/// Instance backends for `auto` on Windows (no `WGPU_BACKEND`) from `dx12_vendors`, the PCI vendor
/// ids of the DX12 adapters: Direct3D 12 always, Vulkan unless an Intel adapter makes its driver
/// unsafe (#4), and OpenGL only when DX12 lists no adapter at all, which on Windows means no
/// Direct3D 12 runtime at all (#5191, #1788): Windows 10 and later list WARP even on old GPUs
/// and in VMs, and WARP already ranks ahead of GL there (see [`rank`]). With any DX12 adapter
/// listed, OpenGL stays out: wgpu's OpenGL backend keeps a hidden window on a thread that
/// pumps no messages (gfx-rs/wgpu#10504), and a keyboard-layout switch through its system
/// hotkey (Ctrl+Shift+<n>) activates the layout inside this process and blocks notifying that
/// window forever, freezing the app (#9219, #15304; vectorcraft closed its same hang, #4150, by not
/// starting OpenGL). `dx12_vendors` is called only for that plan; `None` keeps
/// [`backends`]' choice.
pub fn windows_auto_backends(plan: &Plan, os: Os, dx12_vendors: impl FnOnce() -> Vec<u32>) -> Option<wgpu::Backends> {
    let auto = plan.env.is_none() && plan.backend == GpuBackend::Auto && os == Os::Windows;
    if !auto {
        return None;
    }
    let vendors = dx12_vendors();
    if vendors.is_empty() {
        return None;
    }
    if vendors.contains(&INTEL) { Some(wgpu::Backends::DX12) } else { Some(wgpu::Backends::DX12 | wgpu::Backends::VULKAN) }
}

/// Vendor evidence for [`windows_auto_backends`], which needs to know whether Intel is present
/// and whether any adapter is listed. A complete DXGI scan without Intel is the answer as it
/// stands and skips the expensive D3D12 capability probe. When Intel is present or the scan
/// fails, keep wgpu's filtering (including legacy Intel GPUs) and the original compiler/flags:
/// raw DXGI presence does not imply a usable DX12 adapter.
fn dx12_vendors(desc: &wgpu::InstanceDescriptor) -> Vec<u32> {
    #[cfg(windows)]
    {
        dx12_vendors_after_scan(dxgi_vendors(), || wgpu_dx12_vendors(desc))
    }
    #[cfg(not(windows))]
    {
        wgpu_dx12_vendors(desc)
    }
}

/// Skip `probe` only when the DXGI scan successfully rules Intel out.
///
/// A complete scan without Intel returns the vendors it read (empty when DXGI lists no adapter,
/// which leaves OpenGL in). Intel or an inconclusive scan calls `probe` exactly once and returns
/// its capability-filtered list unchanged, so legacy Intel adapters keep the original decision.
#[cfg(any(windows, test))]
fn dx12_vendors_after_scan<E>(scan: Result<Vec<u32>, E>, probe: impl FnOnce() -> Vec<u32>) -> Vec<u32> {
    match scan {
        Ok(vendors) if !vendors.contains(&INTEL) => vendors,
        Ok(_) | Err(_) => probe(),
    }
}

/// Read vendor IDs until Intel is found (the list then ends with it), the first error occurs,
/// or the scan completes.
///
/// A list without Intel requires successful exhaustion, including an empty scan. An Intel entry
/// and `Err` both retain the original probe, so neither needs to inspect later adapters. Errors
/// after earlier non-Intel entries must not become a partial list that re-enables Vulkan.
#[cfg(any(windows, test))]
fn scan_vendors<E>(vendors: impl IntoIterator<Item = Result<u32, E>>) -> Result<Vec<u32>, E> {
    let mut read = Vec::new();
    for vendor in vendors {
        let vendor = vendor?;
        read.push(vendor);
        if vendor == INTEL {
            break;
        }
    }
    Ok(read)
}

/// Query DXGI vendor IDs without creating a D3D12 device or loading a Vulkan driver.
///
/// Factory, enumeration and descriptor failures propagate to the original wgpu probe. The
/// winsafe iterator treats only `DXGI_ERROR_NOT_FOUND` as successful end-of-enumeration; its
/// other failures remain errors. COM handles are released when the scan returns.
#[cfg(windows)]
fn dxgi_vendors() -> Result<Vec<u32>, winsafe::co::HRESULT> {
    use winsafe::prelude::{dxgi_IDXGIAdapter1, dxgi_IDXGIFactory1};
    let factory = winsafe::CreateDXGIFactory1()?;
    scan_vendors(factory.EnumAdapters1().map(|adapter| Ok(adapter?.GetDesc1()?.VendorId)))
}

/// Run the original capability-filtered DX12 probe with the caller's flags and compiler.
///
/// Raw DXGI presence does not prove that wgpu can use an adapter (e.g. legacy Intel Haswell).
/// This fallback preserves that filtering and never creates a Vulkan instance.
fn wgpu_dx12_vendors(desc: &wgpu::InstanceDescriptor) -> Vec<u32> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: desc.flags,
        backend_options: desc.backend_options.clone(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    crate::services::block_on(instance.enumerate_adapters(wgpu::Backends::DX12)).iter().map(|a| a.get_info().vendor).collect()
}

/// Whether `auto` on Windows picks an NVIDIA card's Vulkan driver whatever DX12 would list ([`rank`]):
/// `vulkan` has a discrete NVIDIA card and as many adapters of every other maker as `dx12_vendors`,
/// none of them discrete. DX12 can then stay out of the instance: wgpu opens a device on every DX12
/// adapter it lists, and AMD's driver reads its whole shader cache folder for that, seconds before
/// the window shows.
fn nvidia_vulkan_wins(dx12_vendors: &[u32], vulkan: &[wgpu::AdapterInfo]) -> bool {
    let discrete = |vendor: u32| vulkan.iter().any(|a| a.vendor == vendor && a.device_type == wgpu::DeviceType::DiscreteGpu);
    let all_listed = |vendor: u32| vulkan.iter().filter(|a| a.vendor == vendor).count() >= dx12_vendors.iter().filter(|&&v| v == vendor).count();
    discrete(NVIDIA) && dx12_vendors.iter().all(|&v| v == NVIDIA || v == MICROSOFT || (all_listed(v) && !discrete(v)))
}

/// Whether this is a Remote Desktop session, where a card's Vulkan driver may not draw windows.
fn remote_session() -> bool {
    #[cfg(windows)]
    {
        winsafe::GetSystemMetrics(winsafe::co::SM::REMOTESESSION) != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The DX12 shader compiler (#712). wgpu's default loads `dxcompiler.dll` by name, and the
/// Windows DLL search falls through to the current directory and `PATH`, so another program's DXC
/// build (a browser's, an SDK's) got loaded and failed device creation or crashed the first shader
/// compile. Use a `dxcompiler.dll` shipped beside the executable, by its full path; otherwise FXC
/// (`d3dcompiler_47.dll`, part of Windows). `WGPU_DX12_COMPILER` still picks one explicitly.
pub fn dx12_compiler(env: Option<&str>, exe_dir: Option<&Path>) -> wgpu::Dx12Compiler {
    if let Some(c) = env.and_then(|v| v.trim().parse().ok()) {
        return c;
    }
    let beside_exe = exe_dir.map(|d| d.join("dxcompiler.dll")).filter(|p| p.is_file());
    match beside_exe.as_deref().and_then(Path::to_str) {
        Some(p) => wgpu::Dx12Compiler::DynamicDxc { dxc_path: p.to_string() },
        None => wgpu::Dx12Compiler::Fxc,
    }
}

/// The GPU makers whose Windows Vulkan driver `auto` avoids, so DX12 comes first: Intel's
/// (`igvk64.dll` crashed while the device was created, #4) and Qualcomm's Adreno driver on
/// Windows on ARM (it lost the device mid-session and the window went with it; DX12 on the same
/// machine didn't, #7537), and AMD's, whose swapchain acquire blocked the UI thread for 1–5 s when
/// the window was resized (Radeon 780M, driver 25.11.1; DX12 on the same machine took
/// milliseconds). The name is for System Info.
fn dx12_first_on_windows(vendor: u32) -> Option<&'static str> {
    match vendor {
        INTEL => Some("Intel"),
        AMD => Some("AMD"),
        QUALCOMM | QUALCOMM_DXGI => Some("Qualcomm"),
        _ => None,
    }
}

/// What adapter selection needs to know about an adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub vendor: u32,
    /// PCI device id, used to avoid selecting the same physical GPU through another backend.
    pub device: u32,
    pub device_type: wgpu::DeviceType,
    pub backend: wgpu::Backend,
    /// Can present to the window.
    pub surface_ok: bool,
    /// Its name matches the adapter the user asked for ([`adapter_matches`]).
    pub wanted: bool,
    /// This Vulkan adapter uses NVK on the GM108 GPU family, which can corrupt egui UI textures.
    pub nvk_gm108: bool,
}

/// Narrow compatibility detection for the reproducible NVIDIA NVK/GM108 rendering corruption.
fn nvk_gm108(vendor: u32, backend: wgpu::Backend, name: &str, driver: &str, driver_info: &str) -> bool {
    let name = name.to_ascii_lowercase();
    vendor == NVIDIA
        && backend == wgpu::Backend::Vulkan
        && name.contains("gm108")
        && (name.contains("nvk") || driver.to_ascii_lowercase().contains("nvk") || driver_info.to_ascii_lowercase().contains("nvk"))
}

/// When a backend exposes the same physical NVIDIA GPU, do not treat it as a safe fallback.
/// If PCI device ids are unavailable, conservatively exclude NVIDIA adapters rather than risk
/// selecting the affected device through Nouveau/OpenGL.
fn same_physical_adapter(a: &Candidate, b: &Candidate) -> bool {
    if a.vendor != b.vendor {
        return false;
    }
    let nvidia = a.vendor == NVIDIA;
    match (a.device, b.device) {
        (left, right) if left != 0 && right != 0 => left == right,
        _ => nvidia,
    }
}

/// Rank of an adapter (lower is better): high-performance device types first (egui's power
/// preference) or software adapters first for `cpu`; then backends, with DX12 before Vulkan for
/// Intel, AMD and Qualcomm on Windows ([`dx12_first_on_windows`]). For `cpu`, any GL adapter comes
/// before Vulkan, which is only the fallback for presenting the window (see [`backends`]). On
/// Windows GL comes after every other adapter, WARP included: GL there (VMware's SVGA3D, GL-only
/// old GPUs) drew a black window (#5191, #1788).
fn rank(a: &Candidate, backend: GpuBackend, os: Os) -> (u8, u8, u8) {
    let fallback = u8::from((backend == GpuBackend::Cpu && a.backend == wgpu::Backend::Vulkan) || (os == Os::Windows && a.backend == wgpu::Backend::Gl));
    let ty = match a.device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    };
    let ty = match (backend, a.device_type) {
        (GpuBackend::Cpu, wgpu::DeviceType::Cpu) => 0,
        (GpuBackend::Cpu, _) => ty + 1,
        _ => ty,
    };
    let be = match a.backend {
        wgpu::Backend::Dx12 if os == Os::Windows && dx12_first_on_windows(a.vendor).is_some() => 0,
        wgpu::Backend::Vulkan | wgpu::Backend::Metal => 1,
        wgpu::Backend::Dx12 => 2,
        wgpu::Backend::Gl => 3,
        wgpu::Backend::BrowserWebGpu | wgpu::Backend::Noop => 4,
    };
    (fallback, ty, be)
}

/// The adapter to use among `adapters` (`None` when there is none). Adapters the user asked for
/// win over the rest when any of them can present; otherwise the ranking decides (see
/// [`wanted_missed`]).
pub fn pick(adapters: &[Candidate], backend: GpuBackend, os: Os) -> Option<usize> {
    let usable = |a: &&Candidate| a.surface_ok;
    let any_wanted = adapters.iter().filter(usable).any(|a| a.wanted);
    adapters.iter().enumerate().filter(|(_, a)| a.surface_ok && (a.wanted || !any_wanted)).min_by_key(|(i, a)| (rank(a, backend, os), *i)).map(|(i, _)| i)
}

/// wgpu 30's native adapter request uses this stable device-type ordering. For `None`, it
/// preserves enumeration order; the Linux workaround must not silently turn that into a
/// high-performance request.
fn power_order(device_type: wgpu::DeviceType, power: wgpu::PowerPreference) -> u8 {
    match (power, device_type) {
        (wgpu::PowerPreference::LowPower, wgpu::DeviceType::IntegratedGpu) => 1,
        (wgpu::PowerPreference::LowPower, wgpu::DeviceType::DiscreteGpu) => 2,
        (wgpu::PowerPreference::HighPerformance, wgpu::DeviceType::DiscreteGpu) => 1,
        (wgpu::PowerPreference::HighPerformance, wgpu::DeviceType::IntegratedGpu) => 2,
        (wgpu::PowerPreference::None, _) => 0,
        (_, wgpu::DeviceType::Other) => 3,
        (_, wgpu::DeviceType::VirtualGpu) => 4,
        (_, wgpu::DeviceType::Cpu) => 5,
    }
}

/// Use the configured preference and wgpu's stable enumeration ordering when the NVK workaround
/// needs a custom selector.
fn pick_with_power(adapters: &[Candidate], power: wgpu::PowerPreference) -> Option<usize> {
    let usable = |a: &&Candidate| a.surface_ok;
    let any_wanted = adapters.iter().filter(usable).any(|a| a.wanted);
    adapters
        .iter()
        .enumerate()
        .filter(|(_, a)| a.surface_ok && (a.wanted || !any_wanted))
        .min_by_key(|(i, a)| (power_order(a.device_type, power), *i))
        .map(|(i, _)| i)
}

/// The workaround is considered only for automatic Linux launches without an explicit adapter
/// or backend override. The detection closure is lazy so ordinary systems do not probe Vulkan.
fn linux_auto_nvk_workaround(plan: &Plan, os: Os, wanted: Option<&str>, linux: bool, detect: impl FnOnce() -> bool) -> bool {
    linux && os == Os::Other && plan.backend == GpuBackend::Auto && plan.env.is_none() && wanted.is_none() && detect()
}

/// List the Vulkan adapters before changing the real instance's backend set.
fn vulkan_adapters(desc: &wgpu::InstanceDescriptor) -> Vec<wgpu::AdapterInfo> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        flags: desc.flags,
        backend_options: desc.backend_options.clone(),
        memory_budget_thresholds: desc.memory_budget_thresholds,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    crate::services::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN)).iter().map(wgpu::Adapter::get_info).collect()
}

/// GL is enabled only on machines where the affected NVK/GM108 adapter is actually present.
fn linux_vulkan_has_nvk_gm108_adapter(desc: &wgpu::InstanceDescriptor) -> bool {
    vulkan_adapters(desc).iter().any(|info| nvk_gm108(info.vendor, info.backend, &info.name, &info.driver, &info.driver_info))
}

/// Select a different surface-compatible physical adapter only when the normal power-ranked
/// choice is the affected NVK/GM108 device. If no safe alternative exists, keep the original.
fn pick_with_nvk_workaround(adapters: &[Candidate], backend: GpuBackend, os: Os, enabled: bool, power: wgpu::PowerPreference) -> Option<(usize, bool)> {
    // All non-workaround selectors retain their established CPU, Windows and explicit-adapter
    // ranking. The wgpu power preference is reproduced only for the Linux NVK automatic path.
    if !enabled {
        return pick(adapters, backend, os).map(|i| (i, false));
    }
    let first = pick_with_power(adapters, power)?;
    if !adapters[first].nvk_gm108 {
        return Some((first, false));
    }
    let affected = &adapters[first];
    adapters
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.surface_ok && !candidate.nvk_gm108 && !same_physical_adapter(affected, candidate))
        .min_by_key(|(i, candidate)| (power_order(candidate.device_type, power), *i))
        .map(|(i, _)| (i, true))
        .or(Some((first, false)))
}

/// Whether an adapter called `name` is the one the user asked for: `wanted` is a case-insensitive
/// piece of its name ("nvidia"), or several words that each appear in it ("arc a370m" finds
/// "Intel(R) Arc(tm) A370M Graphics"). An empty `wanted` matches nothing.
pub fn adapter_matches(name: &str, wanted: &str) -> bool {
    photocraft_engine::prefs::gpu_adapter_matches(name, wanted)
}

/// The user asked for an adapter and none of `adapters` that can present is it.
pub fn wanted_missed(adapters: &[Candidate], wanted: Option<&str>) -> bool {
    wanted.is_some() && !adapters.iter().any(|a| a.surface_ok && a.wanted)
}

/// Choosing an adapter is Linux-only for now: Windows has its own Intel/DX12 selection and macOS a
/// single Metal path, and neither is tested with a requested adapter.
pub const ADAPTER_CHOICE: bool = cfg!(target_os = "linux");

/// The adapter request that applies to this launch: none off Linux (`linux`), and none in CPU mode,
/// which wants a software adapter whatever the preference says.
pub fn applicable_adapter(wanted: Option<String>, backend: GpuBackend, linux: bool) -> Option<String> {
    wanted.filter(|_| linux && backend != GpuBackend::Cpu)
}

/// Whether `PHOTOCRAFT_GPU_ADAPTER` makes this launch its own process: only when startup will act
/// on it (a non-empty value, on Linux, outside CPU mode). Otherwise it changes nothing, and the
/// launch may still be forwarded to the running window.
pub fn adapter_override_is_process_specific(env: Option<&str>, mode: RenderingMode, linux: bool) -> bool {
    env.is_some_and(|v| !v.trim().is_empty()) && linux && mode != RenderingMode::Cpu
}

/// The adapter to ask for: `PHOTOCRAFT_GPU_ADAPTER` when set (for one launch), else
/// `performance.gpuAdapter`; `None` is automatic.
pub fn wanted_adapter(env: Option<&str>, pref: &str) -> Option<String> {
    [env.unwrap_or(""), pref].iter().map(|s| s.trim()).find(|s| !s.is_empty()).map(|s| s.chars().take(256).collect())
}

/// The maker's name when picking `chosen` applied the Windows DX12 default of
/// [`dx12_first_on_windows`]: a Vulkan adapter of the same maker was available, or, for Intel,
/// `vulkan_left_out` ([`windows_auto_backends`] left Vulkan out of the instance).
pub fn dx12_default_applied(adapters: &[Candidate], chosen: usize, os: Os, vulkan_left_out: bool) -> Option<&'static str> {
    let c = adapters.get(chosen)?;
    if os != Os::Windows || c.backend != wgpu::Backend::Dx12 {
        return None;
    }
    let maker = dx12_first_on_windows(c.vendor)?;
    let applied =
        (vulkan_left_out && c.vendor == INTEL) || adapters.iter().any(|a| a.backend == wgpu::Backend::Vulkan && dx12_first_on_windows(a.vendor) == Some(maker));
    applied.then_some(maker)
}

/// wgpu compiles indirect-call validation shaders inside `request_device`; Metal's compiler
/// crashes on them on old Intel Macs (Iris Pro, GPUFamily 1 on Monterey), so no mode could start
/// (#3107). Only Intel Macs skip them: PhotoCraft issues no indirect draws or dispatches, but every
/// other GPU keeps wgpu's default. `WGPU_VALIDATION_INDIRECT_CALL=1` still wins.
fn skips_indirect_validation(os: Os, intel: bool) -> bool {
    os == Os::Mac && intel
}

/// Configure eframe's wgpu setup for `plan`: instance backends, the DX12 shader compiler, adapter
/// selection (Intel and Qualcomm on Windows, software adapters for `cpu`) and the marker update
/// once the adapter is chosen. `note` receives a remark for System Info (e.g. the DX12 default).
pub fn configure(setup: &mut egui_wgpu::WgpuSetup, plan: &Plan, os: Os, wanted: Option<String>, sentinel: SharedSentinel, note: Arc<Mutex<Option<String>>>) {
    if let egui_wgpu::WgpuSetup::CreateNew(create) = setup {
        if let Some(b) = backends(plan, os) {
            create.instance_descriptor.backends = b;
        }
        if skips_indirect_validation(os, cfg!(target_arch = "x86_64")) {
            create.instance_descriptor.flags = create.instance_descriptor.flags.difference(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL).with_env();
        }
        if os == Os::Windows {
            let exe = std::env::current_exe().ok();
            let env = std::env::var("WGPU_DX12_COMPILER").ok();
            create.instance_descriptor.backend_options.dx12.shader_compiler = dx12_compiler(env.as_deref(), exe.as_deref().and_then(Path::parent));
        }
        let mut vendors = Vec::new();
        let auto_backends = windows_auto_backends(plan, os, || {
            vendors = dx12_vendors(&create.instance_descriptor);
            vendors.clone()
        });
        if let Some(b) = auto_backends {
            create.instance_descriptor.backends = b;
            if b.contains(wgpu::Backends::VULKAN)
                && vendors.contains(&NVIDIA)
                && !remote_session()
                && nvidia_vulkan_wins(&vendors, &vulkan_adapters(&create.instance_descriptor))
            {
                create.instance_descriptor.backends = wgpu::Backends::VULKAN;
            }
        }
        let vulkan_left_out = auto_backends.is_some_and(|b| !b.contains(wgpu::Backends::VULKAN));
        let wanted = applicable_adapter(wanted, plan.backend, ADAPTER_CHOICE);
        let linux_auto_nvk =
            linux_auto_nvk_workaround(plan, os, wanted.as_deref(), ADAPTER_CHOICE, || linux_vulkan_has_nvk_gm108_adapter(&create.instance_descriptor));
        // Keep ordinary Linux automatic launches on wgpu's native adapter selection. Only adjust
        // the backend set and install a selector when preflight finds the affected NVK/GM108 adapter.
        if linux_auto_nvk {
            create.instance_descriptor.backends |= wgpu::Backends::GL;
        }
        let select = wanted.is_some()
            || linux_auto_nvk
            || (plan.env.is_none() && (plan.backend == GpuBackend::Cpu || (plan.backend == GpuBackend::Auto && os == Os::Windows)));
        if select {
            let backend = plan.backend;
            let power = create.power_preference;
            create.native_adapter_selector = Some(Arc::new(move |adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>| {
                let cands: Vec<Candidate> = adapters
                    .iter()
                    .map(|a| {
                        let i = a.get_info();
                        Candidate {
                            vendor: i.vendor,
                            device: i.device,
                            device_type: i.device_type,
                            backend: i.backend,
                            surface_ok: surface.is_none_or(|s| a.is_surface_supported(s)),
                            wanted: wanted.as_deref().is_some_and(|w| adapter_matches(&i.name, w)),
                            nvk_gm108: nvk_gm108(i.vendor, i.backend, &i.name, &i.driver, &i.driver_info),
                        }
                    })
                    .collect();
                let (i, nvk_avoided) =
                    pick_with_nvk_workaround(&cands, backend, os, linux_auto_nvk, power).ok_or_else(|| "no graphics adapter found".to_string())?;
                if nvk_avoided {
                    let selected = adapters[i].get_info();
                    let message = format!(
                        "NVK GM108 Vulkan compatibility: automatically using {} ({:?}) instead; select Vulkan or an adapter explicitly to override",
                        selected.name, selected.backend
                    );
                    log::warn!("{message}");
                    *note.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
                }
                if let Some(w) = wanted.as_deref().filter(|_| wanted_missed(&cands, wanted.as_deref())) {
                    *note.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(format!("No graphics adapter named \"{w}\" can draw the window; using the automatic choice"));
                }
                if backend == GpuBackend::Cpu && cands.get(i).is_some_and(|c| c.device_type != wgpu::DeviceType::Cpu) {
                    *note.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some("CPU image rendering; no software graphics adapter is available, so the window uses hardware graphics".into());
                }
                if backend == GpuBackend::Auto
                    && let Some(maker) = dx12_default_applied(&cands, i, os, vulkan_left_out)
                {
                    *note.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(format!("{maker} graphics on Windows: using DirectX 12 (the {maker} Vulkan driver is known to crash)"));
                }
                adapters.get(i).cloned().ok_or_else(|| "no graphics adapter found".to_string())
            }));
        }
    }
    photocraft_ui_egui::gpu_canvas::use_adapter_limits_with(setup, move |adapter| {
        let info = adapter.get_info();
        let mut guard = sentinel.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(s) = guard.as_mut() {
            let mut m = s.marker.clone();
            m.adapter = info.name.clone();
            m.adapter_backend = photocraft_ui_egui::gpu_canvas::backend_name(info.backend).to_string();
            m.driver = [info.driver.as_str(), info.driver_info.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
            if let Err(e) = s.write(m) {
                log::warn!("GPU startup marker: {e}");
            }
        }
    });
}

/// What a previous start left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Previous {
    /// Nothing: it finished starting (or never ran).
    Clean,
    /// Its marker, unlocked: it died before rendering its first frames.
    Crashed(Marker),
    /// Another instance is starting right now (it holds the lock).
    Busy,
}

impl Previous {
    pub fn crashed(&self) -> Option<&Marker> {
        match self {
            Previous::Crashed(m) => Some(m),
            _ => None,
        }
    }
}

/// The locked marker file of this start.
#[derive(Debug)]
pub struct Sentinel {
    path: PathBuf,
    file: Option<File>,
    marker: Marker,
}

/// The sentinel, shared with eframe's adapter hook and the app's started hook.
pub type SharedSentinel = Arc<Mutex<Option<Sentinel>>>;

/// Only renderer errors should affect the next launch's graphics backend. Windowing errors
/// (such as a missing Linux display) and app setup errors never indicate a driver failure.
pub fn keep_marker_after_run(result: &eframe::Result) -> bool {
    matches!(result, Err(eframe::Error::Wgpu(_)))
}

impl Sentinel {
    /// Open (creating) the marker in `dir` and lock it. Returns what a previous start left and,
    /// unless another instance holds the lock or the directory isn't writable, this start's
    /// sentinel (not yet written: see [`Sentinel::write`]).
    pub fn begin(dir: &Path) -> (Previous, Option<Sentinel>) {
        let path = dir.join(MARKER_FILE);
        if let Err(e) = std::fs::create_dir_all(dir) {
            log::warn!("GPU startup marker: {e}");
            return (Previous::Clean, None);
        }
        let mut file = match OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("GPU startup marker {}: {e}", path.display());
                return (Previous::Clean, None);
            }
        };
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return (Previous::Busy, None),
            Err(std::fs::TryLockError::Error(e)) => {
                log::warn!("GPU startup marker lock: {e}");
                return (Previous::Clean, None);
            }
        }
        let mut text = String::new();
        let _ = (&mut file).take(MARKER_MAX).read_to_string(&mut text);
        let previous = if text.trim().is_empty() { Previous::Clean } else { Previous::Crashed(Marker::parse(&text)) };
        (previous, Some(Sentinel { path, file: Some(file), marker: Marker::default() }))
    }

    /// Replace the marker's contents with `m`.
    pub fn write(&mut self, m: Marker) -> std::io::Result<()> {
        self.replace(&m.to_json())?;
        self.marker = m;
        Ok(())
    }

    /// Replace the file's contents only: `marker` stays this start's.
    fn replace(&mut self, text: &str) -> std::io::Result<()> {
        let f = self.file.as_mut().ok_or_else(|| std::io::Error::other("marker closed"))?;
        f.set_len(0)?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(text.as_bytes())?;
        f.flush()
    }

    /// The start succeeded: clear the marker and release the lock.
    pub fn finish(mut self) {
        if let Some(f) = self.file.take() {
            // Empty means "no crash" even if removing fails (another instance has it open).
            if let Err(e) = f.set_len(0) {
                log::warn!("could not clear the graphics start marker {}: {e}", self.path.display());
            }
            drop(f);
        }
        if let Err(e) = std::fs::remove_file(&self.path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::debug!("could not remove the graphics start marker {}: {e}", self.path.display());
        }
    }
}

/// This start ended without new evidence of a driver crash (a returned error outside graphics, or
/// a termination signal): release its marker. The marker a crashed previous start left (`previous`)
/// is put back, so the next start still steps past that backend; otherwise the marker is cleared.
pub fn release_without_crash(sentinel: &SharedSentinel, previous: Option<&Marker>) {
    // Held until the marker is written, so a termination signal meanwhile waits for it.
    let mut held = sentinel.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut s) = held.take() else {
        return;
    };
    match previous {
        // Dropping the sentinel releases the lock and leaves the marker.
        Some(marker) => {
            if let Err(error) = s.write(marker.clone()) {
                log::warn!("couldn't restore previous GPU startup marker: {error}");
            }
        }
        None => s.finish(),
    }
}

/// How long the app's own code may run before the marker is taken back: shorter than the time after
/// which a desktop offers to end a window that doesn't answer (5 s on Windows), long enough that a
/// driver crash on another thread (shaders compile beside the first frames) is still recorded.
const APP_WORK_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The app's own code, not the graphics driver, holds the UI thread until this is dropped. Ending a
/// start that waits there for something else (a recent file on a server that is off) is no driver
/// crash (#14027): past the limit the file holds what the previous start left, and this start's
/// marker again once the wait is over.
struct AppWork {
    sentinel: SharedSentinel,
    /// Dropped to end the watch; the thread returns whether it took the marker back.
    watch: Option<(std::sync::mpsc::Sender<()>, std::thread::JoinHandle<bool>)>,
}

impl AppWork {
    fn begin(sentinel: &SharedSentinel, previous: Option<&Marker>, limit: std::time::Duration) -> Self {
        // Nothing to watch once the start has succeeded.
        let starting = sentinel.lock().unwrap_or_else(PoisonError::into_inner).is_some();
        let watch = starting.then(|| {
            let (done, ended) = std::sync::mpsc::channel::<()>();
            let (sentinel, text) = (sentinel.clone(), previous.map(Marker::to_json).unwrap_or_default());
            let thread = std::thread::Builder::new().name("photocraft-start-watch".into()).spawn(move || {
                let waiting = ended.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
                if waiting {
                    replace_marker(&sentinel, |_| text);
                }
                waiting
            });
            thread.ok().map(|thread| (done, thread))
        });
        AppWork { sentinel: sentinel.clone(), watch: watch.flatten() }
    }
}

impl Drop for AppWork {
    fn drop(&mut self) {
        let Some((done, thread)) = self.watch.take() else { return };
        drop(done);
        if thread.join().unwrap_or(true) {
            replace_marker(&self.sentinel, |s| s.marker.to_json());
        }
    }
}

/// Replace the marker file's contents, unless the start has ended meanwhile.
fn replace_marker(sentinel: &SharedSentinel, text: impl FnOnce(&Sentinel) -> String) {
    if let Some(s) = sentinel.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        let text = text(s);
        if let Err(e) = s.replace(&text) {
            log::warn!("GPU startup marker: {e}");
        }
    }
}

/// Watch the app's part of each frame of the main window ([`AppWork`]); eframe paints after the pass.
pub fn watch_passes(ctx: &eframe::egui::Context, sentinel: &SharedSentinel, previous: Option<Marker>) {
    let is_main = |ui: &eframe::egui::Ui| ui.ctx().viewport_id() == eframe::egui::ViewportId::ROOT;
    let work: Arc<Mutex<Option<AppWork>>> = Arc::default();
    let (sentinel, ended) = (sentinel.clone(), work.clone());
    let begin = move |ui: &mut eframe::egui::Ui| {
        if is_main(ui) {
            *work.lock().unwrap_or_else(PoisonError::into_inner) = Some(AppWork::begin(&sentinel, previous.as_ref(), APP_WORK_LIMIT));
        }
    };
    let end = move |ui: &mut eframe::egui::Ui| {
        if is_main(ui) {
            *ended.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
    };
    ctx.on_begin_pass("startup marker", Arc::new(begin));
    ctx.on_end_pass("startup marker", Arc::new(end));
}

/// Signals that end the process on purpose: `kill`, `systemctl stop`, logout and shutdown send
/// SIGTERM, Ctrl+C SIGINT, a closed terminal SIGHUP.
#[cfg(target_os = "linux")]
const TERMINATION: [async_signal::Signal; 3] = [async_signal::Signal::Term, async_signal::Signal::Int, async_signal::Signal::Hup];

/// A termination signal is not a driver crash (#12401): logout or `kill` in the seconds before
/// the first frames rendered left the marker behind like a segfault in the driver, and the next
/// start fell back to a safer backend (from GL straight to the CPU). From now on such a signal
/// releases the marker ([`release_without_crash`]) and then ends the process with status
/// 128 + the signal's number, as a shell reports a process the signal ended. SIGKILL can't be
/// caught and still counts as a crash.
///
/// The signals are taken over on a thread of their own, for the whole run: once they are, they no
/// longer end the process by themselves, so that thread has to. Returns whether any were taken
/// over. A signal whose registration fails keeps its previous action. A signal the process
/// inherited ignored (`nohup`) stays ignored.
#[cfg(target_os = "linux")]
pub fn release_on_termination(sentinel: SharedSentinel, previous: Option<Marker>) -> bool {
    release_on_termination_with(sentinel, previous, |signals, signal| signals.add_signals([signal]))
}

#[cfg(target_os = "linux")]
fn release_on_termination_with(
    sentinel: SharedSentinel,
    previous: Option<Marker>,
    register: fn(&mut async_signal::Signals, async_signal::Signal) -> std::io::Result<()>,
) -> bool {
    use futures_lite::StreamExt;
    let (ready, registered) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("photocraft-termination".into()).spawn(move || {
        // One inherited ignored (`nohup` ignores SIGHUP, a shell's background job SIGINT) stays
        // ignored: taking it over would let it end the process.
        let wanted: Vec<_> = TERMINATION.into_iter().filter(|&signal| !inherited_ignored(signal)).collect();
        if wanted.is_empty() {
            // All three inherited ignored: nothing was taken over, and the thread has no job.
            let _ = ready.send(false);
            return;
        }
        let mut signals = match async_signal::Signals::new(std::iter::empty::<async_signal::Signal>()) {
            Ok(signals) => signals,
            Err(error) => {
                log::warn!("couldn't initialize termination handling: {error}");
                let _ = ready.send(false);
                return;
            }
        };
        // Keep successful registrations even if a later one fails. Dropping the stream would
        // remove their actions without restoring the old signal dispositions.
        let mut taken = false;
        for signal in wanted {
            match register(&mut signals, signal) {
                Ok(()) => taken = true,
                Err(error) => log::warn!("couldn't register {signal:?} termination handling; keeping its previous action: {error}"),
            }
        }
        if !taken {
            let _ = ready.send(false);
            return;
        }
        let _ = ready.send(true);
        let signal = loop {
            match async_io::block_on(signals.next()) {
                Some(Ok(signal)) => break signal,
                Some(Err(error)) => log::warn!("termination signal: {error}"),
                // The stream never ends while `signals` lives; park rather than drop it.
                None => std::thread::park(),
            }
        };
        log::info!("{signal:?} received: ending without counting it as a graphics crash");
        release_without_crash(&sentinel, previous.as_ref());
        // `_exit`, not `std::process::exit`: exit() runs the graphics driver's exit handlers on this thread while the
        // main thread may still be drawing, and NVIDIA's then crash the process and fault the GPU (SIGSEGV, Xid 13).
        // Nothing is lost: std's exit runs no Rust destructors either.
        signal_hook::low_level::exit(128 + signal as i32);
    });
    match spawned {
        Ok(_) => registered.recv().unwrap_or(false),
        Err(error) => {
            log::warn!("couldn't start termination handling: {error}");
            false
        }
    }
}

/// Whether `signal` is ignored in this process, as a parent such as `nohup` can leave it: the
/// `SigIgn` mask in `/proc/self/status` (bit `n - 1` for signal `n`). Unknown counts as not ignored.
#[cfg(target_os = "linux")]
fn inherited_ignored(signal: async_signal::Signal) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    ignored_in_status(&status, signal as u32)
}

/// Whether `/proc/<pid>/status` text `status` lists signal number `signal` as ignored.
#[cfg(any(target_os = "linux", test))]
fn ignored_in_status(status: &str, signal: u32) -> bool {
    let mask = status.lines().find_map(|line| line.strip_prefix("SigIgn:")).and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok());
    signal.checked_sub(1).is_some_and(|bit| bit < 64 && mask.is_some_and(|m| (m >> bit) & 1 == 1))
}

/// The backend and rendering mode Preferences › Performance asks for, read before the window
/// opens: an explicit Rendering Mode, else the one older settings imply (`useGpu`, `gpuBackend`).
pub fn rendering_prefs(performance: &photocraft_engine::prefs::Performance) -> (GpuBackend, RenderingMode) {
    (performance.gpu_backend, performance.effective_rendering_mode())
}

/// Preferences › Performance › Graphics Adapter, read before the window opens; empty (automatic)
/// when none is chosen.
pub fn gpu_adapter(performance: &photocraft_engine::prefs::Performance) -> String {
    performance.gpu_adapter.chars().take(256).collect()
}

#[cfg(test)]
mod tests;
