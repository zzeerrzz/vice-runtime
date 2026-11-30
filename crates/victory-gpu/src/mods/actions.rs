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

/// Auto repair: twice a second, the current vehicle is fully repaired if it lost health.
pub(super) fn auto_repair() {
    let mut frames = AUTO_REPAIR_FRAMES.lock().unwrap_or_else(|e| e.into_inner());
    *frames += 1;
    if *frames % 15 != 0 {
        return;
    }
    let Some(car) = current_vehicle() else { return };
    let health = invoke("GET_ENTITY_HEALTH", Call::new().handle(car)).map(|r| r[0] as i32);
    let max = invoke("GET_ENTITY_MAX_HEALTH", Call::new().handle(car)).map(|r| r[0] as i32);
    if let (Some(health), Some(max)) = (health, max)
        && health < max
    {
        let vehicle = entity_of(car);
        request_fix(vehicle);
        tracing::info!(health, max, vehicle = format_args!("{vehicle:#x}"), "mods: auto repair");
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
        let name = item_name(hash).unwrap_or_else(|| format!("Item {hash:08X}"));
        entries.push(ListEntry { id: u64::from(hash), a: slot, b: 0, name, group: format!("Slot {slot}") });
    }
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
        command::GIVE_ALL_WEAPONS => {
            let items = weapon_items();
            let given = items.iter().filter(|(hash, ..)| give_weapon(*hash)).count();
            tracing::info!(given, of = items.len(), "mods: all weapons given");
        }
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
        other => tracing::warn!(kind = other, "mods: unknown menu command"),
    }
}
