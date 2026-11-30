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
//! It reads the keys once a frame; it does not call commands: no script runs
//! on its thread at that point, and some commands want one.
//!
//! **Where our commands run.** The interpreter's call site of commands is
//! hooked (`trace`): after a script's own command returns, [`pump`] runs the
//! menu's commands, at most once a frame, on that script's thread.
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
//! F5 god mode on/off (`SET_ENTITY_PROOFS` all on, health kept at its
//! maximum; works in game, 29/11), F6 a vehicle five metres ahead (asked
//! for from the title's creation queue, `spawn`, then found with
//! `GET_CLOSEST_VEHICLE`; model `VICTORY_MODS_CAR`, 64-bit hex,
//! else the vehicle F7 chose), F7 reads every vehicle of the model registry
//! the first time (`models`, also `VICTORY_MODS_MODELS=<seconds>`), then
//! steps through them.
//! Identifiers of entities and vectors take two slots in GTA VI ([`Call::handle`],
//! [`Call::vector`]); models are 64-bit hashes.

#![cfg(windows)]

mod actions;
mod guard;
mod models;
mod noclip;
mod progress;
mod sampler;
mod spawn;
mod trace;

pub use trace::NativeCtx as NativeContext;

use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F5, VK_F6, VK_F7};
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
    /// A raw 8-byte slot (GTA VI's model hashes are 64-bit).
    pub fn word(mut self, v: u64) -> Call {
        self.args[self.count] = v;
        self.count += 1;
        self
    }
    /// An entity, a player's character or a vehicle: 16 bytes, two slots in GTA VI.
    pub fn handle(self, h: Handle) -> Call {
        self.word(h[0]).word(h[1])
    }
    /// A vector: four floats packed in two slots (x, y | z, w), as GTA VI's scripts pass them.
    pub fn vector(self, v: [f32; 4]) -> Call {
        let lo = v[0].to_bits() as u64 | (v[1].to_bits() as u64) << 32;
        let hi = v[2].to_bits() as u64 | (v[3].to_bits() as u64) << 32;
        self.word(lo).word(hi)
    }
}

/// An entity's identifier in GTA VI's scripts: 16 bytes (a key, then type, index and serial).
pub type Handle = [u64; 2];

/// The four floats of a vector result (two slots).
fn floats(r: &[u64; 4]) -> [f32; 4] {
    [f32::from_bits(r[0] as u32), f32::from_bits((r[0] >> 32) as u32), f32::from_bits(r[1] as u32), f32::from_bits((r[1] >> 32) as u32)]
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

/// Calls the command `name` with `call`'s arguments. Only from [`pump`]: on a
/// thread running a script, right after one of its own commands, so the
/// command finds a running script as it expects. `None` if its address is not known.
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
    // The commands' call site: where our own commands run (`pump`), and the trace if asked for.
    trace::attach(base, std::env::var("VICTORY_MODS_TRACE").ok().as_deref() == Some("1"));
    guard::attach(base);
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
    /// The models have been read (or are being read) once.
    models: bool,
    /// The last on-disk vehicle catalog has been offered to Kaxus once.
    catalog: bool,
    keys: [bool; 3],
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State { first: None, scanned: false, god: false, models: false, catalog: false, keys: [false; 3] }))
}

/// The vehicles of the model registry (`models`), and the one F6 makes.
static VEHICLES: Mutex<Vec<models::Model>> = Mutex::new(Vec::new());
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Gives the menu the previous run's registry immediately. The live registry
/// is still read later; this cache only prevents an empty vehicle page during
/// the title's warm-up period.
fn read_cached_vehicle_catalog() {
    let path = std::env::var_os("VICTORY_MODS_MODELS_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| "victory-vehicle-models.txt".into());
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let mut catalog = Vec::new();
    for line in text.lines().filter(|line| !line.trim_start().starts_with('#')) {
        let mut fields = line.split_whitespace();
        let (Some(hash), Some(_index), Some(class), Some(label)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // The make's label (+0x11C) since the names came in; older files have none.
        let make = fields.next().and_then(|f| f.strip_prefix("0x")).and_then(|f| u32::from_str_radix(f, 16).ok()).unwrap_or(0);
        let (Ok(hash), Ok(class_index), Ok(label)) = (
            u64::from_str_radix(hash.trim_start_matches("0x"), 16),
            class.parse::<u8>(),
            u32::from_str_radix(label.trim_start_matches("0x"), 16),
        ) else {
            continue;
        };
        catalog.push(crate::kaxus::VehicleCatalogEntry {
            hash,
            label,
            class_index,
            name: actions::vehicle_display_name(label, make)
                .unwrap_or_else(|| format!("Vehicle {:03}  ·  {:016X}", catalog.len() + 1, hash)),
        });
    }
    if !catalog.is_empty() {
        crate::kaxus::set_vehicle_catalog(&catalog);
        tracing::info!(file = %path.display(), vehicles = catalog.len(), "kaxus menu: cached vehicle catalog sent");
    }
}

/// Reads the registry on a thread of ours (only reads; the scripts' thread
/// is not held up, as the title kills itself when it is held for seconds).
fn read_models() {
    let _ = std::thread::Builder::new().name("victory-mods-models".into()).spawn(|| {
        let vehicles = models::dump();
        let catalog: Vec<crate::kaxus::VehicleCatalogEntry> = vehicles
            .iter()
            .enumerate()
            .map(|(i, model)| crate::kaxus::VehicleCatalogEntry {
                hash: model.hash,
                label: model.label,
                class_index: model.class,
                name: actions::vehicle_display_name(model.label, model.make)
                    .unwrap_or_else(|| format!("Vehicle {:03}  ·  {:016X}", i + 1, model.hash)),
            })
            .collect();
        crate::kaxus::set_vehicle_catalog(&catalog);
        *VEHICLES.lock().unwrap_or_else(|e| e.into_inner()) = vehicles;
        CURRENT.store(0, Ordering::Release);
        show_current();
    });
}

/// F7 after the first: the next vehicle of the registry.
fn step_vehicle() {
    let count = VEHICLES.lock().unwrap_or_else(|e| e.into_inner()).len();
    if count != 0 {
        CURRENT.store((CURRENT.load(Ordering::Acquire) + 1) % count, Ordering::Release);
        show_current();
    }
}

fn show_current() {
    let vehicles = VEHICLES.lock().unwrap_or_else(|e| e.into_inner());
    let at = CURRENT.load(Ordering::Acquire);
    if let Some(m) = vehicles.get(at) {
        let texts: Vec<&str> = m.texts.iter().map(|(_, t)| t.as_str()).collect();
        tracing::info!(at, of = vehicles.len(), model = format_args!("{:#x}", m.hash), class = m.class, label = format_args!("{:#x}", m.label), texts = ?texts, "mods: vehicle for F6");
    }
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
        if !s.catalog {
            s.catalog = true;
            let _ = std::thread::Builder::new()
                .name("victory-mods-catalog".into())
                .spawn(read_cached_vehicle_catalog);
        }
        if !s.scanned
            && let Some(after) = std::env::var("VICTORY_MODS_DISCOVER").ok().and_then(|v| v.parse::<u64>().ok())
            && first.elapsed().as_secs() >= after
        {
            s.scanned = true;
            scan();
        }
        let menu = crate::menu_takes_input();
        let focus = !menu && focused();
        let [mut f5, mut f6, mut f7] = s.keys;
        let god = focus && pressed(VK_F5, &mut f5);
        let car = focus && pressed(VK_F6, &mut f6);
        let next = focus && pressed(VK_F7, &mut f7);
        s.keys = [f5, f6, f7];
        let timed = std::env::var("VICTORY_MODS_MODELS").ok().and_then(|v| v.parse::<u64>().ok()).is_some_and(|after| first.elapsed().as_secs() >= after);
        if !s.models && (next || timed) {
            s.models = true;
            read_models();
        } else if next {
            step_vehicle();
        }
        if god {
            s.god = !s.god;
            GOD.store(s.god, Ordering::Release);
            tracing::info!(on = s.god, "mods: god mode");
        }
        if car {
            CAR_WANTED.store(true, Ordering::Release);
        }
    }
    FRAME.fetch_add(1, Ordering::AcqRel);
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

/// What the keys asked for (on the update's thread), done by [`pump`] on a script's thread.
static GOD: AtomicBool = AtomicBool::new(false);
static APPLIED_GOD: AtomicBool = AtomicBool::new(false);
static APPLIED_NEVER_WANTED: AtomicBool = AtomicBool::new(false);
static CAR_WANTED: AtomicBool = AtomicBool::new(false);
static APPLIED_VEHICLE_GOD: AtomicBool = AtomicBool::new(false);
/// `CTheScripts` updates seen, and the last one [`pump`] ran in.
static FRAME: AtomicU64 = AtomicU64::new(0);
static PUMPED: AtomicU64 = AtomicU64::new(0);

/// Our commands, at most once a frame. Called from the commands' call site
/// (`trace`), right after a script's own command returned: on that script's
/// thread, while its VM is the running one (TLS +0x1478). Some commands note
/// the running script (`REQUEST_MODEL` keeps its requests per script); from
/// [`update`], where no script runs, they would find none.
fn pump() {
    let frame = FRAME.load(Ordering::Acquire);
    if frame == 0 || PUMPED.load(Ordering::Relaxed) == frame || PUMPED.swap(frame, Ordering::AcqRel) == frame {
        return;
    }
    const MENU_GOD_MODE: u32 = 1 << 0;
    let menu_options = crate::kaxus::gameplay_options();
    let god = GOD.load(Ordering::Acquire) || menu_options & MENU_GOD_MODE != 0;
    let was_god = APPLIED_GOD.swap(god, Ordering::AcqRel);
    if was_god != god {
        tracing::info!(on = god, from_menu = menu_options & MENU_GOD_MODE != 0, "mods: effective god mode");
    }
    if was_god != god || god {
        god_mode(god);
    }
    const MENU_NEVER_WANTED: u32 = 1 << 1;
    let never_wanted_on = menu_options & MENU_NEVER_WANTED != 0;
    let was_never_wanted = APPLIED_NEVER_WANTED.swap(never_wanted_on, Ordering::AcqRel);
    if was_never_wanted != never_wanted_on {
        tracing::info!(on = never_wanted_on, "mods: never wanted");
    }
    if never_wanted_on || was_never_wanted {
        never_wanted(never_wanted_on, was_never_wanted != never_wanted_on);
    }
    const MENU_VEHICLE_GOD: u32 = 1 << 2;
    const MENU_REPAIR: u32 = 1 << 3;
    let vehicle_god_on = menu_options & MENU_VEHICLE_GOD != 0;
    let was_vehicle_god = APPLIED_VEHICLE_GOD.swap(vehicle_god_on, Ordering::AcqRel);
    if was_vehicle_god != vehicle_god_on {
        tracing::info!(on = vehicle_god_on, "mods: vehicle god mode");
    }
    if vehicle_god_on || was_vehicle_god {
        actions::vehicle_god_mode(vehicle_god_on);
    }
    if menu_options & MENU_REPAIR != 0 {
        repair_vehicle();
    }
    const MENU_AUTO_REPAIR: u32 = 1 << 4;
    if menu_options & MENU_AUTO_REPAIR != 0 {
        actions::auto_repair();
    }
    // No clip: bit 5, its speed (x1000) in bits 16-31 (Sandbox::GameplayOptions).
    const MENU_NOCLIP: u32 = 1 << 5;
    let noclip_speed = match menu_options >> 16 {
        0 => noclip::SPEED_DEFAULT,
        thousandths => thousandths as f32 / 1000.0,
    };
    noclip::tick(menu_options & MENU_NOCLIP != 0, noclip_speed);
    // Self > Keep Player Clean (bit 6), Vehicle > Keep Vehicle Clean (bit 7) twice a second;
    // Bulletproof Tyres (bit 8) and Handling > Engine Boost (bit 9) when they or the vehicle change.
    const MENU_KEEP_CLEAN: u32 = 1 << 6;
    const MENU_KEEP_VEHICLE_CLEAN: u32 = 1 << 7;
    const MENU_BULLETPROOF_TYRES: u32 = 1 << 8;
    const MENU_ENGINE_BOOST: u32 = 1 << 9;
    if frame % 30 == 0 {
        if menu_options & MENU_KEEP_CLEAN != 0 {
            actions::clean_player();
        }
        if menu_options & MENU_KEEP_VEHICLE_CLEAN != 0 {
            actions::clean_vehicle();
        }
    }
    if frame % 15 == 0 {
        actions::bulletproof_tyres(menu_options & MENU_BULLETPROOF_TYRES != 0);
        let multiplier = crate::kaxus::gameplay_value(crate::kaxus::value::ENGINE_MULTIPLIER).unwrap_or(1.5);
        actions::engine_boost(menu_options & MENU_ENGINE_BOOST != 0, multiplier);
        // World > Time: hour and minute, Freeze Time (bit 10), seconds per game minute.
        const MENU_FREEZE_TIME: u32 = 1 << 10;
        actions::world_time(menu_options & MENU_FREEZE_TIME != 0);
    }
    // World > Auto Teleport to Waypoint (bit 11); the blips that appear are noted either way.
    const MENU_AUTO_WAYPOINT: u32 = 1 << 11;
    if frame % 30 == 0 {
        actions::waypoint_tick(menu_options & MENU_AUTO_WAYPOINT != 0);
        let force = crate::kaxus::gameplay_value(crate::kaxus::value::FORCE_OUTFIT).is_some_and(|v| v >= 0.5);
        actions::force_outfit_tick(force);
    }
    // The vehicle the character sits in, logged when it changes (the vehicle pages depend on it).
    static SEATED: AtomicUsize = AtomicUsize::new(0);
    let seated = seated_vehicle();
    if SEATED.swap(seated, Ordering::AcqRel) != seated {
        let handle = current_vehicle();
        let entity = handle.map(entity_of).unwrap_or(0);
        tracing::info!(
            vehicle = format_args!("{seated:#x}"),
            handle = ?handle.map(|h| format!("{:#x} {:#x}", h[0], h[1])),
            entity = format_args!("{entity:#x}"),
            "mods: seated vehicle changed (component +2200, then GET_PLAYER_VEHICLE's handle and entity)"
        );
        // The editor reads the vehicle by itself, as YimMenu's does: its parts on getting in,
        // an empty list on getting out.
        actions::vehicle_refresh();
    }
    // The menu's queued commands (a few a frame), then what runs every frame.
    for _ in 0..8 {
        let Some(command) = crate::kaxus::take_command() else { break };
        actions::run(command);
    }
    progress::tick(frame);
    actions::preview_tick();
    actions::dressing_tick();
    actions::give_all_tick();
    actions::money_tick();
    if frame % 120 == 0 {
        actions::weapons_send_once();
    }
    if CAR_WANTED.swap(false, Ordering::AcqRel) {
        spawn_car();
    }
    if let Some(model) = crate::kaxus::take_vehicle_spawn() {
        spawn_car_model(model);
    }
    try_pending_car();
}

/// The player's character (`PLAYER_PED_ID`), if there is one.
fn player_ped() -> Option<Handle> {
    invoke("PLAYER_PED_ID", Call::new()).map(|r| [r[0], r[1]]).filter(|h| h[0] != 0)
}

/// God mode: every protection of the character's damage component
/// (`SET_ENTITY_PROOFS`, whose eight booleans GTA VI packs in a mask) and its
/// health back to its maximum. Every frame while on, as a script may undo it;
/// once, everything off, when turned off.
fn god_mode(on: bool) {
    let Some(ped) = player_ped() else { return };
    invoke("SET_ENTITY_PROOFS", Call::new().handle(ped).int(if on { 0xff } else { 0 }).boolean(on));
    if !on {
        return;
    }
    let health = invoke("GET_ENTITY_HEALTH", Call::new().handle(ped)).map(|r| r[0] as i32);
    let max = invoke("GET_ENTITY_MAX_HEALTH", Call::new().handle(ped)).map(|r| r[0] as i32);
    // A dead character is left alone.
    if let (Some(health), Some(max)) = (health, max)
        && max > 0
        && (1..max).contains(&health)
    {
        // As the scripts call it: no instigator, then true, false.
        invoke("SET_ENTITY_HEALTH", Call::new().handle(ped).int(max).handle([0, 0]).boolean(true).boolean(false));
    }
}

/// viper: `PedVehicleComponent* (u32 entityId)`, without creating it: flags at +16 (0x20 =
/// seated), the `CVehicle*` at +2200. `GET_VEHICLE_PED_IS_IN` (0x4bf4fc0) found no vehicle
/// in game (29/11, run 19:44) while the player drove one.
const PED_VEHICLE_COMPONENT: usize = 0x4dd_7540;
const PED_VEHCOMP_FLAGS: usize = 16;
const PED_VEHCOMP_IN_VEHICLE: u32 = 0x20;
const PED_VEHCOMP_VEHICLE: usize = 2200;
/// `void MakeScriptHandle(CEntity*, u32 out[4], i32)`: the title's own maker of an entity's
/// script handle (its vehicle-creation callback uses it, with 2).
const HANDLE_OF_ENTITY: usize = 0x2a_6520;

/// The `CVehicle*` the player's character sits in, 0 if none.
fn seated_vehicle() -> usize {
    let ped = local_ped();
    if ped == 0 {
        return 0;
    }
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: the character's entity id, then the game's component lookup (null if none) and
    // two fields of the component it returns (viper's layout for this exe).
    unsafe {
        let id = std::ptr::read_volatile((ped + 0x9c) as *const u32);
        let component: extern "system" fn(u32) -> usize = std::mem::transmute(base + PED_VEHICLE_COMPONENT);
        let comp = component(id);
        if comp == 0 || std::ptr::read_volatile((comp + PED_VEHCOMP_FLAGS) as *const u32) & PED_VEHCOMP_IN_VEHICLE == 0 {
            return 0;
        }
        std::ptr::read_volatile((comp + PED_VEHCOMP_VEHICLE) as *const usize)
    }
}

/// An entity's script handle, as the title makes it.
fn handle_of(entity: usize) -> Handle {
    let base = BASE.load(Ordering::Acquire);
    let mut words = [0u32; 4];
    // SAFETY: the title's handle maker on a live entity, writing 16 bytes we own.
    unsafe {
        let make: unsafe extern "C" fn(u64, *mut [u32; 4], i32) = std::mem::transmute(base + HANDLE_OF_ENTITY);
        make(entity as u64, &mut words, 2);
    }
    [u64::from(words[0]) | u64::from(words[1]) << 32, u64::from(words[2]) | u64::from(words[3]) << 32]
}

/// The vehicle the player's character sits in (not the last one), as a script handle. The
/// component's flag says whether it sits in one; `GET_PLAYER_VEHICLE` (the vehicle the player
/// is in, else the last one) names it. The component's +2200 is not the entity the handles
/// name (run 21:02: +2200 = 0xdfc37d140 for the car made at 0xdfc37cb40, 0x600 further), so
/// it is not compared; the handle made from it is only a fallback.
fn current_vehicle() -> Option<Handle> {
    let seated = seated_vehicle();
    if seated == 0 {
        return None;
    }
    invoke("GET_PLAYER_VEHICLE", Call::new())
        .map(|r| [r[0], r[1]])
        .filter(|h| h[0] != 0 && entity_of(*h) != 0)
        .or_else(|| Some(handle_of(seated)).filter(|h| h[0] != 0 && entity_of(*h) != 0))
}

/// Repair (menu button): the game's full repair of the current vehicle (body, engine,
/// parts: `Vehicle_RequestFix`, applied on the next frame), and its health to the maximum.
fn repair_vehicle() {
    let Some(car) = current_vehicle() else {
        tracing::warn!("mods: repair asked, but the character is in no vehicle");
        return;
    };
    let vehicle = entity_of(car);
    if vehicle == 0 {
        tracing::warn!(car = format_args!("{:#x} {:#x}", car[0], car[1]), "mods: repair asked, but the vehicle handle names nothing");
        return;
    }
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: the game's own full repair (viper `VEHICLE_REQUEST_FIX`), on a script's thread.
    unsafe {
        let fix: extern "system" fn(usize) = std::mem::transmute(base + VEHICLE_REQUEST_FIX);
        fix(vehicle);
    }
    full_health(car);
    actions::fix_tyres(car);
    tracing::info!(car = format_args!("{:#x} {:#x}", car[0], car[1]), vehicle = format_args!("{vehicle:#x}"), "mods: vehicle repaired (Vehicle_RequestFix, tyres)");
}

/// An entity's health back to its maximum, as god mode does it for the character.
fn full_health(entity: Handle) {
    let health = invoke("GET_ENTITY_HEALTH", Call::new().handle(entity)).map(|r| r[0] as i32);
    let max = invoke("GET_ENTITY_MAX_HEALTH", Call::new().handle(entity)).map(|r| r[0] as i32);
    if let (Some(health), Some(max)) = (health, max)
        && max > 0
        && (1..max).contains(&health)
    {
        invoke("SET_ENTITY_HEALTH", Call::new().handle(entity).int(max).handle([0, 0]).boolean(true).boolean(false));
    }
}

// Never wanted and repair: addresses from viper (https://github.com/viper-community/viper,
// GPL-3.0-or-later, `reference/viper/viper-layout-game.rs`), written for this same exe
// (1.0.2.1); all 245 of its sites were checked byte for byte against it.
/// `CPed*` of the local player (`FindPlayerPed` 0x1404b0330 reads it).
const LOCAL_PLAYER_PED: usize = 0xab5_6e38;
/// `CWantedComp* GetWantedComponent(u32 entityId)`; the entity id is at `CPed + 0x9c`.
const WANTED_COMPONENT: usize = 0xd0_1e10;
/// Current wanted level (i32) in the wanted component.
const WANTED_CURRENT_LEVEL: usize = 0x5f2c;
/// `void Wanted_SetLevelForPed(CPed*, int, bool, bool, bool)`, as the script command: `(ped, 0, 1, 1, 1)`
/// clears thoroughly (also the ped's group and the police tasks on it).
const WANTED_SET_LEVEL: usize = 0x236_7480;
/// `void Wanted_SetMaxLevel(int)`: 0 = no wanted point can be gained; the game's default is 6.
const WANTED_SET_MAX_LEVEL: usize = 0x582_f080;
const WANTED_MAX_LEVEL: i32 = 6;
/// `void Vehicle_RequestFix(CVehicle*)`: the game's full repair, applied on the next frame.
const VEHICLE_REQUEST_FIX: usize = 0x1d1_b1c0;
/// Entity address of a script handle (16 bytes): `0x140350170`, the handle lookup
/// (`0x1404372d0`) kept if the entity is of class `0xb1389614`, as `GET_ENTITY_HEADING` and the
/// other entity commands resolve theirs (peds, vehicles, objects). `0x14526e340`, used until
/// 29/11 21 h 25, checks class `0x94821659` (the ped commands' resolver): it gave 0 for every
/// vehicle, so the editor, repair, vehicle god mode and the preview's moves found nothing.
const ENTITY_OF_HANDLE: usize = 0x35_0170;

/// The local player's `CPed*` (0 while there is none).
fn local_ped() -> usize {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: a pointer-sized global of the title's data section.
    unsafe { std::ptr::read_volatile((base + LOCAL_PLAYER_PED) as *const usize) }
}

/// Never wanted: when turned on, the maximum level to 0 and the level cleared; every
/// frame, cleared again if it rose (a script may lift the maximum); when turned off,
/// the maximum back to the game's default.
fn never_wanted(on: bool, turned: bool) {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    // SAFETY: the title's functions (attach checks the exact image), called on a script's
    // thread as the script commands call them.
    unsafe {
        let set_max: extern "system" fn(i32) = std::mem::transmute(base + WANTED_SET_MAX_LEVEL);
        if turned {
            set_max(if on { 0 } else { WANTED_MAX_LEVEL });
        }
        if !on {
            return;
        }
        let ped = local_ped();
        if ped == 0 {
            return;
        }
        let component: extern "system" fn(u32) -> usize = std::mem::transmute(base + WANTED_COMPONENT);
        let wanted = component(std::ptr::read_volatile((ped + 0x9c) as *const u32));
        let level = if wanted != 0 { std::ptr::read_volatile((wanted + WANTED_CURRENT_LEVEL) as *const i32) } else { 0 };
        if turned || level != 0 {
            tracing::info!(level, turned, "mods: never wanted clears the wanted level");
            let set_level: extern "system" fn(usize, i32, u8, u8, u8) = std::mem::transmute(base + WANTED_SET_LEVEL);
            set_level(ped, 0, 1, 1, 1);
        }
    }
}

/// The entity address of a script handle (0 if it names nothing).
fn entity_of(handle: Handle) -> usize {
    let base = BASE.load(Ordering::Acquire);
    let mut h = handle;
    // SAFETY: the title's handle lookup, reading 16 bytes we own.
    unsafe {
        let of: extern "system" fn(*mut Handle) -> usize = std::mem::transmute(base + ENTITY_OF_HANDLE);
        of(&mut h)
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

/// The model F6 makes: `VICTORY_MODS_CAR` (a 64-bit model hash, hex; GTA VI
/// names its models by 64-bit hashes, see `GET_ENTITY_MODEL`), else a car
/// model the scripts tested (`IS_THIS_MODEL_A_*`) in the trace of 29/11.
fn car_model() -> u64 {
    if let Some(model) = std::env::var("VICTORY_MODS_CAR").ok().and_then(|v| u64::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()) {
        return model;
    }
    // The vehicle F7 chose, once the registry is read.
    let vehicles = VEHICLES.lock().unwrap_or_else(|e| e.into_inner());
    vehicles.get(CURRENT.load(Ordering::Acquire)).map_or(0xfa7e_8f53_2979_07dc, |m| m.hash)
}

/// F6: a vehicle five metres in front of the player, asked for from the
/// title's creation queue (`spawn`, as the scripts' command `0x4a80260`
/// does); [`try_pending_car`] then looks for it for ten seconds.
fn spawn_car() {
    spawn_car_model(car_model());
}

fn spawn_car_model(model: u64) {
    if PENDING_CAR.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        tracing::warn!("mods: F6 ignored while a vehicle request is pending");
        return;
    }
    let Some(ped) = player_ped() else { return };
    let Some(at) = invoke("GET_ENTITY_COORDS", Call::new().handle(ped).boolean(true)) else { return };
    let [x, y, z, _] = floats(&at);
    // GTA VI's headings are radians; ahead is (-sin, cos), as in GTA V.
    let heading = invoke("GET_ENTITY_HEADING", Call::new().handle(ped)).map(|r| f32::from_bits(r[0] as u32)).unwrap_or(0.0);
    let (s, c) = heading.sin_cos();
    let at = [x - 5.0 * s, y + 5.0 * c, z, 0.0];
    invoke("REQUEST_MODEL", Call::new().word(model));
    if let Some(id) = spawn::request_vehicle(model, at, heading) {
        *PENDING_CAR.lock().unwrap_or_else(|e| e.into_inner()) = Some((model, at, Instant::now(), id));
    }
}

static PENDING_CAR: Mutex<Option<(u64, [f32; 4], Instant, i32)>> = Mutex::new(None);

/// The requested vehicle, once the queue has made it: the closest one of its
/// model where it was asked for (`GET_CLOSEST_VEHICLE`; flags 0, then 0x7000
/// for the kinds of vehicle flags 0 leaves out).
fn try_pending_car() {
    let Ok(mut pending) = PENDING_CAR.try_lock() else { return };
    let Some((model, at, since, id)) = *pending else { return };
    // The creation callback's vehicle, given to a script (`spawn::made`): where it is now.
    if let Some((handle, entity, owned)) = spawn::take_made(id) {
        let now = invoke("GET_ENTITY_COORDS", Call::new().handle(handle).boolean(true)).map(|r| floats(&r));
        tracing::info!(
            handle = format_args!("{:#x} {:#x}", handle[0], handle[1]),
            entity = format_args!("{entity:#x}"),
            owned,
            asked = ?at,
            now = ?now,
            ms = since.elapsed().as_millis() as u64,
            "mods: car made"
        );
        *pending = None;
        return;
    }
    if since.elapsed().as_secs() > 10 {
        tracing::warn!(model = format_args!("{model:#x}"), "mods: no car found 10 s after the request");
        *pending = None;
        return;
    }
    for flags in [0, 0x7000] {
        let Some(car) = invoke("GET_CLOSEST_VEHICLE", Call::new().vector(at).float(10.0).word(model).int(flags)) else { return };
        if car[0] != 0 {
            tracing::info!(car = format_args!("{:#x} {:#x}", car[0], car[1]), at = ?at, ms = since.elapsed().as_millis() as u64, "mods: car made");
            *pending = None;
            return;
        }
    }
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
