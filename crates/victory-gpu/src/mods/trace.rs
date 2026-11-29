//! Which script commands ("natives") the title's scripts call, with what:
//! `VICTORY_MODS_TRACE=1` writes them every [`EVERY`] to
//! `VICTORY_MODS_TRACE_FILE` (default `victory-native-trace.txt`).
//!
//! **Where commands are called.** The script interpreter of v1.0.2.1 is the
//! function at RVA `0x3de2550` (threaded code: each opcode's handler ends with
//! its own jump through the table at `0x6553900`, 530 entries, indexed by the
//! 16-bit opcode times `0x3315`). Its handler 139 (RVA `0x3de7411`) calls a
//! command: the address is a base (`0x98c1810`, the image's base, set when a
//! program loads) plus a 32-bit offset from the bytecode, and the call is
//! `lea rcx, [rsp+0xa8]; vzeroupper; call r15` at RVA `0x3de7503`, `rcx`
//! pointing to the call's context ([`NativeCtx`]). There is no table of
//! commands and no hash: the scripts name commands by their offset.
//!
//! **The trace.** `vzeroupper; call r15` (6 bytes) becomes
//! `call [rip+disp]` (6 bytes, same return address) through eight bytes of
//! `int3` padding at RVA `0x3dea078` holding the address of [`stub`]'s code:
//! it calls the command, then [`trace_post`], which counts the call by the
//! command's RVA and keeps the arguments, the results, the strings arguments
//! point to and the calling program's id of a few calls. Nothing else of
//! the title is written; the bytes are checked first and nothing is done on
//! another build.
//!
//! **Our commands.** The call site is put in place whenever `VICTORY_MODS=1`,
//! traced or not: after each command it also calls `mods::pump`, which runs
//! the menu's commands at most once a frame, there, on a script's thread.

use std::io::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use super::{BASE, TEXT};

/// `lea rcx, [rsp+0xa8]; vzeroupper; call r15` in handler 139.
const SITE: usize = 0x3de7503;
const SITE_BYTES: [u8; 14] = [0x48, 0x8d, 0x8c, 0x24, 0xa8, 0, 0, 0, 0xc5, 0xf8, 0x77, 0x41, 0xff, 0xd7];
/// Eight bytes of `int3` padding before the function at RVA `0x3dea080`.
const SLOT: usize = 0x3dea078;
const EVERY: Duration = Duration::from_secs(30);

/// A command's call context in GTA VI (handler 139): the arguments, 8 bytes
/// each; where the results go (null when none are wanted); their counts.
#[repr(C)]
pub struct NativeCtx {
    pub args: *mut u64,
    pub ret: *mut u64,
    pub argc: u32,
    pub retc: u32,
}

const CAP: usize = 8192;
const SAMPLES: usize = 6;
const ARGS: usize = 8;
const RETS: usize = 4;
const STR: usize = 3;

#[repr(C)]
struct Sample {
    args: [AtomicU64; ARGS],
    rets: [AtomicU64; RETS],
    /// Up to 24 bytes of text an argument points to (zero: not text).
    strs: [[AtomicU64; STR]; ARGS],
    script: AtomicU32,
    /// argc | retc << 8 | 1 << 16 once written.
    done: AtomicU32,
}

#[repr(C)]
struct Entry {
    /// The command's RVA + 1 (0: free).
    key: AtomicU32,
    /// argc | retc << 8 | 1 << 16 at the first call, | 1 << 17 if a later call differs.
    shape: AtomicU32,
    count: AtomicU64,
    taken: AtomicU32,
    samples: [Sample; SAMPLES],
}

static TABLE: OnceLock<Box<[Entry]>> = OnceLock::new();
static TOTAL: AtomicU64 = AtomicU64::new(0);
static LOST: AtomicU64 = AtomicU64::new(0);

std::arch::global_asm!(
    ".p2align 4",
    ".def victory_native_trace_stub",
    ".scl 3",
    ".type 32",
    ".endef",
    "victory_native_trace_stub:",
    ".seh_proc victory_native_trace_stub",
    "push rbx",
    ".seh_pushreg rbx",
    "push rsi",
    ".seh_pushreg rsi",
    "sub rsp, 0x28",
    ".seh_stackalloc 0x28",
    ".seh_endprologue",
    // What the replaced bytes did: vzeroupper, then the command with rcx = its context.
    "vzeroupper",
    "mov rbx, rcx",
    "mov rsi, r15",
    "call r15",
    "mov rcx, rsi",
    "mov rdx, rbx",
    "call {post}",
    "add rsp, 0x28",
    "pop rsi",
    "pop rbx",
    "ret",
    ".seh_endproc",
    post = sym trace_post,
);

unsafe extern "C" {
    /// The code [`global_asm`] above defines (called only by the title, through the slot).
    #[link_name = "victory_native_trace_stub"]
    fn stub();
}

/// Puts the call site in place (from `mods::attach`, before the title runs),
/// and the trace if `traced`.
pub(super) fn attach(base: usize, traced: bool) {
    let site = (base + SITE) as *mut u8;
    let slot = (base + SLOT) as *mut u8;
    // SAFETY: the title's image is mapped; 14 and 8 bytes of its code are read.
    let (found, padding) = unsafe { (std::slice::from_raw_parts(site, 14), std::slice::from_raw_parts(slot, 8)) };
    if found != SITE_BYTES || padding != [0xcc; 8] {
        tracing::warn!(site = ?found, slot = ?padding, "mods trace: not the build it was made for, left off");
        return;
    }
    if traced {
        // SAFETY: atomics are valid zeroed.
        TABLE.get_or_init(|| unsafe { Box::<[Entry]>::new_zeroed_slice(CAP).assume_init() });
    }
    let call_at = site as usize + 8;
    let disp = (slot as usize as i64 - (call_at as i64 + 6)) as i32;
    let mut call = [0xffu8, 0x15, 0, 0, 0, 0];
    call[2..].copy_from_slice(&disp.to_le_bytes());
    let mut old = 0;
    // SAFETY: the slot and the six bytes checked above, made writable for the copies;
    // the slot is written first, so the call never reads it half done.
    unsafe {
        if VirtualProtect(slot.cast(), 8, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            tracing::warn!("mods trace: could not write the slot");
            return;
        }
        std::ptr::write_unaligned(slot.cast::<u64>(), stub as *const () as usize as u64);
        VirtualProtect(slot.cast(), 8, old, &mut old);
        if VirtualProtect((call_at as *mut u8).cast(), 6, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            tracing::warn!("mods trace: could not write the call");
            return;
        }
        std::ptr::copy_nonoverlapping(call.as_ptr(), call_at as *mut u8, 6);
        VirtualProtect((call_at as *mut u8).cast(), 6, old, &mut old);
    }
    tracing::info!(at = format_args!("{:#x}", call_at), traced, "mods: commands' call site hooked");
    if !traced {
        return;
    }
    let path = std::env::var_os("VICTORY_MODS_TRACE_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "victory-native-trace.txt".into());
    let _ = std::thread::Builder::new().name("victory-mods-trace".into()).spawn(move || {
        loop {
            std::thread::sleep(EVERY);
            write(&path);
        }
    });
}

fn entry(table: &[Entry], rva: u32) -> Option<&Entry> {
    let key = rva.wrapping_add(1);
    let mut i = (rva.wrapping_mul(0x9e37_79b1) >> 19) as usize & (CAP - 1);
    for _ in 0..CAP {
        let e = &table[i];
        let k = e.key.load(Ordering::Acquire);
        if k == key {
            return Some(e);
        }
        if k == 0 {
            match e.key.compare_exchange(0, key, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Some(e),
                Err(k) if k == key => return Some(e),
                Err(_) => {}
            }
        }
        i = (i + 1) & (CAP - 1);
    }
    None
}

/// Copies `N` bytes at `at` if they can be read (never faults).
pub(super) fn read<const N: usize>(at: u64) -> Option<[u8; N]> {
    if !(0x10000..0x7fff_ffff_0000).contains(&at) {
        return None;
    }
    let mut buf = [0u8; N];
    let mut got = 0usize;
    // SAFETY: a read of our own process into a local buffer; fails instead of faulting.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as _, buf.as_mut_ptr().cast(), N, &mut got) };
    (ok != 0 && got == N).then_some(buf)
}

fn read_u64(at: u64) -> Option<u64> {
    read::<8>(at).map(u64::from_le_bytes)
}

/// Printable text of at least two characters at `at`, as three words.
pub(super) fn text_at(at: u64) -> Option<[u64; STR]> {
    let buf = read::<24>(at)?;
    let len = buf.iter().position(|&b| b == 0).unwrap_or(24);
    if len < 2 || !buf[..len].iter().all(|b| (0x20..0x7f).contains(b)) {
        return None;
    }
    let mut words = [0u64; STR];
    for (i, w) in words.iter_mut().enumerate() {
        *w = u64::from_le_bytes(buf[i * 8..i * 8 + 8].try_into().unwrap());
    }
    Some(words)
}

/// The calling program's id (`u32` at +0x348 of the program the running VM
/// executes: TLS +0x1478 is the VM, VM +8 its program).
fn script_id() -> u32 {
    let tls: u64;
    // SAFETY: reads the thread's TLS array pointer from the TEB.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) tls, options(nostack, readonly, preserves_flags)) };
    (|| {
        let block = read_u64(tls)?;
        let vm = read_u64(block + 0x1478)?;
        let program = read_u64(vm + 8)?;
        read::<4>(program + 0x348).map(u32::from_le_bytes)
    })()
    .unwrap_or(0)
}

/// After every command the scripts call (from [`stub`], on their thread).
extern "C" fn trace_post(native: usize, ctx: *const NativeCtx) {
    record(native, ctx);
    super::pump();
}

/// The trace's part of [`trace_post`] (nothing without `VICTORY_MODS_TRACE=1`).
fn record(native: usize, ctx: *const NativeCtx) {
    let Some(table) = TABLE.get() else { return };
    TOTAL.fetch_add(1, Ordering::Relaxed);
    let rva = native.wrapping_sub(BASE.load(Ordering::Relaxed));
    if !(TEXT.0..TEXT.1).contains(&rva) {
        LOST.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let Some(e) = entry(table, rva as u32) else {
        LOST.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let n = e.count.fetch_add(1, Ordering::Relaxed);
    // SAFETY: the context the interpreter passed the command, still on its stack.
    let ctx = unsafe { &*ctx };
    let shape = ctx.argc.min(255) | ctx.retc.min(255) << 8 | 1 << 16;
    match e.shape.compare_exchange(0, shape, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {}
        Err(old) if old & 0x1_ffff != shape => {
            e.shape.fetch_or(1 << 17, Ordering::Relaxed);
        }
        Err(_) => {}
    }
    if n as usize >= SAMPLES && !(n >= 64 && n.is_power_of_two()) {
        return;
    }
    let slot = (e.taken.fetch_add(1, Ordering::Relaxed) as usize).min(SAMPLES - 1);
    let s = &e.samples[slot];
    let argc = (ctx.argc as usize).min(ARGS);
    for i in 0..argc {
        // SAFETY: argc arguments on the interpreter's stack.
        let v = unsafe { *ctx.args.add(i) };
        s.args[i].store(v, Ordering::Relaxed);
        let text = text_at(v).unwrap_or([0; STR]);
        for (w, t) in s.strs[i].iter().zip(text) {
            w.store(t, Ordering::Relaxed);
        }
    }
    let retc = if ctx.ret.is_null() { 0 } else { (ctx.retc as usize).min(RETS) };
    for i in 0..retc {
        // SAFETY: retc result slots the command just wrote.
        s.rets[i].store(unsafe { *ctx.ret.add(i) }, Ordering::Relaxed);
    }
    s.script.store(script_id(), Ordering::Relaxed);
    s.done.store(argc as u32 | (retc as u32) << 8 | 1 << 16, Ordering::Release);
}

/// A slot's value, readably: small integers, floats, else hex.
fn show(v: u64) -> String {
    let (lo, hi) = (v as u32, (v >> 32) as u32);
    if hi == 0 || (hi == u32::MAX && (lo as i32) < 0) {
        let i = lo as i32;
        let f = f32::from_bits(lo);
        if i.unsigned_abs() < 100_000 {
            return i.to_string();
        }
        if f.is_finite() && (1e-4..1e7).contains(&f.abs()) {
            return format!("{f}f");
        }
        return format!("{lo:#x}");
    }
    format!("{v:#x}")
}

fn write(path: &std::path::Path) {
    let Some(table) = TABLE.get() else { return };
    let base = BASE.load(Ordering::Relaxed);
    let mut list: Vec<&Entry> = table.iter().filter(|e| e.key.load(Ordering::Acquire) != 0).collect();
    list.sort_by_key(|e| std::cmp::Reverse(e.count.load(Ordering::Relaxed)));
    let Ok(mut out) = std::fs::File::create(path) else { return };
    let _ = writeln!(
        out,
        "# base {base:#x}; {} commands, {} calls ({} not counted); RVAs (add 0x140000000 for Ghidra)\n# rva calls args rets [varies], then samples: [program id] args | results | texts",
        list.len(),
        TOTAL.load(Ordering::Relaxed),
        LOST.load(Ordering::Relaxed)
    );
    for e in &list {
        let rva = e.key.load(Ordering::Relaxed) - 1;
        let shape = e.shape.load(Ordering::Relaxed);
        let _ = writeln!(
            out,
            "{rva:#09x} n={} args={} rets={}{}",
            e.count.load(Ordering::Relaxed),
            shape & 0xff,
            shape >> 8 & 0xff,
            if shape & 1 << 17 != 0 { " varies" } else { "" }
        );
        for s in &e.samples {
            let done = s.done.load(Ordering::Acquire);
            if done == 0 {
                continue;
            }
            let (argc, retc) = ((done & 0xff) as usize, (done >> 8 & 0xff) as usize);
            let args: Vec<String> = s.args[..argc].iter().map(|v| show(v.load(Ordering::Relaxed))).collect();
            let rets: Vec<String> = s.rets[..retc].iter().map(|v| show(v.load(Ordering::Relaxed))).collect();
            let mut texts = Vec::new();
            for (i, w) in s.strs[..argc].iter().enumerate() {
                let bytes: Vec<u8> = w.iter().flat_map(|x| x.load(Ordering::Relaxed).to_le_bytes()).collect();
                let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                if len > 0 {
                    texts.push(format!("a{i}=\"{}\"", String::from_utf8_lossy(&bytes[..len])));
                }
            }
            let _ = writeln!(
                out,
                "    [{:08x}] {} | {} | {}",
                s.script.load(Ordering::Relaxed),
                args.join(" "),
                rets.join(" "),
                texts.join(" ")
            );
        }
    }
    tracing::info!(file = %path.display(), commands = list.len(), calls = TOTAL.load(Ordering::Relaxed), "mods trace: written");
}
