// Tonight's plan: a view of the Navigation page with the evening's stops in order. Each says when
// you'd get there, how far it is and what you do there, and is ticked off when you arrive. Touch a
// stop to set a course to it, move it, stay longer or take it away. The plan itself is on the PC
// (bridge/src/tonight.rs): a touch is one of Navigation's commands from 20 on.

#ifdef VMFD_TIGHT_FLASH
#pragma GCC optimize("Os")
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "vmfd_ui_int.h"
#include "vmfd_internal.h"

#define ROWS 8

enum { OP_GO = 20, OP_TICK, OP_REMOVE, OP_UP, OP_DOWN, OP_BEST, OP_START, OP_STOP, OP_CONTRACT = 29, OP_REFUEL, OP_DEST, OP_CLEAR = 33, OP_UNDO, OP_LONGER, OP_SHORTER, OP_PAGE };
enum { ST_OPEN, ST_GOING, ST_DONE, ST_FUEL, ST_LOST };

static bool s_on;
static lv_obj_t *s_list, *s_left, *s_end, *s_fuel, *s_warn, *s_none, *s_acts, *s_page, *s_foot, *s_contract, *s_dest, *s_run, *s_best, *s_undo, *s_tick, *s_go, *s_clear;
static struct { lv_obj_t *box, *mark, *name, *sub, *at, *way; int stop, state; } R[ROWS];
static int s_open = -1;      // the stop whose buttons show
static int32_t s_said;
static bool s_wide;
static int s_next = -1;      // the stop to go to that the list was last moved to

// "running|stops|done|time left|when it ends|fuel it takes|fuel now|aUEC|first listed|undo|trade run"
typedef struct { int run, n, done, need, have, top, undo, trade; long long money; char left[24], end[8]; } sum_t;

// The k-th part of a "a|b|c" line.
static void part(const char *s, int k, char *out, size_t n) {
    *out = 0;
    while (s && k-- > 0) { s = strchr(s, '|'); if (s) s++; }
    if (!s) return;
    const char *e = strchr(s, '|');
    size_t len = e ? (size_t)(e - s) : strlen(s);
    if (len >= n) len = n - 1;
    memcpy(out, s, len);
    out[len] = 0;
}
static int num(const char *s, int k, int none) {
    char b[16];
    part(s, k, b, sizeof b);
    return *b ? atoi(b) : none;
}

static void sum_get(sum_t *o) {
    memset(o, 0, sizeof *o);
    const char *s = vmfd_get_s(VF_PLAN_SUM);
    char b[24];
    o->run = num(s, 0, 0); o->n = num(s, 1, 0); o->done = num(s, 2, 0);
    part(s, 3, o->left, sizeof o->left);
    part(s, 4, o->end, sizeof o->end);
    o->need = num(s, 5, -1); o->have = num(s, 6, -1);
    part(s, 7, b, sizeof b);
    o->money = atoll(b);
    o->top = num(s, 8, 0); o->undo = num(s, 9, 0); o->trade = num(s, 10, 0);
}

bool tonight_on(void) { return s_on; }
void tonight_show(bool on) { s_on = on; s_open = -1; }

static void send(int op, int arg) { vmfd_send_nav((uint8_t)op, (int16_t)arg); }
static void shown(lv_obj_t *o, bool on) {
    if (!o) return;
    if (on) lv_obj_remove_flag(o, LV_OBJ_FLAG_HIDDEN); else lv_obj_add_flag(o, LV_OBJ_FLAG_HIDDEN);
}
static void btn_text(lv_obj_t *b, const char *t) {
    if (b && lv_obj_get_child(b, 0)) ui_set_text(lv_obj_get_child(b, 0), ui_up(t));
}
static void usable(lv_obj_t *b, bool on) {
    if (!b) return;
    if (on) lv_obj_remove_state(b, LV_STATE_DISABLED); else lv_obj_add_state(b, LV_STATE_DISABLED);
    lv_obj_set_style_opa(b, on ? LV_OPA_COVER : LV_OPA_50, 0);
}

static void op_cb(lv_event_t *e) { send((int)(intptr_t)lv_event_get_user_data(e), 0); }
static void back_cb(lv_event_t *e) { (void)e; tonight_show(false); ui_rebuild_soon(); }
void ui_tonight_cb(lv_event_t *e) { (void)e; tonight_show(true); ui_rebuild_soon(); }
static void run_cb(lv_event_t *e) {
    (void)e;
    sum_t s;
    sum_get(&s);
    send(s.run ? OP_STOP : OP_START, 0);
    if (s.run) ui_toast("The plan is on hold", SEV_NONE);
}
static void clear_cb(lv_event_t *e) {
    (void)e;
    s_open = -1;
    send(OP_CLEAR, 0);
    ui_toast("Cleared. Undo puts it back.", SEV_NONE);
}
static void page_cb(lv_event_t *e) {
    (void)e;
    sum_t s;
    sum_get(&s);
    s_open = -1;
    send(OP_PAGE, s.top + ROWS < s.n ? 1 : -(s.top / ROWS));
}
static void add_cb(lv_event_t *e) { (void)e; ui_pick_add(); }

static void row_cb(lv_event_t *e) {
    int k = R[(int)(intptr_t)lv_event_get_user_data(e)].stop;
    s_open = s_open == k ? -1 : k;
    tonight_update();
}
static void mark_cb(lv_event_t *e) {
    sum_t s;
    sum_get(&s);
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    if (s.trade) { ui_toast("The trade run ticks these off", SEV_NONE); return; }
    send(OP_TICK, R[i].stop);
}
static void act_cb(lv_event_t *e) {
    int op = (int)(intptr_t)lv_event_get_user_data(e);
    if (s_open < 0) return;
    send(op, s_open);
    // The buttons stay with the stop.
    sum_t s;
    sum_get(&s);
    if (op == OP_UP && s_open > 0) s_open--;
    else if (op == OP_DOWN && s_open + 1 < s.n) s_open++;
    else if (op == OP_GO || op == OP_REMOVE || op == OP_TICK) s_open = -1;
    if (op == OP_REMOVE) ui_toast("Taken off the plan", SEV_NONE);
    tonight_update();
}

// The stop's mark: its number in a ring, filled while you're going there, or a tick once it's done.
static void mark_draw_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    lv_area_t a;
    lv_obj_get_coords(lv_event_get_target(e), &a);
    lv_layer_t *ly = lv_event_get_layer(e);
    int d = lv_area_get_width(&a) < lv_area_get_height(&a) ? lv_area_get_width(&a) : lv_area_get_height(&a);
    int cx = (a.x1 + a.x2) / 2, cy = (a.y1 + a.y2) / 2, r = d / 2, st = R[i].state;
    lv_draw_rect_dsc_t b;
    lv_draw_rect_dsc_init(&b);
    b.radius = LV_RADIUS_CIRCLE;
    b.border_width = 2;
    b.border_color = C(st == ST_DONE ? T->ok : st == ST_FUEL ? T->caution : T->accent);
    b.bg_color = C(T->accent);
    b.bg_opa = st == ST_GOING ? LV_OPA_COVER : LV_OPA_TRANSP;
    lv_area_t o = {cx - r, cy - r, cx + r - 1, cy + r - 1};
    lv_draw_rect(ly, &b, &o);
    if (st == ST_DONE) {
        lv_draw_line_dsc_t l;
        lv_draw_line_dsc_init(&l);
        l.color = C(T->ok);
        l.width = g_compact ? 2 : 3;
        l.round_start = l.round_end = 1;
        l.p1.x = cx - r * 45 / 100; l.p1.y = cy + r * 5 / 100;
        l.p2.x = cx - r * 10 / 100; l.p2.y = cy + r * 40 / 100;
        lv_draw_line(ly, &l);
        l.p1 = l.p2;
        l.p2.x = cx + r * 50 / 100; l.p2.y = cy - r * 35 / 100;
        lv_draw_line(ly, &l);
        return;
    }
    char n[12];
    snprintf(n, sizeof n, "%d", R[i].stop + 1);
    lv_draw_label_dsc_t t;
    lv_draw_label_dsc_init(&t);
    t.font = F.small;
    t.color = C(st == ST_GOING ? T->on_accent : T->text);
    t.align = LV_TEXT_ALIGN_CENTER;
    t.text = n;
    t.text_local = 1;
    int h = lv_font_get_line_height(F.small);
    lv_area_t ta = {cx - r, cy - h / 2, cx + r, cy - h / 2 + h};
    lv_draw_label(ly, &t, &ta);
}

static lv_obj_t *one_line(lv_obj_t *p, const lv_font_t *f, uint32_t color) {
    lv_obj_t *l = ui_label(p, f, color, "");
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_size(l, LV_PCT(100), lv_font_get_line_height(f));
    return l;
}

// A button of the page's own (not the rail's), as wide as its share of the row.
static lv_obj_t *btn(lv_obj_t *p, const char *text, lv_event_cb_t cb, int op, int w) {
    lv_obj_t *b = ui_nav_btn(p, text, cb, (void *)(intptr_t)op, false);
    lv_obj_set_size(b, w, g_compact ? 26 : 38);
    lv_obj_t *l = lv_obj_get_child(b, 0);
    if (g_compact && l) lv_obj_set_style_text_font(l, &lv_font_montserrat_12, 0);
    return b;
}

void tonight_build(lv_obj_t *content, lv_obj_t *rail) {
    s_said = vmfd_i(VF_PLAN_SAID, 0);
    ui_nav_btn(rail, "Steering", back_cb, NULL, false);
    s_run = ui_nav_btn(rail, "Start", run_cb, NULL, false);
    ui_nav_btn(rail, "+ Stop", add_cb, NULL, false);
    s_best = ui_nav_btn(rail, "Best order", op_cb, (void *)(intptr_t)OP_BEST, false);
    s_undo = ui_nav_btn(rail, "Undo", op_cb, (void *)(intptr_t)OP_UNDO, false);

    lv_obj_t *p = ui_panel(content, g_h < 330 ? NULL : "tonight's plan"), *po = lv_obj_get_parent(p);
    lv_obj_set_size(po, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(p, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(p, g_compact ? 2 : 6, 0);
    lv_obj_update_layout(content);
    int pw = lv_obj_get_content_width(p);
    s_wide = pw >= 420;
    s_next = -1;
    bool fuel = pw >= 300;   // (what matters about it is in the warning)
    // How long is left and when that is; the fuel it takes and what it earns.
    lv_obj_t *h = ui_row(p, g_compact ? 6 : 14);
    lv_obj_set_width(h, LV_PCT(100));
    lv_obj_set_flex_align(h, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    s_left = ui_label(h, F.value, T->accent, "");
    s_end = ui_label(h, F.small, T->text, "");
    s_fuel = ui_label(h, F.small, T->text, "");
    lv_obj_set_flex_grow(s_fuel, 1);
    lv_obj_set_width(s_fuel, 1);
    lv_obj_set_height(s_fuel, lv_font_get_line_height(F.small));
    lv_label_set_long_mode(s_fuel, LV_LABEL_LONG_DOT);
    lv_obj_set_style_text_align(s_fuel, LV_TEXT_ALIGN_RIGHT, 0);
    shown(s_fuel, fuel);
    s_warn = ui_label(p, F.small, T->caution, "");
    lv_label_set_long_mode(s_warn, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(s_warn, LV_PCT(100));

    s_list = ui_box(p);
    lv_obj_set_width(s_list, LV_PCT(100));
    lv_obj_set_flex_grow(s_list, 1);
    lv_obj_set_flex_flow(s_list, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(s_list, g_compact ? 3 : 5, 0);
    ui_scrolls(s_list);
    lv_obj_set_scroll_dir(s_list, LV_DIR_VER);
    s_none = ui_label(s_list, F.body, T->text, "");
    lv_label_set_long_mode(s_none, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(s_none, LV_PCT(100));
    int md = g_compact ? 22 : 32;
    for (int i = 0; i < ROWS; i++) {
        lv_obj_t *b = ui_row(s_list, g_compact ? 6 : 10);
        R[i].box = b;
        R[i].stop = -1;
        lv_obj_add_flag(b, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_add_event_cb(b, row_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        lv_obj_set_width(b, LV_PCT(100));
        lv_obj_set_style_bg_color(b, C(T->panel2), 0);
        lv_obj_set_style_bg_opa(b, LV_OPA_COVER, 0);
        lv_obj_set_style_radius(b, T->radius > 8 ? 8 : T->radius, 0);
        lv_obj_set_style_border_width(b, 2, 0);
        lv_obj_set_style_border_color(b, C(T->panel2), 0);
        lv_obj_set_style_pad_hor(b, g_compact ? 4 : 8, 0);
        lv_obj_set_style_pad_ver(b, g_compact ? 1 : 4, 0);
        lv_obj_set_flex_align(b, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        R[i].mark = ui_box(b);
        lv_obj_set_size(R[i].mark, md, md);
        lv_obj_add_flag(R[i].mark, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_set_ext_click_area(R[i].mark, g_compact ? 6 : 8);
        lv_obj_add_event_cb(R[i].mark, mark_draw_cb, LV_EVENT_DRAW_MAIN, (void *)(intptr_t)i);
        lv_obj_add_event_cb(R[i].mark, mark_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        lv_obj_t *c = ui_col(b, 0);
        lv_obj_set_flex_grow(c, 1);
        lv_obj_set_width(c, 1);
        R[i].name = one_line(c, F.body, T->text);
        R[i].sub = one_line(c, F.small, T->text);
        if (s_wide) {
            lv_obj_t *d = ui_col(b, 0);
            lv_obj_set_width(d, LV_SIZE_CONTENT);
            lv_obj_set_flex_align(d, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_END, LV_FLEX_ALIGN_END);
            R[i].at = ui_label(d, F.body, T->text, "");
            R[i].way = ui_label(d, F.small, T->text, "");
        } else {
            R[i].at = ui_label(b, F.body, T->text, "");
            R[i].way = NULL;   // (under the name)
        }
        shown(b, false);
    }
    // What can be done with the stop touched: one set of buttons, under whichever it is.
    int gap = g_compact ? 3 : 6, per = pw >= 620 ? 7 : pw < 180 ? 2 : 4, w = (pw - (g_compact ? 6 : 10) - gap * (per - 1)) / per;
    s_acts = ui_row(s_list, gap);
    lv_obj_set_width(s_acts, LV_PCT(100));
    lv_obj_set_flex_flow(s_acts, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_row(s_acts, gap, 0);
    s_go = btn(s_acts, "Go", act_cb, OP_GO, per < 7 ? w * 2 + gap : w);
    s_tick = btn(s_acts, "Done", act_cb, OP_TICK, w);
    btn(s_acts, "Remove", act_cb, OP_REMOVE, w);
    btn(s_acts, LV_SYMBOL_UP, act_cb, OP_UP, w);
    btn(s_acts, LV_SYMBOL_DOWN, act_cb, OP_DOWN, w);
    btn(s_acts, "-5 min", act_cb, OP_SHORTER, w);
    btn(s_acts, "+5 min", act_cb, OP_LONGER, w);
    lv_obj_set_style_bg_color(s_go, C(T->accent), 0);
    lv_obj_set_style_bg_opa(s_go, LV_OPA_COVER, 0);
    lv_obj_set_style_text_color(lv_obj_get_child(s_go, 0), C(T->on_accent), 0);
    shown(s_acts, false);

    s_page = btn(s_list, "", page_cb, 0, LV_PCT(100));
    // What's added often, and starting afresh.
    s_foot = ui_row(s_list, gap);
    lv_obj_set_width(s_foot, LV_PCT(100));
    lv_obj_set_flex_flow(s_foot, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_row(s_foot, gap, 0);
    int fper = pw >= 420 ? 4 : pw < 180 ? 1 : 2, fw = (pw - (g_compact ? 6 : 10) - gap * (fper - 1)) / fper;
    s_contract = btn(s_foot, "+ Contract", op_cb, OP_CONTRACT, fw);
    btn(s_foot, "+ Refuel", op_cb, OP_REFUEL, fw);
    s_dest = btn(s_foot, pw < 260 ? "+ Dest." : "+ Destination", op_cb, OP_DEST, fw);
    s_clear = btn(s_foot, "Clear all", clear_cb, 0, fw);
    tonight_update();
}

void tonight_update(void) {
    if (!s_on || !s_list || !lv_obj_is_valid(s_list)) return;
    char b[128];
    sum_t s;
    sum_get(&s);
    // What the PC did with the last touch.
    int32_t said = vmfd_i(VF_PLAN_SAID, 0);
    if (said != s_said) {
        s_said = said;
        const char *note = vmfd_get_s(VF_PLAN_NOTE);
        if (note && *note) ui_toast(note, SEV_OK);
    }
    btn_text(s_run, s.run ? "Hold" : s.done > 0 && s.done < s.n ? "Resume" : "Start");
    usable(s_run, s.n > 0);
    usable(s_best, s.n - s.done > 1 && !s.trade);
    usable(s_undo, s.undo && !s.trade);
    const char *route = vmfd_get_s(VF_VG_ROUTE_TO);
    shown(s_contract, vmfd_b(VF_HAS_CONTRACT));
    shown(s_dest, route && *route);
    shown(s_clear, s.n > 0);
    shown(s_foot, !s.trade);
    bool over = s.n > 0 && s.done == s.n;
    if (over) snprintf(b, sizeof b, "%s", ui_up("All done"));
    else if (s.n) snprintf(b, sizeof b, "%s", s.left);
    else b[0] = 0;
    ui_set_text(s_left, b);
    shown(lv_obj_get_parent(s_left), b[0] != 0);
    if (over || !s.n) b[0] = 0;
    else if (s.end[0]) snprintf(b, sizeof b, g_compact ? "to %s" : "left, done by %s", s.end);
    else snprintf(b, sizeof b, "left");
    ui_set_text(s_end, b);
    size_t o = 0;
    b[0] = 0;
    if (s.need >= 0 && !over && s.n) {
        o += (size_t)snprintf(b, sizeof b, "Fuel %d%%", s.need);
        if (s.have >= 0 && (s_wide || g_compact)) o += (size_t)snprintf(b + o, sizeof b - o, " of %d%%", s.have);
    }
    if (s.money > 0 && s_wide) {
        char m[24];
        ui_fmt_thousands(m, sizeof m, s.money);
        snprintf(b + o, sizeof b - o, "%s%s aUEC", o ? "   " : "", m);
    }
    ui_set_text(s_fuel, b);
    const char *w = vmfd_get_s(VF_PLAN_WARN);
    ui_set_text(s_warn, w ? w : "");
    shown(s_warn, w && *w);
    ui_set_text(s_none, "No stops yet. Touch + Stop and pick places in the order you want them, or say \"add Area 18 to the plan\".");
    shown(s_none, s.n == 0);

    int open_row = -1;
    for (int i = 0; i < ROWS; i++) {
        const char *r = i + s.top < s.n ? vmfd_get_s((uint16_t)(VF_PLAN_ROW_0 + i)) : NULL;
        shown(R[i].box, r && *r);
        if (!r || !*r) { R[i].stop = -1; continue; }
        int stop = num(r, 0, 0), st = num(r, 1, 0), stay = num(r, 4, 0);
        if (stop != R[i].stop || st != R[i].state) lv_obj_invalidate(R[i].mark);
        R[i].stop = stop;
        R[i].state = st;
        char way[40], at[8], name[64], wt[80], sub[128];
        part(r, 2, way, sizeof way);
        part(r, 3, at, sizeof at);
        part(r, 5, name, sizeof name);
        bool done = st == ST_DONE;
        ui_set_text(R[i].name, name);
        ui_set_text(R[i].at, done ? "" : at);
        shown(R[i].sub, !done || s_open == stop);   // (done with: one line is enough)
        if (*way == 'Q') snprintf(wt, sizeof wt, s_wide ? "Quantum %s" : "%s", way + 1);
        else if (*way == 'F') snprintf(wt, sizeof wt, "Fly %s", way + 1);
        else if (*way == 'G') snprintf(wt, sizeof wt, "Jump point to %s", way + 1);
        else if (*way == 'H') snprintf(wt, sizeof wt, "You're here");
        else wt[0] = 0;
        if (st == ST_LOST) snprintf(wt, sizeof wt, "Not on the map");
        const char *what = vmfd_get_s((uint16_t)(VF_PLAN_WHAT_0 + i));
        bool full = s_open == stop;
        // What you do there; how long you stay once it's touched. Little room: the way there instead.
        if (full && stay > 0) snprintf(sub, sizeof sub, "%d min there%s%s", stay, what && *what ? ": " : "", what ? what : "");
        else if (done) snprintf(sub, sizeof sub, "Done%s%s", what && *what ? ": " : "", what ? what : "");
        else if (what && *what && s_wide) snprintf(sub, sizeof sub, "%s", what);
        else if (!s_wide && wt[0]) snprintf(sub, sizeof sub, "%s%s%s", wt, what && *what ? ": " : "", what ? what : "");
        else snprintf(sub, sizeof sub, stay > 0 ? "%d min there" : "Stop %d", stay > 0 ? stay : stop + 1);
        ui_set_text(R[i].sub, sub);
        if (R[i].way) ui_set_text(R[i].way, done ? "" : wt);
        ui_set_color(R[i].name, st == ST_GOING ? T->accent : T->text);
        ui_set_color(R[i].way ? R[i].way : R[i].sub, st == ST_FUEL || st == ST_LOST ? T->caution : T->text);
        lv_obj_set_style_border_color(R[i].box, C(full || st == ST_GOING ? T->accent : T->panel2), 0);
        if (full) open_row = i;
    }
    // The buttons go under the stop they're for.
    if (open_row >= 0) {
        bool done = R[open_row].state == ST_DONE;
        btn_text(s_go, "Set course");
        btn_text(s_tick, done ? "Not done" : "Done");
        uint32_t n = lv_obj_get_child_count(s_acts);
        for (uint32_t i = 1; i < n; i++) shown(lv_obj_get_child(s_acts, (int32_t)i), !s.trade);
        int want = lv_obj_get_index(R[open_row].box), at = lv_obj_get_index(s_acts);
        if (at != want + 1) lv_obj_move_to_index(s_acts, at < want ? want : want + 1);
    }
    bool was = !lv_obj_has_flag(s_acts, LV_OBJ_FLAG_HIDDEN);
    shown(s_acts, open_row >= 0);
    if (open_row >= 0 && !was) {
        lv_obj_update_layout(s_list);
        lv_obj_scroll_to_view(s_acts, LV_ANIM_OFF);
    }
    // The next stop comes into view when it's another one, with the one before it.
    int nx = num(vmfd_get_s(VF_PLAN_NEXT), 0, 0) - 1;
    if (nx != s_next && s.n > 0) {
        s_next = nx;
        int i = nx - s.top;
        if (i >= 0 && i < ROWS && R[i].stop >= 0 && s_open < 0) {
            lv_obj_update_layout(s_list);
            int to = g_h >= 330 && i > 0 ? i - 1 : i;
            lv_obj_scroll_to_y(s_list, lv_obj_get_y(R[to].box) + lv_obj_get_scroll_y(s_list), LV_ANIM_OFF);
        }
    }
    shown(s_page, s.n > ROWS);
    if (s.n > ROWS) {
        if (s.top + ROWS < s.n) snprintf(b, sizeof b, "Stops %d to %d", s.top + ROWS + 1, s.n < s.top + 2 * ROWS ? s.n : s.top + 2 * ROWS);
        else snprintf(b, sizeof b, "Back to stop 1");
        btn_text(s_page, b);
    }
}

// ---- On the steering view: one line about it, which opens it -----------------------------------
lv_obj_t *ui_tonight_strip(lv_obj_t *parent) {
    lv_obj_t *b = ui_nav_btn(parent, "", ui_tonight_cb, NULL, false);
    lv_obj_set_size(b, LV_PCT(100), g_compact ? 24 : 34);
    lv_obj_set_style_pad_hor(b, g_compact ? 6 : 10, 0);
    lv_obj_t *l = lv_obj_get_child(b, 0);
    lv_obj_set_style_text_font(l, g_compact ? &lv_font_montserrat_12 : F.body, 0);
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_size(l, LV_PCT(100), lv_font_get_line_height(g_compact ? &lv_font_montserrat_12 : F.body));
    lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_LEFT, 0);
    lv_obj_align(l, LV_ALIGN_LEFT_MID, 0, 0);
    return b;
}

// "Stop 2 of 5: Area18 at 21:40". With no plan it only shows where there's room for it.
void ui_tonight_strip_update(lv_obj_t *b, bool room) {
    if (!b) return;
    sum_t s;
    sum_get(&s);
    char t[128], name[40], at[8], what[64];
    const char *n = vmfd_get_s(VF_PLAN_NEXT);
    if (s.n && n && *n) {
        part(n, 2, name, sizeof name);
        part(n, 3, at, sizeof at);
        part(n, 4, what, sizeof what);
        snprintf(t, sizeof t, "%s %d/%d: %s%s%s%s%.40s", s.run ? "Stop" : g_compact ? "Plan" : "Tonight's plan,", num(n, 0, 1), s.n, name, at[0] ? ", " : "", at, what[0] && !g_compact ? "  " : "", g_compact ? "" : what);
    } else if (s.n) snprintf(t, sizeof t, "Tonight's plan: all done");
    else snprintf(t, sizeof t, "Tonight's plan: add your stops");
    ui_set_text(lv_obj_get_child(b, 0), t);
    ui_set_color(lv_obj_get_child(b, 0), T->text);
    // (StarScreen on the PC from before it had this says nothing about it.)
    int32_t v;
    shown(b, vmfd_get_i(VF_PLAN_SAID, &v) && (s.n > 0 || room));
}
