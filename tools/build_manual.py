#!/usr/bin/env python3
"""Makes the manual the app shows, from docs/MANUAL.md and the voice commands' own lists.

    python3 tools/build_manual.py                    writes bridge/assets/manual/* and docs/VOICE_COMMANDS.md
    python3 tools/build_manual.py --check            says whether they're up to date (CI)
    python3 tools/build_manual.py --single FILE      one HTML file with the pictures inside, to share
"""
import base64, html, re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "bridge/assets/manual"
PICS = ROOT / "docs/manual"

# What each command of assets/voice_catalog.txt does, in plain words.
NAMES = {
    "v_toggle_landing_system": "Landing gear", "v_vtol_on": "VTOL on", "v_vtol_off": "VTOL off", "v_vtol_toggle": "VTOL, the other way",
    "v_atc_request": "Ask for landing or takeoff", "v_toggle_docking_request": "Docking", "takeoff": "Take off",
    "seq:v_flightready,v_atc_request@4000": "Start the ship, then ask to leave", "seq:v_power_set_off,pl_exit@1500/900": "Power down and get out",
    "v_ifcs_vector_decoupling_toggle": "Coupled or decoupled", "v_ifcs_toggle_esp": "ESP", "v_ifcs_toggle_gforce_safety": "G-safe",
    "v_ifcs_proximity_assist_toggle": "Proximity assist", "v_ifcs_gravity_compensation_toggle": "Gravity compensation",
    "v_ifcs_stability_toggle": "Stability assist", "v_ifcs_wind_compensation_toggle": "Wind compensation", "v_ifcs_core_toggle": "Flight computer",
    "v_ifcs_command_toggle": "Command mode", "v_ifcs_reset_gmeter_max": "Clear the highest G", "v_ifcs_speed_limiter_on": "Speed limiter on",
    "v_ifcs_speed_limiter_off": "Speed limiter off", "v_ifcs_speed_limiter_toggle": "Speed limiter, the other way",
    "v_ifcs_speed_limiter_up": "Raise the speed limit", "v_ifcs_speed_limiter_down": "Lower the speed limit",
    "v_ifcs_throttle_set_normal": "Normal throttle", "v_ifcs_throttle_set_sticky": "Throttle that holds", "v_flight_advanced_hud_toggle": "Advanced HUD",
    "v_flightready": "Flight ready", "v_power_toggle": "The ship's power", "v_power_toggle_shields": "Shield power",
    "v_power_toggle_weapons": "Weapon power", "v_power_toggle_thrusters": "Engine power",
    "v_engineering_assignment_engine_increase": "More power to engines", "v_engineering_assignment_engine_decrease": "Less power to engines",
    "v_engineering_assignment_engine_max": "All power to engines", "v_engineering_assignment_engine_min": "Least power to engines",
    "v_engineering_assignment_shields_increase": "More power to shields", "v_engineering_assignment_shields_decrease": "Less power to shields",
    "v_engineering_assignment_shields_max": "All power to shields", "v_engineering_assignment_shields_min": "Least power to shields",
    "v_engineering_assignment_weapons_increase": "More power to weapons", "v_engineering_assignment_weapons_decrease": "Less power to weapons",
    "v_engineering_assignment_weapons_max": "All power to weapons", "v_engineering_assignment_weapons_min": "Least power to weapons",
    "v_engineering_assignment_reset": "Balance the power", "v_set_guns_mode": "Guns mode", "v_set_missile_mode": "Missile mode",
    "v_weapon_launch_missile": "Launch a missile", "v_weapon_countermeasure_decoy_launch": "Decoys", "v_weapon_countermeasure_noise_launch": "Noise",
    "v_weapon_gimbals_state_toggle": "Gimbals", "v_weapon_staggered_fire_toggle": "Staggered fire", "v_weapon_pip_toggle_lead_lag": "Lead or lag pips",
    "v_weapon_pip_fade_toggle": "Fading pips", "v_weapon_pip_prec_line_toggle": "Precision lines", "v_jettison_volatile_cargo": "Dump volatile cargo (asks first)",
    "v_target_under_reticle": "Target what's ahead", "v_target_unlock": "Let the target go", "v_target_cycle_hostile_fwd": "Next hostile",
    "v_target_hail": "Hail the target", "v_invoke_ping": "Ping", "v_scanning_trigger_scan": "Scan", "v_inc_scan_focus_level": "Narrower scan",
    "v_dec_scan_focus_level": "Wider scan", "v_starmap": "The game's star map", "v_master_mode_set_nav": "NAV mode",
    "v_master_mode_set_scm": "SCM mode", "v_master_mode_cycle": "The other master mode", "v_set_flight_mode": "Flight mode",
    "v_set_scan_mode": "Scan mode", "v_set_mining_mode": "Mining mode", "v_set_salvage_mode": "Salvage mode",
    "v_set_quantum_mode": "Ready the quantum drive", "jump": "Jump", "v_toggle_mining_laser_type": "Fracture or extract",
    "v_mining_use_consumable1": "Mining module 1", "v_mining_use_consumable2": "Mining module 2", "v_mining_use_consumable3": "Mining module 3",
    "v_salvage_toggle_gimbal_mode": "Salvage gimbals", "v_salvage_reset_gimbal": "Centre the salvage heads", "v_salvage_focus_left": "Left salvage head",
    "v_salvage_focus_right": "Right salvage head", "v_salvage_focus_all_heads": "All salvage heads", "v_salvage_cycle_modifiers_focused": "Next salvage modifier",
    "v_salvage_increase_beam_spacing": "Salvage beams apart", "v_salvage_decrease_beam_spacing": "Salvage beams together", "v_lights": "Lights",
    "v_light_amplification_on": "Night vision on", "v_light_amplification_off": "Night vision off", "v_light_amplification_toggle": "Night vision, the other way",
    "v_toggle_all_doors": "Doors and ramps", "v_toggle_all_doorlocks": "Door locks", "v_transform_cycle": "Change the ship's shape",
    "v_transform_deploy": "Wings or arms out", "v_transform_retract": "Wings or arms in", "hold:pl_exit:900": "Leave the seat",
    "hold:pl_exit:2500": "Eject (asks first)", "v_self_destruct": "Self destruct (asks first)", "songask": "Request a song",
    "watches": "Which orders are running", "unwatch:all": "Cancel every order",
}
PAGES = {
    "FLT": "Flight", "NAV": "Navigation", "SHIP": "Self Status", "CMBT": "Combat", "SYS": "Power", "COMMS": "Comms", "QT": "Quantum", "VIT": "Vitals",
    "MSN": "Mission", "TRADE": "Trade", "MAP": "Star Map", "RADIO": "Radio", "WING": "Wing", "OPS": "Operator Mode", "SET": "Settings", "CUSTOM": "Your own page",
}
ORDERS = {
    "gear_up_above": "Gear up on the way up", "gear_on_approach": "Gear down on approach", "vtol_below": "VTOL near the ground", "lights_after_dark": "Lights after dark",
    "shields_if_hit": "Shields up if hit", "countermeasures_on_lock": "Countermeasures on a missile lock", "weapons_hot_outside": "Weapons on outside armistice",
    "weapons_cold_inside": "Weapons off inside armistice", "doors_on_takeoff": "Doors shut on takeoff", "lock_on_leaving": "Lock up behind you",
    "flight_ready_on_seat": "Flight ready when you sit", "power_down_after_landing": "Power down after landing", "jump_when_spooled": "Jump when ready",
    "radio_off_in_combat": "Radio off in combat", "record_fights": "Record fights", "wake_on_arrival": "Tell me on arrival", "fuel_warning": "Fuel warning",
    "target_within": "Target within a distance", "contract_reminder": "Contract reminder", "oxygen_warning": "Oxygen warning",
}
TITLES = {
    "Flight systems (IFCS)": "Flight systems", "StarScreen pages": "Pages", "Automatic commands (watches)": "Orders that keep running",
    "The People's Radio song requests": "Song requests",
}


def label(target):
    if target.startswith("page:"):
        return PAGES[target[5:]]
    if target.startswith("watch:"):
        return ORDERS[target[6:]]
    if target.startswith("unwatch:") and target != "unwatch:all":
        return "Cancel: " + ORDERS[target[8:]].lower()
    return NAMES[target]


def plain(pattern):
    """`[the] (gear|landing gear) up` -> `(the) **gear / landing gear** up`."""
    p = pattern.strip()
    empty = re.compile(r"\((?:[^()]*\|)?\)|\(([^()]*)\|\)")
    p = empty.sub(lambda m: f"[{m[1]}]" if m[1] and "|" not in m[1] else m[0], p)
    p = re.sub(r"\[([^\[\]]*)\]", lambda m: "\x01" + re.sub(r"[()]", "", m[1]).replace("|", " / ") + "\x02", p)
    p = re.sub(r"\(([^()]*)\)", lambda m: "**" + " / ".join(x for x in m[1].split("|")) + "**", p)
    p = p.replace("\x01", "(").replace("\x02", ")").replace("<n>", "*number*")
    return re.sub(r"\s+", " ", p.replace("|", " / "))


def voice_md():
    out = ["# Every way to say it", "",
           "Say *computer* first. Every line beside a name does the same thing. **Bold words with a / between them** are choices: say one. "
           "(Words in brackets) can be left out. Where it says *number*, say any number.", ""]
    src = (ROOT / "bridge/src/voice.rs").read_text(encoding="utf-8")
    body = src[src.index("let groups: Vec<"):]
    body = body[:body.index("    ];")]
    out += ["## Quick words", "", "Short phrases that say which way you want it. If the ship is already that way, nothing happens.", "", "| Say | Or |", "|---|---|"]
    for m in re.finditer(r"^\s*\(&\[(.*?)\],", body, re.M):
        ps = [x.replace("s c m", "SCM") for x in re.findall(r'"([^"]+)"', m[1])]
        out.append(f"| {ps[0][0].upper() + ps[0][1:]} | {' · '.join(ps[1:]) or '-'} |")
    rows, order = {}, []
    title = None
    for l in (ROOT / "bridge/assets/voice_catalog.txt").read_text(encoding="utf-8").splitlines():
        m = re.match(r"# ---- (.*?) -{3,}", l)
        if m:
            title = TITLES.get(m[1], m[1])
            order.append(title)
            rows[title] = []
        elif l and not l.startswith("#"):
            t, ps = l.split(" | ", 1)
            name = label(t.strip())
            text = " · ".join(plain(x) for x in ps.split(" ; "))
            if rows[title] and rows[title][-1][0] == name:
                rows[title][-1][1] += " · " + text
            else:
                rows[title].append([name, text])
    for t in order:
        out += ["", f"## {t}", "", "| What it does | Say |", "|---|---|"] + [f"| {a} | {b} |" for a, b in rows[t]]
    return re.sub(r"\bi(?='m\b| )(?!')|\bi(?='m\b)", "I", "\n".join(out)) + "\n"


def inline(t, say=False):
    t = html.escape(t, quote=False)
    t = re.sub(r"`([^`]+)`", r"<code>\1</code>", t)
    t = re.sub(r"\*\*([^*]+)\*\*", r"<b>\1</b>", t)
    t = re.sub(r"\*([^*]+)\*", r'<q class="say">\1</q>' if say else r"<em>\1</em>", t)
    return t.replace(" · ", " ") if say else t


def slug(t):
    return re.sub(r"[^a-z0-9]+", "-", t.lower()).strip("-")


def to_html(md, level=0):
    """The little Markdown the manual uses: headings, paragraphs, lists, tables, pictures."""
    out, toc, lines, i, opened = [], [], md.splitlines(), 0, False
    while i < len(lines):
        l = lines[i]
        if not l.strip():
            i += 1
        elif m := re.match(r"(#+) (.*)", l):
            n, t = len(m[1]) + level, m[2]
            if n == 2:
                out.append(("</section>" if opened else "") + f'<section id="{slug(t)}">')
                opened = True
                toc.append((slug(t), t))
            out.append(f"<h{n}>{inline(t)}</h{n}>")
            i += 1
        elif m := re.match(r"!\[(.*?)\]\((.*?)\)", l):
            name = m[2].split("/")[-1]
            size = webp_size((PICS / name).read_bytes())
            cls = ' class="tall"' if size[1] > size[0] else ""
            out.append(f'<figure{cls}><img src="manual/{name}" alt="{html.escape(m[1])}" width="{size[0]}" height="{size[1]}" loading="lazy"></figure>')
            i += 1
        elif l.startswith("|"):
            cells = lambda r: [c.strip() for c in r.strip().strip("|").split("|")]
            head = cells(l)
            say = head[0] in ("Say", "Ask your companion") and head[1] != "Or"
            out.append(f'<table class="{"t-say" if say else "t"}"><thead><tr>' + "".join(f"<th>{inline(c)}</th>" for c in head) + "</tr></thead><tbody>")
            i += 2
            while i < len(lines) and lines[i].startswith("|"):
                c = cells(lines[i])
                out.append("<tr>" + "".join(f"<td>{inline(x, say and k == 0)}</td>" for k, x in enumerate(c)) + "</tr>")
                i += 1
            out.append("</tbody></table>")
        elif m := re.match(r"(\d+\.|-) ", l):
            tag = "ul" if m[1] == "-" else "ol"
            out.append(f"<{tag}>")
            while i < len(lines) and (k := re.match(r"(?:\d+\.|-) (.*)", lines[i])):
                out.append(f"<li>{inline(k[1])}</li>")
                i += 1
            out.append(f"</{tag}>")
        else:
            out.append(f"<p>{inline(l)}</p>")
            i += 1
    return "\n".join(out) + ("</section>" if opened else ""), toc


def webp_size(b):
    if b[12:16] == b"VP8X":
        return int.from_bytes(b[24:27], "little") + 1, int.from_bytes(b[27:30], "little") + 1
    if b[12:16] == b"VP8L":
        n = int.from_bytes(b[21:25], "little")
        return (n & 0x3FFF) + 1, (n >> 14 & 0x3FFF) + 1
    return int.from_bytes(b[26:28], "little") & 0x3FFF, int.from_bytes(b[28:30], "little") & 0x3FFF


def page():
    man = (ROOT / "docs/MANUAL.md").read_text(encoding="utf-8")
    man = re.sub(r"\n<!-- github -->.*?<!-- /github -->\n", "\n", man, flags=re.S)
    a, toc = to_html(man)
    v = voice_md().split("\n", 1)[1]
    intro, rest = v.split("## Quick words", 1)
    rest = ("### Quick words" + rest).replace("\n## ", "\n### ")
    b, toc2 = to_html("## Every way to say it\n" + intro + rest)
    nav = "".join(f'<a href="#{s}">{html.escape(t)}</a>' for s, t in toc + toc2)
    t = (ROOT / "tools/manual_page.html").read_text(encoding="utf-8")
    return t.replace("{{TOC}}", nav).replace("{{BODY}}", a + b)


def main():
    pics = sorted(p.name for p in PICS.glob("*.webp"))
    p = page()
    if "--single" in sys.argv:
        for n in pics:
            p = p.replace(f'src="manual/{n}"', f'src="data:image/webp;base64,{base64.b64encode((PICS / n).read_bytes()).decode()}"')
        Path(sys.argv[sys.argv.index("--single") + 1]).write_text(p, encoding="utf-8", newline="\n")
        return
    rs = "// Made by tools/build_manual.py.\nconst PICTURES: &[(&str, &[u8])] = &[\n" + "".join(
        f'    ("{n}", include_bytes!("../../../docs/manual/{n}")),\n' for n in pics) + "];\n"
    files = {OUT / "manual.html": p, OUT / "pictures.rs": rs, ROOT / "docs/VOICE_COMMANDS.md": voice_md()}
    if "--check" in sys.argv:
        old = [str(f.relative_to(ROOT)) for f, t in files.items() if not f.exists() or f.read_text(encoding="utf-8") != t]
        if old:
            sys.exit("Out of date, run python3 tools/build_manual.py: " + ", ".join(old))
        print("The manual is up to date.")
        return
    OUT.mkdir(parents=True, exist_ok=True)
    for f, t in files.items():
        f.write_text(t, encoding="utf-8", newline="\n")
    print(f"{len(p) // 1024} KB page, {len(pics)} pictures")


main()
