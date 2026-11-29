//! Where the title's script thread spends its time inside `CTheScripts`'s
//! update: `VICTORY_MODS_SAMPLE=<seconds>` starts, that long after the hook,
//! [`SECONDS`] of samples every [`EVERY`], written to
//! `VICTORY_MODS_SAMPLES` (default `victory-script-samples.txt`).
//!
//! A sample suspends the thread (only while it is in the update), reads its
//! registers and copies [`STACK`] bytes of its stack into buffers made
//! beforehand, and resumes it: nothing is allocated and no lock is taken while
//! it is suspended. Afterwards, the stack copy is read for return addresses
//! into the title's code (a call, direct `E8` or indirect `FF /2`, just before
//! them): chains of them give caller -> callee edges. The script interpreter
//! is the function whose indirect call sites reach the most distinct callees:
//! those callees are the script commands. Nothing of the title is written.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64, GetThreadContext, ReadProcessMemory,
    RtlLookupFunctionEntry,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION,
    THREAD_SUSPEND_RESUME,
};

use super::{BASE, IN_SCRIPTS, SCRIPT_THREAD, TEXT};

const SECONDS: u64 = 60;
const EVERY: Duration = Duration::from_millis(4);
const STACK: usize = 16 * 1024;
/// Return addresses kept per sample, innermost first.
const DEPTH: usize = 24;

#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// One sample: the instruction pointer and the return addresses found, as RVAs (0: none).
struct Sample {
    rip: usize,
    returns: [usize; DEPTH],
    count: usize,
}

pub(super) fn run(after: u64) {
    std::thread::sleep(Duration::from_secs(after));
    let base = BASE.load(Ordering::Acquire);
    let id = SCRIPT_THREAD.load(Ordering::Acquire);
    if base == 0 || id == 0 {
        tracing::warn!("mods sampler: no script thread seen yet, nothing sampled");
        return;
    }
    // SAFETY: a thread of this process, opened for suspend, context and query.
    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, id) };
    if thread.is_null() {
        tracing::warn!(id, "mods sampler: could not open the script thread");
        return;
    }
    let text = (base + TEXT.0)..(base + TEXT.1);
    let mut stack = vec![0u8; STACK];
    // SAFETY: zeroed is a valid CONTEXT.
    let mut context = Aligned(unsafe { std::mem::zeroed() });
    let mut samples: Vec<Sample> = Vec::with_capacity(16_000);
    let (mut tries, mut outside) = (0u64, 0u64);
    let started = Instant::now();
    tracing::info!(id, "mods sampler: sampling the script thread for {SECONDS} s");
    while started.elapsed() < Duration::from_secs(SECONDS) {
        std::thread::sleep(EVERY);
        if !IN_SCRIPTS.load(Ordering::Acquire) {
            outside += 1;
            continue;
        }
        tries += 1;
        let (mut rsp, mut rip, mut copied) = (0usize, 0usize, 0usize);
        // SAFETY: suspend, read the context and copy stack bytes into buffers made above, resume.
        // Nothing here allocates or takes a lock the suspended thread could hold.
        unsafe {
            if SuspendThread(thread) == u32::MAX {
                continue;
            }
            context.0.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;
            if GetThreadContext(thread, &mut context.0) != 0 {
                rsp = context.0.Rsp as usize;
                rip = context.0.Rip as usize;
                // The stack may end before STACK bytes: try smaller copies.
                for size in [STACK, STACK / 4, STACK / 16] {
                    let mut read = 0usize;
                    if ReadProcessMemory(GetCurrentProcess(), rsp as _, stack.as_mut_ptr().cast(), size, &mut read) != 0 {
                        copied = read;
                        break;
                    }
                }
            }
            ResumeThread(thread);
        }
        if rsp == 0 {
            continue;
        }
        let mut sample = Sample { rip: if text.contains(&rip) { rip - base } else { 0 }, returns: [0; DEPTH], count: 0 };
        for chunk in stack[..copied].chunks_exact(8) {
            let value = usize::from_le_bytes(chunk.try_into().unwrap());
            if text.contains(&value) && called_from(value).is_some() {
                sample.returns[sample.count] = value - base;
                sample.count += 1;
                if sample.count == DEPTH {
                    break;
                }
            }
        }
        samples.push(sample);
    }
    // SAFETY: the handle opened above.
    unsafe { windows_sys::Win32::Foundation::CloseHandle(thread) };
    write(base, &samples, tries, outside);
}

/// The kind of call just before a return address `at` in the title's code, if there is one.
fn called_from(at: usize) -> Option<bool> {
    // SAFETY: up to 7 bytes before an address inside the title's code section.
    let b = |back: usize| unsafe { *((at - back) as *const u8) };
    if b(5) == 0xE8 {
        return Some(false);
    }
    let modrm_call = |m: u8| m & 0x38 == 0x10;
    let indirect = (b(2) == 0xFF && modrm_call(b(1)) && b(1) >= 0xD0) // call reg
        || (b(3) == 0x41 && b(2) == 0xFF && (b(1) & 0xF8) == 0xD0) // call r8-r15
        || (b(2) == 0xFF && modrm_call(b(1)) && b(1) < 0x40) // call [reg]
        || (b(3) == 0xFF && modrm_call(b(2))) // call [reg+disp8] / [sib]
        || (b(4) == 0xFF && modrm_call(b(3))) // call [sib+disp8]
        || (b(6) == 0xFF && modrm_call(b(5))) // call [reg+disp32] / [rip+disp32]
        || (b(7) == 0xFF && modrm_call(b(6))); // call [sib+disp32]
    indirect.then_some(true)
}

/// The start of the function holding `rva`: its unwind entry, else (a leaf, no entry) the first
/// 16-byte boundary after a run of padding before it.
fn function_of(base: usize, rva: usize) -> usize {
    let mut image = 0u64;
    // SAFETY: a lookup in the title's registered unwind tables.
    let entry = unsafe { RtlLookupFunctionEntry((base + rva) as u64, &mut image, std::ptr::null_mut()) };
    if !entry.is_null() {
        // SAFETY: the entry the lookup returned.
        return unsafe { (*entry).BeginAddress } as usize;
    }
    let mut at = rva & !0xF;
    for _ in 0..256 {
        // SAFETY: bytes of the title's code section, before `rva`.
        let before = unsafe { *((base + at - 1) as *const u8) };
        if before == 0xCC || before == 0xC3 {
            return at;
        }
        at -= 16;
        if at < TEXT.0 {
            break;
        }
    }
    rva
}

fn write(base: usize, samples: &[Sample], tries: u64, outside: u64) {
    let path = std::env::var_os("VICTORY_MODS_SAMPLES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "victory-script-samples.txt".into());
    let mut functions: HashMap<usize, usize> = HashMap::new();
    let mut own: HashMap<usize, usize> = HashMap::new();
    let mut inclusive: HashMap<usize, usize> = HashMap::new();
    // call site (return RVA) -> (samples, callee functions)
    let mut sites: HashMap<usize, (usize, HashSet<usize>, bool)> = HashMap::new();
    let mut func = |rva: usize| *functions.entry(rva).or_insert_with(|| function_of(base, rva));
    for sample in samples {
        if sample.rip != 0 {
            *own.entry(func(sample.rip)).or_default() += 1;
        }
        let mut seen = HashSet::new();
        let mut inner = if sample.rip != 0 { Some(func(sample.rip)) } else { None };
        for &ret in &sample.returns[..sample.count] {
            let caller = func(ret);
            if seen.insert(caller) {
                *inclusive.entry(caller).or_default() += 1;
            }
            // SAFETY: `ret` came from the title's code section above.
            let indirect = called_from(base + ret).unwrap_or(false);
            let site = sites.entry(ret).or_insert_with(|| (0, HashSet::new(), indirect));
            site.0 += 1;
            if let Some(callee) = inner {
                site.1.insert(callee);
            }
            inner = Some(caller);
        }
    }
    let Ok(mut out) = std::fs::File::create(&path) else { return };
    let _ = writeln!(out, "# base {base:#x}; {} samples ({tries} tries in the update, {outside} outside); RVAs (add 0x140000000 for Ghidra)", samples.len());
    let top = |title: &str, map: &HashMap<usize, usize>, n: usize, out: &mut std::fs::File| {
        let mut list: Vec<_> = map.iter().collect();
        list.sort_by(|a, b| b.1.cmp(a.1));
        let _ = writeln!(out, "\n## {title}");
        for (rva, count) in list.into_iter().take(n) {
            let _ = writeln!(out, "{rva:#09x} {count}");
        }
    };
    top("own time (function holding RIP)", &own, 60, &mut out);
    top("on the stack (inclusive)", &inclusive, 80, &mut out);
    let mut list: Vec<_> = sites.iter().filter(|(_, s)| s.2).collect();
    list.sort_by(|a, b| b.1 .1.len().cmp(&a.1 .1.len()).then(b.1 .0.cmp(&a.1 .0)));
    let _ = writeln!(out, "\n## indirect call sites by distinct callees: return rva, function, samples, distinct, callees");
    for (ret, (count, callees, _)) in list.into_iter().take(40) {
        let mut callees: Vec<_> = callees.iter().copied().collect();
        callees.sort_unstable();
        let shown: Vec<String> = callees.iter().take(400).map(|c| format!("{c:x}")).collect();
        let _ = writeln!(out, "{ret:#09x} {:#09x} {count} {} {}", function_of(base, *ret), callees.len(), shown.join(" "));
    }
    tracing::info!(file = %path.display(), samples = samples.len(), "mods sampler: script thread samples written");
}
