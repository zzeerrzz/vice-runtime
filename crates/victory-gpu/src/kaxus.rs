//! The Kaxus mod menu, a C++ DLL (`KaxusMenu.dll`, from the `kaxus-menu`
//! repository: NexusV2's Nexus UI and Click UI on ImGui), drawn on the
//! picture after the F1 menu.
//!
//! Off unless `VICTORY_KAXUS_MENU` names the DLL. Then:
//! - at the first present, [`draw`] loads it and gives it the device, our
//!   direct queue, the window and the back buffer's format (`kaxus_menu_init`);
//! - at every present it records the menu into our list, onto the back buffer,
//!   which it gets and leaves in COPY_DEST (`kaxus_menu_render`);
//! - the window procedure passes it every message ([`window_message`]); while
//!   the menu is shown it takes the keyboard and the clicks, and
//!   [`crate::MOD_MENU_OPEN`] keeps them from the title as F1 does.
//!
//! Insert, or RB + D-pad right on a pad, opens and closes it.

#![cfg(windows)]

use std::ffi::{CString, c_char, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::{Interface, PCSTR, PCWSTR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type Init = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, i32) -> i32;
type Render = unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32);
type WndProc = unsafe extern "C" fn(*mut c_void, u32, usize, isize) -> i32;
type IsOpen = unsafe extern "C" fn() -> i32;
type SetVehicleCatalog = unsafe extern "C" fn(*const VehicleCatalogWire, usize);
type TakeVehicleSpawn = unsafe extern "C" fn(*mut u64) -> i32;
type GameplayOptions = unsafe extern "C" fn() -> u32;
/// A menu value by index (`gameplay_value`).
type GameplayValue = unsafe extern "C" fn(i32) -> f32;
type TakeCommand = unsafe extern "C" fn(*mut MenuCommand) -> i32;
type SetList = unsafe extern "C" fn(i32, *const ListEntryWire, usize);

/// A command the menu queued (`kaxus_menu_take_command`, KaxusMenuDll.cpp `KaxusCommand`).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct MenuCommand {
    pub kind: u32,
    pub a: u32,
    pub b: u64,
    pub c: u64,
}

const _: () = assert!(std::mem::size_of::<MenuCommand>() == 24);

/// Command kinds (KaxusMenuDll.cpp keeps the same numbers).
pub(crate) mod command {
    pub const PREVIEW_SET: u32 = 1; // b = model
    pub const PREVIEW_CLEAR: u32 = 2;
    pub const GIVE_WEAPON: u32 = 10; // a = weapon hash
    pub const GIVE_ALL_WEAPONS: u32 = 11;
    pub const VEHICLE_REFRESH: u32 = 20;
    pub const VEHICLE_ITEM_ADD: u32 = 21; // a = item hash
    pub const VEHICLE_ITEM_REMOVE: u32 = 22; // a = item hash
    pub const VEHICLE_TINT: u32 = 23; // a = 0xRRGGBB
    pub const OUTFIT_REFRESH: u32 = 30;
    pub const OUTFIT_STRIP: u32 = 31; // a = item hash
    pub const OUTFIT_VARIANT: u32 = 32; // a = item hash, b = variant
    pub const OUTFIT_ADD: u32 = 33; // a = item hash, b = variant (puts a piece back on)
    pub const MONEY_REFRESH: u32 = 40;
    pub const GIVE_MONEY: u32 = 41; // b = amount (dollars)
    pub const VEHICLE_FLIP: u32 = 24; // the current vehicle back on its wheels
    pub const PLAYER_CLEAN: u32 = 50; // blood, dirt and wetness off the character, once
    pub const TELEPORT_WAYPOINT: u32 = 60; // World > Teleport to Waypoint
    pub const PROGRESS_BASELINE: u32 = 70; // Recovery > Progress > Take Baseline
    pub const PROGRESS_COMPARE: u32 = 71; // Recovery > Progress > Compare to Baseline
}

/// Values the menu holds (`kaxus_menu_gameplay_value`), by index.
pub(crate) mod value {
    pub const ENGINE_MULTIPLIER: i32 = 0; // Vehicle > Handling > Engine Multiplier, 1 to 2
    pub const CLOCK_HOUR: i32 = 1; // World > Time > Hour, 0 to 23
    pub const CLOCK_MINUTE: i32 = 2; // World > Time > Minute, 0 to 59
    pub const FORCE_OUTFIT: i32 = 4; // World > All Peds Force Outfit, 1 = on
    pub const CLOCK_SPEED: i32 = 3; // World > Time > Seconds per game minute, 0.5 to 60 (the game's 5)
}

/// Lists sent to the menu (`kaxus_menu_set_list`).
pub(crate) mod list {
    pub const WEAPONS: i32 = 1; // id = hash, a = group order, name, group
    pub const VEHICLE_ITEMS: i32 = 2; // id = hash, a = slot, b = installed (0/1, 2 unknown), name
    pub const OUTFIT_ITEMS: i32 = 3; // id = hash, a = variant, name
    pub const MONEY: i32 = 4; // one entry: id = cash held, name = "Cash: $N"
}

#[repr(C)]
struct ListEntryWire {
    id: u64,
    a: u32,
    b: u32,
    name: *const c_char,
    group: *const c_char,
}

const _: () = assert!(std::mem::size_of::<ListEntryWire>() == 32);

/// One entry of a list for the menu.
pub(crate) struct ListEntry {
    pub id: u64,
    pub a: u32,
    pub b: u32,
    pub name: String,
    pub group: String,
}

#[repr(C)]
struct VehicleCatalogWire {
    hash: u64,
    label: u32,
    class_index: u8,
    reserved: [u8; 3],
    name: *const c_char,
}

const _: () = assert!(std::mem::size_of::<VehicleCatalogWire>() == 24);

pub(crate) struct VehicleCatalogEntry {
    pub hash: u64,
    pub label: u32,
    pub class_index: u8,
    pub name: String,
}

struct Dll {
    init: Init,
    render: Render,
    wndproc: WndProc,
    is_open: IsOpen,
    set_vehicle_catalog: SetVehicleCatalog,
    take_vehicle_spawn: TakeVehicleSpawn,
    gameplay_options: GameplayOptions,
    /// Optional (a DLL from before them still loads).
    take_command: Option<TakeCommand>,
    set_list: Option<SetList>,
    gameplay_value: Option<GameplayValue>,
}

/// Set once `kaxus_menu_init` succeeded; window messages go to the DLL only then.
static READY: AtomicBool = AtomicBool::new(false);
/// `kaxus_menu_init` failed: the menu is off for the run.
static FAILED: AtomicBool = AtomicBool::new(false);

fn dll() -> Option<&'static Dll> {
    static DLL: OnceLock<Option<Dll>> = OnceLock::new();
    DLL.get_or_init(load).as_ref()
}

fn load() -> Option<Dll> {
    let path = std::env::var_os("VICTORY_KAXUS_MENU")?;
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).chain([0]).collect();
    // SAFETY: a library the user named; its exports are looked up by name below.
    let module = match unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) } {
        Ok(module) => module,
        Err(err) => {
            tracing::warn!(path = %path.to_string_lossy(), %err, "kaxus menu: could not load the DLL");
            return None;
        }
    };
    let find = |name: &'static [u8]| {
        // SAFETY: a nul-terminated name, in the module just loaded.
        let found = unsafe { GetProcAddress(module, PCSTR(name.as_ptr())) };
        if found.is_none() {
            tracing::warn!(export = %String::from_utf8_lossy(&name[..name.len() - 1]), "kaxus menu: export missing");
        }
        found
    };
    // SAFETY: the exports of KaxusMenuDll.cpp, with these signatures.
    unsafe {
        let dll = Dll {
            init: std::mem::transmute::<_, Init>(find(b"kaxus_menu_init\0")?),
            render: std::mem::transmute::<_, Render>(find(b"kaxus_menu_render\0")?),
            wndproc: std::mem::transmute::<_, WndProc>(find(b"kaxus_menu_wndproc\0")?),
            is_open: std::mem::transmute::<_, IsOpen>(find(b"kaxus_menu_is_open\0")?),
            set_vehicle_catalog: std::mem::transmute::<_, SetVehicleCatalog>(find(b"kaxus_menu_set_vehicle_catalog\0")?),
            take_vehicle_spawn: std::mem::transmute::<_, TakeVehicleSpawn>(find(b"kaxus_menu_take_vehicle_spawn\0")?),
            gameplay_options: std::mem::transmute::<_, GameplayOptions>(find(b"kaxus_menu_gameplay_options\0")?),
            take_command: GetProcAddress(module, PCSTR(b"kaxus_menu_take_command\0".as_ptr()))
                .map(|f| std::mem::transmute::<_, TakeCommand>(f)),
            set_list: GetProcAddress(module, PCSTR(b"kaxus_menu_set_list\0".as_ptr()))
                .map(|f| std::mem::transmute::<_, SetList>(f)),
            gameplay_value: GetProcAddress(module, PCSTR(b"kaxus_menu_gameplay_value\0".as_ptr()))
                .map(|f| std::mem::transmute::<_, GameplayValue>(f)),
        };
        tracing::info!(path = %path.to_string_lossy(), "kaxus menu: DLL loaded (Insert opens it)");
        Some(dll)
    }
}

/// Gives the DLL an owned copy of the title's vehicle registry. The strings
/// only need to live through the call; KaxusMenu copies them immediately.
pub(crate) fn set_vehicle_catalog(entries: &[VehicleCatalogEntry]) {
    let Some(dll) = dll() else { return };
    let names: Vec<CString> = entries
        .iter()
        .map(|entry| CString::new(entry.name.as_bytes()).unwrap_or_else(|_| CString::new("Vehicle").unwrap()))
        .collect();
    let wire: Vec<VehicleCatalogWire> = entries
        .iter()
        .zip(&names)
        .map(|(entry, name)| VehicleCatalogWire {
            hash: entry.hash,
            label: entry.label,
            class_index: entry.class_index,
            reserved: [0; 3],
            name: name.as_ptr(),
        })
        .collect();
    // SAFETY: the records and their strings stay alive for the call; the DLL copies both.
    unsafe { (dll.set_vehicle_catalog)(wire.as_ptr(), wire.len()) };
    tracing::info!(vehicles = wire.len(), "kaxus menu: vehicle catalog sent");
}

/// A vehicle chosen in either the Click UI or Nexus UI. Polled from the
/// script-thread pump so creation never runs on the render thread.
pub(crate) fn take_vehicle_spawn() -> Option<u64> {
    let dll = dll()?;
    let mut model = 0;
    // SAFETY: a valid out pointer for the duration of the call.
    (unsafe { (dll.take_vehicle_spawn)(&mut model) } != 0 && model != 0).then_some(model)
}

/// The next command the menu queued, if any (polled on a script's thread by `mods::pump`).
pub(crate) fn take_command() -> Option<MenuCommand> {
    let take = dll()?.take_command?;
    let mut command = MenuCommand::default();
    // SAFETY: a valid out pointer for the call.
    (unsafe { take(&mut command) } != 0).then_some(command)
}

/// Gives the menu a list (weapons, vehicle items, outfit items); the DLL copies it at once.
pub(crate) fn set_list(kind: i32, entries: &[ListEntry]) {
    let Some(set) = dll().and_then(|dll| dll.set_list) else { return };
    let clean = |text: &str| CString::new(text.replace('\0', "")).unwrap_or_default();
    let names: Vec<CString> = entries.iter().map(|e| clean(&e.name)).collect();
    let groups: Vec<CString> = entries.iter().map(|e| clean(&e.group)).collect();
    let wire: Vec<ListEntryWire> = entries
        .iter()
        .zip(names.iter().zip(&groups))
        .map(|(e, (name, group))| ListEntryWire { id: e.id, a: e.a, b: e.b, name: name.as_ptr(), group: group.as_ptr() })
        .collect();
    // SAFETY: the records and their strings live through the call; the DLL copies them.
    unsafe { set(kind, wire.as_ptr(), wire.len()) };
}

/// Options selected in either Kaxus UI. The DLL publishes this as an atomic
/// snapshot, so the game's script thread never touches ImGui command state.
pub(crate) fn gameplay_options() -> u32 {
    dll().map_or(0, |dll| unsafe { (dll.gameplay_options)() })
}

/// A value the menu holds ([`value`]), `None` with a DLL that has no such export or a value
/// that is not a finite number.
pub(crate) fn gameplay_value(index: i32) -> Option<f32> {
    let get = dll()?.gameplay_value?;
    // SAFETY: the DLL's export, which only reads an atomic snapshot.
    Some(unsafe { get(index) }).filter(|v| v.is_finite())
}

/// Records the menu onto `back` (in COPY_DEST, left in COPY_DEST) at the end of `list`.
pub(crate) fn draw(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    (width, height): (u32, u32),
    format: DXGI_FORMAT,
    hwnd: HWND,
) {
    if FAILED.load(Ordering::Relaxed) {
        return;
    }
    let Some(dll) = dll() else { return };
    // SAFETY: live interfaces for the length of the calls; the DLL takes its own references.
    unsafe {
        if !READY.load(Ordering::Acquire) {
            if (dll.init)(device.as_raw(), queue.as_raw(), hwnd.0, format.0) == 0 {
                tracing::warn!("kaxus menu: init failed, off for this run");
                FAILED.store(true, Ordering::Relaxed);
                return;
            }
            READY.store(true, Ordering::Release);
        }
        (dll.render)(list.as_raw(), back.as_raw(), width, height);
        crate::MOD_MENU_OPEN.store((dll.is_open)() != 0, Ordering::Relaxed);
    }
}

/// A message to the title's window, for the menu first: true when the menu took it
/// (the title must not see it).
pub fn window_message(hwnd: *mut c_void, message: u32, wparam: usize, lparam: isize) -> bool {
    if !READY.load(Ordering::Acquire) {
        return false;
    }
    let Some(dll) = dll() else { return false };
    // SAFETY: the export, called on the window's thread as a window procedure would be.
    unsafe { (dll.wndproc)(hwnd, message, wparam, lparam) != 0 }
}
