//! No clip, as YimMenuV2's (`src/game/features/self/Noclip.cpp`): the character, or the
//! vehicle it sits in, flies where the gameplay camera looks.
//!
//! - Left stick (or the keys bound to it: Z Q S D / W A S D) moves it on the horizontal plane,
//!   turned to the camera's heading; right trigger / Space or Shift go up, left trigger / Ctrl
//!   go down (at half speed, as YimMenu's sprint and duck do).
//! - Speed: the menu's « Speed » (0.1 to 2, YimMenu's default 0.14), times a multiplier that
//!   grows by 0.07 a frame up to 20 while it moves and falls back to 0 when it stops. YimMenu
//!   counts frames at 60 a second; this counts real time the same way, so the speed does not
//!   depend on the frame rate.
//! - At rest it stays where it is (YimMenu freezes it): its position is set again every frame
//!   and its velocity zeroed, so it neither falls nor drifts.
//! - While it is on, the input module keeps the left stick and the triggers from the title
//!   (`crate::NOCLIP_ACTIVE`), as YimMenu disables those controls.
//!
//! Not as YimMenu: its collision stays on (the command that turns it off is not identified);
//! moving through walls works because the position is set, not pushed.

use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Instant;

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LCONTROL, VK_LSHIFT, VK_SPACE};

use super::{Call, Handle, actions, current_vehicle, entity_of, floats, focused, invoke, local_ped, player_ped, seated_vehicle};

/// The menu's « Speed » range and YimMenu's default.
pub(super) const SPEED_MIN: f32 = 0.1;
pub(super) const SPEED_MAX: f32 = 2.0;
pub(super) const SPEED_DEFAULT: f32 = 0.14;
/// YimMenu's multiplier: +0.07 a frame (at 60 frames a second) up to 20.
const RAMP: f32 = 0.07;
const RAMP_MAX: f32 = 20.0;
/// Stick travel below this is ignored.
const DEAD_ZONE: f32 = 0.15;

struct State {
    /// The entity flown (a `CPed*` or a `CVehicle*`): another one starts again from its position.
    entity: usize,
    /// Where it is held (moved by hand, never read back while flying).
    at: [f32; 4],
    multiplier: f32,
    last: Instant,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn down(vk: u16) -> bool {
    // SAFETY: plain Win32 query.
    let state = unsafe { GetAsyncKeyState(i32::from(vk)) };
    state as u16 & 0x8000 != 0
}

/// Every frame, on a script's thread (`pump`): flies the character or its vehicle while `on`.
pub(super) fn tick(on: bool, speed: f32) {
    crate::NOCLIP_ACTIVE.store(on, Ordering::Relaxed);
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        if state.take().is_some() {
            tracing::info!("mods: no clip off");
        }
        return;
    }
    // The vehicle it sits in, else the character (YimMenu: Self::GetVehicle, else GetPed).
    let (handle, entity): (Handle, usize) = match current_vehicle() {
        Some(car) if seated_vehicle() != 0 => (car, entity_of(car)),
        _ => match player_ped() {
            Some(ped) => (ped, local_ped()),
            None => return,
        },
    };
    if entity == 0 {
        return;
    }
    let now = Instant::now();
    if state.as_ref().is_none_or(|s| s.entity != entity) {
        let Some(at) = invoke("GET_ENTITY_COORDS", Call::new().handle(handle).boolean(true)).map(|r| floats(&r)) else { return };
        if !at[..3].iter().all(|v| v.is_finite()) {
            return;
        }
        tracing::info!(entity = format_args!("{entity:#x}"), vehicle = entity != local_ped(), ?at, speed, "mods: no clip on this entity");
        *state = Some(State { entity, at: [at[0], at[1], at[2], 0.0], multiplier: 0.0, last: now });
    }
    let Some(s) = state.as_mut() else { return };
    // Frames at 60 a second since the last one (YimMenu counts frames); a hitch moves no further
    // than a tenth of a second would.
    let frames = (now.duration_since(s.last).as_secs_f32() * 60.0).clamp(0.0, 6.0);
    s.last = now;

    // What the player pushes: the pad the title would have had (the keyboard's movement keys
    // reach it through the same pad), and Space / Shift / Ctrl read here for up and down.
    let [lx, ly, lt, rt] = crate::noclip_input();
    let keys = focused() && !crate::menu_takes_input();
    let key_up = keys && (down(VK_SPACE) || down(VK_LSHIFT));
    let key_down = keys && down(VK_LCONTROL);
    let stick = |v: f32| if v.abs() < DEAD_ZONE { 0.0 } else { v.clamp(-1.0, 1.0) };
    let vertical = (stick(rt) - stick(lt) + f32::from(u8::from(key_up)) - f32::from(u8::from(key_down))).clamp(-1.0, 1.0);
    let speed = speed.clamp(SPEED_MIN, SPEED_MAX);
    let push = [stick(lx) * speed, stick(ly) * speed, vertical * speed / 2.0];

    // Turned to the gameplay camera's heading (radians, z of GET_GAMEPLAY_CAM_ROT order 2).
    let heading = invoke("GET_GAMEPLAY_CAM_ROT", Call::new().int(2)).map(|r| floats(&r)[2]).filter(|h| h.is_finite());
    if let Some(h) = heading {
        invoke("SET_ENTITY_HEADING", Call::new().handle(handle).float(h));
    }
    if push == [0.0; 3] {
        s.multiplier = 0.0;
    } else {
        s.multiplier = (s.multiplier + RAMP * frames).min(RAMP_MAX);
        let (sin, cos) = heading.unwrap_or(0.0).sin_cos();
        // GTA's axes: heading 0 looks along +y; right is (cos, sin), forward (-sin, cos).
        let step = s.multiplier * frames;
        s.at[0] += (push[0] * cos - push[1] * sin) * step;
        s.at[1] += (push[0] * sin + push[1] * cos) * step;
        s.at[2] += push[2] * step;
    }
    actions::set_position(entity, s.at);
    actions::hold_still(entity);
}
