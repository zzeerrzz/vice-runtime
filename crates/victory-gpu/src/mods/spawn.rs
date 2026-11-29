//! Making a vehicle (v1.0.2.1), the way the scripts' command at RVA
//! `0x4a80260` does it, without a script's callback.
//!
//! **GTA VI makes vehicles asynchronously.** That command (14 slots) takes a
//! request of 12 slots (model, model set, 0, `(0, -1)`, position as a vector,
//! heading, flags, ...) and a reference to a script function, the callback
//! that gets the vehicle once it exists. Its implementation (`0x144ab82c0`)
//! checks the request (`0x144ab8720`: position bounds, `0x144ab8800`: a
//! vehicle model), builds the creation parameters (`0x145285ab0`, then
//! `0x144ab8920`) and hands them to the creation queue (`0x1407920b0`) with
//! made, failed and may-go-on functors. The title's functors are tied to a
//! running script and look every request up in that script's callback table;
//! a made-up script id leaves an orphaned lookup. We use stable Victory
//! callbacks instead. The queue makes the vehicle on a later frame and calls
//! [`made`] (on its own thread). There we do what the title's callback
//! (`0x144ab8fc0`) does for a script: give the vehicle to the script that
//! asked (`0x140cb5900` with that script's handler, script object
//! `0x144f61f30(id)` +0x378, unless the script has ended, +0x344 == 7), then
//! make its script handle (`0x1402a6520`, 16 bytes). A vehicle nobody owns was
//! made (the callback got it) but never seen: the population clean-up took it.
//! The script is the one running when F6 is handled (`0x144f61e80`, on a
//! script's thread, see `pump`). Done under the commands' lock, as the command is.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use super::BASE;

/// The command's code around the steps we redo: checked before anything is called.
const GUARD: [(usize, &[u8]); 2] = [
    (
        0x4ab_8343,
        &[
            0x48, 0x8d, 0x9c, 0x24, 0x60, 0x01, 0x00, 0x00, 0x48, 0x89, 0xd9, 0xe8, 0x5d, 0xd7,
            0x7c, 0x00, 0xb0, 0x01, 0x66, 0xc7, 0x83, 0x30, 0x07, 0x00,
        ],
    ),
    (
        0x4ab_8446,
        &[
            0x49, 0x89, 0xd8, 0x48, 0x89, 0x41, 0x18, 0xc5, 0xf8, 0x77, 0xe8, 0x5b, 0x9c, 0xcd,
            0xfb, 0x89,
        ],
    ),
];
const LOCK: usize = 0xaad_44e0;
const LOCK_TAKE: usize = 0x4b40;
const LOCK_GIVE: usize = 0x4d9_dab0;
const CHECK_PLACE: usize = 0x4ab_8720;
const CHECK_MODEL: usize = 0x4ab_8800;
const CREATION_NEW: usize = 0x528_5ab0;
const CREATION_FILL: usize = 0x4ab_8920;
const QUEUE: usize = 0x79_20b0;
const CREATION_PART_FREE: usize = 0x528_58a0;
const FREE: usize = 0x4d9_c130;
const RELEASE: usize = 0x522_4170;
/// The script running on this thread: `fn(*mut u32)`.
const CURRENT_SCRIPT: usize = 0x4f6_1e80;
/// A script's object by id (0: none): `fn(u32) -> usize`; +0x344 state (7: ended), +0x378 handler.
const SCRIPT_BY_ID: usize = 0x4f6_1f30;
/// Gives an entity to a script handler (a mission entity): `fn(entity, 0, 0, 0, handler, 0)`.
const ADOPT: usize = 0xcb_5900;
/// An entity's script handle (16 bytes): `fn(entity, *mut [u32; 4], 2)`.
const HANDLE_OF: usize = 0x2a_6520;

/// The script that asked for the pending vehicle.
static ASKER: AtomicU32 = AtomicU32::new(0);
/// What [`made`] got, per request: request id, script handle, entity address, whether a
/// script took it. Several requests can be in flight (the menu's preview and a spawn).
static MADE: Mutex<Vec<(i32, [u64; 2], u64, bool)>> = Mutex::new(Vec::new());

/// The vehicle made for request `id`, once [`made`] has had it: its handle, its address
/// and whether a script owns it.
pub(super) fn take_made(id: i32) -> Option<([u64; 2], u64, bool)> {
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let at = made.iter().position(|m| m.0 == id)?;
    let (_, handle, entity, owned) = made.remove(at);
    Some((handle, entity, owned))
}

// The title's callbacks at 0x144ab8e10/60/fc0 are script callbacks. They look
// the request id up in the running script's table, which our request does not
// enter. Calling them with script id 0 leaves an orphaned lookup that can fault
// long after F6. The queue copies these four-word function objects by value, so
// stable Victory callbacks with trivial data are sufficient here.
static CALLBACK_DATA: u8 = 0;

unsafe extern "C" fn made(_data: *const u8, id: i32, vehicle: u64) {
    let base = BASE.load(Ordering::Acquire);
    let script = ASKER.load(Ordering::Acquire);
    let mut owned = false;
    let mut handle = [0u32; 4];
    if vehicle != 0 {
        // SAFETY: the title's functions, called as its own callback calls them.
        unsafe {
            let by_id: unsafe extern "C" fn(u32) -> usize = std::mem::transmute(base + SCRIPT_BY_ID);
            let object = if script != 0 { by_id(script) } else { 0 };
            if object != 0 && *((object + 0x344) as *const u8) != 7 {
                let handler = *((object + 0x378) as *const usize);
                if handler != 0 {
                    let adopt: unsafe extern "C" fn(u64, u64, u32, u64, usize, u8) = std::mem::transmute(base + ADOPT);
                    adopt(vehicle, 0, 0, 0, handler, 0);
                    owned = true;
                }
            }
            let handle_of: unsafe extern "C" fn(u64, *mut [u32; 4], i32) = std::mem::transmute(base + HANDLE_OF);
            handle_of(vehicle, &mut handle, 2);
        }
    }
    let handle = [u64::from(handle[0]) | u64::from(handle[1]) << 32, u64::from(handle[2]) | u64::from(handle[3]) << 32];
    tracing::info!(
        id,
        vehicle = format_args!("{vehicle:#x}"),
        script,
        owned,
        handle = format_args!("{:#x} {:#x}", handle[0], handle[1]),
        "mods spawn: creation callback"
    );
    let mut list = MADE.lock().unwrap_or_else(|e| e.into_inner());
    // Requests nobody took within a few seconds are forgotten (at most a few kept).
    if list.len() >= 64 {
        list.remove(0);
    }
    list.push((id, handle, vehicle, owned));
}

unsafe extern "C" fn failed(_data: *const u8, id: i32) {
    tracing::warn!(id, "mods spawn: creation failed");
}

unsafe extern "C" fn may_go_on(_data: *const u8) -> u8 {
    1
}

unsafe extern "C" fn copy_nop(_to: *mut u8, _from: *const u8) {}

unsafe extern "C" fn drop_nop(_data: *mut u8) {}

/// The creation parameters (0x732 bytes used; the command keeps them in 0x740).
#[repr(C, align(32))]
struct Creation([u8; 0x800]);

/// The request, as the command takes it (12 slots).
#[repr(C, align(32))]
struct Request([u64; 12]);

fn matches(base: usize) -> bool {
    GUARD.iter().all(|(rva, bytes)| {
        // SAFETY: bytes of the title's code section.
        unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) == *bytes }
    })
}

/// Asks the title for a vehicle of `model` at `at` (x, y, z), turned
/// `heading` radians. The creation queue's request number, or `None` if the
/// request was refused (not this build, a model that is not a vehicle, a
/// place out of bounds, the queue full).
pub(super) fn request_vehicle(model: u64, at: [f32; 4], heading: f32) -> Option<i32> {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 || !matches(base) {
        tracing::warn!("mods spawn: not the build this was made for");
        return None;
    }
    let f = |rva: usize| base + rva;
    let mut request = Box::new(Request([0; 12]));
    request.0[0] = model;
    request.0[3] = 0xffff_ffff_0000_0000;
    request.0[4] = u64::from(at[0].to_bits()) | u64::from(at[1].to_bits()) << 32;
    request.0[5] = u64::from(at[2].to_bits());
    request.0[6] = u64::from(heading.to_bits());
    // Flags, bytes 0x38..0x3a: as the scripts pass them, without the byte that ties the request to a script.
    request.0[7] = 0x1_0000;
    let req = request.0.as_mut_ptr().cast::<u8>();
    // The script running now (we are on a script's thread): it will own the vehicle.
    let mut script = 0u32;
    // SAFETY: writes the current script's id.
    unsafe {
        let current: unsafe extern "C" fn(*mut u32) = std::mem::transmute(f(CURRENT_SCRIPT));
        current(&mut script);
    }
    if script == 0 {
        tracing::warn!("mods spawn: no script running on this thread, the vehicle would have no owner");
        return None;
    }
    ASKER.store(script, Ordering::Release);
    // SAFETY: the title's functions, called as its command calls them (same arguments, same
    // order, under the same lock), on a thread that runs scripts (`pump`).
    unsafe {
        let call1: unsafe extern "C" fn(usize) = std::mem::transmute(f(LOCK_TAKE));
        let lock = f(LOCK);
        call1(lock);
        let check: unsafe extern "C" fn(*mut u8, usize) -> u8 = std::mem::transmute(f(CHECK_PLACE));
        let check_model: unsafe extern "C" fn(*mut u8, usize) -> u8 =
            std::mem::transmute(f(CHECK_MODEL));
        let give: unsafe extern "C" fn(usize) = std::mem::transmute(f(LOCK_GIVE));
        if check(req, 0) == 0 || check_model(req, 0) == 0 {
            give(lock);
            tracing::warn!(model = format_args!("{model:#x}"), at = ?at, "mods spawn: request refused (place or model)");
            return None;
        }
        let mut creation = Box::new(Creation([0; 0x800]));
        let c = creation.0.as_mut_ptr();
        let new: unsafe extern "C" fn(*mut u8) = std::mem::transmute(f(CREATION_NEW));
        new(c);
        c.add(0x730).cast::<u16>().write_unaligned(0x10);
        let flags = *req.add(0x48);
        *c.add(0x691) = 1;
        *c.add(0x693) = flags;
        *c.add(0x694) = flags;
        *c.add(0x696) = 1;
        let fill: unsafe extern "C" fn(*mut u8, *mut u8, u32) =
            std::mem::transmute(f(CREATION_FILL));
        fill(req, c, 0);
        // Four-word function objects: stable data, call, copy, destruction.
        // None of our callbacks touches the script registry.
        let data = std::ptr::addr_of!(CALLBACK_DATA) as usize;
        let made = [
            data,
            made as *const () as usize,
            copy_nop as *const () as usize,
            drop_nop as *const () as usize,
        ];
        let failed = [
            data,
            failed as *const () as usize,
            copy_nop as *const () as usize,
            drop_nop as *const () as usize,
        ];
        let go_on = [
            data,
            may_go_on as *const () as usize,
            copy_nop as *const () as usize,
            drop_nop as *const () as usize,
        ];
        let queue: unsafe extern "C" fn(*const usize, *const usize, *mut u8, *const usize) -> i32 =
            std::mem::transmute(f(QUEUE));
        let id = queue(made.as_ptr(), failed.as_ptr(), c, go_on.as_ptr());
        // The parameters' clean-up, as the command does it.
        c.add(0x350).cast::<u64>().write_unaligned(0x16);
        let part_free: unsafe extern "C" fn(*mut u8) = std::mem::transmute(f(CREATION_PART_FREE));
        part_free(c.add(0x280));
        let free: unsafe extern "C" fn(usize) = std::mem::transmute(f(FREE));
        c.add(0x158).cast::<u64>().write_unaligned(0x10);
        c.add(0x144).cast::<u32>().write_unaligned(0);
        let p = c.add(0x148).cast::<usize>().read_unaligned();
        if p != 0 {
            free(p);
        }
        c.add(0x140).cast::<u32>().write_unaligned(0);
        c.add(0x148).cast::<u64>().write_unaligned(0);
        let release: unsafe extern "C" fn(u64) = std::mem::transmute(f(RELEASE));
        release(c.add(0x130).cast::<u64>().read_unaligned());
        c.add(0xcc).cast::<u32>().write_unaligned(0);
        let p = c.add(0xd0).cast::<usize>().read_unaligned();
        if p != 0 {
            free(p);
        }
        give(lock);
        if id == -1 {
            tracing::warn!(
                model = format_args!("{model:#x}"),
                "mods spawn: the creation queue refused the request"
            );
            return None;
        }
        tracing::info!(id, script, model = format_args!("{model:#x}"), at = ?at, "mods spawn: vehicle requested");
        Some(id)
    }
}
