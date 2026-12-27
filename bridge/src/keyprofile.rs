//! The key profile maker. Some actions StarScreen offers can only be done by their key, and the game
//! gives many of them none, so saying them did nothing. This finds those, gives each a key nothing
//! else uses, and writes a control profile the game can load, with every binding you have kept.
//!
//! It never touches the game's own settings file: it writes a new profile beside the ones you've
//! exported, and you load it in the game. An action you have on any key, or whose key you took off
//! yourself, is left alone.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;

/// What can be given a key, most useful first: the action and what it's called here.
const WANTED: &[(&str, &str)] = &[
    ("v_shield_raise_level_forward", "Shields to the front"),
    ("v_shield_raise_level_back", "Shields to the back"),
    ("v_shield_raise_level_left", "Shields to the left"),
    ("v_shield_raise_level_right", "Shields to the right"),
    ("v_shield_raise_level_up", "Shields to the top"),
    ("v_shield_raise_level_down", "Shields to the bottom"),
    ("v_shield_reset_level", "Shields even"),
    ("v_target_lock_selected", "Lock the selected target"),
    ("v_mfd_quick_action_repair_all", "Repair everything"),
    ("ship_recall", "Recall your ship"),
    ("v_weapon_preset_guns0", "Weapon group 1"),
    ("v_weapon_preset_guns1", "Weapon group 2"),
    ("v_weapon_preset_guns2", "Weapon group 3"),
    ("v_weapon_preset_guns3", "Weapon group 4"),
    ("v_weapon_preset_emp", "EMP"),
    ("v_weapon_preset_qid", "Quantum snare"),
    ("v_weapon_preset_qid_jammer", "Quantum jammer"),
    ("v_toggle_jump_request", "Jump point request"),
    ("v_toggle_mining_mode", "Mining mode on or off"),
    ("v_toggle_salvage_mode", "Salvage mode on or off"),
    ("v_salvage_toggle_fire_focused", "Salvage beam on or off"),
    ("v_target_cycle_hostile_back", "Previous hostile"),
    ("v_target_cycle_attacker_back", "Previous attacker"),
    ("v_target_cycle_in_view_back", "Previous target in view"),
    ("v_target_cycle_pinned_fwd", "Next pinned target"),
    ("v_target_cycle_subitem_back", "Previous part of the target"),
    ("v_weapon_decrease_max_missiles", "One missile fewer"),
    ("v_weapon_aim_type_set_auto", "Aiming: automatic"),
    ("v_weapon_aim_type_set_pip_aiming", "Aiming: by the pip"),
    ("v_weapon_aim_type_set_painting", "Aiming: by painting"),
    ("v_auto_precision_mode_toggle", "Automatic precision mode"),
    ("v_cycle_pitch_ladder_mode", "Pitch ladder"),
    ("turret_esp_toggle", "Turret stick precision"),
    ("turret_limiter_toggle", "Turret speed limiter"),
    ("nextweapon", "Next weapon"),
    ("prevweapon", "Previous weapon"),
    ("inspect", "Inspect what you hold"),
    ("stopwatch_trigger", "Stopwatch"),
];

/// The keys to give out, in order: right Ctrl with a key that's called the same on any keyboard. (The
/// game uses right Alt and right Shift on their own or with letters, and right Alt is AltGr on many.)
fn pool() -> impl Iterator<Item = String> {
    let f = (1..=12).map(|n| format!("rctrl+f{n}"));
    let np = (0..=9).map(|n| format!("rctrl+np_{n}"));
    let d = (1..=9).chain([0]).map(|n| format!("rctrl+{n}"));
    let e = ["home", "end", "pgup", "pgdn", "insert", "delete"].into_iter().map(|k| format!("rctrl+{k}"));
    f.chain(np).chain(d).chain(e)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Add {
    pub action: String,
    pub label: String,
    /// The game's groups it's in (an action can be in several).
    pub maps: Vec<String>,
    pub key: String,
}

/// The game's own bindings: for each action its groups and default input.
pub type Defaults = HashMap<String, (Vec<String>, String)>;

/// "f5+lalt" and "lalt+f5" are the same keys.
fn even(k: &str) -> String {
    let mut p: Vec<String> = k.trim().split('+').map(|x| x.trim().to_ascii_lowercase()).collect();
    p.sort();
    p.join("+")
}

/// Every keyboard and mouse input in an actionmaps.xml.
fn inputs(xml: &str) -> impl Iterator<Item = &str> {
    xml.split("input=\"").skip(1).filter_map(|r| r.split('"').next()).filter_map(|i| i.strip_prefix("kb1_").or_else(|| i.strip_prefix("mo1_"))).map(str::trim).filter(|i| !i.is_empty())
}

/// The piece of an actionmaps.xml for an action in a group: from its tag to its end.
fn block<'a>(xml: &'a str, map: &str, action: &str) -> Option<&'a str> {
    let m = &xml[xml.find(&format!("<actionmap name=\"{map}\""))?..];
    let m = &m[..m.find("</actionmap>")?];
    let a = &m[m.find(&format!("<action name=\"{action}\""))?..];
    Some(&a[..a.find("</action>")?])
}

/// The actions with no key, and the key each would get.
pub fn missing(defaults: &Defaults, yours: &str, telemetry: &BTreeSet<String>) -> Vec<Add> {
    let mut used: BTreeSet<String> = defaults.values().map(|d| even(&d.1)).chain(inputs(yours).map(even)).collect();
    // (Held on its own for something: no good as part of another.)
    if used.contains("rctrl") {
        return Vec::new();
    }
    let mut free = pool();
    let mut out = Vec::new();
    for (action, label) in WANTED {
        let Some((maps, default)) = defaults.get(*action) else { continue };
        if !default.trim().is_empty() || telemetry.contains(*action) {
            continue;
        }
        if maps.iter().any(|m| block(yours, m, action).is_some_and(|b| inputs(b).next().is_some())) {
            continue;
        }
        let Some(key) = free.find(|k| !used.contains(&even(k))) else { break };
        used.insert(even(&key));
        out.push(Add { action: (*action).into(), label: (*label).into(), maps: maps.clone(), key });
    }
    out
}

/// Your bindings with the new keys, as a control profile the game can load.
pub fn profile(yours: &str, adds: &[Add]) -> String {
    let nl = if yours.contains("\r\n") { "\r\n" } else { "\n" };
    // Inside <ActionProfiles ...>, when there is one: a file with no changes yet may have none.
    let inner = yours
        .find("<ActionProfiles")
        .and_then(|i| yours[i..].find('>').map(|j| i + j + 1))
        .and_then(|a| yours[a..].find("</ActionProfiles>").map(|z| yours[a..a + z].trim_matches(['\r', '\n']).trim_end().to_owned()))
        .unwrap_or_else(|| "  <options type=\"keyboard\" instance=\"1\" Product=\"Keyboard  {6F1D2B61-D5A0-11CF-BFC7-444553540000}\"/>".into());
    let mut x = inner;
    for a in adds {
        for m in &a.maps {
            let rebind = format!("    <rebind input=\"kb1_{}\"/>", a.key);
            let map_tag = format!("<actionmap name=\"{m}\">");
            let act_tag = format!("<action name=\"{}\">", a.action);
            match x.find(&map_tag) {
                Some(i) => {
                    let start = i + map_tag.len();
                    let end = x[start..].find("</actionmap>").map_or(x.len(), |e| start + e);
                    match x[start..end].find(&act_tag) {
                        // Bound to something else already (a gamepad): beside that.
                        Some(j) => x.insert_str(start + j + act_tag.len(), &format!("{nl}{rebind}")),
                        None => x.insert_str(start, &format!("{nl}   {act_tag}{nl}{rebind}{nl}   </action>")),
                    }
                }
                None => x.push_str(&format!("{nl}  {map_tag}{nl}   {act_tag}{nl}{rebind}{nl}   </action>{nl}  </actionmap>")),
            }
        }
    }
    format!(
        "<ActionMaps version=\"1\" optionsVersion=\"2\" rebindVersion=\"2\" profileName=\"StarScreen\">{nl} <CustomisationUIHeader label=\"StarScreen\" description=\"Your bindings, with keys for the commands that had none\" image=\"\">{nl}  <devices>{nl}   <keyboard instance=\"1\"/>{nl}   <mouse instance=\"1\"/>{nl}  </devices>{nl} </CustomisationUIHeader>{nl}{x}{nl}</ActionMaps>{nl}"
    )
}

/// What the game takes over telemetry (written down by the bridge once per build): no key needed.
fn telemetry(data_dir: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(data_dir.join("game_actions.txt")).unwrap_or_default().lines().map(str::to_owned).collect()
}

/// Where things stand: the actions with no key and what each would get. None: the game's files or
/// your settings can't be read here.
pub fn status(data_dir: &Path) -> Option<Vec<Add>> {
    let (_, yours) = crate::keybinds::yours()?;
    Some(missing(&crate::keybinds::default_maps()?, &yours, &telemetry(data_dir)))
}

/// Writes the profile where the game looks for them, after a copy of your settings. Returns the file
/// and how many keys it adds.
pub fn make(data_dir: &Path) -> anyhow::Result<(PathBuf, usize)> {
    use anyhow::{anyhow, Context};
    let (file, yours) = crate::keybinds::yours().ok_or_else(|| anyhow!("your game settings weren't found: start the game once"))?;
    let defaults = crate::keybinds::default_maps().ok_or_else(|| anyhow!("the game's own bindings can't be read"))?;
    let adds = missing(&defaults, &yours, &telemetry(data_dir));
    if adds.is_empty() {
        return Err(anyhow!("every command has a key already"));
    }
    let backups = data_dir.join("key_backups");
    std::fs::create_dir_all(&backups)?;
    std::fs::copy(&file, backups.join(format!("actionmaps-{}.xml", chrono::Local::now().format("%Y-%m-%d-%H%M%S")))).context("a copy of your settings")?;
    // .../user/client/0/Profiles/default/actionmaps.xml -> .../user/client/0/controls/mappings
    let client = file.ancestors().nth(3).ok_or_else(|| anyhow!("your game settings are somewhere unexpected"))?;
    let dir = ["controls/mappings", "Controls/Mappings"].iter().map(|d| client.join(d)).find(|d| d.is_dir()).unwrap_or_else(|| client.join("controls/mappings"));
    std::fs::create_dir_all(&dir)?;
    let out = dir.join("layout_StarScreen_exported.xml");
    std::fs::write(&out, profile(&yours, &adds)).with_context(|| format!("writing {}", out.display()))?;
    tracing::info!("key profile: {} keys added, in {}", adds.len(), out.display());
    Ok((out, adds.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const YOURS: &str = r#"<ActionMaps>
 <ActionProfiles version="1" optionsVersion="2" rebindVersion="2" profileName="default">
  <options type="keyboard" instance="1" Product="Keyboard"/>
  <modifiers />
  <actionmap name="seat_general">
   <action name="v_toggle_mining_mode">
    <rebind input="gp1_dpad_right"/>
   </action>
  </actionmap>
  <actionmap name="spaceship_defensive">
   <action name="v_shield_raise_level_back">
    <rebind input="kb1_rctrl+f2"/>
   </action>
  </actionmap>
 </ActionProfiles>
</ActionMaps>
"#;

    fn defaults() -> Defaults {
        let d = |m: &str, k: &str| (vec![m.to_owned()], k.to_owned());
        [
            ("v_shield_raise_level_forward", d("spaceship_defensive", " ")),
            ("v_shield_raise_level_back", d("spaceship_defensive", " ")),
            ("v_shield_raise_level_left", d("spaceship_defensive", " ")),
            ("v_toggle_mining_mode", d("seat_general", "")),
            ("ship_recall", d("player", " ")),
            ("nextweapon", d("player", "mwheel_up")),
            ("v_eject", d("seat_general", "ralt+y")),
            ("v_weapon_preset_emp", d("spaceship_weapons", " ")),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b))
        .collect()
    }

    #[test]
    fn only_the_gaps_get_keys_nothing_else_uses() {
        let a = missing(&defaults(), YOURS, &["v_weapon_preset_emp".to_owned()].into());
        let got: Vec<(&str, &str)> = a.iter().map(|x| (x.action.as_str(), x.key.as_str())).collect();
        // Not the one you bound, not one on the mouse wheel, not one the game takes over telemetry;
        // F2 is yours, so it's skipped.
        assert_eq!(got, [("v_shield_raise_level_forward", "rctrl+f1"), ("v_shield_raise_level_left", "rctrl+f3"), ("ship_recall", "rctrl+f4"), ("v_toggle_mining_mode", "rctrl+f5")]);
        for x in &a {
            assert!(crate::keybinds::vk_codes(&x.key).is_some(), "{}", x.key);
        }
    }

    #[test]
    fn the_profile_keeps_yours_and_adds_the_rest() {
        let a = missing(&defaults(), YOURS, &BTreeSet::new());
        let p = profile(YOURS, &a);
        assert!(p.starts_with("<ActionMaps version=\"1\"") && p.contains("profileName=\"StarScreen\"") && !p.contains("ActionProfiles"));
        assert!(p.contains("kb1_rctrl+f2") && p.contains("gp1_dpad_right"));
        // Every group once, every tag closed.
        for m in ["seat_general", "spaceship_defensive", "player", "spaceship_weapons"] {
            assert_eq!(p.matches(&format!("<actionmap name=\"{m}\">")).count(), 1, "{m}");
        }
        assert_eq!(p.matches("<actionmap ").count(), p.matches("</actionmap>").count());
        assert_eq!(p.matches("<action ").count(), p.matches("</action>").count());
        let b = block(&p, "seat_general", "v_toggle_mining_mode").unwrap();
        assert!(b.contains("gp1_dpad_right") && b.contains("kb1_rctrl+"));
        // Loaded in the game, nothing is missing any more.
        assert!(missing(&defaults(), &p, &BTreeSet::new()).is_empty());
    }

    #[test]
    fn enough_keys_for_everything() {
        assert!(pool().count() >= WANTED.len());
    }
}
