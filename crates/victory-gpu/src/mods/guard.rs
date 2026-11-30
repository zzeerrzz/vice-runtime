//! A guard on a crash of the title's own code that the vehicle editor leads to.
//!
//! `0x140735990` resolves an attachment point of an entity: a group of the entity's model by
//! hash (`0x140134920`), then an item of that group by id (`0x1401348f0`), and reads the item
//! without checking it was found. A custom item added to a vehicle whose model has no such
//! item (Vehicle > Editor, some slots) made it read null: the run of 2026-11-29 22:57 closed
//! 3 s after `ADD_VEHICLE_CUSTOM_ITEM 0x3420b72a`. The call is sent through [`stub`]: when the
//! item is not found, it hands back [`EMPTY`], whose method +0x48 returns null, and the title
//! then skips the block (as it does for a null there).

use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};

/// `call 0x1401348f0; mov rbx, rax` in `0x140735990`.
const SITE: usize = 0x735a36;
const SITE_BYTES: [u8; 8] = [0xe8, 0xb5, 0xee, 0x9f, 0xff, 0x48, 0x89, 0xc3];
/// Eight bytes of `int3` padding after that function.
const SLOT: usize = 0x735c08;
/// The item lookup the site calls.
const LOOKUP: usize = 0x1348f0;

/// The lookup's address, for [`stub`].
#[unsafe(no_mangle)]
static VICTORY_ATTACH_LOOKUP: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn nothing(_: usize, _: usize) -> usize {
    0
}

/// A stand-in item: every method returns null; its fields are zero.
#[repr(C)]
struct Empty {
    vtable: &'static [unsafe extern "system" fn(usize, usize) -> usize; 32],
    fields: [u64; 31],
}

static NOTHING: [unsafe extern "system" fn(usize, usize) -> usize; 32] = [nothing; 32];
#[unsafe(no_mangle)]
static VICTORY_ATTACH_EMPTY: Empty = Empty { vtable: &NOTHING, fields: [0; 31] };

std::arch::global_asm!(
    ".p2align 4",
    ".def victory_attach_guard",
    ".scl 3",
    ".type 32",
    ".endef",
    "victory_attach_guard:",
    ".seh_proc victory_attach_guard",
    "sub rsp, 0x28",
    ".seh_stackalloc 0x28",
    ".seh_endprologue",
    "call qword ptr [rip + VICTORY_ATTACH_LOOKUP]",
    "add rsp, 0x28",
    "test rax, rax",
    "jnz 2f",
    "lea rax, [rip + VICTORY_ATTACH_EMPTY]",
    "2:",
    // The replaced `mov rbx, rax`.
    "mov rbx, rax",
    "ret",
    ".seh_endproc",
);

unsafe extern "C" {
    #[link_name = "victory_attach_guard"]
    fn stub();
}

/// Puts the guard in place (from `mods::attach`, before the title runs).
pub(super) fn attach(base: usize) {
    let site = (base + SITE) as *mut u8;
    let slot = (base + SLOT) as *mut u8;
    // SAFETY: the title's image is mapped; 8 and 8 bytes of its code are read.
    let (found, padding) = unsafe { (std::slice::from_raw_parts(site, 8), std::slice::from_raw_parts(slot, 8)) };
    if found != SITE_BYTES || padding != [0xcc; 8] {
        tracing::warn!(site = ?found, slot = ?padding, "mods: attachment guard: not the build it was made for, left off");
        return;
    }
    VICTORY_ATTACH_LOOKUP.store(base + LOOKUP, Ordering::Release);
    let disp = (slot as i64 - (site as i64 + 6)) as i32;
    let mut call = [0xffu8, 0x15, 0, 0, 0, 0, 0x90, 0x90];
    call[2..6].copy_from_slice(&disp.to_le_bytes());
    let mut old = 0;
    // SAFETY: the slot and the eight bytes checked above, made writable for the copies; the slot
    // is written first, so the call never reads it half done.
    unsafe {
        if VirtualProtect(slot.cast(), 8, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            tracing::warn!("mods: attachment guard: could not write the slot");
            return;
        }
        std::ptr::write_unaligned(slot.cast::<u64>(), stub as *const () as usize as u64);
        VirtualProtect(slot.cast(), 8, old, &mut old);
        if VirtualProtect(site.cast(), 8, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            tracing::warn!("mods: attachment guard: could not write the call");
            return;
        }
        std::ptr::copy_nonoverlapping(call.as_ptr(), site, 8);
        VirtualProtect(site.cast(), 8, old, &mut old);
    }
    tracing::info!(at = format_args!("{:#x}", base + SITE), "mods: attachment guard in place (vehicle editor crash)");
}
