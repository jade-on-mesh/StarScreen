//! Did it work? The game answers "OK" to some actions and then does nothing: its "decoupling on"
//! and "decoupling off" are two. So after a spoken command whose result the telemetry shows, this
//! looks whether the ship really changed, and if it didn't, tries another way.

use std::time::{Duration, Instant};

use crate::actions;
use crate::fields_gen::id;
use crate::snapshot::Snapshot;
use crate::wire::Value;

/// How long the ship gets to show it (the gear takes a second to begin), and to finish once it has begun.
const WAIT: Duration = Duration::from_millis(2500);
const FINISH: Duration = Duration::from_secs(12);

/// In flight with its engines on, a ship that's decoupled gives its coupled setting as "not there"
/// (as it does parked). In flight that's simply off, and everything downstream can show it.
pub fn settle_coupled(snap: &mut Snapshot) {
    let is = |f, want| matches!(snap.get(f), Value::Bool(b) if *b == want);
    if matches!(snap.get(id::IFCS_COUPLED), Value::U8(1)) && is(id::VEH_PRESENT, true) && is(id::PWR_ENGINES, true) && is(id::LANDED, false) {
        snap.put(id::IFCS_COUPLED, Value::U8(2));
    }
}

/// The reading that shows a toggle's state.
fn field(toggle: &str) -> Option<u16> {
    Some(match toggle {
        "v_ifcs_vector_decoupling_toggle" => id::IFCS_COUPLED,
        "v_ifcs_toggle_esp" => id::IFCS_ESP,
        "v_ifcs_gravity_compensation_toggle" => id::IFCS_GRAVCOMP,
        "v_ifcs_toggle_gforce_safety" => id::IFCS_GSAFE,
        "v_ifcs_proximity_assist_toggle" => id::IFCS_PROX,
        "v_ifcs_stability_toggle" => id::IFCS_STABILITY,
        "v_ifcs_core_toggle" => id::IFCS_CORE,
        "v_ifcs_wind_compensation_toggle" => id::IFCS_WIND,
        "v_ifcs_command_toggle" => id::IFCS_COMMAND,
        "v_ifcs_speed_limiter_toggle" => id::IFCS_LIMITER,
        "v_lights" => id::LIGHTS,
        "v_light_amplification_toggle" => id::LIGHT_AMP,
        "v_weapon_gimbals_state_toggle" => id::GIMBALS_LOCKED,
        "v_toggle_landing_system" => id::GEAR,
        "v_vtol_toggle" => id::VTOL,
        // (One for each mode: `now` picks the one that counts.)
        HUD => id::ADV_HUD_SCM,
        "v_power_toggle" => id::PWR_PLANTS,
        "v_toggle_all_doors" => id::DOOR_OPEN,
        "v_toggle_all_doorlocks" => id::DOOR_LOCK,
        "v_power_toggle_shields" => id::PWR_SHIELD_GEN,
        "v_power_toggle_thrusters" => id::PWR_ENGINES,
        "v_power_toggle_weapons" => id::PWR_WEAPONS,
        // Nav mode is `true`, combat mode `false`.
        MODES => id::MASTER_MODE,
        _ => return None,
    })
}
const MODES: &str = "v_master_mode_cycle";
const HUD: &str = "v_flight_advanced_hud_toggle";

/// The reading itself, as it is now.
fn now_reads(snap: &Snapshot, toggle: &str) -> Option<Value> {
    let f = field(toggle)?;
    let f = if toggle == HUD && matches!(snap.get(id::MASTER_MODE), Value::U8(1)) { id::ADV_HUD_NAV } else { f };
    Some(snap.get(f).clone())
}

/// How the ship is now. None: it doesn't say (or hasn't got one).
fn state(snap: &Snapshot, toggle: &str) -> Option<bool> {
    if toggle == "v_power_toggle" {
        return crate::voice::ship_powered(snap);
    }
    let f = field(toggle)?;
    match (f, &now_reads(snap, toggle)?) {
        (_, Value::Bool(b)) => Some(*b),
        (id::GEAR | id::VTOL, Value::U8(1)) => Some(false),
        (id::GEAR | id::VTOL, Value::U8(3)) => Some(true),
        // (On its way; a door without a reading.)
        (id::GEAR | id::VTOL, _) => None,
        (id::DOOR_OPEN, Value::U8(v @ 1..=2)) => Some(*v == 1),
        (id::DOOR_LOCK, Value::U8(v @ 1..=2)) => Some(*v == 2),
        (id::DOOR_OPEN | id::DOOR_LOCK, _) => None,
        (id::MASTER_MODE, Value::U8(v @ 1..=2)) => Some(*v == 1),
        (_, Value::U8(2)) => Some(false),
        (_, Value::U8(3)) => Some(true),
        _ => None,
    }
}

/// What a toggle's two actions are called, and which way each goes.
fn set(toggle: &str, on: bool) -> Option<&'static str> {
    if toggle == MODES {
        return Some(if on { "v_master_mode_set_nav" } else { "v_master_mode_set_scm" });
    }
    actions::set_to(toggle, on)
}

/// Said as an action that goes one way ("v_vtol_on"): its toggle, and which way.
fn one_way(action: &str) -> Option<(&'static str, bool)> {
    const TOGGLES: [&str; 23] = [
        "v_vtol_toggle", HUD, "v_power_toggle",
        "v_ifcs_vector_decoupling_toggle", "v_ifcs_gravity_compensation_toggle", "v_ifcs_toggle_gforce_safety", "v_ifcs_proximity_assist_toggle", "v_ifcs_stability_toggle", "v_ifcs_core_toggle",
        "v_ifcs_wind_compensation_toggle", "v_ifcs_command_toggle", "v_ifcs_speed_limiter_toggle", "v_lights", "v_light_amplification_toggle", "v_weapon_gimbals_state_toggle", "v_toggle_landing_system",
        "v_toggle_all_doors", "v_toggle_all_doorlocks", "v_power_toggle_shields", "v_power_toggle_thrusters", "v_power_toggle_weapons", "v_ifcs_toggle_esp", MODES,
    ];
    TOGGLES.iter().flat_map(|t| [(*t, true), (*t, false)]).find(|(t, on)| set(t, *on) == Some(action))
}

/// Never flipped blind or twice: a door in space, the gear on the pad, the power in a fight. What
/// sets them one way is asked for again instead.
fn careful(toggle: &str) -> bool {
    toggle.starts_with("v_power_") || toggle.starts_with("v_toggle_all_door") || toggle == "v_toggle_landing_system" || toggle == "v_vtol_toggle"
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    /// Over telemetry (or its key, where the game doesn't take it so).
    Act(&'static str),
    /// Its key, whatever telemetry takes.
    Key(&'static str),
    Say(&'static str),
}

/// The ways to get there, the best first.
fn ways(toggle: &'static str, on: bool) -> Vec<Do> {
    match set(toggle, on) {
        None => vec![Do::Act(toggle), Do::Key(toggle)],
        Some(set) if careful(toggle) => vec![Do::Act(set), Do::Act(set)],
        // (The game's own "on" and "off" for this one do nothing.)
        Some(set) if toggle == "v_ifcs_vector_decoupling_toggle" => vec![Do::Act(toggle), Do::Key(toggle), Do::Act(set)],
        Some(set) => vec![Do::Act(set), Do::Act(toggle), Do::Key(toggle)],
    }
}

struct Wait {
    toggle: &'static str,
    want: bool,
    /// The reading when it was asked for: any change means the ship heard.
    was: Value,
    left: std::collections::VecDeque<Do>,
    tried: Do,
    at: Instant,
}

/// Actions the game turned down (their answers come back on another thread).
pub static REFUSED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

#[derive(Default)]
pub struct Did(Vec<Wait>);

pub const NOT_TAKEN: &str = "I tried, but the ship didn't change.";

impl Did {
    /// A spoken command: what to do first. `want` None: flip it.
    pub fn ask(&mut self, snap: &Snapshot, action: &'static str, want: Option<bool>, now: Instant) -> Option<Do> {
        let (toggle, want) = match one_way(action) {
            Some((t, on)) => (t, Some(on)),
            None => (action, want),
        };
        self.0.retain(|w| w.toggle != toggle);
        let is = state(snap, toggle);
        // Nothing to see it by: asked for, as ever.
        let blind = Do::Act(want.and_then(|w| set(toggle, w)).unwrap_or(action));
        let (Some(is), Some(was)) = (is, now_reads(snap, toggle)) else { return Some(blind) };
        let mut left: std::collections::VecDeque<Do> = match want {
            Some(w) => ways(toggle, w),
            None if careful(toggle) => return Some(blind),
            None => vec![Do::Act(toggle), Do::Key(toggle)],
        }
        .into();
        let want = want.unwrap_or(!is);
        let first = left.pop_front()?;
        if is == want {
            // It's that way already: a flip would undo it. (Asking again for what sets it is harmless.)
            return (first != Do::Act(toggle)).then_some(first);
        }
        self.0.push(Wait { toggle, want, was, left, tried: first, at: now });
        Some(first)
    }

    /// The game turned this one down and said why: nothing more to try.
    pub fn refused(&mut self, action: &str) {
        self.0.retain(|w| !matches!(w.tried, Do::Act(a) if a == action));
    }

    pub fn tick(&mut self, snap: &Snapshot, now: Instant) -> Vec<Do> {
        let mut out = Vec::new();
        self.0.retain_mut(|w| {
            if state(snap, w.toggle) == Some(w.want) {
                tracing::info!("voice: {} done", w.toggle);
                return false;
            }
            let moved = now_reads(snap, w.toggle).is_some_and(|v| v != w.was);
            if now.duration_since(w.at) < if moved { FINISH } else { WAIT } {
                return true;
            }
            if moved {
                return false; // it did something: leave it be
            }
            match w.left.pop_front() {
                Some(next) => {
                    tracing::info!("voice: the game took {:?} and nothing changed: trying {next:?}", w.tried);
                    w.tried = next;
                    w.at = now;
                    out.push(next);
                    true
                }
                None => {
                    tracing::warn!("voice: {} didn't change, whatever was tried", w.toggle);
                    // (Power and doors can just be slow about it.)
                    if !careful(w.toggle) {
                        out.push(Do::Say(NOT_TAKEN));
                    }
                    false
                }
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CPL: &str = "v_ifcs_vector_decoupling_toggle";
    fn ship(coupled: u8) -> Snapshot {
        let mut s = Snapshot::empty();
        s.put(id::VEH_PRESENT, Value::Bool(true));
        s.put(id::PWR_ENGINES, Value::Bool(true));
        s.put(id::LANDED, Value::Bool(false));
        s.put(id::IFCS_COUPLED, Value::U8(coupled));
        settle_coupled(&mut s);
        s
    }

    #[test]
    fn couple_and_decouple() {
        let t = Instant::now();
        let s = |n: f32| t + Duration::from_secs_f32(n);
        let mut d = Did::default();
        // Decoupled in flight reads "not there" (1): flipped, not asked for with the action that does nothing.
        assert_eq!(d.ask(&ship(1), CPL, Some(true), t), Some(Do::Act(CPL)));
        assert!(d.tick(&ship(1), s(1.0)).is_empty());
        assert!(d.tick(&ship(3), s(1.2)).is_empty() && d.0.is_empty());
        // Coupled already: left alone, never undone.
        assert_eq!(d.ask(&ship(3), CPL, Some(true), t), None);
        assert_eq!(d.ask(&ship(3), CPL, Some(false), t), Some(Do::Act(CPL)));
        // Nothing happens: its key, then the last way, then you're told.
        assert_eq!(d.tick(&ship(3), s(2.6)), [Do::Key(CPL)]);
        assert_eq!(d.tick(&ship(3), s(5.2)), [Do::Act("v_ifcs_vector_decoupling_on")]);
        assert_eq!(d.tick(&ship(3), s(7.8)), [Do::Say(NOT_TAKEN)]);
        assert!(d.tick(&ship(3), s(20.0)).is_empty());
        // Parked, it doesn't say.
        let mut p = ship(3);
        p.put(id::LANDED, Value::Bool(true));
        p.put(id::IFCS_COUPLED, Value::U8(1));
        settle_coupled(&mut p);
        assert_eq!(state(&p, CPL), None);
    }

    #[test]
    fn the_gear_and_doors_are_never_flipped() {
        let t = Instant::now();
        let mut s = ship(3);
        s.put(id::GEAR, Value::U8(3));
        let mut d = Did::default();
        assert_eq!(d.ask(&s, "v_toggle_landing_system", Some(false), t), Some(Do::Act("v_retract_landing_system")));
        // On its way up: waited for.
        s.put(id::GEAR, Value::U8(4));
        assert!(d.tick(&s, t + Duration::from_secs(4)).is_empty());
        s.put(id::GEAR, Value::U8(1));
        assert!(d.tick(&s, t + Duration::from_secs(6)).is_empty() && d.0.is_empty());
        for tg in ["v_power_toggle", "v_vtol_toggle", "v_toggle_landing_system", "v_toggle_all_doors", "v_toggle_all_doorlocks", "v_power_toggle_shields", "v_power_toggle_thrusters", "v_power_toggle_weapons"] {
            for on in [true, false] {
                assert!(!ways(tg, on).iter().any(|w| matches!(w, Do::Act(a) | Do::Key(a) if *a == tg)), "{tg}");
            }
        }
    }

    #[test]
    fn other_settings_get_a_second_way() {
        let t = Instant::now();
        let mut s = ship(3);
        s.put(id::IFCS_LIMITER, Value::U8(2));
        let mut d = Did::default();
        // Said as the one-way action: known by its toggle all the same.
        assert_eq!(d.ask(&s, "v_ifcs_speed_limiter_on", None, t), Some(Do::Act("v_ifcs_speed_limiter_on")));
        assert_eq!(d.tick(&s, t + WAIT), [Do::Act("v_ifcs_speed_limiter_toggle")]);
        d.refused("v_ifcs_speed_limiter_toggle");
        assert!(d.0.is_empty());
        // What the telemetry doesn't show is asked for as before.
        assert_eq!(d.ask(&s, "v_atc_request", None, t), Some(Do::Act("v_atc_request")));
        assert_eq!(d.ask(&s, "v_power_toggle", Some(false), t), Some(Do::Act("v_power_set_off")));
        assert!(d.0.is_empty());
    }

    const KNOWN: [&str; 3] = ["v_weapon_staggered_fire_toggle", "v_salvage_toggle_gimbal_mode", "v_toggle_docking_request"];

    /// Every spoken command that sets something either has its result checked, or is on this list
    /// because the game's telemetry doesn't show it.
    #[test]
    fn every_setting_is_checked_or_known_not_to_show() {
        let mut unseen = std::collections::BTreeSet::new();
        for (_, c) in crate::voice::phrases() {
            if let crate::voice::Cmd::Action { action, want, .. } = c {
                let t = one_way(action).map_or(action, |x| x.0);
                // (Those that aren't switches have nothing to check: "call ATC".)
                if want.is_some() && field(t).is_none() && (set(t, true).is_some() || t.contains("toggle")) {
                    unseen.insert(t);
                }
            }
        }
        println!("{unseen:?}");
        for t in &unseen {
            assert!(t.contains("pip") || KNOWN.contains(t), "{t}");
        }
    }
}
