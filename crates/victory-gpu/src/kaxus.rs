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

use std::ffi::c_void;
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

struct Dll {
    init: Init,
    render: Render,
    wndproc: WndProc,
    is_open: IsOpen,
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
        };
        tracing::info!(path = %path.to_string_lossy(), "kaxus menu: DLL loaded (Insert opens it)");
        Some(dll)
    }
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
