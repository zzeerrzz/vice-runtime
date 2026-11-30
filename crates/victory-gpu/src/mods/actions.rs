//! What the Kaxus menu asks for, done on a script's thread by [`super::pump`]:
//! vehicle god mode and auto repair, the vehicle catalog's names, the preview
//! vehicle in the world, the vehicle editor (custom items, tint), weapons and
//! the outfit worn.
//!
//! Addresses and layouts from viper (https://github.com/viper-community/viper,
//! GPL-3.0-or-later, copied in `reference/viper/`, `viper-layout-game.rs`),
//! written for this same `game_scarlett_master.exe` 1.0.2.1; all 245 of its
//! sites were checked byte for byte against it. Every pointer the title hands
//! us is read through [`read`] (copies that cannot fault) and every count is
//! bounded as viper bounds it.

use std::sync::Mutex;
use std::sync::atomic::Ordering;

use super::trace::read;
use super::{BASE, Call, Handle, current_vehicle, entity_of, invoke, player_ped, spawn};
use crate::kaxus::{ListEntry, MenuCommand, command, list};

// --- Vehicles (viper: "Vehicles: repair, upright, speed, invincibility") ---
/// The entity-component world the component functions take: `*(u64*)ECS_WORLD`.
const ECS_WORLD: usize = 0xab5_6e30;
/// `HealthComp* GetOrCreateHealthComponent(world, CEntity*)`.
const HEALTH_COMPONENT_CREATE: usize = 0x1a6_1c00;
/// In a vehicle's health component: bits 0b111 make the game reject all damage.
const VEH_DAMAGE_PROOF: usize = 0x2b0;
const VEH_DAMAGE_PROOF_ALL: u8 = 0b111;
/// `void Vehicle_RequestFix(CVehicle*)`: the game's full repair, on the next frame.
const VEHICLE_REQUEST_FIX: usize = 0x1d1_b1c0;
/// `void Vehicle_DeleteDeferred(CVehicle*, u32 0)`: queues the vehicle for deletion.
const VEHICLE_DELETE: usize = 0x9e_a7e0;
/// `AppearanceComp* (u32 entityId)`, and its fields.
const VEHICLE_APPEARANCE_COMPONENT: usize = 0x4e6_8150;
const APPEARANCE_ALLOWED_COUNT: u64 = 772;
const APPEARANCE_ALLOWED_LIST: u64 = 776;
const APPEARANCE_INSTALLED: u64 = 656;
const APPEARANCE_INSTALLED_COUNT: u64 = 12;
const APPEARANCE_INSTALLED_LIST: u64 = 16;
const APPEARANCE_INSTALLED_MAX: u32 = 256;
const APPEARANCE_ITEM_DEF_USABLE: u64 = 25;
const APPEARANCE_ITEM_DEF_HASH: u64 = 32;
const APPEARANCE_ITEM_DEF_SLOT: u64 = 40;
const APPEARANCE_ITEMS_MAX: u32 = 512;

// --- Text (viper: "Models") ---
/// `const char* Text_GetString(u32 label, bool emptyIfMissing)`; takes its own lock.
const TEXT_GET_STRING: usize = 0x10f_bf80;

// --- Weapons (viper: "Weapons") ---
const ITEMDEF_REGISTRY: usize = 0xabb_75a0;
const ITEMDEF_ENTRIES: u64 = 0x58;
const ITEMDEF_COUNT: u64 = 0x60;
const ITEMDEF_ENTRY_SIZE: u64 = 104;
const ITEMDEF_ENTRY_REC: u64 = 8;
const ITEMDEF_REC_HASH: u64 = 0x08;
const ITEMDEF_REC_TYPE: u64 = 0x10;
const ITEM_TYPE_WEAPON: u32 = 0xe68a_4a98;
const HIDDEN_WEAPONS: [u32; 3] = [0x86c4_f67d, 0x0621_0773, 0x3858_6be1];
/// `bool ItemDef_GetNameLabel(u32 itemHash, u32* outLabel, bool pickupVariant)`.
const ITEMDEF_NAME_LABEL: usize = 0x306_1ef0;
/// `WeaponInfo* WeaponInfo_FindByHash(u32)`: only loaded weapons; `*(info+0x10)+0x2c` = group.
const WEAPON_INFO_FIND: usize = 0x8_1790;
const WEAPON_GROUPS: [(u32, &str); 13] = [
    (0x451b_04bc, "Machine gun"),
    (0x18d5_fa97, "Pistol"),
    (0xdc8f_b3e9, ""),
    (0xbe5b_8969, "Revolver"),
    (0x39d5_c192, "Rifle"),
    (0x3343_1399, "Shotgun"),
    (0xc6e9_a5c5, "SMG"),
    (0xb7bb_d827, "Sniper"),
    (0xd493_21d4, "Melee"),
    (0xdce4_bb7d, ""),
    (0x5c4c_5883, "Thrown"),
    (0xa27a_4f9f, "Heavy"),
    (0x2926_8262, "Stun gun"),
];
/// `Inventory* Inventory_Get(u32 entityId)`; the item query is at +0x190.
const INVENTORY_GET: usize = 0x50a_b0d0;
const INVENTORY_QUERY: usize = 0x190;
/// `void Inventory_AddWeapon(inv+QUERY, u32* outTxn, WeaponGiveReq*, Callback*)`: queued; txn 0 = refused.
const INV_CAN_ADD_WEAPON: usize = 0x2ec_72c0;
const INV_ADD_WEAPON: usize = 0x2ee_4c60;
const GIVE_REQ_SIZE: usize = 0x88;
const GIVE_WEAPON_HASH: usize = 0x64;
const GIVE_REASON: usize = 0x70;
const GIVE_AMMO: usize = 0x74;
const GIVE_SLOT_HINT: usize = 0x78;
const SLOT_NONE: u32 = 0xa121_2100;
const REASON_PICKUP: u32 = 0xbc93_f7c8;
const CALLBACK_SIZE: usize = 0x70;
/// Rounds given with a weapon.
const GIVE_AMMO_ROUNDS: u32 = 250;

// --- Money (viper: inventory transactions) ---
/// Cash is an inventory item: « Argent » (`0x7c407083`, item type `0xbe9763a8` = currencies,
/// with « DacityCoin »), found in the item registry (`victory-items.txt`, 29/11).
const MONEY_ITEM: u32 = 0x7c40_7083;
/// `void Inventory_AddItemsByHash_Checked(Txn* query2, u32* outTxn, u32 hash, i64 count, u32 reason,
/// u8* flag)`: adds items of a definition as a queued transaction, the way a picked-up item goes in
/// (`query2` = `*(inventory + QUERY + 8)`, reason [`ITEM_ADD_REASON`], flag 0); refused = the
/// "none" transaction.
const INV_ADD_ITEMS_CHECKED: usize = 0x11f_c930;
const ITEM_ADD_REASON: u32 = 0xbc94_03c8;
/// `i32 Inventory_GetItemCountByHash(inv + QUERY, u32 hash)`: how many items of a definition.
const INV_ITEM_COUNT: usize = 0xd1_5860;
/// Frames after a gift before the amount is read again (the inventory applies it a moment later).
const MONEY_REFRESH_DELAY: u32 = 20;
/// The cap: « Argent » stops at 20 000 in the cash held and in the stash (29/11, 20:47: the first
/// gift filled both, the next ones were refused). It is a property of the item's definition,
/// the one the scripts read through command 0x3e8d940 `(item, 0xf8248dc6, 0) -> 20000`
/// (implementation 0x141729700 -> 0x141729740): `ItemDef* ItemRegistry_Find(registry, u32 hash)`
/// (0x140b1ed80, registry `*0x14abb75a0`), then the definition's properties, u16 count at +0x48
/// and at +0x40 entries `{u64 value, u32 key}` of 16 bytes. Raising that value lets more in.
const ITEMDEF_FIND: usize = 0xb1_ed80;
const ITEMDEF_PROPS: u64 = 0x40;
const ITEMDEF_PROP_COUNT: u64 = 0x48;
const ITEMDEF_PROP_SIZE: u64 = 16;
const PROP_MAX_COUNT: u32 = 0xf824_8dc6;
/// The cap we put instead (below 2^31: the count the inventory returns is an i32).
const MONEY_CAP: u64 = 1_000_000_000;

// --- Outfits (viper: "Ped appearance: outfits") ---
const LOCK_ENTER: usize = 0x4b40;
const LOCK_LEAVE: usize = 0x4d9_dab0;
const OUTFIT_LOCK: usize = 0x789_5ab8;
/// `OutfitEntry* Outfit_Lookup(u32 outfit)` (under the outfit lock). The public item list is
/// `{u32 capacity, u32 count, Item*}` at +0x48. `OUTFIT_CAPTURE_PED` also keeps its 12-byte
/// captured variation records at +0x68; ambient peds can have only that second list populated.
const OUTFIT_LOOKUP: usize = 0x277_2490;
const OUTFIT_ITEM_COUNT: u64 = 0x4c;
const OUTFIT_ITEMS: u64 = 0x50;
const OUTFIT_ITEM_SIZE: u64 = 8;
const OUTFIT_CAPTURED_COUNT: u64 = 0x6c;
const OUTFIT_CAPTURED_ITEMS: u64 = 0x70;
const OUTFIT_CAPTURED_ITEM_SIZE: u64 = 12;
const OUTFIT_MAX_ITEMS: u32 = 255;
/// `bool Outfit_Request(u32 outfit, i32 owner, Functor32* done, Functor32* failed)`; owner 6 = scripts.
/// viper: `PhysicsComp* (u32 entityId)` and `void PhysComp_SetVelocity(comp, const float4*)` (m/s,
/// world axes): the preview is held still every frame, as YimMenu's preview zeroes its velocity.
const PHYSICS_COMPONENT: usize = 0x50b_b780;
const PHYSICS_SET_VELOCITY: usize = 0x1e_3b80;
const OUTFIT_REQUEST: usize = 0x279_93d0;
const OUTFIT_OWNER_SCRIPT: i32 = 6;

fn base() -> usize {
    BASE.load(Ordering::Acquire)
}

fn u8_at(at: u64) -> Option<u8> {
    read::<1>(at).map(|[b]| b)
}
fn u16_at(at: u64) -> Option<u16> {
    read::<2>(at).map(u16::from_le_bytes)
}
fn u32_at(at: u64) -> Option<u32> {
    read::<4>(at).map(u32::from_le_bytes)
}
fn u64_at(at: u64) -> Option<u64> {
    read::<8>(at).map(u64::from_le_bytes)
}

/// The entity id the component functions take (`CEntity + 0x9c`).
fn entity_id(entity: usize) -> Option<u32> {
    (entity != 0).then(|| u32_at(entity as u64 + 0x9c)).flatten()
}

/// The text of a label in the player's language (`None` when the game has none).
pub(super) fn text(label: u32) -> Option<String> {
    if label == 0 {
        return None;
    }
    // SAFETY: the game's text lookup (its own lock); the result is copied at once.
    unsafe {
        let get: extern "system" fn(u32, u8) -> *const std::ffi::c_char = std::mem::transmute(base() + TEXT_GET_STRING);
        let p = get(label, 1);
        if p.is_null() {
            return None;
        }
        let s = std::ffi::CStr::from_ptr(p).to_string_lossy().trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// "Make Name" for a vehicle model's two labels (+0x118 name, +0x11C make), or `None`.
pub(super) fn vehicle_display_name(name_label: u32, make_label: u32) -> Option<String> {
    match (text(make_label), text(name_label)) {
        (Some(make), Some(name)) => Some(format!("{make} {name}")),
        (None, Some(name)) => Some(name),
        (Some(make), None) => Some(make),
        (None, None) => None,
    }
}

/// An item's display name (weapons, vehicle items, clothing), through its name label.
fn item_name(hash: u32) -> Option<String> {
    let mut label = 0u32;
    // SAFETY: (u32, u32*, bool) -> bool; `label` outlives the call.
    let ok = unsafe {
        let f: extern "system" fn(u32, *mut u32, u8) -> u8 = std::mem::transmute(base() + ITEMDEF_NAME_LABEL);
        f(hash, &mut label, 0)
    };
    if ok == 0 { None } else { text(label) }
}

// ---------------------------------------------------------------------------------------------
// Vehicle god mode and auto repair
// ---------------------------------------------------------------------------------------------

static GOD_VEHICLE: Mutex<usize> = Mutex::new(0);

/// The damage-proof bits of a vehicle's health component (created if missing), on or off.
fn set_vehicle_proof(vehicle: usize, on: bool) -> bool {
    let b = base();
    // SAFETY: a global of the title; the game's own get-or-create, as the damage code calls it.
    unsafe {
        let world = std::ptr::read_volatile((b + ECS_WORLD) as *const usize);
        if world == 0 {
            return false;
        }
        let create: extern "system" fn(usize, usize) -> usize = std::mem::transmute(b + HEALTH_COMPONENT_CREATE);
        let health = create(world, vehicle);
        if health == 0 {
            return false;
        }
        let flags = (health + VEH_DAMAGE_PROOF) as *mut u8;
        let now = std::ptr::read_volatile(flags);
        let want = if on { now | VEH_DAMAGE_PROOF_ALL } else { now & !VEH_DAMAGE_PROOF_ALL };
        if want != now {
            std::ptr::write_volatile(flags, want);
        }
    }
    true
}

/// Vehicle god mode, every frame while on: the current vehicle rejects all damage; the one
/// left behind (or every one, when turned off) gets its damage back.
pub(super) fn vehicle_god_mode(on: bool) {
    let now = if on { current_vehicle().map(entity_of).unwrap_or(0) } else { 0 };
    let mut last = GOD_VEHICLE.lock().unwrap_or_else(|e| e.into_inner());
    if *last != 0 && *last != now {
        set_vehicle_proof(*last, false);
        *last = 0;
    }
    if now == 0 {
        return;
    }
    if *last != now {
        let done = set_vehicle_proof(now, true);
        tracing::info!(vehicle = format_args!("{now:#x}"), done, "mods: vehicle god mode on this vehicle");
        *last = now;
    } else {
        set_vehicle_proof(now, true);
    }
}

/// The game's full repair of a vehicle (applied on the next frame).
pub(super) fn request_fix(vehicle: usize) {
    if vehicle == 0 {
        return;
    }
    // SAFETY: the game's repair, on a live vehicle the handle lookup just returned.
    unsafe {
        let fix: extern "system" fn(usize) = std::mem::transmute(base() + VEHICLE_REQUEST_FIX);
        fix(vehicle);
    }
}

static AUTO_REPAIR_FRAMES: Mutex<u32> = Mutex::new(0);

/// Auto repair: the current vehicle fully repaired (the game's repair, tyres) as soon as it lost
/// health, and every [`AUTO_REPAIR_EVERY`] frames in any case: with Vehicle God Mode its health
/// stays at the maximum while the body still dents (2026-11-30: auto repair never ran).
const AUTO_REPAIR_EVERY: u32 = 45;

pub(super) fn auto_repair() {
    let mut frames = AUTO_REPAIR_FRAMES.lock().unwrap_or_else(|e| e.into_inner());
    *frames += 1;
    if *frames % 15 != 0 {
        return;
    }
    let Some(car) = current_vehicle() else { return };
    let health = invoke("GET_ENTITY_HEALTH", Call::new().handle(car)).map(|r| r[0] as i32);
    let max = invoke("GET_ENTITY_MAX_HEALTH", Call::new().handle(car)).map(|r| r[0] as i32);
    let hurt = matches!((health, max), (Some(h), Some(m)) if h < m);
    if !hurt && *frames % AUTO_REPAIR_EVERY != 0 {
        return;
    }
    let vehicle = entity_of(car);
    request_fix(vehicle);
    fix_tyres(car);
    if hurt {
        tracing::info!(?health, ?max, vehicle = format_args!("{vehicle:#x}"), "mods: auto repair (health lost)");
    } else if *frames % (AUTO_REPAIR_EVERY * 40) == 0 {
        tracing::info!(vehicle = format_args!("{vehicle:#x}"), "mods: auto repair (periodic, still running)");
    }
}

// ---------------------------------------------------------------------------------------------
// The preview vehicle: the real model, see-through and turning, in front of the player
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Preview {
    /// The model shown (or being made).
    model: u64,
    /// The model asked for, and for how many frames it has stayed the same: a request is only
    /// sent once the selection rests (scrolling a list asked for 18 vehicles in 4 s).
    wanted: u64,
    wanted_frames: u32,
    /// The creation request in flight, and requests that came too late (deleted on arrival).
    request: Option<i32>,
    stale: Vec<i32>,
    handle: Option<Handle>,
    heading: f32,
    /// Alpha read back once after it was set (logged), and deleted vehicles checked later.
    alpha_logged: bool,
    deleted: Vec<(Handle, u32)>,
}

static PREVIEW: Mutex<Option<Preview>> = Mutex::new(None);

/// Frames the selection must rest before a preview vehicle is made.
const PREVIEW_SETTLE_FRAMES: u32 = 10;
/// The preview's alpha (255 opaque).
const PREVIEW_ALPHA: i32 = 120;
/// Distance in front of the player, and the turn per frame (YimMenu: 1.8 degrees).
const PREVIEW_DISTANCE: f32 = 7.0;
const PREVIEW_SPIN: f32 = 1.8 * std::f32::consts::PI / 180.0;

fn delete_vehicle(handle: Handle) -> bool {
    let vehicle = entity_of(handle);
    if vehicle == 0 {
        return false;
    }
    // SAFETY: the game's deferred deletion of a vehicle we made.
    unsafe {
        let delete: extern "system" fn(usize, u32) = std::mem::transmute(base() + VEHICLE_DELETE);
        delete(vehicle, 0);
    }
    true
}

fn preview_clear(state: &mut Preview) {
    if let Some(h) = state.handle.take() {
        if delete_vehicle(h) {
            state.deleted.push((h, 0));
        }
        tracing::info!("mods: preview vehicle deleted");
    }
    if let Some(id) = state.request.take() {
        state.stale.push(id);
    }
    state.model = 0;
    state.wanted = 0;
    state.alpha_logged = false;
}

fn preview_set(model: u64) {
    let mut guard = PREVIEW.lock().unwrap_or_else(|e| e.into_inner());
    let state = guard.get_or_insert_with(Preview::default);
    if state.wanted != model {
        state.wanted = model;
        state.wanted_frames = 0;
    }
}

/// Where the preview stands, as YimMenu places it: in front of the player along the gameplay
/// camera's heading, at the player's height (so it never falls or sinks). Also the camera heading.
fn preview_place() -> Option<([f32; 4], f32)> {
    let ped = player_ped()?;
    let at = invoke("GET_ENTITY_COORDS", Call::new().handle(ped).boolean(true))?;
    let [x, y, z, _] = super::floats(&at);
    // viper: GET_GAMEPLAY_CAM_ROT(order 2) -> radians, z = heading; the ped's heading otherwise.
    let heading = invoke("GET_GAMEPLAY_CAM_ROT", Call::new().int(2))
        .map(|r| super::floats(&r)[2])
        .filter(|h| h.is_finite())
        .or_else(|| invoke("GET_ENTITY_HEADING", Call::new().handle(ped)).map(|r| f32::from_bits(r[0] as u32)))
        .unwrap_or(0.0);
    let (s, c) = heading.sin_cos();
    Some(([x - PREVIEW_DISTANCE * s, y + PREVIEW_DISTANCE * c, z, 0.0], heading))
}

#[repr(C, align(16))]
struct Float4([f32; 4]);

/// viper: `void SetPosition(CEntity*, const float4* pos, bool updateWorld, bool updatePhysics,
/// bool warp)`, vtable slot 0x178 (vehicles override it).
const VT_SET_POSITION: usize = 0x178;

/// Moves an entity (warped: no interpolation).
pub(super) fn set_position(entity: usize, at: [f32; 4]) {
    if entity == 0 {
        return;
    }
    let pos = Float4(at);
    // SAFETY: a live entity (just resolved from its handle); its own virtual position setter.
    unsafe {
        let vtable = *(entity as *const usize);
        if vtable == 0 {
            return;
        }
        let f: extern "system" fn(usize, *const Float4, bool, bool, bool) = std::mem::transmute(*((vtable + VT_SET_POSITION) as *const usize));
        f(entity, &pos, true, true, true);
    }
}

/// Holds an entity still: velocity zeroed (the preview and the no clip move it by hand every frame).
pub(super) fn hold_still(vehicle: usize) {
    let Some(id) = entity_id(vehicle) else { return };
    let zero = Float4([0.0; 4]);
    // SAFETY: the game's physics component lookup (null if none) and velocity setter (viper).
    unsafe {
        let component: extern "system" fn(u32) -> usize = std::mem::transmute(base() + PHYSICS_COMPONENT);
        let comp = component(id);
        if comp != 0 {
            let set: extern "system" fn(usize, *const Float4) = std::mem::transmute(base() + PHYSICS_SET_VELOCITY);
            set(comp, &zero);
        }
    }
}

fn preview_request(state: &mut Preview, model: u64) {
    let Some((at, heading)) = preview_place() else { return };
    invoke("REQUEST_MODEL", Call::new().word(model));
    if let Some(id) = spawn::request_vehicle(model, at, heading) {
        state.request = Some(id);
        state.heading = heading;
        tracing::info!(id, model = format_args!("{model:#x}"), "mods: preview vehicle requested");
    }
}

/// Every frame: makes the preview once the selection rests, picks it up once made
/// (see-through, every frame), deletes late and replaced ones (and checks they went),
/// and turns it.
pub(super) fn preview_tick() {
    let mut guard = PREVIEW.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = guard.as_mut() else { return };
    // Late vehicles of requests that were replaced: deleted as they arrive.
    let mut arrived = Vec::new();
    state.stale.retain(|&id| match spawn::take_made(id) {
        Some((handle, _, _)) => {
            arrived.push(handle);
            false
        }
        None => true,
    });
    for handle in arrived {
        if delete_vehicle(handle) {
            state.deleted.push((handle, 0));
        }
        tracing::info!("mods: late preview vehicle deleted");
    }
    if state.stale.len() > 64 {
        state.stale.remove(0);
    }
    // Deleted vehicles still there a second later: deleted again (and said so).
    for (handle, frames) in &mut state.deleted {
        *frames += 1;
        if *frames % 30 == 0 && entity_of(*handle) != 0 {
            tracing::warn!(handle = format_args!("{:#x} {:#x}", handle[0], handle[1]), frames = *frames, "mods: preview vehicle still there after deletion, deleting again");
            delete_vehicle(*handle);
        }
    }
    state.deleted.retain(|(handle, frames)| *frames < 150 && entity_of(*handle) != 0);
    // A new selection, once it rests.
    if state.wanted != state.model {
        state.wanted_frames += 1;
        if state.wanted_frames >= PREVIEW_SETTLE_FRAMES {
            let wanted = state.wanted;
            if state.model != 0 || state.request.is_some() || state.handle.is_some() {
                preview_clear(state);
            }
            if wanted != 0 {
                preview_request(state, wanted);
            }
            state.wanted = wanted;
            state.model = wanted;
        }
    }
    if let Some(id) = state.request
        && let Some((handle, _, _)) = spawn::take_made(id)
    {
        state.request = None;
        state.handle = Some(handle);
        tracing::info!(handle = format_args!("{:#x} {:#x}", handle[0], handle[1]), "mods: preview vehicle shown");
        // SET_ENTITY_COLLISION (0x3c13540, found 2026-11-30: its body calls the entity's
        // collision off/on virtuals, +0x148/+0x140): no collision, as YimMenu's preview.
        let done = invoke("SET_ENTITY_COLLISION", Call::new().handle(handle).boolean(false).boolean(false)).is_some();
        tracing::info!(done, "mods: preview vehicle collision off");
    }
    if let Some(handle) = state.handle {
        // viper: SET_ENTITY_ALPHA (Handle, i32 0..=255, bool skin); set every frame, as a
        // vehicle not yet drawn may not keep it.
        invoke("SET_ENTITY_ALPHA", Call::new().handle(handle).int(PREVIEW_ALPHA).boolean(false));
        if !state.alpha_logged {
            state.alpha_logged = true;
            let alpha = invoke("GET_ENTITY_ALPHA", Call::new().handle(handle)).map(|r| r[0] as i32);
            tracing::info!(?alpha, wanted = PREVIEW_ALPHA, "mods: preview vehicle alpha read back");
        }
        // As YimMenu: moved in front of the player every frame, held still, turning 1.8 degrees
        // a frame.
        if let Some((at, _)) = preview_place() {
            set_position(entity_of(handle), at);
        }
        state.heading = (state.heading + PREVIEW_SPIN) % std::f32::consts::TAU;
        invoke("SET_ENTITY_HEADING", Call::new().handle(handle).float(state.heading));
        hold_still(entity_of(handle));
    }
}

// ---------------------------------------------------------------------------------------------
// Vehicle editor: custom items and tint
// ---------------------------------------------------------------------------------------------

/// The current vehicle's appearance component, or 0.
fn appearance_of(vehicle: usize) -> usize {
    let Some(id) = entity_id(vehicle) else { return 0 };
    // SAFETY: the game's component lookup (null if none).
    unsafe {
        let f: extern "system" fn(u32) -> usize = std::mem::transmute(base() + VEHICLE_APPEARANCE_COMPONENT);
        f(id)
    }
}

/// Sends the menu the items the current vehicle allows, with whether each is installed.
/// Names of the vehicle editor's slots: the game keeps none (2026-11-30: no text label among a
/// part definition's fields, no RTTI; the definition holds the part hash +0x20, the slot +0x28,
/// and at +0x10 a small record {vtable, part hash, a second hash}). GTA VI's slot numbers are not
/// GTA V's, so nothing is guessed: `VICTORY_MODS_SLOT_NAMES` (default
/// `victory-vehicle-slots.txt`), lines `84=Spoiler`, names the slots found in game.
fn slot_names() -> &'static std::collections::HashMap<u32, String> {
    static NAMES: std::sync::OnceLock<std::collections::HashMap<u32, String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let path = std::env::var_os("VICTORY_MODS_SLOT_NAMES").unwrap_or_else(|| "victory-vehicle-slots.txt".into());
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let names: std::collections::HashMap<u32, String> = text
            .lines()
            .filter_map(|l| l.split('#').next())
            .filter_map(|l| l.split_once('='))
            .filter_map(|(k, v)| Some((k.trim().parse().ok()?, v.trim().to_string())))
            .filter(|(_, v): &(u32, String)| !v.is_empty())
            .collect();
        tracing::info!(path = ?path, slots = names.len(), "mods: vehicle editor slot names read");
        names
    })
}

fn slot_name(slot: u32) -> String {
    slot_names().get(&slot).cloned().unwrap_or_else(|| format!("Slot {slot}"))
}

pub(super) fn vehicle_refresh() {
    let Some(car) = current_vehicle() else {
        crate::kaxus::set_list(list::VEHICLE_ITEMS, &[]);
        tracing::warn!("mods: vehicle editor: the character is in no vehicle");
        return;
    };
    let comp = appearance_of(entity_of(car)) as u64;
    if comp == 0 {
        crate::kaxus::set_list(list::VEHICLE_ITEMS, &[]);
        tracing::warn!("mods: vehicle editor: this vehicle has no appearance component");
        return;
    }
    let allowed = u32_at(comp + APPEARANCE_ALLOWED_COUNT).unwrap_or(0).min(APPEARANCE_ITEMS_MAX);
    let list_at = u64_at(comp + APPEARANCE_ALLOWED_LIST).unwrap_or(0);
    // Installed items: a count and a list of 32-bit item hashes (read as such; checked against
    // the allowed ones below, and reported as unknown when nothing matches).
    let installed_at = comp + APPEARANCE_INSTALLED;
    let installed_count = u32_at(installed_at + APPEARANCE_INSTALLED_COUNT).unwrap_or(0).min(APPEARANCE_INSTALLED_MAX);
    let installed_list = u64_at(installed_at + APPEARANCE_INSTALLED_LIST).unwrap_or(0);
    let installed: Vec<u32> = (0..installed_count as u64)
        .filter_map(|i| if installed_list == 0 { None } else { u32_at(installed_list + i * 4) })
        .collect();
    let mut entries = Vec::new();
    for i in 0..allowed as u64 {
        let Some(def) = (list_at != 0).then(|| u64_at(list_at + i * 8)).flatten().filter(|&d| d != 0) else { continue };
        if u8_at(def + APPEARANCE_ITEM_DEF_USABLE) != Some(1) {
            continue;
        }
        let Some(hash) = u32_at(def + APPEARANCE_ITEM_DEF_HASH) else { continue };
        let slot = u32_at(def + APPEARANCE_ITEM_DEF_SLOT).unwrap_or(0);
        // Parts are numbered within their slot ("Slot 84 #3"): the game has no name for them.
        let group = slot_name(slot);
        let k = entries.iter().filter(|e: &&ListEntry| e.a == slot).count() + 1;
        let name = item_name(hash).unwrap_or_else(|| format!("{group} #{k}"));
        entries.push(ListEntry { id: u64::from(hash), a: slot, b: 0, name, group });
    }
    entries.sort_by_key(|e| e.a);
    let matched = entries.iter().any(|e| installed.contains(&(e.id as u32)));
    for e in &mut entries {
        e.b = if !matched { 2 } else { u32::from(installed.contains(&(e.id as u32))) };
    }
    tracing::info!(items = entries.len(), installed = installed.len(), matched, "mods: vehicle editor items sent");
    crate::kaxus::set_list(list::VEHICLE_ITEMS, &entries);
}

fn vehicle_item(add: bool, hash: u32) {
    let Some(car) = current_vehicle() else { return };
    // viper: the handlers dereference the appearance component without a null check.
    if appearance_of(entity_of(car)) == 0 {
        tracing::warn!("mods: vehicle editor: no appearance component");
        return;
    }
    let name = if add { "ADD_VEHICLE_CUSTOM_ITEM" } else { "REMOVE_VEHICLE_CUSTOM_ITEM" };
    let done = invoke(name, Call::new().handle(car).uint(hash)).is_some();
    tracing::info!(add, item = format_args!("{hash:#010x}"), done, "mods: vehicle custom item");
    vehicle_refresh();
}

fn vehicle_tint(rgb: u32) {
    let Some(car) = current_vehicle() else { return };
    let (r, g, b) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    let done = invoke("SET_VEHICLE_TINT_RGB", Call::new().handle(car).uint(r).uint(g).uint(b)).is_some();
    tracing::info!(r, g, b, done, "mods: vehicle tint");
}

// ---------------------------------------------------------------------------------------------
// Weapons
// ---------------------------------------------------------------------------------------------

/// Every weapon item of the item registry (hash, name, group order and name).
fn weapon_items() -> Vec<(u32, String, usize, &'static str)> {
    let b = base() as u64;
    let Some(registry) = u64_at(b + ITEMDEF_REGISTRY as u64).filter(|&r| r != 0) else { return Vec::new() };
    let entries = u64_at(registry + ITEMDEF_ENTRIES).unwrap_or(0);
    let count = u16_at(registry + ITEMDEF_COUNT).unwrap_or(0) as u64;
    let mut out = Vec::new();
    if entries == 0 {
        return out;
    }
    for i in 0..count {
        let rec = entries + i * ITEMDEF_ENTRY_SIZE + ITEMDEF_ENTRY_REC;
        if u32_at(rec + ITEMDEF_REC_TYPE) != Some(ITEM_TYPE_WEAPON) {
            continue;
        }
        let Some(hash) = u32_at(rec + ITEMDEF_REC_HASH) else { continue };
        if HIDDEN_WEAPONS.contains(&hash) {
            continue;
        }
        // The group only for weapons whose info is loaded.
        // SAFETY: the game's weapon info lookup (null if not loaded).
        let info = unsafe {
            let f: extern "system" fn(u32) -> u64 = std::mem::transmute(base() + WEAPON_INFO_FIND);
            f(hash)
        };
        let group = (info != 0).then(|| u64_at(info + 0x10)).flatten().and_then(|d| u32_at(d + 0x2c)).unwrap_or(0);
        let (order, group) = WEAPON_GROUPS
            .iter()
            .position(|&(h, _)| h == group)
            .map_or((WEAPON_GROUPS.len(), ""), |i| (i, WEAPON_GROUPS[i].1));
        let name = item_name(hash).unwrap_or_default();
        out.push((hash, name, order, group));
    }
    out.sort_by(|a, b| (a.2, a.1.is_empty(), a.1.to_lowercase()).cmp(&(b.2, b.1.is_empty(), b.1.to_lowercase())));
    out
}

static WEAPONS_SENT: Mutex<bool> = Mutex::new(false);

/// Sends the weapon list to the menu once (the item registry is loaded with the game).
pub(super) fn weapons_send_once() {
    let mut sent = WEAPONS_SENT.lock().unwrap_or_else(|e| e.into_inner());
    if *sent {
        return;
    }
    let items = weapon_items();
    if items.is_empty() {
        return;
    }
    *sent = true;
    let entries: Vec<ListEntry> = items
        .iter()
        .map(|(hash, name, order, group)| ListEntry {
            id: u64::from(*hash),
            a: *order as u32,
            b: 0,
            name: if name.is_empty() { format!("Weapon {hash:08X}") } else { name.clone() },
            group: if group.is_empty() { "Other".into() } else { (*group).into() },
        })
        .collect();
    tracing::info!(weapons = entries.len(), "mods: weapon list sent");
    crate::kaxus::set_list(list::WEAPONS, &entries);
    items_dump();
}

/// Money: where the game keeps it is not known yet. The HUD's $ amount was read in a trace from
/// command 0x3e8a940 `(u32 store 0xC0000003, key*, bool) -> i64` (a data-store lookup through
/// 0x143ea7410), which may only be what the HUD shows. Weapons are inventory items, so cash may
/// be one too: every item of the registry (hash, type, name) is written once to
/// `VICTORY_MODS_ITEMS_FILE` (default `victory-items.txt`), to look for it.
fn items_dump() {
    let b = base() as u64;
    let Some(registry) = u64_at(b + ITEMDEF_REGISTRY as u64).filter(|&r| r != 0) else { return };
    let entries = u64_at(registry + ITEMDEF_ENTRIES).unwrap_or(0);
    let count = u16_at(registry + ITEMDEF_COUNT).unwrap_or(0) as u64;
    if entries == 0 {
        return;
    }
    let mut text = String::from("# hash type name (item registry, one line per item)\n");
    let mut types = std::collections::BTreeMap::<u32, usize>::new();
    for i in 0..count {
        let rec = entries + i * ITEMDEF_ENTRY_SIZE + ITEMDEF_ENTRY_REC;
        let (Some(hash), Some(kind)) = (u32_at(rec + ITEMDEF_REC_HASH), u32_at(rec + ITEMDEF_REC_TYPE)) else { continue };
        *types.entry(kind).or_default() += 1;
        let name = item_name(hash).unwrap_or_default();
        text.push_str(&format!("{hash:08x} {kind:08x} {name}\n"));
    }
    let path = std::env::var_os("VICTORY_MODS_ITEMS_FILE").unwrap_or_else(|| "victory-items.txt".into());
    let written = std::fs::write(&path, text).is_ok();
    tracing::info!(items = count, ?types, written, path = ?path, "mods: item registry written (looking for cash)");
}

/// The local character's inventory (`Inventory_Get(entity id)`), if it has one.
fn inventory() -> Option<usize> {
    let id = entity_id(super::local_ped())?;
    // SAFETY: the game's inventory lookup by entity id (null when there is none).
    let inventory = unsafe {
        let get: extern "system" fn(u32) -> usize = std::mem::transmute(base() + INVENTORY_GET);
        get(id)
    };
    (inventory != 0).then_some(inventory)
}

/// The cash the character holds (count of the « Argent » item).
fn money() -> Option<i32> {
    let inventory = inventory()?;
    // SAFETY: the inventory's own count of a definition (a plain read, viper `INV_ITEM_COUNT`).
    Some(unsafe {
        let count: extern "system" fn(usize, u32) -> i32 = std::mem::transmute(base() + INV_ITEM_COUNT);
        count(inventory + INVENTORY_QUERY, MONEY_ITEM)
    })
}

/// Frames left before the amount is read again after a gift (0: nothing pending).
static MONEY_REFRESH_IN: Mutex<u32> = Mutex::new(0);

/// Sends the cash held to the menu (Recovery > Money).
fn money_refresh() {
    let held = money();
    tracing::info!(cash = ?held, "mods: money read");
    let name = match held {
        Some(n) => format!("Cash: ${n}"),
        None => "Cash: no inventory".into(),
    };
    crate::kaxus::set_list(list::MONEY, &[ListEntry { id: held.unwrap_or(0) as u32 as u64, a: 0, b: 0, name, group: String::new() }]);
}

/// Raises the most cash one can hold (the « Argent » definition's [`PROP_MAX_COUNT`]) to
/// [`MONEY_CAP`]. Returns the value found before; nothing is written to a page that is not
/// plain read-write memory.
fn raise_money_cap() -> Option<u64> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualQuery};
    let registry = u64_at((base() + ITEMDEF_REGISTRY) as u64).filter(|&r| r != 0)?;
    // SAFETY: the game's own lookup of an item definition by hash (null when none).
    let def = unsafe {
        let find: extern "system" fn(u64, u32) -> u64 = std::mem::transmute(base() + ITEMDEF_FIND);
        find(registry, MONEY_ITEM)
    };
    if def == 0 || u32_at(def + 8) != Some(MONEY_ITEM) {
        tracing::warn!(def = format_args!("{def:#x}"), "mods: money cap: no definition for « Argent »");
        return None;
    }
    let count = u64::from(u16_at(def + ITEMDEF_PROP_COUNT)?).min(256);
    let list = u64_at(def + ITEMDEF_PROPS).filter(|&l| l != 0)?;
    let mut found = None;
    let mut all = Vec::new();
    for i in 0..count {
        let entry = list + i * ITEMDEF_PROP_SIZE;
        let (Some(value), Some(key)) = (u64_at(entry), u32_at(entry + 8)) else { continue };
        all.push(format!("{key:#010x}={value}"));
        if key == PROP_MAX_COUNT {
            found = Some((entry, value));
        }
    }
    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| tracing::info!(def = format_args!("{def:#x}"), properties = %all.join(" "), "mods: « Argent » definition"));
    let (entry, value) = found?;
    if value >= MONEY_CAP {
        return Some(value);
    }
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a query of our own address space.
    let queried = unsafe { VirtualQuery(entry as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
    if !queried || info.State != MEM_COMMIT || info.Protect != PAGE_READWRITE {
        tracing::warn!(protect = info.Protect, "mods: money cap: the definition is not in read-write memory, left as is");
        return Some(value);
    }
    // SAFETY: the property's value, in committed read-write memory, checked just above.
    unsafe { std::ptr::write_volatile(entry as *mut u64, MONEY_CAP) };
    tracing::info!(before = value, now = MONEY_CAP, "mods: money cap raised");
    Some(value)
}

/// Gives cash: `amount` of the « Argent » item, added as a picked-up item is (queued; read
/// back a moment later), after raising the cap. Offline only: nothing here talks to a server.
fn give_money(amount: u64) {
    let amount = amount.clamp(1, 100_000_000) as i64;
    raise_money_cap();
    let Some(inventory) = inventory() else {
        tracing::warn!("mods: give money: the character has no inventory");
        return;
    };
    let before = money();
    let Some(query2) = u64_at((inventory + INVENTORY_QUERY + 8) as u64).filter(|&q| q != 0) else {
        tracing::warn!("mods: give money: no transaction object");
        return;
    };
    let mut txn = 0u32;
    let mut flag = 0u8;
    // SAFETY: the game's own add of a picked-up item, with the reason and flag its pickups use.
    unsafe {
        let add: extern "system" fn(usize, *mut u32, u32, i64, u32, *mut u8) = std::mem::transmute(base() + INV_ADD_ITEMS_CHECKED);
        add(query2 as usize, &mut txn, MONEY_ITEM, amount, ITEM_ADD_REASON, &mut flag);
    }
    tracing::info!(amount, ?before, txn, "mods: money given (queued; txn is the game's none value when refused)");
    *MONEY_REFRESH_IN.lock().unwrap_or_else(|e| e.into_inner()) = MONEY_REFRESH_DELAY;
}

/// Every frame: reads the cash again once a gift had time to go through.
pub(super) fn money_tick() {
    let mut wait = MONEY_REFRESH_IN.lock().unwrap_or_else(|e| e.into_inner());
    if *wait == 0 {
        return;
    }
    *wait -= 1;
    if *wait == 0 {
        drop(wait);
        money_refresh();
    }
}

/// Give All Weapons in progress: the weapons left to give, and how many were given.
static GIVE_ALL: Mutex<Option<(Vec<u32>, usize, usize)>> = Mutex::new(None);
/// One weapon every this many frames (giving them all in one frame reloaded a save).
const GIVE_ALL_EVERY: u32 = 6;

/// Give All Weapons: the weapons of the weapon wheel's groups only (not the "Other" items: balls,
/// camera, "none"...), given one at a time by [`give_all_tick`].
fn give_all_start() {
    let list: Vec<u32> = weapon_items()
        .into_iter()
        .filter(|(_, _, order, group)| *order < WEAPON_GROUPS.len() && !group.is_empty())
        .map(|(hash, ..)| hash)
        .collect();
    tracing::info!(weapons = list.len(), "mods: give all weapons started (one at a time)");
    let total = list.len();
    *GIVE_ALL.lock().unwrap_or_else(|e| e.into_inner()) = Some((list.into_iter().rev().collect(), 0, total));
}

pub(super) fn give_all_tick() {
    static FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if FRAMES.fetch_add(1, Ordering::Relaxed) % GIVE_ALL_EVERY != 0 {
        return;
    }
    let mut state = GIVE_ALL.lock().unwrap_or_else(|e| e.into_inner());
    let Some((left, given, total)) = state.as_mut() else { return };
    match left.pop() {
        Some(hash) => {
            if give_weapon(hash) {
                *given += 1;
            }
        }
        None => {
            tracing::info!(given = *given, of = *total, "mods: all weapons given");
            *state = None;
        }
    }
}

/// Gives the player a weapon, the way pickups add one (queued by the inventory).
fn give_weapon(hash: u32) -> bool {
    let ped = super::local_ped();
    let Some(id) = entity_id(ped) else { return false };
    // SAFETY: the game's inventory lookup and its pickup path, with a zeroed request and
    // callback block of the sizes viper gives, filled as viper fills them.
    unsafe {
        let get: extern "system" fn(u32) -> usize = std::mem::transmute(base() + INVENTORY_GET);
        let inventory = get(id);
        if inventory == 0 {
            tracing::warn!("mods: give weapon: the character has no inventory");
            return false;
        }
        #[repr(C, align(16))]
        struct Block<const N: usize>([u8; N]);
        // viper: `bool Inventory_CanAddWeapon(inv + QUERY, WeaponInfo*, bool 0)`: whether the ped
        // can take the weapon now (an item exists for it, it fits a slot, it isn't owned). Giving
        // 131 weapons at once without asking sent the player back to another save
        // (2026-11-30 00:54, Lucia): only weapons the game accepts are given.
        let find: extern "system" fn(u32) -> usize = std::mem::transmute(base() + WEAPON_INFO_FIND);
        let info = find(hash);
        if info == 0 {
            tracing::info!(weapon = format_args!("{hash:#010x}"), "mods: weapon not given (its info is not loaded)");
            return false;
        }
        let can_add: extern "system" fn(usize, usize, u8) -> u8 = std::mem::transmute(base() + INV_CAN_ADD_WEAPON);
        if can_add(inventory + INVENTORY_QUERY, info, 0) == 0 {
            tracing::info!(weapon = format_args!("{hash:#010x}"), "mods: weapon not given (the character cannot take it now)");
            return false;
        }
        let mut request = Block([0u8; GIVE_REQ_SIZE]);
        let mut callback = Block([0u8; CALLBACK_SIZE]);
        let r = request.0.as_mut_ptr();
        r.add(GIVE_WEAPON_HASH).cast::<u32>().write_unaligned(hash);
        r.add(GIVE_REASON).cast::<u32>().write_unaligned(REASON_PICKUP);
        r.add(GIVE_AMMO).cast::<u32>().write_unaligned(GIVE_AMMO_ROUNDS);
        r.add(GIVE_SLOT_HINT).cast::<u32>().write_unaligned(SLOT_NONE);
        let mut txn = 0u32;
        let add: extern "system" fn(usize, *mut u32, *mut u8, *mut u8) = std::mem::transmute(base() + INV_ADD_WEAPON);
        add(inventory + INVENTORY_QUERY, &mut txn, r, callback.0.as_mut_ptr());
        tracing::info!(weapon = format_args!("{hash:#010x}"), txn, "mods: weapon given (0 = refused)");
        txn != 0
    }
}

// ---------------------------------------------------------------------------------------------
// Cleaning, tyres, engine boost, flipping (YimMenu's Self > Clean Player, Vehicle > Handling)
// ---------------------------------------------------------------------------------------------

/// Blood, dirt and wetness off the character (YimMenu's « Clean Player »). The three commands
/// are named by their place in the PED group and what they do (see `victory-natives.txt`).
pub(super) fn clean_player() {
    let Some(ped) = player_ped() else { return };
    for name in ["CLEAR_PED_BLOOD_DAMAGE", "CLEAR_PED_ENV_DIRT", "CLEAR_PED_WETNESS"] {
        invoke(name, Call::new().handle(ped));
    }
}

/// The current vehicle's dirt to 0 (it builds up again while driving).
pub(super) fn clean_vehicle() {
    if let Some(car) = current_vehicle() {
        invoke("SET_VEHICLE_DIRT_LEVEL", Call::new().handle(car).float(0.0));
    }
}

/// What was last applied to a vehicle: its entity, and the value.
static TYRES: Mutex<(usize, bool)> = Mutex::new((0, false));
static ENGINE: Mutex<(usize, i32)> = Mutex::new((0, 0));

/// Bulletproof tyres on the current vehicle while `on`; turned back off on it when `on` ends.
pub(super) fn bulletproof_tyres(on: bool) {
    let car = current_vehicle();
    let entity = car.map(entity_of).unwrap_or(0);
    let mut last = TYRES.lock().unwrap_or_else(|e| e.into_inner());
    if *last == (entity, on) {
        return;
    }
    if let Some(car) = car {
        invoke("SET_VEHICLE_TYRES_CAN_BURST", Call::new().handle(car).boolean(!on));
        tracing::info!(on, vehicle = format_args!("{entity:#x}"), "mods: bulletproof tyres");
    }
    *last = (entity, on);
}

/// Engine boost (Vehicle > Handling): `MODIFY_VEHICLE_TOP_SPEED` by `(multiplier - 1) x 100` %
/// on the current vehicle while `on` (the game keeps it); back to 0 % when `on` ends.
pub(super) fn engine_boost(on: bool, multiplier: f32) {
    let car = current_vehicle();
    let entity = car.map(entity_of).unwrap_or(0);
    let percent = if on { (((multiplier - 1.0) * 100.0).round() as i32).clamp(0, 100) } else { 0 };
    let mut last = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if *last == (entity, percent) || (entity == 0 && !on) {
        return;
    }
    if let Some(car) = car {
        invoke("MODIFY_VEHICLE_TOP_SPEED", Call::new().handle(car).float(percent as f32));
        tracing::info!(percent, vehicle = format_args!("{entity:#x}"), "mods: engine boost (top speed and pull)");
    }
    *last = (entity, percent);
}

/// The game's length of a game minute, in ms (`0x1430136e0` sets 5,000 at a new game).
const GAME_MINUTE_MS: i32 = 5000;
/// A game minute while the clock is frozen: about a day of play.
const FROZEN_MINUTE_MS: i32 = 100_000_000;

/// World > Time: the hour and minute the menu last showed (set when the player changes them, not
/// at the start), and the game-minute length last applied.
static CLOCK: Mutex<(Option<(i32, i32)>, i32)> = Mutex::new((None, GAME_MINUTE_MS));

/// World > Time: `SET_CLOCK_TIME` when the menu's hour or minute changes; the clock frozen
/// (`SET_MILLISECONDS_PER_GAME_MINUTE` a day long) while `frozen`, else running at the menu's
/// seconds per game minute.
pub(super) fn world_time(frozen: bool) {
    use crate::kaxus::{gameplay_value, value};
    let Some(hour) = gameplay_value(value::CLOCK_HOUR) else { return };
    let minute = gameplay_value(value::CLOCK_MINUTE).unwrap_or(0.0);
    let shown = ((hour.round() as i32).clamp(0, 23), (minute.round() as i32).clamp(0, 59));
    let speed = gameplay_value(value::CLOCK_SPEED).map_or(GAME_MINUTE_MS, |s| (s.clamp(0.5, 60.0) * 1000.0).round() as i32);
    let minute_ms = if frozen { FROZEN_MINUTE_MS } else { speed };
    let mut last = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
    if last.0.is_some_and(|was| was != shown) {
        invoke("SET_CLOCK_TIME", Call::new().int(shown.0).int(shown.1).int(0).boolean(false));
        tracing::info!(hour = shown.0, minute = shown.1, "mods: clock set");
    }
    last.0 = Some(shown);
    if last.1 != minute_ms {
        invoke("SET_MILLISECONDS_PER_GAME_MINUTE", Call::new().int(minute_ms));
        tracing::info!(frozen, minute_ms, "mods: game minute length");
        last.1 = minute_ms;
    }
}

/// The map waypoint, as viper reads it (`viper-layout-game.rs`, "World: waypoint"): the waypoint
/// manager's pointer at [`WAYPOINT_MGR`] (read by `mov rax, [rip+X]; ret` at 0x140d8a760);
/// slot 0 is the player's waypoint: its blip (+0x08, 0 = none), world x (+0x14) and y (+0x18).
/// Checked on the running game 2026-11-30: a waypoint set far away read (-1486.6, -4755.7) with
/// its blip, the player at (-2281, -5523). (Searching the blip pool for a "waypoint kind" picked
/// blips that keep appearing next to the player: 0x239551e3 was not the waypoint.)
const WAYPOINT_MGR: usize = 0x74f_c268;
const WAYPOINT_BLIP: u64 = 0x08;
const WAYPOINT_X: u64 = 0x14;
const WAYPOINT_Y: u64 = 0x18;
/// viper: `float HeightMap_GetHeight(float x, float y)` (terrain, 0 until the map is up) and
/// `bool GetGroundZAndNormal(const float4* pos, float* z, float4* normal)` (a downward probe
/// against loaded collision).
const HEIGHTMAP_HEIGHT: usize = 0x4e7_8810;
const GROUND_Z: usize = 0x19a_fe80;
/// Height when the terrain height is not known: the ground of Leonida is near sea level.
const WAYPOINT_FALLBACK_Z: f32 = 10.0;

/// The waypoint set on the map: (its blip, x, y).
fn waypoint() -> Option<(u64, f32, f32)> {
    let mgr = u64_at((base() + WAYPOINT_MGR) as u64).filter(|&m| m != 0)?;
    let blip = u64_at(mgr + WAYPOINT_BLIP).filter(|&b| b != 0)?;
    let x = f32::from_bits(u32_at(mgr + WAYPOINT_X)?);
    let y = f32::from_bits(u32_at(mgr + WAYPOINT_Y)?);
    (x.is_finite() && y.is_finite() && (x != 0.0 || y != 0.0)).then_some((blip, x, y))
}

/// The waypoint last gone to (blip, x and y to the metre): each waypoint is gone to once.
static WAYPOINT_DONE: Mutex<Option<(u64, i32, i32)>> = Mutex::new(None);
/// After a teleport: where to settle on the ground once the collision there has loaded
/// (x, y, checks left).
static WAYPOINT_SETTLE: Mutex<Option<(f32, f32, u32)>> = Mutex::new(None);

fn waypoint_key(w: (u64, f32, f32)) -> (u64, i32, i32) {
    (w.0, w.1.round() as i32, w.2.round() as i32)
}

/// Every 30 frames: settles a teleport on the ground, and with World > Auto Teleport to Waypoint
/// goes to a new waypoint once.
pub(super) fn waypoint_tick(auto: bool) {
    waypoint_settle();
    if !auto {
        return;
    }
    let Some(w) = waypoint() else { return };
    let mut done = WAYPOINT_DONE.lock().unwrap_or_else(|e| e.into_inner());
    if *done != Some(waypoint_key(w)) {
        *done = Some(waypoint_key(w));
        drop(done);
        teleport_to(w.1, w.2);
    }
}

/// World > Teleport to Waypoint.
pub(super) fn teleport_waypoint() {
    match waypoint() {
        Some(w) => {
            *WAYPOINT_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some(waypoint_key(w));
            teleport_to(w.1, w.2);
        }
        None => tracing::warn!("mods: teleport to waypoint: no waypoint set"),
    }
}

/// The terrain height at (x, y), if the height map has it.
fn terrain_height(x: f32, y: f32) -> Option<f32> {
    // SAFETY: the game's height map lookup (viper), plain floats in and out.
    let z = unsafe {
        let f: extern "system" fn(f32, f32) -> f32 = std::mem::transmute(base() + HEIGHTMAP_HEIGHT);
        f(x, y)
    };
    (z.is_finite() && z != 0.0).then_some(z)
}

/// The ground under (x, y) from `from_z` down, if the collision there is loaded.
fn ground_z(x: f32, y: f32, from_z: f32) -> Option<f32> {
    let pos = Float4([x, y, from_z, 0.0]);
    let mut z = 0.0f32;
    let mut normal = Float4([0.0; 4]);
    // SAFETY: the game's downward probe (viper), with a 16-aligned position and outputs that
    // outlive the call.
    let hit = unsafe {
        let f: extern "system" fn(*const Float4, *mut f32, *mut Float4) -> u8 = std::mem::transmute(base() + GROUND_Z);
        f(&pos, &mut z, &mut normal)
    };
    (hit != 0 && z.is_finite()).then_some(z)
}

/// Moves the player (or the vehicle they drive) to (x, y), on the terrain height for now; the
/// ground there is checked again once its collision has loaded ([`waypoint_settle`]).
fn teleport_to(x: f32, y: f32) {
    let Some(target) = current_vehicle().or_else(player_ped) else { return };
    let z = terrain_height(x, y).map_or(WAYPOINT_FALLBACK_Z, |h| h + 1.5);
    set_position(entity_of(target), [x, y, z, 0.0]);
    *WAYPOINT_SETTLE.lock().unwrap_or_else(|e| e.into_inner()) = Some((x, y, 10));
    tracing::info!(x, y, z, "mods: teleported to the waypoint");
}

fn waypoint_settle() {
    let mut settle = WAYPOINT_SETTLE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((x, y, left)) = *settle else { return };
    let top = terrain_height(x, y).unwrap_or(WAYPOINT_FALLBACK_Z) + 50.0;
    if let Some(z) = ground_z(x, y, top) {
        if let Some(target) = current_vehicle().or_else(player_ped) {
            set_position(entity_of(target), [x, y, z + 1.0, 0.0]);
            tracing::info!(x, y, z, "mods: teleport settled on the ground");
        }
        *settle = None;
    } else {
        *settle = (left > 1).then_some((x, y, left - 1));
    }
}

/// The entity grid the spatial searches ask (`GET_CLOSEST_VEHICLE`'s `0x144aad680`), and its
/// query: `(grid, &position, radius, out, max, &types wanted, &types left out, bool) -> count`.
/// An entry's entity is `*(entry - 0x6f4) & !0xf`.
/// That grid is the vehicles' (an entry's vehicle at entry - 0x6f4): it gave no entry next to
/// four characters (2026-11-29 22:55). The characters' search `0x144a44010` asks another grid
/// with the same query, types 0x40, an entry's entity at `*(entry - 0x20) & !0xf`.
const ENTITY_GRID: usize = 0xab7_2e08;
const GRID_QUERY: usize = 0x53e_2820;
const GRID_ENTRY_ENTITY: u64 = 0x20;
const GRID_MAX: usize = 0x400;
/// The types `0x144a44010` asks for (vehicles: 0x80); every type when that finds no character.
const GRID_TYPES_PEDS: u32 = 0x40;
/// `CPed`'s class, which `IsA` (vtable +8) checks (`0x14526e340`).
const PED_CLASS: u32 = 0x9482_1659;
/// `void MakeHandle(CEntity*, u32 out[4], int mode)`, mode 2 as `GET_CLOSEST_VEHICLE` gives it.
const ENTITY_HANDLE: usize = 0x2a_6520;
/// World > All Peds Force Outfit: radius, and characters undressed per look (spread over looks).
const FORCE_OUTFIT_RADIUS: f32 = 100.0;
const FORCE_OUTFIT_PER_LOOK: usize = 12;

/// The characters within `radius` of `at` (entities), the player's own included, and how many
/// entries the grid gave (-1: no grid).
fn peds_near(at: [f32; 3], radius: f32, types: u32) -> (Vec<usize>, i32) {
    let b = base();
    let Some(grid) = u64_at((b + ENTITY_GRID) as u64).filter(|&g| g != 0) else { return (Vec::new(), -1) };
    let pos = Float4([at[0], at[1], at[2], 0.0]);
    let mut out = vec![0u64; GRID_MAX];
    let (wanted, left_out) = (types, 0u32);
    // SAFETY: the game's grid query, as `0x144aad680` calls it, on buffers that live through it.
    let n = unsafe {
        let query: extern "system" fn(u64, *const Float4, f32, *mut u64, u32, *const u32, *const u32, u8) -> i32 =
            std::mem::transmute(b + GRID_QUERY);
        query(grid, &pos, radius, out.as_mut_ptr(), GRID_MAX as u32, &wanted, &left_out, 0)
    };
    let mut peds = Vec::new();
    for &entry in out.iter().take(n.clamp(0, GRID_MAX as i32) as usize) {
        let Some(id) = entry.checked_sub(GRID_ENTRY_ENTITY).and_then(u64_at) else { continue };
        let entity = (id & !0xf) as usize;
        let Some(vtable) = u64_at(entity as u64).filter(|&v| v != 0) else { continue };
        let Some(is_a) = u64_at(vtable + 8).filter(|&f| f != 0) else { continue };
        // SAFETY: the entity's own `IsA`, as `0x14526e340` calls it.
        let ped = unsafe { std::mem::transmute::<u64, extern "system" fn(usize, u32) -> u8>(is_a)(entity, PED_CLASS) != 0 };
        if ped {
            peds.push(entity);
        }
    }
    (peds, n)
}

/// A script handle of `entity` (as `GET_CLOSEST_VEHICLE` returns one).
fn handle_of(entity: usize) -> Handle {
    let mut out = [0u32; 4];
    // SAFETY: the game's handle maker on a live entity, writing 16 bytes.
    unsafe {
        let make: extern "system" fn(usize, *mut u32, i32) = std::mem::transmute(base() + ENTITY_HANDLE);
        make(entity, out.as_mut_ptr(), 2);
    }
    [u64::from(out[0]) | u64::from(out[1]) << 32, u64::from(out[2]) | u64::from(out[3]) << 32]
}

/// The characters already undressed (entities), while the option is on.
static UNDRESSED: Mutex<Option<std::collections::HashSet<usize>>> = Mutex::new(None);

/// World > All Peds Force Outfit: every character within 100 m but the player has each piece it
/// wears taken off (`PED_STRIP_ITEM`, as Self > Outfit does), once each.
pub(super) fn force_outfit_tick(on: bool) {
    static WAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if WAS.swap(on, Ordering::Relaxed) != on {
        tracing::info!(on, "mods: all peds force outfit");
    }
    let mut done = UNDRESSED.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        *done = None;
        return;
    }
    let done = done.get_or_insert_with(Default::default);
    let Some(me) = player_ped() else { return };
    let Some(at) = invoke("GET_ENTITY_COORDS", Call::new().handle(me).boolean(true)) else { return };
    let [x, y, z, _] = super::floats(&at);
    let mine = entity_of(me);
    let (mut peds, mut entries) = peds_near([x, y, z], FORCE_OUTFIT_RADIUS, GRID_TYPES_PEDS);
    let mut types = GRID_TYPES_PEDS;
    if peds.iter().all(|&p| p == mine) {
        (peds, entries) = peds_near([x, y, z], FORCE_OUTFIT_RADIUS, u32::MAX);
        types = u32::MAX;
    }
    let found = peds.len();
    let (mut stripped, mut unread, mut pieces) = (0, 0, 0);
    let fresh: Vec<usize> = peds.into_iter().filter(|&p| p != mine && !done.contains(&p)).take(FORCE_OUTFIT_PER_LOOK).collect();
    let mut first: Option<String> = None;
    let apply = force_outfit_applies();
    for entity in fresh {
        let ped = handle_of(entity);
        first.get_or_insert_with(|| format!("{entity:#x} handle {:#x} {:#x}", ped[0], ped[1]));
        let Some((outfit, items)) = capture_outfit(ped) else {
            unread += 1;
            continue;
        };
        log_first_outfit(&items);
        log_first_wearing(ped, &items);
        if force_outfit_way() == "player" {
            invoke("OUTFIT_RELEASE", Call::new().uint(outfit));
            pieces += dress_as_player(ped);
        } else if apply {
            pieces += undress_by_outfit(ped, outfit, &items);
        } else {
            invoke("OUTFIT_RELEASE", Call::new().uint(outfit));
            for &(hash, _) in &items {
                invoke("PED_STRIP_ITEM", Call::new().handle(ped).uint(hash));
            }
            pieces += items.len();
        }
        done.insert(entity);
        stripped += 1;
    }
    undress_tick();
    static LOOKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if stripped > 0 || LOOKS.fetch_add(1, Ordering::Relaxed) % 5 == 0 {
        tracing::info!(
            entries,
            types = format_args!("{types:#x}"),
            found,
            stripped,
            pieces,
            unread,
            so_far = done.len(),
            first = first.as_deref().unwrap_or("-"),
            "mods: peds' outfits taken off (grid entries, characters found, undressed, pieces, outfits not read)"
        );
    }
}

/// `VICTORY_MODS_FORCE_OUTFIT_WAY`: `strip` takes each piece off with `PED_STRIP_ITEM` (what
/// Self > Outfit does on the player; on ambient characters it changed nothing), else (default)
/// their captured outfit is applied back without its pieces, through the game's outfit request
/// (`PED_APPLY_OUTFIT_REQUEST`, as a variant change on the player is).
/// `player`: each character is dressed in a copy of what the player wears (a test of whether an
/// outfit applied to an ambient character changes it at all).
fn force_outfit_applies() -> bool {
    force_outfit_way() != "strip"
}

fn force_outfit_way() -> &'static str {
    static WAY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    WAY.get_or_init(|| std::env::var("VICTORY_MODS_FORCE_OUTFIT_WAY").map(|w| w.trim().to_owned()).unwrap_or_default())
}

/// `VICTORY_MODS_FORCE_OUTFIT_REPLACE=1`: `PED_APPLY_OUTFIT_REQUEST`'s last argument true (the
/// player's own variant change passes false).
fn force_outfit_replace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_MODS_FORCE_OUTFIT_REPLACE").is_ok_and(|v| v.trim() == "1"))
}

/// For the first characters (8 once per game): how many of the pieces read the game says they
/// wear (`PED_IS_WEARING`): none would mean the pieces read are not what dresses them.
fn log_first_wearing(ped: Handle, items: &[(u32, u32)]) {
    static LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if items.is_empty() || LOGGED.fetch_add(1, Ordering::Relaxed) >= 8 {
        return;
    }
    let worn = items
        .iter()
        .filter(|&&(hash, _)| invoke("PED_IS_WEARING", Call::new().handle(ped).uint(hash)).is_some_and(|r| r[0] as u8 != 0))
        .count();
    tracing::info!(pieces = items.len(), worn, "mods: force outfit: pieces the character wears, by PED_IS_WEARING");
}

/// A copy of what the player wears (`OUTFIT_ADD_ITEM` of each piece, as viper's apply makes one),
/// streamed in and applied to `ped` by [`undress_tick`]; returns the pieces.
fn dress_as_player(ped: Handle) -> usize {
    let Some(me) = player_ped() else { return 0 };
    let Some((mine, items)) = capture_outfit(me) else { return 0 };
    invoke("OUTFIT_RELEASE", Call::new().uint(mine));
    let Some(copy) = invoke("OUTFIT_CREATE", Call::new()).map(|r| r[0] as u32).filter(|o| o & 0xffff != 0xffff) else {
        return 0;
    };
    let added = items
        .iter()
        .filter(|&&(hash, variant)| {
            invoke("OUTFIT_ADD_ITEM", Call::new().uint(copy).word(u64::from(hash) | u64::from(variant) << 32))
                .is_some_and(|r| r[0] as u8 != 0)
        })
        .count();
    let none = [0u8; 32];
    // SAFETY: the game's outfit streaming request, owner = the scripts, as `outfit_edit` makes it.
    let requested = unsafe {
        let request: extern "system" fn(u32, i32, *const u8, *const u8) -> u8 = std::mem::transmute(base() + OUTFIT_REQUEST);
        request(copy, OUTFIT_OWNER_SCRIPT, none.as_ptr(), none.as_ptr()) != 0
    };
    if !requested {
        invoke("OUTFIT_RELEASE", Call::new().uint(copy));
        tracing::warn!(added, "mods: force outfit: the game would not stream the player's outfit");
        return 0;
    }
    UNDRESSING.lock().unwrap_or_else(|e| e.into_inner()).push(Undressing { ped, outfit: copy, looks: 0 });
    added
}

/// `VICTORY_MODS_FORCE_OUTFIT_ALL=1`: every captured piece is taken out of the outfit; else only
/// those with a display name (clothing has one; the body's pieces are taken to have none).
fn force_outfit_all() -> bool {
    static ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALL.get_or_init(|| std::env::var("VICTORY_MODS_FORCE_OUTFIT_ALL").is_ok_and(|v| v.trim() == "1"))
}

/// The pieces of the first character's outfit, with their names, once per game.
fn log_first_outfit(items: &[(u32, u32)]) {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if items.is_empty() || LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    let list: Vec<String> = items
        .iter()
        .map(|&(hash, variant)| format!("{hash:08x}/{variant}={}", item_name(hash).unwrap_or_else(|| "?".to_owned())))
        .collect();
    tracing::info!(pieces = items.len(), items = %list.join(", "), "mods: force outfit: a character's outfit");
}

/// A character's outfit without its pieces, streaming in before it is applied.
struct Undressing {
    ped: Handle,
    outfit: u32,
    looks: u32,
}

static UNDRESSING: Mutex<Vec<Undressing>> = Mutex::new(Vec::new());

/// Takes the pieces out of `outfit` (the character's captured outfit, released here or once
/// applied) and asks the game to stream it in; returns the pieces taken out.
fn undress_by_outfit(ped: Handle, outfit: u32, items: &[(u32, u32)]) -> usize {
    let all = force_outfit_all();
    let mut removed = 0;
    for &(hash, _) in items {
        if !all && item_name(hash).is_none() {
            continue;
        }
        if invoke("OUTFIT_REMOVE_ITEM", Call::new().uint(outfit).uint(hash)).is_some_and(|r| r[0] as u8 != 0) {
            removed += 1;
        }
    }
    let none = [0u8; 32];
    // SAFETY: the game's outfit streaming request, owner = the scripts, as `outfit_edit` makes it.
    let requested = unsafe {
        let request: extern "system" fn(u32, i32, *const u8, *const u8) -> u8 = std::mem::transmute(base() + OUTFIT_REQUEST);
        request(outfit, OUTFIT_OWNER_SCRIPT, none.as_ptr(), none.as_ptr()) != 0
    };
    if !requested {
        invoke("OUTFIT_RELEASE", Call::new().uint(outfit));
        tracing::warn!(removed, "mods: force outfit: the game would not stream the outfit");
        return removed;
    }
    UNDRESSING.lock().unwrap_or_else(|e| e.into_inner()).push(Undressing { ped, outfit, looks: 0 });
    removed
}

/// Applies the outfits streamed in (every look, 20 looks at most, some 10 s).
fn undress_tick() {
    let mut pending = UNDRESSING.lock().unwrap_or_else(|e| e.into_inner());
    let (mut applied, mut refused, mut late) = (0, 0, 0);
    pending.retain_mut(|u| {
        u.looks += 1;
        let id = invoke("OUTFIT_REQUEST_ID", Call::new().uint(u.outfit)).map(|r| [r[0], r[1] & 0xffff_ffff]);
        let loaded = id.is_some_and(|id| invoke("OUTFIT_REQUEST_IS_LOADED", Call::new().word(id[0]).word(id[1])).is_some_and(|r| r[0] as u8 != 0));
        if loaded {
            let id = id.unwrap_or_default();
            let ok = invoke("PED_APPLY_OUTFIT_REQUEST", Call::new().handle(u.ped).word(id[0]).word(id[1]).boolean(force_outfit_replace()))
                .is_some_and(|r| r[0] as u8 != 0);
            if ok { applied += 1 } else { refused += 1 }
        } else if u.looks < 20 {
            return true;
        } else {
            late += 1;
        }
        invoke("OUTFIT_RELEASE", Call::new().uint(u.outfit));
        false
    });
    if applied + refused + late > 0 {
        tracing::info!(applied, refused, late, waiting = pending.len(), "mods: force outfit: outfits applied");
    }
}

/// viper: `void Vehicle_PlaceOnGroundProperly(CVehicle*)`, what the game's spawn cheat runs to
/// settle a car on its wheels.
const VEHICLE_PLACE_ON_GROUND: usize = 0x1cc_8570;

/// The current vehicle back on its wheels: its heading set again (a vehicle's heading setter
/// rebuilds an upright matrix, viper `CVehicle::SetHeading`), then settled on the ground.
fn flip_vehicle() {
    let Some(car) = current_vehicle() else {
        tracing::warn!("mods: flip asked, but the character is in no vehicle");
        return;
    };
    let heading = invoke("GET_ENTITY_HEADING", Call::new().handle(car)).map(|r| f32::from_bits(r[0] as u32)).filter(|h| h.is_finite()).unwrap_or(0.0);
    invoke("SET_ENTITY_HEADING", Call::new().handle(car).float(heading));
    let vehicle = entity_of(car);
    if vehicle != 0 {
        // SAFETY: the game's own placement of a live vehicle, on a script's thread.
        unsafe {
            let place: extern "system" fn(usize) = std::mem::transmute(base() + VEHICLE_PLACE_ON_GROUND);
            place(vehicle);
        }
    }
    tracing::info!(heading, vehicle = format_args!("{vehicle:#x}"), "mods: vehicle flipped upright");
}

/// The current vehicle's tyres repaired (part of Repair).
pub(super) fn fix_tyres(car: Handle) {
    let wheels = invoke("GET_VEHICLE_WHEEL_COUNT", Call::new().handle(car)).map(|r| r[0] as i32).unwrap_or(4).clamp(0, 6);
    for wheel in 0..wheels {
        invoke("SET_VEHICLE_TYRE_FIXED", Call::new().handle(car).uint(wheel as u32));
    }
}

// ---------------------------------------------------------------------------------------------
// Outfit: what the player wears, taking pieces off, changing a variant
// ---------------------------------------------------------------------------------------------

/// A new outfit holding what the player wears (caller releases it), with its items.
fn capture_outfit(ped: Handle) -> Option<(u32, Vec<(u32, u32)>)> {
    let outfit = invoke("OUTFIT_CREATE", Call::new())?[0] as u32;
    if outfit & 0xffff == 0xffff {
        return None;
    }
    let ok = invoke("OUTFIT_CAPTURE_PED", Call::new().handle(ped).uint(outfit)).is_some_and(|r| r[0] as u8 != 0);
    if !ok {
        invoke("OUTFIT_RELEASE", Call::new().uint(outfit));
        return None;
    }
    let b = base();
    let mut items = Vec::new();
    // SAFETY: the outfit pool's lock around its lookup, as the game's outfit functions do.
    unsafe {
        let enter: extern "system" fn(usize) = std::mem::transmute(b + LOCK_ENTER);
        let leave: extern "system" fn(usize) = std::mem::transmute(b + LOCK_LEAVE);
        let lookup: extern "system" fn(u32) -> u64 = std::mem::transmute(b + OUTFIT_LOOKUP);
        enter(b + OUTFIT_LOCK);
        let entry = lookup(outfit);
        if entry != 0 {
            let count = u32_at(entry + OUTFIT_ITEM_COUNT).unwrap_or(0).min(OUTFIT_MAX_ITEMS) as u64;
            let list_at = u64_at(entry + OUTFIT_ITEMS).unwrap_or(0);
            for i in 0..count {
                if list_at == 0 {
                    break;
                }
                if let (Some(hash), Some(variant)) = (
                    u32_at(list_at + i * OUTFIT_ITEM_SIZE),
                    u32_at(list_at + i * OUTFIT_ITEM_SIZE + 4),
                ) && hash != 0
                    && !items.contains(&(hash, variant))
                {
                    items.push((hash, variant));
                }
            }
            // `FUN_141ad8e10` (the body of OUTFIT_CAPTURE_PED) fills this second vector with
            // 12-byte `{hash, variant, flags}` records. Story/ambient peds often have no public
            // outfit items, which made the old reader report an empty outfit despite a valid ped.
            let captured_count = u32_at(entry + OUTFIT_CAPTURED_COUNT)
                .unwrap_or(0)
                .min(OUTFIT_MAX_ITEMS) as u64;
            let captured_at = u64_at(entry + OUTFIT_CAPTURED_ITEMS).unwrap_or(0);
            for i in 0..captured_count {
                if captured_at == 0 {
                    break;
                }
                if let (Some(hash), Some(variant)) = (
                    u32_at(captured_at + i * OUTFIT_CAPTURED_ITEM_SIZE),
                    u32_at(captured_at + i * OUTFIT_CAPTURED_ITEM_SIZE + 4),
                ) && hash != 0
                    && !items.contains(&(hash, variant))
                {
                    items.push((hash, variant));
                }
            }
        }
        leave(b + OUTFIT_LOCK);
    }
    Some((outfit, items))
}

fn outfit_refresh() {
    let Some(ped) = player_ped() else { return };
    let Some((outfit, items)) = capture_outfit(ped) else {
        tracing::warn!("mods: outfit: the clothes could not be read");
        return;
    };
    invoke("OUTFIT_RELEASE", Call::new().uint(outfit));
    let entries: Vec<ListEntry> = items
        .iter()
        .map(|&(hash, variant)| ListEntry {
            id: u64::from(hash),
            a: variant,
            b: 0,
            name: item_name(hash).unwrap_or_else(|| format!("Item {hash:08X}")),
            group: String::new(),
        })
        .collect();
    tracing::info!(items = entries.len(), "mods: outfit items sent");
    crate::kaxus::set_list(list::OUTFIT_ITEMS, &entries);
}

fn outfit_strip(hash: u32) {
    let Some(ped) = player_ped() else { return };
    invoke("PED_STRIP_ITEM", Call::new().handle(ped).uint(hash));
    tracing::info!(item = format_args!("{hash:#010x}"), "mods: outfit item taken off");
    outfit_refresh();
}

/// A variant change in flight: the outfit, until its items are streamed in, then applied.
struct Dressing {
    outfit: u32,
    frames: u32,
}

static DRESSING: Mutex<Option<Dressing>> = Mutex::new(None);

/// Edits what the player wears (`OUTFIT_SET_ITEM_VARIANT`, or `OUTFIT_ADD_ITEM` to put a piece
/// back on) and dresses the player in the result once streamed in.
fn outfit_variant(hash: u32, variant: u32) {
    outfit_edit("OUTFIT_SET_ITEM_VARIANT", hash, variant);
}

fn outfit_edit(native: &str, hash: u32, variant: u32) {
    let Some(ped) = player_ped() else { return };
    let Some((outfit, _)) = capture_outfit(ped) else { return };
    let item = u64::from(hash) | u64::from(variant) << 32;
    let ok = invoke(native, Call::new().uint(outfit).word(item)).is_some_and(|r| r[0] as u8 != 0);
    if !ok {
        invoke("OUTFIT_RELEASE", Call::new().uint(outfit));
        tracing::warn!(native, item = format_args!("{hash:#010x}"), variant, "mods: outfit: the game refused the edit");
        return;
    }
    // viper: the game's own apply path passes all-zero functors (32 bytes each).
    let none = [0u8; 32];
    // SAFETY: the game's outfit streaming request, owner = the scripts.
    let requested = unsafe {
        let request: extern "system" fn(u32, i32, *const u8, *const u8) -> u8 = std::mem::transmute(base() + OUTFIT_REQUEST);
        request(outfit, OUTFIT_OWNER_SCRIPT, none.as_ptr(), none.as_ptr()) != 0
    };
    if !requested {
        invoke("OUTFIT_RELEASE", Call::new().uint(outfit));
        tracing::warn!("mods: outfit: the game would not stream it");
        return;
    }
    let mut dressing = DRESSING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = dressing.take() {
        invoke("OUTFIT_RELEASE", Call::new().uint(old.outfit));
    }
    *dressing = Some(Dressing { outfit, frames: 0 });
    tracing::info!(native, item = format_args!("{hash:#010x}"), variant, "mods: outfit change requested");
}

/// Every frame: applies a variant change once its items are streamed in (10 s at most).
pub(super) fn dressing_tick() {
    let mut dressing = DRESSING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(d) = dressing.as_mut() else { return };
    d.frames += 1;
    let id = invoke("OUTFIT_REQUEST_ID", Call::new().uint(d.outfit)).map(|r| [r[0], r[1] & 0xffff_ffff]);
    let loaded = id.is_some_and(|id| invoke("OUTFIT_REQUEST_IS_LOADED", Call::new().word(id[0]).word(id[1])).is_some_and(|r| r[0] as u8 != 0));
    if loaded {
        if let (Some(ped), Some(id)) = (player_ped(), id) {
            let ok = invoke("PED_APPLY_OUTFIT_REQUEST", Call::new().handle(ped).word(id[0]).word(id[1]).boolean(false)).is_some_and(|r| r[0] as u8 != 0);
            tracing::info!(ok, frames = d.frames, "mods: outfit applied");
        }
    } else if d.frames < 300 {
        return;
    } else {
        tracing::warn!("mods: outfit did not stream in time");
    }
    invoke("OUTFIT_RELEASE", Call::new().uint(d.outfit));
    *dressing = None;
    drop(dressing);
    outfit_refresh();
}

// ---------------------------------------------------------------------------------------------

/// Runs one command from the menu.
pub(super) fn run(c: MenuCommand) {
    match c.kind {
        command::PREVIEW_SET => preview_set(c.b),
        command::PREVIEW_CLEAR => {
            if let Some(state) = PREVIEW.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                preview_clear(state);
                state.wanted_frames = 0;
            }
        }
        command::GIVE_WEAPON => {
            give_weapon(c.a);
        }
        command::GIVE_ALL_WEAPONS => give_all_start(),
        command::VEHICLE_REFRESH => vehicle_refresh(),
        command::VEHICLE_ITEM_ADD => vehicle_item(true, c.a),
        command::VEHICLE_ITEM_REMOVE => vehicle_item(false, c.a),
        command::VEHICLE_TINT => vehicle_tint(c.a),
        command::OUTFIT_REFRESH => outfit_refresh(),
        command::OUTFIT_STRIP => outfit_strip(c.a),
        command::OUTFIT_VARIANT => outfit_variant(c.a, c.b as u32),
        command::OUTFIT_ADD => outfit_edit("OUTFIT_ADD_ITEM", c.a, c.b as u32),
        command::MONEY_REFRESH => money_refresh(),
        command::GIVE_MONEY => give_money(c.b),
        command::PLAYER_CLEAN => {
            clean_player();
            tracing::info!("mods: player cleaned");
        }
        command::VEHICLE_FLIP => flip_vehicle(),
        command::TELEPORT_WAYPOINT => teleport_waypoint(),
        command::PROGRESS_BASELINE => super::progress::take_baseline(super::FRAME.load(Ordering::Acquire)),
        command::PROGRESS_COMPARE => super::progress::compare(super::FRAME.load(Ordering::Acquire)),
        other => tracing::warn!(kind = other, "mods: unknown menu command"),
    }
}
