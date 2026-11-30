//! Recovery > Progress: finds the script words that change when the story moves on.
//!
//! The story's progress lives in the scripts, not in the title's C++ (`docs`:
//! `2026-11-29-recovery-progression.md` on Kaxus). The running script threads are in the
//! open-addressed map the loader `0x141c18340` keeps: entries at `*(u64*)0x1498c1848`,
//! capacity `*(u32*)0x1498c1840`, 16 bytes each (thread id `u32`, then the thread); a thread
//! keeps its module (the program resource) at +0x270 and its id at +0x348. A module's
//! `+0xf0` segment turned out to be constants (a first run: 18 modules, 6.4 MB, not one slot
//! changed in 10 s), so this copies each thread's own structure and what the pointers in it
//! lead to, where the scripts' variables are expected to live.
//!
//! "Take Baseline" copies all that; 3 s later it copies it again and marks the 8-byte slots
//! that changed meanwhile as noise (timers, positions). "Compare to Baseline", after a step
//! of the story, writes the slots that changed and are not noise to
//! `VICTORY_MODS_PROGRESS_FILE` with its number (`victory-progress-diff-1.txt`, `-2`...), then
//! takes the present as its new baseline and counts what it wrote as noise: compares made while
//! standing still take the rest of the noise out, and the one made right after the step keeps
//! little more than the step. Everything is read
//! through [`read`] (copies that cannot fault); nothing is written to the game. At most
//! [`TOTAL_MAX`] bytes are copied, so the script thread is held a fraction of a second.

use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::BASE;
use super::trace::read;

const THREAD_MAP: usize = 0x98c_1848;
const THREAD_MAP_CAPACITY: usize = 0x98c_1840;
const THREAD_MODULE: u64 = 0x270;
const THREAD_ID: u64 = 0x348;
/// The thread structure copied (its fields reach +0x350 at least).
const THREAD_SIZE: u64 = 0x400;
const MODULE_DATA: u64 = 0xf0;
const MODULE_CODE: u64 = 0xe8;
/// A module's resource, code and constants included (its code starts at +0x180).
const MODULE_SPAN: u64 = 0x20_0000;
/// The title's image, kept out of the pointers followed.
const IMAGE_SIZE: u64 = 0xb10_0000;
/// Bytes copied where a thread's pointer leads, and how many pointers of a thread are followed.
const POINTEE_SIZE: u64 = 0x4000;
const POINTEES_MAX: usize = 48;
/// All regions together, at most (the baseline is kept in memory).
const TOTAL_MAX: usize = 64 << 20;
const NOISE_AFTER: Duration = Duration::from_secs(3);
const LINES_MAX: usize = 20_000;

struct Region {
    /// What it is: "thread <id> (<at>)" or "thread <id> +<offset> ->".
    label: String,
    at: u64,
    bytes: Vec<u8>,
}

struct Baseline {
    regions: Vec<Region>,
    /// Per region, one flag per 8-byte slot: changed while nothing was played.
    noise: Vec<Vec<bool>>,
    noise_due: Option<Instant>,
    taken_frame: u64,
    /// Compares made since the baseline; each one numbers its file.
    compares: u32,
}

static BASELINE: Mutex<Option<Baseline>> = Mutex::new(None);

fn u64_at(at: u64) -> Option<u64> {
    read::<8>(at).map(u64::from_le_bytes)
}

fn u32_at(at: u64) -> Option<u32> {
    read::<4>(at).map(u32::from_le_bytes)
}

/// A module looks real if its code and data pointers can be read.
fn plausible(module: u64) -> bool {
    let (Some(code), Some(data)) = (u64_at(module + MODULE_CODE), u64_at(module + MODULE_DATA))
    else {
        return false;
    };
    code != 0 && data != 0 && read::<8>(code).is_some() && read::<8>(data).is_some()
}

/// Copies `len` bytes at `at`, page by page, stopping at the first page that cannot be read.
fn copy(at: u64, len: u64) -> Vec<u8> {
    const PAGE: u64 = 0x1000;
    let mut out = Vec::with_capacity(len as usize);
    let mut done = 0u64;
    while done < len {
        // A piece never crosses a page boundary, so a readable start page is all it needs.
        let room = (PAGE - (at + done) % PAGE).min(len - done);
        let Some(page) = read::<0x1000>((at + done) & !(PAGE - 1)) else {
            break;
        };
        let from = ((at + done) % PAGE) as usize;
        out.extend_from_slice(&page[from..from + room as usize]);
        done += room;
    }
    out
}

fn current_thread() -> Option<(u64, u32)> {
    let tls: u64;
    // SAFETY: reads the thread's TLS array pointer from the TEB.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) tls, options(nostack, readonly, preserves_flags))
    };
    let block = u64_at(tls)?;
    let vm = u64_at(block + 0x1478)?;
    let thread = u64_at(vm + 8)?;
    Some((thread, u32_at(thread + THREAD_ID)?))
}

/// The running threads, (thread, id): the current one, then the loader's map.
fn threads() -> Vec<(u64, u32)> {
    let base = BASE.load(Ordering::Acquire) as u64;
    let mut out: Vec<(u64, u32)> = current_thread().into_iter().collect();
    let (Some(entries), Some(capacity)) = (
        u64_at(base + THREAD_MAP as u64),
        u32_at(base + THREAD_MAP_CAPACITY as u64),
    ) else {
        tracing::warn!("mods progress: thread map not readable");
        return out;
    };
    for i in 0..capacity.min(4096) as u64 {
        let (Some(id), Some(thread)) = (u32_at(entries + i * 16), u64_at(entries + i * 16 + 8))
        else {
            continue;
        };
        if id != 0 && u32_at(thread + THREAD_ID) == Some(id) && !out.iter().any(|t| t.0 == thread) {
            out.push((thread, id));
        }
    }
    out
}

/// Each thread's structure and what its pointers lead to (not the image, not the modules).
fn regions() -> Vec<Region> {
    let base = BASE.load(Ordering::Acquire) as u64;
    let image = base..base + IMAGE_SIZE;
    let threads = threads();
    let mut modules: Vec<u64> = Vec::new();
    for &(thread, _) in &threads {
        if let Some(m) = u64_at(thread + THREAD_MODULE)
            && plausible(m)
            && !modules.contains(&m)
        {
            modules.push(m);
        }
    }
    let in_module = |p: u64| modules.iter().any(|&m| (m..m + MODULE_SPAN).contains(&p));
    let mut out: Vec<Region> = Vec::new();
    let mut total = 0usize;
    let mut full = false;
    'threads: for &(thread, id) in &threads {
        let Some(own) = read::<{ THREAD_SIZE as usize }>(thread) else {
            continue;
        };
        let mut wanted = vec![(format!("thread {id:#x} ({thread:#x})"), thread, THREAD_SIZE)];
        for (k, c) in own.chunks_exact(8).enumerate() {
            let p = u64::from_le_bytes(c.try_into().unwrap());
            if p < 0x10000 || p & 7 != 0 || image.contains(&p) || in_module(p) {
                continue;
            }
            if (thread..thread + THREAD_SIZE).contains(&p) || read::<8>(p).is_none() {
                continue;
            }
            wanted.push((format!("thread {id:#x} +{:#x} ->", k * 8), p, POINTEE_SIZE));
            if wanted.len() > POINTEES_MAX {
                break;
            }
        }
        for (label, at, len) in wanted {
            if out
                .iter()
                .any(|r| (r.at..r.at + r.bytes.len() as u64).contains(&at))
            {
                continue;
            }
            if total + len as usize > TOTAL_MAX {
                full = true;
                break 'threads;
            }
            let bytes = copy(at, len);
            total += bytes.len();
            if !bytes.is_empty() {
                out.push(Region { label, at, bytes });
            }
        }
    }
    if full {
        tracing::warn!(
            regions = out.len(),
            "mods progress: size limit reached, later threads left out"
        );
    }
    tracing::info!(
        threads = threads.len(),
        modules = modules.len(),
        regions = out.len(),
        "mods progress: threads found"
    );
    out
}

fn slots(bytes: &[u8]) -> impl Iterator<Item = u64> + '_ {
    bytes
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
}

/// Recovery > Progress > Take Baseline.
pub(super) fn take_baseline(frame: u64) {
    let regions = regions();
    let total: usize = regions.iter().map(|r| r.bytes.len()).sum();
    tracing::info!(
        regions = regions.len(),
        bytes = total,
        "mods progress: baseline taken, noise pass in 3 s (stand still)"
    );
    let noise = regions
        .iter()
        .map(|r| vec![false; r.bytes.len() / 8])
        .collect();
    *BASELINE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Baseline {
        regions,
        noise,
        noise_due: Some(Instant::now() + NOISE_AFTER),
        taken_frame: frame,
        compares: 0,
    });
}

/// Called every frame: the noise pass, once, 3 s after the baseline.
pub(super) fn tick(_frame: u64) {
    let mut guard = BASELINE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = guard.as_mut() else { return };
    if b.noise_due.is_none_or(|due| Instant::now() < due) {
        return;
    }
    b.noise_due = None;
    let mut marked = 0usize;
    for (r, noise) in b.regions.iter().zip(b.noise.iter_mut()) {
        let now = copy(r.at, r.bytes.len() as u64);
        for (i, (old, new)) in slots(&r.bytes).zip(slots(&now)).enumerate() {
            if old != new && !noise[i] {
                noise[i] = true;
                marked += 1;
            }
        }
    }
    tracing::info!(
        slots = marked,
        "mods progress: noise pass done, play the step now"
    );
}

/// Recovery > Progress > Compare to Baseline: writes the slots that moved since the baseline.
pub(super) fn compare(frame: u64) {
    let mut guard = BASELINE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = guard.as_mut() else {
        tracing::warn!("mods progress: no baseline yet");
        return;
    };
    if b.noise_due.is_some() {
        tracing::warn!(
            "mods progress: noise pass not done yet (3 s after the baseline): compare again"
        );
        return;
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Kaxus progress diff: baseline at frame {}, compared at frame {frame}; base {:#x}\n# region, offset, baseline -> now (8-byte slots, noise removed)",
        b.taken_frame,
        BASE.load(Ordering::Relaxed)
    );
    let mut changed = 0usize;
    let mut lines = 0usize;
    let mut noisy = 0usize;
    b.compares += 1;
    let number = b.compares;
    for (index, (r, noise)) in b.regions.iter_mut().zip(b.noise.iter_mut()).enumerate() {
        noisy += noise.iter().filter(|&&n| n).count();
        let now = copy(r.at, r.bytes.len() as u64);
        let mut first = true;
        for (i, (old, new)) in slots(&r.bytes).zip(slots(&now)).enumerate() {
            if old == new || noise[i] {
                continue;
            }
            changed += 1;
            // Rolling: what moved now is left out of the next compare.
            noise[i] = true;
            if first {
                let _ = writeln!(
                    out,
                    "[{index}] {} at {:#x} len {:#x}",
                    r.label,
                    r.at,
                    r.bytes.len()
                );
                first = false;
            }
            if lines < LINES_MAX {
                let _ = writeln!(out, "  +{:#07x}: {old:#018x} -> {new:#018x}", i * 8);
                lines += 1;
            }
        }
        r.bytes = now;
    }
    let _ = writeln!(
        out,
        "\n# {changed} slots changed, {noisy} noise slots left out\n\n# regions"
    );
    for (index, r) in b.regions.iter().enumerate() {
        let _ = writeln!(
            out,
            "[{index}] {} at {:#x} len {:#x}",
            r.label,
            r.at,
            r.bytes.len()
        );
    }
    let path = std::env::var_os("VICTORY_MODS_PROGRESS_FILE")
        .unwrap_or_else(|| "victory-progress-diff.txt".into());
    // victory-progress-diff.txt -> victory-progress-diff-1.txt, -2.txt...
    let path = {
        let p = std::path::Path::new(&path);
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("victory-progress-diff");
        p.with_file_name(format!("{stem}-{number}.txt"))
    };
    match std::fs::write(&path, out) {
        Ok(()) => {
            tracing::info!(changed, noisy, file = ?path, "mods progress: compared to the baseline")
        }
        Err(e) => tracing::warn!(error = %e, file = ?path, "mods progress: diff not written"),
    }
}
