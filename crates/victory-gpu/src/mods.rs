//! Mod menu, first step: a hook that runs our code on the title's own thread
//! once a frame, a way to call its script commands ("natives") from there,
//! and, until their addresses are known, a read-only search for the table
//! the title fills with them at start.
//!
//! Off unless `VICTORY_MODS=1`. Only for `game_scarlett_master.exe` v1.0.2.1:
//! the hook checks the bytes it replaces and does nothing on another build.
//!
//! **The hook.** The title's `gameSkeleton` calls `CTheScripts`'s update
//! (RVA `0xb1ae00`, found by the joaat of "CTheScripts", `0x249760f7`, in
//! the skeleton's registrations at `0x14589f2d8`) once a frame, on the
//! thread that runs the scripts. Its first five bytes are a `jmp` to the
//! body at `0xb1ae10`, followed by eleven `int3`: we put an absolute jump to
//! [`update`] in those sixteen bytes, and [`update`] calls the body itself.
//! Script commands called from there run where the title's own scripts run.
//!
//! **Script commands.** A command is a function `fn(&mut NativeContext)`.
//! GTA VI's context is not GTA V's `scrNativeCallContext`: it is a pointer
//! to the arguments (8 bytes each), a pointer to the result slots, then the
//! two counts (`trace`, handler 139 of the interpreter). The scripts name a
//! command by its offset in the image, not by a hash. Its address is read
//! from `VICTORY_MODS_NATIVES` (default `victory-natives.txt` beside the
//! settings file), lines `NAME=0xRVA`: `VICTORY_MODS_TRACE=1` lists the
//! commands the scripts call (`trace`). A command not in the file is not
//! called.
//!
//! **The search.** With `VICTORY_MODS_DISCOVER=<seconds>`, that long after
//! the first update the hook reads (never writes) the title's committed
//! read-write memory once, and writes to `victory-natives-scan.txt` every
//! place that looks like a command table: at least four pointers in a row
//! into the title's code next to at least four 64-bit values that look like
//! hashes. That file is what finds the table on this build. It found only
//! vtables on v1.0.2.1 (29/11): the commands are not kept beside hashes there.
//! So the same pass also writes `<file>.runs.txt`, every run of at least
//! [`LONG_RUN`] pointers into the code: a loaded script's resolved command
//! list (one pointer per command it calls) is such a run.
//!
//! **The sampler.** `VICTORY_MODS_SAMPLE=<seconds>` profiles the script thread
//! inside the update (`sampler`), to find the script interpreter and the
//! commands it calls without reading all memory on the game's thread.
//!
//! Keys, while our window has the focus and the F1 menu is closed:
//! F5 god mode on/off, F6 a car in front of the player.

#![cfg(windows)]

mod sampler;
mod trace;

pub use trace::NativeCtx as NativeContext;

use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F5, VK_F6};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// `CTheScripts`'s update and its body, as RVAs of v1.0.2.1.
const UPDATE: usize = 0xb1ae00;
const UPDATE_BODY: usize = 0xb1ae10;
/// What we replace: `jmp UPDATE_BODY` and eleven `int3`.
const UPDATE_BYTES: [u8; 16] = [0xe9, 0x0b, 0, 0, 0, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc];
/// The title's code section, as RVAs (`.text`).
const TEXT: (usize, usize) = (0x1000, 0x1000 + 0x5f3f966);

static BASE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);

/// The arguments and the return slots of one call.
pub struct Call {
    args: [u64; 32],
    count: usize,
    ret: [u64; 4],
}

impl Call {
    pub fn new() -> Call {
        Call { args: [0; 32], count: 0, ret: [0; 4] }
    }
    pub fn int(mut self, v: i32) -> Call {
        self.args[self.count] = v as u32 as u64;
        self.count += 1;
        self
    }
    pub fn uint(self, v: u32) -> Call {
        self.int(v as i32)
    }
    pub fn float(mut self, v: f32) -> Call {
        self.args[self.count] = v.to_bits() as u64;
        self.count += 1;
        self
    }
    pub fn boolean(self, v: bool) -> Call {
        self.int(v as i32)
    }
}

/// The commands' addresses, read once from the file.
fn natives() -> &'static HashMap<String, usize> {
    static N: OnceLock<HashMap<String, usize>> = OnceLock::new();
    N.get_or_init(|| {
        let path = std::env::var_os("VICTORY_MODS_NATIVES").map(PathBuf::from).unwrap_or_else(|| "victory-natives.txt".into());
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut map = HashMap::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((name, rva)) = line.split_once('=') else { continue };
            let rva = rva.trim().trim_start_matches("0x");
            if let Ok(rva) = usize::from_str_radix(rva, 16)
                && (TEXT.0..TEXT.1).contains(&rva)
            {
                map.insert(name.trim().to_ascii_uppercase(), rva);
            }
        }
        tracing::info!(file = %path.display(), commands = map.len(), "mods: script commands read");
        map
    })
}

/// Calls the command `name` with `call`'s arguments, on the title's thread
/// (only from [`update`]). `None` if its address is not known.
fn invoke(name: &str, mut call: Call) -> Option<[u64; 4]> {
    let rva = *natives().get(name)?;
    let base = BASE.load(Ordering::Acquire);
    let mut context = NativeContext {
        args: call.args.as_mut_ptr(),
        ret: call.ret.as_mut_ptr(),
        argc: call.count as u32,
        retc: call.ret.len() as u32,
    };
    // SAFETY: an address from the file, inside the title's code; called on
    // the thread that runs the title's scripts, as they call it.
    let command: extern "system" fn(*mut NativeContext) = unsafe { std::mem::transmute(base + rva) };
    command(&mut context);
    Some(call.ret)
}

/// Puts the hook in place, if the title is the build it was made for.
pub fn attach(base: usize) {
    if std::env::var("VICTORY_MODS").ok().as_deref() != Some("1") || HOOKED.swap(true, Ordering::AcqRel) {
        return;
    }
    BASE.store(base, Ordering::Release);
    if std::env::var("VICTORY_MODS_TRACE").ok().as_deref() == Some("1") {
        trace::attach(base);
    }
    let site = (base + UPDATE) as *mut u8;
    // SAFETY: the title's image is mapped; we read 16 bytes of its code.
    let found = unsafe { std::slice::from_raw_parts(site, 16) };
    if found != UPDATE_BYTES {
        tracing::warn!(found = ?found, "mods: not the build the hook was made for, left off");
        return;
    }
    // jmp qword ptr [rip+0]; dq update
    let mut patch = [0xccu8; 16];
    patch[..6].copy_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
    patch[6..14].copy_from_slice(&(update as *const () as usize as u64).to_le_bytes());
    let mut old = 0;
    // SAFETY: the 16 bytes checked above, made writable for the copy.
    unsafe {
        if VirtualProtect(site.cast(), 16, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            tracing::warn!("mods: could not write the hook");
            return;
        }
        std::ptr::copy_nonoverlapping(patch.as_ptr(), site, 16);
        VirtualProtect(site.cast(), 16, old, &mut old);
    }
    tracing::info!(at = format_args!("{:#x}", base + UPDATE), "mods: hooked CTheScripts update");
    if let Some(after) = std::env::var("VICTORY_MODS_SAMPLE").ok().and_then(|v| v.parse::<u64>().ok()) {
        let _ = std::thread::Builder::new().name("victory-mods-sampler".into()).spawn(move || sampler::run(after));
    }
}

/// What the hook does between frames.
struct State {
    first: Option<Instant>,
    scanned: bool,
    god: bool,
    keys: [bool; 2],
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State { first: None, scanned: false, god: false, keys: [false; 2] }))
}

/// Our window has the focus (so keys are meant for the game).
fn focused() -> bool {
    // SAFETY: plain Win32 queries.
    unsafe {
        let window = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        pid == std::process::id()
    }
}

/// A key's press, once (not while held).
fn pressed(vk: u16, was: &mut bool) -> bool {
    // SAFETY: plain Win32 query.
    let down = unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
    let edge = down && !*was;
    *was = down;
    edge
}

/// The hook: our work, then `CTheScripts`'s own update.
extern "system" fn update() {
    if let Ok(mut s) = state().try_lock() {
        let first = *s.first.get_or_insert_with(Instant::now);
        if !s.scanned
            && let Some(after) = std::env::var("VICTORY_MODS_DISCOVER").ok().and_then(|v| v.parse::<u64>().ok())
            && first.elapsed().as_secs() >= after
        {
            s.scanned = true;
            scan();
        }
        let menu = crate::menu_takes_input();
        let focus = !menu && focused();
        let [mut f5, mut f6] = s.keys;
        let god = focus && pressed(VK_F5, &mut f5);
        let car = focus && pressed(VK_F6, &mut f6);
        s.keys = [f5, f6];
        if god {
            s.god = !s.god;
            tracing::info!(on = s.god, "mods: god mode");
        }
        if s.god {
            god_mode(true);
        } else if god {
            god_mode(false);
        }
        if car {
            spawn_car();
        }
        try_pending_car();
    }
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: the body the replaced jump went to.
    let body: extern "system" fn() = unsafe { std::mem::transmute(base + UPDATE_BODY) };
    if SCRIPT_THREAD.load(Ordering::Relaxed) == 0 {
        // SAFETY: plain query.
        SCRIPT_THREAD.store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, Ordering::Release);
    }
    IN_SCRIPTS.store(true, Ordering::Release);
    body();
    IN_SCRIPTS.store(false, Ordering::Release);
}

/// The thread `CTheScripts` updates on, and whether it is inside that update now (the sampler).
static SCRIPT_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static IN_SCRIPTS: AtomicBool = AtomicBool::new(false);

/// The player's character, by the commands (`PLAYER_PED_ID`).
fn player_ped() -> Option<i32> {
    invoke("PLAYER_PED_ID", Call::new()).map(|r| r[0] as i32)
}

/// God mode: the player and the character take no damage. Done every frame
/// while on, as a script may turn it off.
fn god_mode(on: bool) {
    if invoke("PLAYER_ID", Call::new())
        .and_then(|r| invoke("SET_PLAYER_INVINCIBLE", Call::new().int(r[0] as i32).boolean(on)))
        .is_some()
    {
        return;
    }
    // Without the player's command, the character's.
    if let Some(ped) = player_ped() {
        invoke("SET_ENTITY_INVINCIBLE", Call::new().int(ped).boolean(on));
    }
}

/// The joaat hash RAGE names models by.
pub fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes().map(|b| b.to_ascii_lowercase()) {
        h = h.wrapping_add(b as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A car five metres in front of the player. The model is asked for here and
/// the car made on a later frame, once it is loaded (`HAS_MODEL_LOADED`).
fn spawn_car() {
    let model = std::env::var("VICTORY_MODS_CAR").unwrap_or_else(|_| "police".into());
    let hash = joaat(&model);
    let Some(ped) = player_ped() else {
        tracing::warn!("mods: PLAYER_PED_ID not known, no car");
        return;
    };
    invoke("REQUEST_MODEL", Call::new().uint(hash));
    PENDING_CAR.lock().unwrap_or_else(|e| e.into_inner()).replace((hash, ped, Instant::now()));
}

static PENDING_CAR: Mutex<Option<(u32, i32, Instant)>> = Mutex::new(None);

fn try_pending_car() {
    let mut pending = PENDING_CAR.lock().unwrap_or_else(|e| e.into_inner());
    let Some((hash, ped, since)) = *pending else { return };
    if since.elapsed().as_secs() > 10 {
        tracing::warn!(model = format_args!("{hash:#x}"), "mods: model not loaded in 10 s, no car");
        *pending = None;
        return;
    }
    let loaded = invoke("HAS_MODEL_LOADED", Call::new().uint(hash)).is_some_and(|r| r[0] as u32 & 0xff != 0);
    if !loaded {
        return;
    }
    // GET_ENTITY_COORDS returns a vector: x, y, z as 8-byte slots.
    let Some(at) = invoke("GET_ENTITY_COORDS", Call::new().int(ped).boolean(true)) else { return };
    let (x, y, z) = (f32::from_bits(at[0] as u32), f32::from_bits(at[1] as u32), f32::from_bits(at[2] as u32));
    let heading = invoke("GET_ENTITY_HEADING", Call::new().int(ped)).map(|r| f32::from_bits(r[0] as u32)).unwrap_or(0.0);
    let (s, c) = heading.to_radians().sin_cos();
    let car = invoke(
        "CREATE_VEHICLE",
        Call::new().uint(hash).float(x - 5.0 * s).float(y + 5.0 * c).float(z).float(heading).boolean(false).boolean(false),
    );
    invoke("SET_MODEL_AS_NO_LONGER_NEEDED", Call::new().uint(hash));
    tracing::info!(car = ?car.map(|r| r[0] as i32), "mods: car made");
    *pending = None;
}

/// The shortest run of code pointers the v2 search writes (`.runs.txt`).
const LONG_RUN: usize = 48;

/// The read-only search for the command table (see the module's comment).
fn scan() {
    let base = BASE.load(Ordering::Acquire);
    let code = (base + TEXT.0) as u64..(base + TEXT.1) as u64;
    let hashlike = |q: u64| q > 0xff_ffff_ffff && (20..=44).contains(&q.count_ones()) && !code.contains(&q);
    let path = std::env::var_os("VICTORY_MODS_SCAN").map(PathBuf::from).unwrap_or_else(|| "victory-natives-scan.txt".into());
    let Ok(mut out) = std::fs::File::create(&path) else { return };
    let _ = writeln!(out, "# base {base:#x}; lines: address, rva of the region, then 24 qwords from 64 bytes before");
    // v2 output beside v1's: `<scan file>.runs.txt`, one line a run, RVAs in hex.
    let mut runs_path = path.clone().into_os_string();
    runs_path.push(".runs.txt");
    let mut runs = std::fs::File::create(&runs_path).ok();
    if let Some(runs) = runs.as_mut() {
        let _ = writeln!(runs, "# base {base:#x}; runs of at least {LONG_RUN} pointers into the code: address, where, length, distinct targets, target RVAs");
    }
    let mut long_runs = 0usize;
    let started = Instant::now();
    let (mut at, mut found, mut bytes) = (0usize, 0usize, 0usize);
    loop {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space.
        if unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let (start, size) = (info.BaseAddress as usize, info.RegionSize);
        let in_image = (base..base + 0xb100000).contains(&start);
        // The title's own memory is views of sections (xmem's MapViewOfFile3: MEM_MAPPED), up to
        // several GB each; the first scans read only MEM_PRIVATE regions under 512 MB and missed it.
        if info.State == MEM_COMMIT
            && info.Protect == PAGE_READWRITE
            && (info.Type == MEM_PRIVATE || info.Type == MEM_MAPPED || in_image)
        {
            bytes += size;
            // SAFETY: committed read-write memory, read as qwords.
            let q = unsafe { std::slice::from_raw_parts(start as *const u64, size / 8) };
            let mut i = 0;
            while i + 8 < q.len() {
                let run = q[i..].iter().take_while(|v| code.contains(v)).count();
                if run >= 4 {
                    let near = q[i.saturating_sub(16)..(i + run + 16).min(q.len())].iter().filter(|v| hashlike(**v)).count();
                    if run <= 16 && near >= 4 {
                        let from = i.saturating_sub(8);
                        let words: Vec<String> = q[from..(from + 24).min(q.len())].iter().map(|v| format!("{v:016x}")).collect();
                        let _ = writeln!(out, "{:#x} {} {}", start + i * 8, if in_image { "image" } else { "heap" }, words.join(" "));
                        found += 1;
                    }
                    // v2: a script's resolved command list (`scrProgram` natives) is a long run of
                    // pointers into the code and nothing else, one per command the script calls.
                    if run >= LONG_RUN {
                        if let Some(runs) = runs.as_mut() {
                            let distinct: std::collections::BTreeSet<u64> = q[i..i + run].iter().copied().collect();
                            let rvas: Vec<String> = q[i..i + run].iter().map(|v| format!("{:x}", *v as usize - base)).collect();
                            let _ = writeln!(
                                runs,
                                "{:#x} {} len={} distinct={} {}",
                                start + i * 8,
                                if in_image { "image" } else { "heap" },
                                run,
                                distinct.len(),
                                rvas.join(" ")
                            );
                            long_runs += 1;
                        }
                    }
                    i += run;
                } else {
                    i += 1;
                }
            }
        }
        at = start + size;
        if found > 200_000 {
            break;
        }
    }
    tracing::info!(file = %path.display(), found, long_runs, mb = bytes >> 20, ms = started.elapsed().as_millis() as u64, "mods: command table search written");
}

#[cfg(test)]
mod tests {
    /// The skeleton's names, as found in v1.0.2.1 (`0x14589f2d8`, `0x1458a07de`).
    #[test]
    fn joaat_matches_the_title() {
        assert_eq!(super::joaat("CTheScripts"), 0x2497_60f7);
        assert_eq!(super::joaat("CScriptPeds"), 0x806a_092f);
        assert_eq!(super::joaat("CStreaming"), 0x9a08_92b1);
    }
}
