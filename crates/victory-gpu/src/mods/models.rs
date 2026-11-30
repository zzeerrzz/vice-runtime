//! The title's model registry (v1.0.2.1), read at run time: every model the
//! game knows by its 64-bit hash, and the vehicles among them.
//!
//! **The registry.** `FUN_1400bf810(hash, &index, 0)` finds a model by hash in
//! inline buckets at RVA `0x76d5cd8` (`0x58` bytes each, their count at
//! `0x76d5cd4`): a bucket holds its entry count (+4), its 64-bit hashes (+8)
//! and its model indices (+0x18). `FUN_144e929d0(index)` reads the model's
//! info from the slots at `0x76d5c98` (stride `0x76d5ca0`) if the index's bit
//! is set in the bitmap at `0x76d5cc0`. A model's info holds its hash (+0x60)
//! and its kind (+0x99 & 7: 5 vehicle, 6 ped, as `IS_MODEL_A_VEHICLE` and
//! `IS_MODEL_A_PED` read it); a vehicle's, its class (+0x3da & 0x1f, as the
//! scripts' class command reads it) and the hash of its display name's text
//! label (+0x118). Only read here, through copies that cannot fault.
//!
//! Written to `VICTORY_MODS_MODELS_FILE` (default `victory-vehicle-models.txt`)
//! by F7's first press, or `VICTORY_MODS_MODELS=<seconds>` after the first
//! update; F7 then steps through the vehicles, and F6 makes the current one.

use std::io::Write as _;
use std::sync::atomic::Ordering;

use super::BASE;
use super::trace::{read, text_at};

const BUCKET_COUNT: u64 = 0x76d_5cd4;
const BUCKETS: u64 = 0x76d_5cd8;
const BUCKET_SIZE: u64 = 0x58;
const SLOTS: u64 = 0x76d_5c98;
const SLOT_STRIDE: u64 = 0x76d_5ca0;
const VALID: u64 = 0x76d_5cc0;
const NO_INDEX: u32 = 0x3f_ffff;

pub(super) const VEHICLE: u8 = 5;
pub(super) const PED: u8 = 6;

/// One model of the registry.
#[derive(Clone)]
pub(super) struct Model {
    pub hash: u64,
    pub index: u32,
    pub info: u64,
    pub kind: u8,
    /// Vehicles only: class (+0x3da) and the display name's label hash (+0x118).
    pub class: u8,
    pub label: u32,
    /// Vehicles only: the make's text label (+0x11C, viper `vehicle_model::MAKE_LABEL`).
    pub make: u32,
    /// Vehicles only: printable texts found in the info (offset, text; `*` when through a pointer).
    pub texts: Vec<(u16, String)>,
}

fn u32_at(at: u64) -> Option<u32> {
    read::<4>(at).map(u32::from_le_bytes)
}

fn u64_at(at: u64) -> Option<u64> {
    read::<8>(at).map(u64::from_le_bytes)
}

/// What the last [`all`] passed over: buckets (as the registry gives their
/// count), entries, entries without an index, with their valid bit clear,
/// and with no info.
static CENSUS: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];

/// Every registered model, from the registry's hash buckets.
pub(super) fn all() -> Vec<Model> {
    let base = BASE.load(Ordering::Acquire) as u64;
    let mut out = Vec::new();
    let (Some(buckets), Some(slots), Some(stride), Some(valid)) =
        (u32_at(base + BUCKET_COUNT), u64_at(base + SLOTS), u32_at(base + SLOT_STRIDE), u64_at(base + VALID))
    else {
        return out;
    };
    if slots == 0 || stride == 0 || valid == 0 {
        return out;
    }
    let mut census = [u64::from(buckets), 0, 0, 0, 0];
    // The registry's own bucket count (v1.0.2.1: 10,007); the cap is only a bound against a bad
    // read. At 4,096 the 5,911 buckets past it, most of the vehicles among them, went unread.
    for b in 0..u64::from(buckets.min(1 << 16)) {
        let bucket = base + BUCKETS + b * BUCKET_SIZE;
        let (Some(count), Some(hashes), Some(indices)) = (u32_at(bucket + 4), u64_at(bucket + 8), u64_at(bucket + 0x18)) else {
            continue;
        };
        for k in 0..u64::from(count.min(1 << 20)) {
            let (Some(hash), Some(index)) = (u64_at(hashes + 8 * k), u32_at(indices + 4 * k)) else { break };
            census[1] += 1;
            let index = index & NO_INDEX;
            if index == NO_INDEX {
                census[2] += 1;
                continue;
            }
            let Some([bits]) = read::<1>(valid + u64::from(index >> 3)) else { continue };
            if bits >> (index & 7) & 1 == 0 {
                census[3] += 1;
                continue;
            }
            let Some(info) = u64_at(slots + u64::from(index) * u64::from(stride)).filter(|&i| i != 0) else {
                census[4] += 1;
                continue;
            };
            let kind = read::<1>(info + 0x99).map_or(0, |[k]| k & 7);
            let mut model = Model { hash, index, info, kind, class: 0, label: 0, make: 0, texts: Vec::new() };
            if kind == VEHICLE {
                model.class = read::<1>(info + 0x3da).map_or(0, |[c]| c & 0x1f);
                model.label = u32_at(info + 0x118).unwrap_or(0);
                model.make = u32_at(info + 0x11c).unwrap_or(0);
                model.texts = texts(info);
            }
            out.push(model);
        }
    }
    for (c, n) in CENSUS.iter().zip(census) {
        c.store(n, Ordering::Relaxed);
    }
    out
}

/// Printable runs of at least four characters in the first 0x400 bytes of an
/// info, and texts its first 0x200 bytes point to (at most eight).
fn texts(info: u64) -> Vec<(u16, String)> {
    let mut found = Vec::new();
    let Some(bytes) = read::<0x400>(info) else { return found };
    let printable = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' ' | b'.');
    let mut start = None;
    for (i, &b) in bytes.iter().enumerate() {
        match (printable(b), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= 4 && b == 0 {
                    found.push((s as u16, String::from_utf8_lossy(&bytes[s..i]).into_owned()));
                }
                start = None;
            }
            _ => {}
        }
    }
    for (i, chunk) in bytes[..0x200].chunks_exact(8).enumerate() {
        let p = u64::from_le_bytes(chunk.try_into().unwrap());
        if let Some(words) = text_at(p) {
            let text: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take_while(|&b| b != 0).collect();
            if text.len() >= 3 {
                found.push(((i * 8) as u16, format!("*{}", String::from_utf8_lossy(&text))));
            }
        }
    }
    found.truncate(8);
    found
}

/// Writes the vehicles (and counts of the rest) to the models file; returns the vehicles.
pub(super) fn dump() -> Vec<Model> {
    let models = all();
    let vehicles: Vec<Model> = models.iter().filter(|m| m.kind == VEHICLE).cloned().collect();
    let peds = models.iter().filter(|m| m.kind == PED).count();
    let path = std::env::var_os("VICTORY_MODS_MODELS_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "victory-vehicle-models.txt".into());
    if let Ok(mut out) = std::fs::File::create(&path) {
        let _ = writeln!(
            out,
            "# {} models, {} vehicles, {} peds; vehicle lines: hash64 index class label(+0x118) make(+0x11c) hash-check texts(offset:text)",
            models.len(),
            vehicles.len(),
            peds
        );
        let [buckets, entries, no_index, not_valid, no_info] = CENSUS.each_ref().map(|c| c.load(Ordering::Relaxed));
        let _ = writeln!(
            out,
            "# registry: {buckets} buckets (read up to 65536), {entries} entries; passed over: {no_index} without an index, {not_valid} not valid (not loaded?), {no_info} without info"
        );
        for m in &vehicles {
            let check = u64_at(m.info + 0x60).map_or("?", |h| if h == m.hash { "ok" } else { "differs" });
            let texts: Vec<String> = m.texts.iter().map(|(o, t)| format!("{o:#x}:{t}")).collect();
            let _ = writeln!(out, "{:#018x} {} {} {:#010x} {:#010x} {} {}", m.hash, m.index, m.class, m.label, m.make, check, texts.join(" | "));
        }
    }
    tracing::info!(file = %path.display(), models = models.len(), vehicles = vehicles.len(), peds, "mods: models written");
    vehicles
}
