//! Process-wide memory admission and adaptive tile residency. Native measurements are safe
//! `sysinfo` calls; web clients retain their explicit MB limit without filesystem assumptions.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

pub mod system;

const MIB: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub process_resident_bytes: u64,
    /// Address-space/virtual usage; this is not a portable measure of committed memory.
    pub process_virtual_bytes: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// None keeps the pre-streaming absolute MB setting.
    pub percent: Option<u8>,
    pub absolute_bytes: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self { percent: None, absolute_bytes: 8 << 30 }
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Budgets {
    pub process_ceiling_bytes: u64,
    pub effective_process_bytes: u64,
    pub tile_bytes: u64,
    pub transient_bytes: u64,
}

/// The largest share of the reachable memory ([`reachable_memory`]) the process may take, in percent; the rest stays
/// for the system.
pub const MAX_PROCESS_PERCENT: u8 = 95;

/// Other applications and untiled buffers count against the same ceiling. Keep both system
/// headroom and a working reserve; virtual address-space size is deliberately not treated as RSS.
pub fn budgets(policy: Policy, sample: Snapshot, resident_tiles: u64) -> Budgets {
    let ceiling = match (policy.percent, sample.total_bytes) {
        (Some(p), total) if total > 0 => total / 100 * u64::from(p.clamp(1, MAX_PROCESS_PERCENT)),
        _ => policy.absolute_bytes,
    }
    .max(MIB);
    let headroom = (sample.total_bytes / 20).max(256 * MIB);
    let effective = if sample.total_bytes == 0 {
        ceiling
    } else {
        ceiling.min(sample.process_resident_bytes.saturating_add(sample.available_bytes).saturating_sub(headroom))
    }
    .max(MIB);
    let transient = (effective / 8).clamp(MIB, 2 << 30);
    let other = sample.process_resident_bytes.saturating_sub(resident_tiles);
    let tiles = effective.saturating_sub(other).saturating_sub(transient).max(MIB);
    Budgets { process_ceiling_bytes: ceiling, effective_process_bytes: effective, tile_bytes: tiles, transient_bytes: transient }
}

/// The memory a process can reach on a machine with `installed` bytes: its memory cgroup's limit
/// where that is lower. Under a cgroup tighter than the host, the installed memory is the wrong
/// base for a share: 5% of a 64 GiB host is more than a 1.5 GiB container can use, which left a
/// 1 MiB budget that refused a filter on a 200x200 image (#18045). Without a readable finite
/// cgroup limit it is the installed memory.
pub fn reachable_total(installed: u64, cgroup_limit: Option<u64>) -> u64 {
    cgroup_limit.map_or(installed, |limit| installed.min(limit))
}

/// The process's memory cgroup limit as last read; 0 before the first read, `u64::MAX` for none.
static CGROUP_LIMIT: AtomicU64 = AtomicU64::new(0);

fn remember_cgroup_limit(memory: &system::SystemMemory) -> u64 {
    // At least 1: a total of 0 means unknown memory.
    let limit = memory.cgroup_limit.unwrap_or(u64::MAX).max(1);
    CGROUP_LIMIT.store(limit, Ordering::Relaxed);
    limit
}

/// [`reachable_total`] of this process on a machine with `installed` bytes: the one total every
/// share of memory is taken of, here ([`budgets`]) and in Preferences › Performance › Memory Usage
/// with the limits it sets. Cheap to ask: the cgroup is read on the first call and then by each
/// [`measure`], so a limit changed while the process runs is followed.
pub fn reachable_memory(installed: u64) -> u64 {
    let limit = match CGROUP_LIMIT.load(Ordering::Relaxed) {
        0 => remember_cgroup_limit(&system::current()),
        limit => limit,
    };
    reachable_total(installed, Some(limit))
}

static POLICY: Mutex<Policy> = Mutex::new(Policy { percent: None, absolute_bytes: 8 << 30 });
static CURRENT: Mutex<(Snapshot, Budgets)> = Mutex::new((
    Snapshot { total_bytes: 0, available_bytes: 0, process_resident_bytes: 0, process_virtual_bytes: 0 },
    Budgets { process_ceiling_bytes: 8 << 30, effective_process_bytes: 8 << 30, tile_bytes: 7 << 30, transient_bytes: 1 << 30 },
));
static RESERVED: AtomicU64 = AtomicU64::new(0);
static CONFIGURATION: AtomicU64 = AtomicU64::new(0);

pub fn configuration_generation() -> u64 {
    CONFIGURATION.load(Ordering::Relaxed)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn measure() -> Snapshot {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    static SYSTEM: OnceLock<Mutex<Option<System>>> = OnceLock::new();
    let mut guard = SYSTEM.get_or_init(|| Mutex::new(System::new().ok())).lock().unwrap_or_else(PoisonError::into_inner);
    // No provider: an unknown total keeps the configured ceiling (see [`budgets`]).
    let Some(s) = guard.as_mut() else { return Snapshot::default() };
    s.refresh_memory();
    let pid = Pid::from_u32(std::process::id());
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory());
    // The shared detector bounds host memory by the process's cgroup and, on macOS, counts only
    // reclaimable pages. A constraint it could not read leaves sysinfo's host figure here.
    let memory = system::current();
    remember_cgroup_limit(&memory);
    let available = match memory {
        system::SystemMemory { available_ram: Some(ram), constraint_unreadable: false, .. } => ram,
        _ => s.available_memory(),
    };
    let resident = s.process(pid).map_or(0, |p| p.memory());
    Snapshot {
        total_bytes: reachable_memory(s.total_memory()),
        available_bytes: available,
        process_resident_bytes: resident,
        process_virtual_bytes: s.process(pid).map_or(0, |p| p.virtual_memory()),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn measure() -> Snapshot {
    Snapshot::default()
}

pub fn refresh() -> Budgets {
    let sample = measure();
    let heap = heap_bytes();
    *SAMPLED.lock().unwrap_or_else(PoisonError::into_inner) = (sample, heap);
    apply(sample)
}

/// [`refresh`] without measuring the system again: the last measurement, moved by how much the
/// process's heap grew or shrank since (exact and cheap with the application's counting
/// allocator, see [`set_heap_counter`]; without one this only recomputes). The residency worker
/// calls it every tick, so the tile budget follows a large buffer within about 100 ms instead of
/// the next measurement two seconds later, and tiles move to the scratch disk before the system
/// runs out.
pub fn refresh_fast() -> Budgets {
    let (sample, heap0) = *SAMPLED.lock().unwrap_or_else(PoisonError::into_inner);
    apply(live(sample, heap0, heap_bytes()))
}

/// `sample` moved by the heap's change since it was taken (`heap0` then, `heap` now).
fn live(mut sample: Snapshot, heap0: Option<u64>, heap: Option<u64>) -> Snapshot {
    if let (Some(then), Some(now)) = (heap0, heap) {
        if now >= then {
            sample.process_resident_bytes = sample.process_resident_bytes.saturating_add(now - then);
            sample.available_bytes = sample.available_bytes.saturating_sub(now - then);
        } else {
            sample.process_resident_bytes = sample.process_resident_bytes.saturating_sub(then - now);
            sample.available_bytes = sample.available_bytes.saturating_add(then - now);
        }
    }
    sample
}

fn apply(sample: Snapshot) -> Budgets {
    let policy = *POLICY.lock().unwrap_or_else(PoisonError::into_inner);
    let b = budgets(policy, sample, crate::spill::stats().resident_bytes as u64);
    *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = (sample, b);
    // The test override remains fixed even when process pressure changes.
    let tiles = std::env::var("PHOTOCRAFT_TILE_BUDGET_MB").ok().and_then(|s| s.parse::<u64>().ok()).map_or(b.tile_bytes, |mb| mb.saturating_mul(MIB));
    // A buffer making room ([`make_room`]) keeps its lower target until it has its room: the
    // residency worker's refresh in between set the budget back, and the tiles it had to move
    // stayed. The lock is held through the publication, as in `Admission::set`: a target read
    // before a buffer's lower one was added can't be published after it.
    let admissions = ADMISSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let tiles = admissions.iter().fold(tiles, |t, &a| t.min(a));
    crate::spill::set_budget(usize::try_from(tiles).unwrap_or(usize::MAX));
    drop(admissions);
    b
}

/// The tile targets of the buffers making room now ([`make_room`]): the budget stays at or below
/// the lowest while they do.
static ADMISSIONS: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// One buffer's tile target in [`ADMISSIONS`], taken out when it is dropped.
struct Admission(Option<u64>);

impl Admission {
    /// Sets this buffer's target to `target` and applies it.
    fn set(&mut self, target: u64) {
        let mut all = ADMISSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = self.0.and_then(|old| all.iter().position(|&t| t == old)) {
            all.swap_remove(old);
        }
        all.push(target);
        self.0 = Some(target);
        let lowest = all.iter().copied().min().unwrap_or(target);
        crate::spill::set_budget(usize::try_from(lowest).unwrap_or(usize::MAX).max(1));
        drop(all);
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        let mut all = ADMISSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = self.0.and_then(|t| all.iter().position(|&a| a == t)) {
            all.swap_remove(i);
        }
    }
}

/// The last system measurement and the heap bytes when it was taken.
static SAMPLED: Mutex<(Snapshot, Option<u64>)> =
    Mutex::new((Snapshot { total_bytes: 0, available_bytes: 0, process_resident_bytes: 0, process_virtual_bytes: 0 }, None));

/// The application's live heap count (its counting global allocator), when it installed one.
static HEAP: std::sync::OnceLock<fn() -> u64> = std::sync::OnceLock::new();

/// Install the application's live heap count: every byte the process allocates from Rust code,
/// whoever allocates it. The memory budget then follows buffers outside the tile store as they
/// are allocated (see [`refresh_fast`] and [`make_room`]). Only the first call counts.
pub fn set_heap_counter(counter: fn() -> u64) {
    let _ = HEAP.set(counter);
}

/// The process's live heap bytes, when the application counts them.
pub fn heap_bytes() -> Option<u64> {
    HEAP.get().map(|count| count())
}

/// Make room for a buffer of `bytes` about to be allocated outside the tile store: tiles in
/// memory move to the scratch disk first, as many as it takes. `Err` ("not enough memory") only
/// when that can't make enough room: the buffer is larger than the memory limit leaves for it,
/// or the tiles in the way can't move (the scratch disk is off, paused after a failure or full).
/// A buffer within the working-set allowance left (`transient_bytes` less what is reserved) is
/// never refused, as [`try_reserve_operation`] never refuses one: tiles still move for it first.
pub fn make_room(bytes: u64) -> Result<(), String> {
    let floor = |b: &Budgets, reserved: u64| bytes <= b.transient_bytes.saturating_sub(reserved);
    let refused = |b: &Budgets, reserved: u64, why: &str| {
        if floor(b, reserved) { Ok(()) } else { Err(format!("not enough memory for {} MB ({why})", bytes.div_ceil(MIB))) }
    };
    let mut admission = Admission(None);
    let mut moved = false;
    // Each pass moves a bounded number of tiles; a few passes cover several gigabytes. A pass that
    // moved nothing doesn't end it: a sweep over recently used tiles only marks them, and the next
    // moves them. Sixteen passes bound it when every tile is in use.
    for _ in 0..16 {
        // Without the application's heap count the last measurement doesn't move as tiles leave:
        // measure again.
        let b = if heap_bytes().is_some() { refresh_fast() } else { refresh() };
        let (sample, _, reserved) = stats();
        let tiles = crate::spill::stats().resident_bytes as u64;
        let used = sample.process_resident_bytes.saturating_add(reserved);
        let free = b.effective_process_bytes.saturating_sub(used);
        if bytes <= free || sample.total_bytes == 0 {
            return Ok(());
        }
        // Every tile in memory moved out still wouldn't leave enough.
        if bytes > free.saturating_add(tiles) {
            return refused(&b, reserved, "the memory limit, after moving every image tile to the scratch disk");
        }
        if !crate::spill::enabled() {
            return refused(&b, reserved, "no scratch disk to move image tiles to");
        }
        if crate::spill::paused() {
            return refused(&b, reserved, "the scratch disk is full or failing");
        }
        admission.set(tiles.saturating_sub(bytes - free).max(1));
        crate::spill::maintain_budget();
        moved |= (crate::spill::stats().resident_bytes as u64) < tiles;
    }
    // The last pass may have made the room: measure once more.
    let b = if heap_bytes().is_some() { refresh_fast() } else { refresh() };
    let (sample, _, reserved) = stats();
    if bytes <= b.effective_process_bytes.saturating_sub(sample.process_resident_bytes.saturating_add(reserved)) {
        return Ok(());
    }
    refused(&b, reserved, if moved { "the scratch disk couldn't take the image tiles fast enough" } else { "no image tile could move to the scratch disk" })
}

pub fn configure(policy: Policy) -> Budgets {
    *POLICY.lock().unwrap_or_else(PoisonError::into_inner) = policy;
    CONFIGURATION.fetch_add(1, Ordering::Relaxed);
    refresh()
}

pub fn stats() -> (Snapshot, Budgets, u64) {
    let (s, b) = *CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    (s, b, RESERVED.load(Ordering::Relaxed))
}

/// A bounded temporary working set. Callers retain the guard until the allocation is released.
pub struct Reservation(u64);

pub fn try_reserve(bytes: u64) -> Result<Reservation, String> {
    let (_, b, _) = stats();
    RESERVED
        .try_update(Ordering::AcqRel, Ordering::Relaxed, |n| n.checked_add(bytes).filter(|next| *next <= b.transient_bytes))
        .map_err(|_| "not enough working memory; reduce the operation or wait for other jobs".to_string())?;
    Ok(Reservation(bytes))
}

/// Admit a legacy operation that needs a whole buffer, including concurrent working sets and
/// the current process RSS. Streaming workers keep the smaller [`try_reserve`] allowance.
/// This deliberately refuses work before an allocation rather than relying on OS paging.
pub fn try_reserve_operation(bytes: u64) -> Result<Reservation, String> {
    let b = refresh();
    let (sample, _, _) = stats();
    // Resident tiles are evictable when spilling is on, so only the untiled part of RSS is
    // charged. The transient allowance is always admissible: it is what the budget reserves
    // for working sets, so normal-sized operations are never refused by a high RSS sample.
    let evictable = if crate::spill::enabled() { crate::spill::stats().resident_bytes as u64 } else { 0 };
    let untiled = sample.process_resident_bytes.saturating_sub(evictable);
    let available = if sample.total_bytes == 0 { b.transient_bytes } else { b.effective_process_bytes.saturating_sub(untiled).max(b.transient_bytes) };
    let refused = || "not enough working memory for this operation; reduce its region or use a streaming format".to_string();
    if bytes > available {
        return Err(refused());
    }
    // It fits on its own: wait (bounded) for concurrent operations to return their working
    // sets instead of failing an operation that only overlapped another one.
    let wait = Wait::new();
    loop {
        if RESERVED.try_update(Ordering::AcqRel, Ordering::Relaxed, |n| n.checked_add(bytes).filter(|next| *next <= available)).is_ok() {
            return Ok(Reservation(bytes));
        }
        if !wait.for_release() {
            return Err(refused());
        }
    }
}

/// How long [`try_reserve_operation`] waits for a working set to be returned. WebAssembly has one
/// thread, so nothing can be returned meanwhile and it tries once.
struct Wait {
    #[cfg(not(target_arch = "wasm32"))]
    deadline: std::time::Instant,
}

impl Wait {
    fn new() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        }
    }

    /// Sleeps until a reservation is released or a slice ends; false once the deadline has passed.
    #[cfg(not(target_arch = "wasm32"))]
    fn for_release(&self) -> bool {
        let now = std::time::Instant::now();
        if now >= self.deadline {
            return false;
        }
        let guard = RELEASED.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Re-checked after the wake-up; a missed notification costs at most this slice.
        let slice = self.deadline.saturating_duration_since(now).min(std::time::Duration::from_millis(50));
        drop(RELEASED.1.wait_timeout(guard, slice).unwrap_or_else(PoisonError::into_inner));
        true
    }

    #[cfg(target_arch = "wasm32")]
    fn for_release(&self) -> bool {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
static RELEASED: (Mutex<()>, std::sync::Condvar) = (Mutex::new(()), std::sync::Condvar::new());

impl Drop for Reservation {
    fn drop(&mut self) {
        RESERVED.fetch_sub(self.0, Ordering::AcqRel);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _guard = RELEASED.0.lock().unwrap_or_else(PoisonError::into_inner);
            RELEASED.1.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// `RESERVED` is process-wide, and `cargo test` runs this module's tests on threads of one
    /// process (nextest gives each test its own), so the tests that reserve take turns: one's
    /// reservation must not show up in another's before/after count.
    static RESERVING: Mutex<()> = Mutex::new(());
    fn reserving() -> std::sync::MutexGuard<'static, ()> {
        RESERVING.lock().unwrap_or_else(PoisonError::into_inner)
    }
    #[test]
    fn ceiling_includes_non_tile_memory_and_other_apps() {
        let s = Snapshot { total_bytes: 64 << 30, available_bytes: 10 << 30, process_resident_bytes: 20 << 30, process_virtual_bytes: 100 << 30 };
        let b = budgets(Policy { percent: Some(90), absolute_bytes: 8 << 30 }, s, 15 << 30);
        assert!(b.process_ceiling_bytes > 57 << 30);
        assert!(b.effective_process_bytes < 30 << 30);
        assert!(b.tile_bytes + (5 << 30) + b.transient_bytes <= b.effective_process_bytes);
    }
    /// #18045: a 1.5 GiB container on a 64 GiB host. Sizing the headroom from the host's total
    /// (3.2 GiB) left a 1 MiB budget, below what a filter needs on a 200x200 image.
    #[test]
    fn a_small_container_on_a_large_host_admits_a_small_filter() {
        let (host, available, resident) = (64u64 << 30, 1400 * MIB, 60 * MIB);
        // A filter's working set on a 200x200 RGBA image: three float result buffers.
        let filter = 200 * 200 * 4 * 4 * 3;
        for policy in [Policy::default(), Policy { percent: Some(70), absolute_bytes: 8 << 30 }] {
            let s = Snapshot {
                total_bytes: reachable_total(host, Some(resident + available)),
                available_bytes: available,
                process_resident_bytes: resident,
                process_virtual_bytes: 0,
            };
            let b = budgets(policy, s, 0);
            assert!(b.transient_bytes >= filter, "{policy:?}: {b:?}");
            assert!(b.effective_process_bytes <= resident + available, "never more than the cgroup allows: {b:?}");
        }
        // Without a cgroup the host's total still sizes the headroom.
        assert_eq!(reachable_total(host, None), host);
        assert_eq!(reachable_total(1 << 30, Some(4 << 30)), 1 << 30, "never above the host");
        assert_eq!(reachable_total(u64::MAX, Some(u64::MAX)), u64::MAX);
    }
    /// The CodeRabbit case on #18249: a 512 MiB container using 60 MiB on a 64 GiB host whose
    /// own `MemAvailable` (400 MiB) is below the container's remaining 452 MiB. The host's
    /// figure then supplies available RAM, but the container still caps what the process can
    /// reach, so the host's total must not size the headroom.
    #[test]
    fn a_container_under_host_memory_pressure_admits_a_small_filter() {
        let (host, host_available, cgroup_room, resident) = (64u64 << 30, 400 * MIB, 452 * MIB, 60 * MIB);
        let filter = 200 * 200 * 4 * 4 * 3;
        let s = Snapshot {
            total_bytes: reachable_total(host, Some(resident + cgroup_room)),
            available_bytes: host_available,
            process_resident_bytes: resident,
            process_virtual_bytes: 0,
        };
        let b = budgets(Policy::default(), s, 0);
        assert!(b.transient_bytes >= filter, "{b:?}");
        assert!(b.effective_process_bytes <= resident + host_available, "never more than the host has free: {b:?}");
    }
    #[test]
    fn a_live_sample_follows_the_heap() {
        let s = Snapshot { total_bytes: 32 << 30, available_bytes: 10 << 30, process_resident_bytes: 4 << 30, process_virtual_bytes: 0 };
        let grown = live(s, Some(1 << 30), Some(3 << 30));
        assert_eq!(grown.process_resident_bytes, 6 << 30);
        assert_eq!(grown.available_bytes, 8 << 30);
        let shrunk = live(s, Some(3 << 30), Some(1 << 30));
        assert_eq!(shrunk.process_resident_bytes, 2 << 30);
        assert_eq!(shrunk.available_bytes, 12 << 30);
        assert_eq!(live(s, None, Some(9 << 30)).process_resident_bytes, s.process_resident_bytes, "no count when it was taken");
    }
    #[test]
    fn room_beyond_every_tile_is_refused() {
        let _turn = reserving();
        refresh();
        assert!(make_room(u64::MAX / 2).is_err(), "more than the memory limit allows");
        assert!(make_room(0).is_ok());
    }
    #[test]
    fn old_absolute_setting_and_missing_measurements_work() {
        let b = budgets(Policy { percent: None, absolute_bytes: 512 * MIB }, Snapshot::default(), 0);
        assert_eq!(b.process_ceiling_bytes, 512 * MIB);
        assert_eq!(b.tile_bytes + b.transient_bytes, b.effective_process_bytes);
    }
    #[test]
    fn hostile_percent_and_pressure_do_not_overflow() {
        let b = budgets(Policy { percent: Some(255), absolute_bytes: u64::MAX }, Snapshot { total_bytes: u64::MAX, ..Snapshot::default() }, u64::MAX);
        assert!(b.process_ceiling_bytes < u64::MAX);
        assert_eq!(b.tile_bytes, MIB);
    }
    #[test]
    fn an_operation_that_fits_alone_waits_for_a_concurrent_one() {
        let _turn = reserving();
        let available = refresh().transient_bytes;
        let first = try_reserve_operation(available / 2 + 1).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(first);
        });
        let second = try_reserve_operation(available / 2 + 1);
        releaser.join().unwrap();
        assert!(second.is_ok(), "overlapping work is serialized, not refused");
        assert!(try_reserve_operation(u64::MAX).is_err(), "work that can never fit is refused at once");
    }
    #[test]
    fn reservations_are_bounded_and_returned() {
        let _turn = reserving();
        let before = stats().2;
        let r = try_reserve(1024).unwrap();
        assert_eq!(stats().2, before + 1024);
        assert!(try_reserve(u64::MAX).is_err());
        drop(r);
        assert_eq!(stats().2, before);
    }
}
