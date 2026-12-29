// TIME: everything you're waiting on in one list, soonest first (the contract's clock, refinery
// orders, your own timers), and the Executive Hangar: its five lights, when it opens or closes, and
// its next openings. All from fields, so the small panels have it too.
// Its second view is a calendar of the 'verse's year with its festivals and shows.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "vmfd_ui_int.h"
#include "vmfd_internal.h"

#define ROWS 8

static lv_obj_t *s_content, *s_list, *s_none, *s_more, *s_event;
static struct { lv_obj_t *box, *name, *sub, *left; int timer; } R[ROWS];
static lv_obj_t *s_light[5], *s_state, *s_big, *s_cap, *s_next, *s_set;
static int s_end;                  // the timer tapped once: the next tap ends it
static uint32_t s_end_at;

typedef struct { char name[64], sub[48]; long secs; int timer; } wait_t;   // secs 0: ready; timer -1: not one of yours

static void clock_text(char *b, size_t n, long s) {
    if (s < 0) s = 0;
    if (s >= 3600) snprintf(b, n, "%ld:%02ld:%02ld", s / 3600, s / 60 % 60, s % 60);
    else snprintf(b, n, "%ld:%02ld", s / 60, s % 60);
}

static int by_time(const void *a, const void *b) {
    long x = ((const wait_t *)a)->secs, y = ((const wait_t *)b)->secs;
    return x < y ? -1 : x > y;
}

// All there is to wait for, soonest first.
static int gather(wait_t *w) {
    int n = 0;
    int64_t ends, now;
    const char *t = vmfd_get_s(VF_CONTRACT_TITLE);
    if (vmfd_b(VF_HAS_CONTRACT) && vmfd_get_l(VF_CONTRACT_ENDS_MS, &ends) && vmfd_get_l(VF_GAME_TIME_MS, &now) && ends > now) {
        snprintf(w[n].name, sizeof w[n].name, "%s", t && *t ? t : "Contract");
        snprintf(w[n].sub, sizeof w[n].sub, "Contract runs out");
        w[n].secs = (long)((ends - now) / 1000);
        w[n++].timer = -1;
    }
    for (int i = 0; i < 4; i++) {
        const char *r = vmfd_get_s((uint16_t)(VF_REF0 + i));   // "station|ores|seconds" (-1: ready)
        if (!r || !*r) continue;
        const char *a = strchr(r, '|'), *b = a ? strchr(a + 1, '|') : NULL;
        if (!b) continue;
        snprintf(w[n].name, sizeof w[n].name, "%.*s", (int)(a - r), r);
        snprintf(w[n].sub, sizeof w[n].sub, "Refinery%s%.*s", b - a > 1 ? ": " : "", (int)(b - a - 1), a + 1);
        long s = atol(b + 1);
        w[n].secs = s < 0 ? 0 : s;
        w[n++].timer = -1;
    }
    for (int i = 0; i < 3 && n < ROWS; i++) {
        const char *s = vmfd_get_s((uint16_t)(VF_TMR_1 + i));  // "Name 1:04:32"
        const char *sp = s ? strrchr(s, ' ') : NULL;
        if (!sp) continue;
        long v = 0, part = 0;
        for (const char *c = sp + 1; *c; c++) {
            if (*c == ':') { v = (v + part) * 60; part = 0; }
            else if (*c >= '0' && *c <= '9') part = part * 10 + (*c - '0');
        }
        snprintf(w[n].name, sizeof w[n].name, "%.*s", (int)(sp - s), s);
        snprintf(w[n].sub, sizeof w[n].sub, "Timer");
        w[n].secs = v + part;
        w[n++].timer = i;
    }
    qsort(w, (size_t)n, sizeof *w, by_time);
    return n;
}

static void row_cb(lv_event_t *e) {
    int i = R[(int)(intptr_t)lv_event_get_user_data(e)].timer;
    if (i < 0) return;
    uint32_t now = vmfd_millis();
    if (s_end != i + 1 || now - s_end_at > 4000) {
        s_end = i + 1;
        s_end_at = now;
        ui_toast("Tap again to end this timer", SEV_CAUTION);
        return;
    }
    s_end = 0;
    vmfd_send_timer(6, (int16_t)i);
}

static lv_obj_t *sheet_btn(lv_obj_t *b, const char *t, lv_event_cb_t cb, int v, int pct) {
    lv_obj_t *k = ui_nav_btn(b, t, cb, (void *)(intptr_t)v, false);
    lv_obj_set_size(k, LV_PCT(pct), g_compact ? 30 : 42);
    return k;
}
static lv_obj_t *sheet(const char *title) {
    lv_obj_t *b = ui_sheet_open(title);
    lv_obj_set_flex_flow(b, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_row(b, g_compact ? 4 : 8, 0);
    lv_obj_set_style_pad_column(b, 0, 0);
    lv_obj_set_flex_align(b, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    ui_scrolls(b);
    lv_obj_set_scroll_dir(b, LV_DIR_VER);
    return b;
}

static void add_cb(lv_event_t *e) {
    vmfd_send_timer(5, (int16_t)(intptr_t)lv_event_get_user_data(e));
    ui_sheet_close();
}
static void new_cb(lv_event_t *e) {
    (void)e;
    lv_obj_t *b = sheet("New timer");
    static const int M[] = {5, 10, 15, 20, 30, 45, 60, 90, 120};
    for (int i = 0; i < 9; i++) {
        char t[16];
        if (M[i] < 60) snprintf(t, sizeof t, "%d min", M[i]);
        else if (M[i] % 60) snprintf(t, sizeof t, "%d h %d min", M[i] / 60, M[i] % 60);
        else snprintf(t, sizeof t, "%d h", M[i] / 60);
        sheet_btn(b, t, add_cb, M[i], 32);
    }
}

static void lights_pick(lv_event_t *e) {
    int v = (int)(intptr_t)lv_event_get_user_data(e);
    vmfd_send_timer((uint8_t)(v / 10), (int16_t)(v % 10));
    ui_toast(v / 10 == 4 ? "Hangar clock cleared" : "Hangar clock set", SEV_GOOD);
    ui_sheet_close();
}
static void lights_say(lv_obj_t *b, const char *t) {
    lv_obj_t *l = ui_label(b, F.body, T->text, t);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(l, LV_PCT(100));
}
static void lights_cb(lv_event_t *e) {
    (void)e;
    lv_obj_t *b = sheet("Set the hangar's clock");
    lights_say(b, "Watch the five lights by the hangar door. When one changes, press what it did.");
    static const char *const N[5] = {"1st", "2nd", "3rd", "4th", "5th"};
    sheet_btn(b, "All five turned red", lights_pick, 10, 100);
    lights_say(b, "Turned green (it's closed, charging):");
    for (int i = 0; i < 5; i++) sheet_btn(b, N[i], lights_pick, 21 + i, 19);
    lights_say(b, "Went out (it's open):");
    for (int i = 0; i < 5; i++) sheet_btn(b, N[i], lights_pick, 31 + i, 19);
    if (vmfd_i(VF_TMR_EXEC_STATE, 0)) sheet_btn(b, "Forget the clock", lights_pick, 40, 100);
}

static void hangar_build(lv_obj_t *p) {
    lv_obj_set_flex_flow(p, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(p, g_compact ? 3 : 8, 0);
    lv_obj_set_flex_align(p, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_t *r = ui_row(p, g_compact ? 8 : 14);
    lv_obj_set_width(r, LV_PCT(100));
    lv_obj_set_flex_align(r, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_update_layout(p);
    int d = (lv_obj_get_content_width(p) - 4 * (g_compact ? 8 : 14)) / 5, most = g_compact ? 26 : 44;
    if (d > most) d = most;
    if (d < 12) d = 12;
    for (int i = 0; i < 5; i++) {
        s_light[i] = ui_box(r);
        lv_obj_set_size(s_light[i], d, d);
        lv_obj_set_style_radius(s_light[i], LV_RADIUS_CIRCLE, 0);
        lv_obj_set_style_border_width(s_light[i], 2, 0);
        lv_obj_set_style_bg_opa(s_light[i], LV_OPA_COVER, 0);
    }
    s_state = ui_label(p, F.value, T->text, "");
    s_big = ui_label(p, g_compact ? F.big : F.huge, T->text, "");
    s_cap = ui_label(p, F.small, T->text, "");
    s_next = ui_label(p, F.small, T->text, "");
    lv_obj_t *wrap[2] = {s_cap, s_next};
    for (int i = 0; i < 2; i++) {
        lv_label_set_long_mode(wrap[i], LV_LABEL_LONG_WRAP);
        lv_obj_set_width(wrap[i], LV_PCT(100));
        lv_obj_set_style_text_align(wrap[i], LV_TEXT_ALIGN_CENTER, 0);
    }
    s_set = ui_nav_btn(p, "Set by the lights", lights_cb, NULL, false);
    lv_obj_set_size(s_set, LV_PCT(90), g_compact ? 28 : 38);
}

// ---- The calendar ---------------------------------------------------------------------------------

// A month of the 'verse's year (930 on from ours), with its festivals and shows as bars: solid when
// their dates are announced, dashed at their usual time. The days are Standard Earth Time's.

#define CAL_EV 12
#define CAL_ROWS 3
#define CAL_REACH 12     // months either way: as far as the bridge's list goes
typedef struct { int ev, from, to; bool sure; } held_t;

static bool s_cal;       // the calendar is up, not the timers
static int s_month;      // months from this one
static lv_obj_t *s_grid, *s_mon, *s_prev, *s_nextm, *s_evl, *s_evnone;
static struct { lv_obj_t *box, *name, *about, *when, *how; } E[CAL_ROWS];
static uint32_t s_cal_sum;
static int s_mon_w;      // room for the month's name
static int s_open;       // the event whose lines are open (0: none), when there's more than one

void timers_show(bool calendar) {
    s_cal = calendar;
    s_month = 0;
}

static const char *const MONTHS[12] = {"January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"};

// Days since 1 January 2020 <-> a date (Howard Hinnant's algorithms).
#define DAY0 18262
static int day_of(int y, int m, int d) {
    y -= m <= 2;
    int era = y / 400, yoe = y - era * 400, doy = (153 * (m + (m > 2 ? -3 : 9)) + 2) / 5 + d - 1;
    return era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468 - DAY0;
}
static void date_of(int n, int *y, int *m, int *d) {
    int z = n + DAY0 + 719468, era = z / 146097, doe = z - era * 146097;
    int yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365, doy = doe - (365 * yoe + yoe / 4 - yoe / 100), mp = (5 * doy + 2) / 153;
    *d = doy - (153 * mp + 2) / 5 + 1;
    *m = mp < 10 ? mp + 3 : mp - 9;
    *y = yoe + era * 400 + (*m <= 2);
}
// The month shown: its year and month, first day and last.
static bool cal_month(int *y, int *m, int *first, int *last) {
    int32_t today;
    if (!vmfd_get_i(VF_CAL_TODAY, &today)) return false;
    int d;
    date_of(today, y, m, &d);
    int k = *y * 12 + *m - 1 + s_month;
    *y = k / 12;
    *m = k % 12 + 1;
    *first = day_of(*y, *m, 1);
    *last = day_of(*y + *m / 12, *m % 12 + 1, 1) - 1;
    return true;
}
static int digits(const char *s, int n) {
    int v = 0;
    while (n--) v = v * 10 + (*s++ - '0');
    return v;
}
static int by_start(const void *a, const void *b) {
    const held_t *x = a, *y = b;
    return x->from != y->from ? (x->from < y->from ? -1 : 1) : x->ev - y->ev;
}
// What's held between two days, the first to start first.
static int held(int first, int last, held_t *h, int most) {
    int n = 0;
    for (int i = 0; i < CAL_EV; i++) {
        const char *s = vmfd_get_s((uint16_t)(VF_CAL_EV_0 + i)), *t = s ? strchr(s, '|') : NULL;
        if (!t) continue;
        for (t++; strlen(t) >= 7 && n < most; t += 7) {
            int a = digits(t, 4), b = a + digits(t + 4, 2) - 1;
            if (a > last || b < first) continue;
            h[n++] = (held_t){i, a, b, t[6] == '1'};
        }
    }
    qsort(h, (size_t)n, sizeof *h, by_start);
    return n;
}
// (Each its own colour, the same every month. Read on dark and on light, with black on them.)
static uint32_t ev_color(int ev) {
    static const uint32_t C8[] = {0xE0605A, 0xC98AD0, 0x5FBF77, 0x5FA8E8, 0x45B8B0, 0xD9A23C, 0xF08A4B, 0xE0605A, 0xC98AD0, 0x5FA8E8, 0xE8B93A, 0x5FBF77};
    return C8[ev % 12];
}

static void put(lv_layer_t *l, int x1, int y1, int x2, int y2, uint32_t col, int radius, lv_opa_t opa) {
    if (x2 < x1 || y2 < y1) return;
    lv_draw_rect_dsc_t r;
    lv_draw_rect_dsc_init(&r);
    r.bg_color = C(col);
    r.bg_opa = opa;
    r.radius = radius;
    lv_area_t a = {x1, y1, x2, y2};
    lv_draw_rect(l, &r, &a);
}
static void write_at(lv_layer_t *l, int x1, int y1, int x2, const char *t, uint32_t col, const lv_font_t *f, lv_text_align_t al, lv_opa_t opa) {
    lv_draw_label_dsc_t d;
    lv_draw_label_dsc_init(&d);
    d.color = C(col);
    d.opa = opa;
    d.font = f;
    d.align = al;
    d.text = t;
    d.text_local = 1;
    lv_area_t a = {x1, y1, x2, y1 + lv_font_get_line_height(f) - 1};
    lv_draw_label(l, &d, &a);
}

static void grid_cb(lv_event_t *e) {
    int y, m, first, last;
    if (!cal_month(&y, &m, &first, &last)) return;
    lv_layer_t *l = lv_event_get_layer(e);
    lv_area_t o;
    lv_obj_get_coords(lv_event_get_target(e), &o);
    static const char *const D3[7] = {"Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"}, *const D1[7] = {"S", "M", "T", "W", "T", "F", "S"};
    int w = lv_area_get_width(&o), h = lv_area_get_height(&o), hh = lv_font_get_line_height(F.small) + 2, nh = lv_font_get_line_height(F.small);
    lv_point_t two;
    lv_text_get_size(&two, "30", F.small, 0, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
    bool tight = w / 7 < two.x + 2;                // no room for every number: the Sundays' and today's
    int start = first - (first + 3) % 7;            // the Sunday on or before (1 January 2020 was a Wednesday)
    int weeks = (last - start) / 7 + 1, ch = (h - hh) / weeks, today = vmfd_i(VF_CAL_TODAY, -1), gap = g_compact ? 1 : 2;
    if (ch < 6) return;
    #define CX(i) (o.x1 + (i) * w / 7)
    for (int i = 0; i < 7; i++) write_at(l, CX(i), o.y1, CX(i + 1) - 1, ui_up(w / 7 >= 34 ? D3[i] : D1[i]), T->text, F.small, LV_TEXT_ALIGN_CENTER, LV_OPA_COVER);
    held_t H[8];
    int n = held(first, last, H, 8);
    // Which line of a day's cell each goes on, so two at once don't cover each other.
    int line[8], lines = 0;
    for (int i = 0; i < n; i++) {
        line[i] = 0;
        for (int k = 0; k < i; k++) if (H[k].to >= H[i].from && line[k] == line[i]) { line[i]++; k = -1; }
        if (line[i] >= lines) lines = line[i] + 1;
    }
    int room = ch - gap - nh - 1, bh = lines ? (room - lines + 1) / lines : 0, most = nh - 1;
    if (bh > most) bh = most;
    if (bh < 2) bh = 2;
    if (lines > 1 && bh > 8) bh = 8;
    for (int k = 0; k < weeks; k++) {
        int y1 = o.y1 + hh + k * ch, y2 = y1 + ch - 1 - gap;
        for (int i = 0; i < 7; i++) {
            int day = start + k * 7 + i, x1 = CX(i) + gap / 2, x2 = CX(i + 1) - 1 - gap, yy, mm, dd;
            bool in = day >= first && day <= last, now = in && day == today;
            put(l, x1, y1, x2, y2, now ? T->accent : T->panel2, T->radius > 5 ? 5 : T->radius, in ? LV_OPA_COVER : LV_OPA_40);
            date_of(day, &yy, &mm, &dd);
            char t[4];
            snprintf(t, sizeof t, "%d", dd);
            if (in && (!tight || i == 0 || now)) write_at(l, tight ? x1 : x1 + (g_compact ? 2 : 5), y1, x2, t, now ? T->on_accent : T->text, F.small, LV_TEXT_ALIGN_LEFT, LV_OPA_COVER);
        }
        for (int i = 0; i < n; i++) {
            int a = H[i].from < first ? first : H[i].from, b = H[i].to > last ? last : H[i].to, wk = start + k * 7;
            bool begins = a >= wk;
            if (a > wk + 6 || b < wk) continue;
            if (a < wk) a = wk;
            if (b > wk + 6) b = wk + 6;
            int x1 = CX(a - wk) + gap / 2 + 1, x2 = CX(b - wk + 1) - 2 - gap, yb = y2 - 1 - line[i] * (bh + 1), yt = yb - bh + 1;
            uint32_t c = ev_color(H[i].ev);
            if (H[i].sure) put(l, x1, yt, x2, yb, c, bh / 2, LV_OPA_COVER);
            else {
                // Its usual time: dashes, thinner.
                int th = bh > 4 ? 4 : bh, step = g_compact ? 7 : 10;
                for (int x = x1; x <= x2; x += step) put(l, x, yb - th + 1, x + step - 4 > x2 ? x2 : x + step - 4, yb, c, 0, LV_OPA_COVER);
            }
            if (H[i].sure && begins && bh >= nh - 1 && !g_compact) {
                const char *s = vmfd_get_s((uint16_t)(VF_CAL_EV_0 + H[i].ev)), *z = s ? strchr(s, '|') : NULL;
                char t[40];
                snprintf(t, sizeof t, "%.*s", z ? (int)(z - s) : 0, s ? s : "");
                lv_point_t sz;
                lv_text_get_size(&sz, ui_up(t), F.small, 0, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
                if (sz.x + 12 <= x2 - x1) write_at(l, x1 + 7, yt + (bh - nh) / 2, x2, ui_up(t), 0x000000, F.small, LV_TEXT_ALIGN_LEFT, LV_OPA_COVER);
            }
        }
    }
    #undef CX
}

static void cal_update(void);
static void month_cb(lv_event_t *e) {
    int by = (int)(intptr_t)lv_event_get_user_data(e), to = by ? s_month + by : 0;
    if (to < -CAL_REACH || to > CAL_REACH) return;
    s_open = 0;
    s_month = to;
    s_cal_sum = 0;
    cal_update();
}
static void ev_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e) + 1;
    s_open = s_open == i ? 0 : i;
    s_cal_sum = 0;
    cal_update();
}
static void view_cb(lv_event_t *e) {
    bool to = (intptr_t)lv_event_get_user_data(e) != 0;
    if (to == s_cal) return;
    timers_show(to);
    ui_rebuild_soon();
}

static void cal_build(lv_obj_t *content) {
    s_cal_sum = 0;
    s_open = 0;
    lv_obj_t *p = ui_panel(content, NULL), *po = lv_obj_get_parent(p);
    lv_obj_set_size(po, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(p, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(p, g_compact ? 2 : 6, 0);
    lv_obj_update_layout(content);
    int pw = lv_obj_get_content_width(p), ph = lv_obj_get_content_height(p);
    lv_obj_t *r = ui_row(p, 4);
    lv_obj_set_width(r, LV_PCT(100));
    lv_obj_set_flex_align(r, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    int bw = g_compact ? 30 : 56, bh = g_compact ? 24 : 38;
    s_prev = ui_nav_btn(r, LV_SYMBOL_LEFT, month_cb, (void *)(intptr_t)-1, false);
    lv_obj_set_size(s_prev, bw, bh);
    lv_obj_set_ext_click_area(s_prev, g_compact ? 8 : 4);
    s_mon_w = pw - 2 * bw - 12;
    // The largest that takes the longest month.
    const lv_font_t *fs[3] = {F.big, F.value, F.body}, *mf = F.small;
    for (int i = g_compact ? 1 : 0; i < 3; i++) {
        lv_point_t z;
        lv_text_get_size(&z, ui_up("September 2958"), fs[i], 0, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
        if (z.x <= s_mon_w) { mf = fs[i]; break; }
    }
    s_mon = ui_label(r, mf, T->accent, "");
    s_nextm = ui_nav_btn(r, LV_SYMBOL_RIGHT, month_cb, (void *)(intptr_t)1, false);
    lv_obj_set_size(s_nextm, bw, bh);
    lv_obj_set_ext_click_area(s_nextm, g_compact ? 8 : 4);
    s_grid = ui_box(p);
    lv_obj_set_width(s_grid, LV_PCT(100));
    // Six rows with room for a bar under each number; where that leaves too little for the list, the
    // page scrolls instead.
    int need = lv_font_get_line_height(F.small) + 2 + 6 * (lv_font_get_line_height(F.small) + (g_compact ? 8 : 12));
    bool scrolls = ph - bh - need < ph / 5;
    if (scrolls) {
        lv_obj_set_height(s_grid, need);
        ui_scrolls(p);
        lv_obj_set_scroll_dir(p, LV_DIR_VER);
    } else lv_obj_set_flex_grow(s_grid, 1);
    lv_obj_add_event_cb(s_grid, grid_cb, LV_EVENT_DRAW_MAIN, NULL);
    s_evl = ui_box(p);
    lv_obj_set_size(s_evl, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(s_evl, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(s_evl, g_compact ? 2 : 5, 0);
    if (!scrolls) {
        lv_obj_set_style_max_height(s_evl, ph * 36 / 100, 0);
        ui_scrolls(s_evl);
        lv_obj_set_scroll_dir(s_evl, LV_DIR_VER);
    }
    for (int i = 0; i < CAL_ROWS; i++) {
        lv_obj_t *b = ui_row(s_evl, g_compact ? 4 : 8);
        lv_obj_add_flag(b, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_add_event_cb(b, ev_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        lv_obj_set_style_border_side(b, LV_BORDER_SIDE_LEFT, 0);
        lv_obj_set_style_border_width(b, g_compact ? 4 : 6, 0);
        lv_obj_set_width(b, LV_PCT(100));
        lv_obj_set_style_bg_color(b, C(T->panel2), 0);
        lv_obj_set_style_bg_opa(b, LV_OPA_COVER, 0);
        lv_obj_set_style_pad_hor(b, g_compact ? 4 : 8, 0);
        lv_obj_set_style_pad_ver(b, g_compact ? 1 : 4, 0);
        lv_obj_set_flex_align(b, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        E[i].box = b;
        lv_obj_t *c = ui_col(b, 0);
        lv_obj_set_flex_grow(c, 1);
        lv_obj_set_width(c, 1);
        E[i].name = ui_label(c, F.body, T->text, "");
        lv_obj_set_width(E[i].name, LV_PCT(100));
        lv_label_set_long_mode(E[i].name, LV_LABEL_LONG_DOT);
        lv_obj_set_height(E[i].name, lv_font_get_line_height(F.body));
        // (On a narrow screen the dates go under the name.)
        lv_obj_t *d = c;
        if (pw >= 300) {
            d = ui_col(b, 0);
            lv_obj_set_width(d, LV_SIZE_CONTENT);
            lv_obj_set_flex_align(d, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_END, LV_FLEX_ALIGN_END);
        }
        E[i].when = ui_label(d, F.small, T->text, "");
        E[i].how = ui_label(d, F.small, T->text, "");
        E[i].about = ui_label(c, F.small, T->text, "");
        lv_label_set_long_mode(E[i].about, LV_LABEL_LONG_WRAP);
        lv_obj_set_width(E[i].about, LV_PCT(100));
        lv_obj_add_flag(b, LV_OBJ_FLAG_HIDDEN);
    }
    s_evnone = ui_label(s_evl, F.small, T->text, "");
}

static void cal_update(void) {
    if (!s_grid || !lv_obj_is_valid(s_grid)) return;
    int y = 0, m = 1, first = 0, last = 0, today = vmfd_i(VF_CAL_TODAY, 0);
    bool ok = cal_month(&y, &m, &first, &last);
    held_t H[8];
    int n = ok ? held(first, last, H, 8) : 0;
    // Drawn again only when there's something new to draw.
    uint32_t sum = 2166136261u;
    #define MIX(v) (sum = (sum ^ (uint32_t)(v)) * 16777619u)
    MIX(ok); MIX(first); MIX(today); MIX(n);
    for (int i = 0; i < n; i++) { MIX(H[i].ev); MIX(H[i].from); MIX(H[i].to); MIX(H[i].sure); }
    #undef MIX
    if (sum == s_cal_sum) return;
    s_cal_sum = sum;
    char b[200];
    if (ok) snprintf(b, sizeof b, "%s %d", MONTHS[m - 1], y + 930);
    else snprintf(b, sizeof b, "Calendar");
    lv_point_t z;
    lv_text_get_size(&z, ui_up(b), lv_obj_get_style_text_font(s_mon, 0), 0, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
    if (ok && z.x > s_mon_w) snprintf(b, sizeof b, "%.3s %d", MONTHS[m - 1], y + 930);
    ui_set_text(s_mon, ui_up(b));
    if (s_month <= -CAL_REACH) lv_obj_add_state(s_prev, LV_STATE_DISABLED); else lv_obj_remove_state(s_prev, LV_STATE_DISABLED);
    if (s_month >= CAL_REACH) lv_obj_add_state(s_nextm, LV_STATE_DISABLED); else lv_obj_remove_state(s_nextm, LV_STATE_DISABLED);
    for (int i = 0; i < CAL_ROWS; i++) {
        if (i >= n) { lv_obj_add_flag(E[i].box, LV_OBJ_FLAG_HIDDEN); continue; }
        lv_obj_remove_flag(E[i].box, LV_OBJ_FLAG_HIDDEN);
        const char *s = vmfd_get_s((uint16_t)(VF_CAL_EV_0 + H[i].ev)), *z = s ? strchr(s, '|') : NULL;
        snprintf(b, sizeof b, "%.*s", z ? (int)(z - s) : 0, s ? s : "");
        ui_set_text(E[i].name, b);
        lv_obj_set_style_border_color(E[i].box, C(ev_color(H[i].ev)), 0);
        int y1, m1, d1, y2, m2, d2;
        date_of(H[i].from, &y1, &m1, &d1);
        date_of(H[i].to, &y2, &m2, &d2);
        snprintf(b, sizeof b, "%d %.3s to %d %.3s", d1, MONTHS[m1 - 1], d2, MONTHS[m2 - 1]);
        ui_set_text(E[i].when, b);
        int left = H[i].to - today, in = H[i].from - today;
        if (left < 0) snprintf(b, sizeof b, H[i].sure ? "Over" : "Usual dates");
        else if (!H[i].sure) snprintf(b, sizeof b, "Usual dates");
        else if (in > 0) snprintf(b, sizeof b, in == 1 ? "Starts tomorrow" : "In %d days", in);
        else if (left == 0) snprintf(b, sizeof b, "Last day");
        else snprintf(b, sizeof b, left == 1 ? "Ends tomorrow" : "Ends in %d days", left);
        ui_set_text(E[i].how, b);
        const char *a0 = vmfd_get_s((uint16_t)(VF_CAL_ABOUT_0 + H[i].ev * 2)), *a1 = vmfd_get_s((uint16_t)(VF_CAL_ABOUT_0 + H[i].ev * 2 + 1));
        snprintf(b, sizeof b, "%s%s", a0 ? a0 : "", a1 ? a1 : "");
        ui_set_text(E[i].about, b);
        // (One alone says what it's about; of several, the one you touch.)
        if (*b && (n == 1 || s_open == i + 1)) lv_obj_remove_flag(E[i].about, LV_OBJ_FLAG_HIDDEN); else lv_obj_add_flag(E[i].about, LV_OBJ_FLAG_HIDDEN);
    }
    ui_set_text(s_evnone, ok ? "Nothing on this month." : "Waiting for StarScreen on your PC.");
    if (n) lv_obj_add_flag(s_evnone, LV_OBJ_FLAG_HIDDEN); else lv_obj_remove_flag(s_evnone, LV_OBJ_FLAG_HIDDEN);
    if (!s_open) lv_obj_scroll_to_y(s_evl, 0, LV_ANIM_OFF);
    lv_obj_invalidate(s_grid);
}

void timers_build(lv_obj_t *content, lv_obj_t *rail) {
    s_content = content;
    s_grid = NULL;
    ui_nav_btn(rail, "Waiting on", view_cb, (void *)0, !s_cal);
    ui_nav_btn(rail, "Calendar", view_cb, (void *)1, s_cal);
    if (s_cal) {
        ui_nav_btn(rail, "Today", month_cb, (void *)0, false);
        cal_build(content);
        return;
    }
    s_end = 0;
    lv_obj_update_layout(content);
    int cw = lv_obj_get_content_width(content);
    bool narrow = cw < 420;
    lv_obj_t *root = ui_box(content);
    lv_obj_set_size(root, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(root, narrow ? LV_FLEX_FLOW_COLUMN : LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(root, UI_PAD, 0);
    lv_obj_set_style_pad_row(root, UI_PAD, 0);
    if (narrow) {
        ui_scrolls(root);
        lv_obj_set_scroll_dir(root, LV_DIR_VER);
    }
    lv_obj_t *lp = ui_panel(root, "waiting on"), *lo = lv_obj_get_parent(lp);
    lv_obj_t *hp = ui_panel(root, "executive hangar"), *ho = lv_obj_get_parent(hp);
    if (narrow) {
        lv_obj_set_width(lo, LV_PCT(100));
        lv_obj_set_width(ho, LV_PCT(100));
        lv_obj_set_height(lo, LV_SIZE_CONTENT);
        lv_obj_set_height(ho, LV_SIZE_CONTENT);
        lv_obj_set_height(lp, LV_SIZE_CONTENT);
        lv_obj_set_height(hp, LV_SIZE_CONTENT);
        lv_obj_set_flex_grow(lp, 0);
        lv_obj_set_flex_grow(hp, 0);
    } else {
        lv_obj_set_height(lo, LV_PCT(100));
        lv_obj_set_height(ho, LV_PCT(100));
        lv_obj_set_width(lo, 1);
        lv_obj_set_width(ho, 1);
        lv_obj_set_flex_grow(lo, 5);
        lv_obj_set_flex_grow(ho, 4);
        ui_scrolls(lp);
        lv_obj_set_scroll_dir(lp, LV_DIR_VER);
    }
    s_list = lp;
    lv_obj_set_flex_flow(lp, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(lp, g_compact ? 3 : 6, 0);
    for (int i = 0; i < ROWS; i++) {
        lv_obj_t *b = lv_button_create(lp);
        lv_obj_remove_style_all(b);
        lv_obj_set_size(b, LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_style_bg_color(b, C(T->panel2), 0);
        lv_obj_set_style_bg_opa(b, LV_OPA_COVER, 0);
        lv_obj_set_style_radius(b, T->radius > 8 ? 8 : T->radius, 0);
        lv_obj_set_style_pad_hor(b, 8, 0);
        lv_obj_set_style_pad_ver(b, g_compact ? 3 : 6, 0);
        lv_obj_set_style_pad_column(b, 8, 0);
        lv_obj_set_flex_flow(b, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(b, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_add_event_cb(b, row_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        lv_obj_t *c = ui_col(b, 1);
        lv_obj_set_flex_grow(c, 1);
        lv_obj_set_width(c, 1);
        R[i].box = b;
        R[i].name = ui_label(c, F.body, T->text, "");
        R[i].sub = ui_label(c, F.small, T->text, "");
        lv_obj_t *two[2] = {R[i].name, R[i].sub};
        for (int k = 0; k < 2; k++) {
            lv_label_set_long_mode(two[k], LV_LABEL_LONG_DOT);
            lv_obj_set_size(two[k], LV_PCT(100), lv_font_get_line_height(k ? F.small : F.body));
        }
        R[i].left = ui_label(b, g_compact ? F.body : F.value, T->text, "");
        R[i].timer = -1;
        lv_obj_add_flag(b, LV_OBJ_FLAG_HIDDEN);
    }
    s_more = ui_label(lp, F.small, T->text, "");
    s_none = ui_label(lp, F.body, T->text, "Nothing to wait for. Contracts with a time limit, refinery orders and your timers show here.");
    lv_label_set_long_mode(s_none, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(s_none, LV_PCT(100));
    s_event = ui_label(lp, F.small, T->text, "");
    lv_label_set_long_mode(s_event, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(s_event, LV_PCT(100));
    hangar_build(hp);
    ui_nav_btn(rail, "New timer", new_cb, NULL, false);
}

static void shown(lv_obj_t *o, bool on) {
    if (on) lv_obj_remove_flag(o, LV_OBJ_FLAG_HIDDEN);
    else lv_obj_add_flag(o, LV_OBJ_FLAG_HIDDEN);
}

void timers_update(void) {
    if (s_cal) { cal_update(); return; }
    if (!s_content || !s_list || !lv_obj_is_valid(s_list)) return;
    wait_t w[ROWS + 1];
    int n = gather(w);
    char b[128];
    for (int i = 0; i < ROWS; i++) {
        shown(R[i].box, i < n);
        if (i >= n) continue;
        R[i].timer = w[i].timer;
        ui_set_text(R[i].name, w[i].name);
        ui_set_text(R[i].sub, w[i].sub);
        if (w[i].secs > 0) clock_text(b, sizeof b, w[i].secs);
        else snprintf(b, sizeof b, "%s", ui_up("Ready"));
        ui_set_text(R[i].left, b);
        ui_set_color(R[i].left, w[i].secs <= 0 ? T->ok : w[i].secs < 300 ? T->caution : T->text);
    }
    shown(s_none, n == 0);
    int more = vmfd_i(VF_TMR_MORE, 0);
    shown(s_more, more > 0);
    snprintf(b, sizeof b, "And %d more timer%s", more, more == 1 ? "" : "s");
    ui_set_text(s_more, b);

    // What's on in the 'verse, and what comes next.
    char ev[160];
    size_t en = 0;
    ev[0] = 0;
    for (int i = 0; i < 2; i++) {
        const char *s = vmfd_get_s(i ? VF_EVENT_NEXT : VF_EVENT_NOW);
        char f[4][40] = {{0}};
        if (!s || sscanf(s, "%39[^|]|%39[^|]|%39[^|]|%39[^|]", f[0], f[1], f[2], f[3]) < 4) continue;
        en += (size_t)snprintf(ev + en, sizeof ev - en, i ? "%s%s %s, %s%s" : "%s%s ends %s, %s%s", en ? "\n" : "", f[0], f[1], f[3][0] == '1' ? "" : "usually near ", f[2]);
        if (en >= sizeof ev) break;
    }
    ui_set_text(s_event, ev);
    shown(s_event, ev[0] != 0);

    int st = vmfd_i(VF_TMR_EXEC_STATE, 0), green = vmfd_i(VF_TMR_EXEC_GREEN, 0);
    for (int i = 0; i < 5; i++) {
        // Charging: green one by one, the rest red. Open: they go out one by one.
        // (Their own colours in every theme: you're matching them to the ones on the wall.)
        bool lit = st && i < green, red = st == 1 && i >= green;
        uint32_t c = lit ? 0x2FC75A : red ? 0xE5383B : T->panel2;
        lv_obj_set_style_bg_color(s_light[i], C(c), 0);
        lv_obj_set_style_border_color(s_light[i], C(lit || red ? c : T->text), 0);
        lv_obj_set_style_border_opa(s_light[i], lit || red ? LV_OPA_COVER : LV_OPA_50, 0);
    }
    ui_set_text(s_state, ui_up(st == 0 ? "Not set" : st == 2 ? "Open" : "Closed"));
    ui_set_color(s_state, st == 2 ? T->ok : st ? T->warning : T->text);
    shown(s_big, st != 0);
    shown(s_next, st != 0);
    if (!st) {
        ui_set_text(s_cap, "The game doesn't say where the hangar is in its cycle. Set it once by its lights, and it counts from there.");
        return;
    }
    clock_text(b, sizeof b, vmfd_i(VF_TMR_EXEC_LEFT, 0));
    ui_set_text(s_big, b);
    char c[24];
    clock_text(c, sizeof c, vmfd_i(VF_TMR_EXEC_LIGHT, 0));
    snprintf(b, sizeof b, "%s. Next light %s", st == 2 ? "until it closes" : "until it opens", c);
    ui_set_text(s_cap, b);
    const char *nx = vmfd_get_s(VF_TMR_EXEC_NEXT);
    snprintf(b, sizeof b, "%s", nx ? nx : "");
    char t[128];
    size_t k = (size_t)snprintf(t, sizeof t, "Next openings\n");
    for (const char *p = b; *p && k < sizeof t - 1; p++) t[k++] = *p == '|' ? '\n' : *p;
    t[k] = 0;
    ui_set_text(s_next, t);
}
