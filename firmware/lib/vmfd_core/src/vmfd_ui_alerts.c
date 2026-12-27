// ALERTS: what needs your attention, worst first, each with what to do about it and a button for it
// where there is one; below, what has passed and when. All from fields, so the small panels have it
// too. The bridge can put this page on a panel by itself for two minutes (its coord.rs).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "vmfd_ui_int.h"
#include "vmfd_internal.h"

#define ROWS 5

static lv_obj_t *s_list, *s_none, *s_count, *s_early, *s_quiet;
static struct { lv_obj_t *box, *icon, *name, *note, *btn, *word; int fix; } R[ROWS];
static struct { lv_obj_t *row, *at, *what; } P[ROWS];

// What a row's button does, by the bridge's number (alerts.rs).
static bool s_tiny;      // too narrow for a name and a whole word beside it
static const char *fix_word(int fix) {
    if (s_tiny && fix) return fix == 1 ? "On" : fix == 4 ? LV_SYMBOL_OK : "Go";
    switch (fix) {
        case 1: return "Turn on";
        case 2: return "Set course";
        case 3: return "Show the way";
        case 4: return "Course set";
        case 10: return "Ship page";
        case 11: return "Mission";
        default: return NULL;
    }
}

static void fix_cb(lv_event_t *e) {
    int fix = R[(int)(intptr_t)lv_event_get_user_data(e)].fix;
    if (fix >= 10) ui_show_page_later(fix == 10 ? PG_SHIP : PG_MSN);
    else if (fix == 4) ui_show_page_later(PG_NAV);
    else if (fix) {
        vmfd_send_alert((uint8_t)fix);
        ui_toast(fix == 1 ? "Shields on" : "NAV shows the way", SEV_GOOD);
    }
}
static void quiet_cb(lv_event_t *e) {
    (void)e;
    vmfd_send_alert(20);
}
static void read_cb(lv_event_t *e) {
    (void)e;
    vmfd_send_alert(21);
}

static void shown(lv_obj_t *o, bool on) {
    if (on) lv_obj_remove_flag(o, LV_OBJ_FLAG_HIDDEN);
    else lv_obj_add_flag(o, LV_OBJ_FLAG_HIDDEN);
}

static lv_obj_t *one_line(lv_obj_t *parent, const lv_font_t *f) {
    lv_obj_t *l = ui_label(parent, f, T->text, "");
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_size(l, LV_PCT(100), lv_font_get_line_height(f));
    return l;
}

void alerts_build(lv_obj_t *content, lv_obj_t *rail) {
    lv_obj_t *p = ui_panel(content, "now"), *out = lv_obj_get_parent(p);
    lv_obj_set_size(out, LV_PCT(100), LV_PCT(100));
    s_count = ui_label(out, F.small, T->text, "");
    lv_obj_add_flag(s_count, LV_OBJ_FLAG_IGNORE_LAYOUT);
    // (StarTrip's panel names stand at the right.)
    bool left = T->frame == VT_FRAME_ELBOW;
    lv_obj_align(s_count, left ? LV_ALIGN_TOP_LEFT : LV_ALIGN_TOP_RIGHT, left ? 0 : g_compact ? -4 : -8, 0);
    s_list = p;
    lv_obj_add_flag(p, LV_OBJ_FLAG_SCROLLABLE);
    lv_obj_set_scroll_dir(p, LV_DIR_VER);
    lv_obj_set_flex_flow(p, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(p, g_compact ? 3 : 6, 0);
    lv_obj_update_layout(content);
    s_tiny = lv_obj_get_content_width(p) < 190;
    int bw = lv_obj_get_content_width(p) * (g_compact ? 30 : 26) / 100, most = g_compact ? 116 : 170;
    if (bw > most) bw = most;
    if (bw < 82) bw = 82;
    if (s_tiny) bw = 36;
    for (int i = 0; i < ROWS; i++) {
        lv_obj_t *b = ui_row(p, g_compact ? 6 : 12);
        lv_obj_set_size(b, LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_style_bg_color(b, C(T->panel2), 0);
        lv_obj_set_style_bg_opa(b, LV_OPA_COVER, 0);
        lv_obj_set_style_border_width(b, g_compact ? 1 : 2, 0);
        lv_obj_set_style_radius(b, T->radius > 8 ? 8 : T->radius, 0);
        lv_obj_set_style_pad_hor(b, g_compact ? 5 : 10, 0);
        lv_obj_set_style_pad_ver(b, g_compact ? 2 : 5, 0);
        lv_obj_set_style_min_height(b, g_compact ? 32 : 50, 0);
        R[i].box = b;
        R[i].icon = ui_label(b, g_compact ? &lv_font_montserrat_14 : &lv_font_montserrat_20, T->text, LV_SYMBOL_WARNING);
        lv_obj_t *c = ui_col(b, g_compact ? 0 : 1);
        lv_obj_set_width(c, 1);
        lv_obj_set_flex_grow(c, 1);
        R[i].name = one_line(c, F.body);
        R[i].note = one_line(c, F.small);
        R[i].btn = ui_nav_btn(b, "Show the way", fix_cb, (void *)(intptr_t)i, false);
        lv_obj_set_size(R[i].btn, bw, g_compact ? 26 : 40);
        lv_obj_set_style_border_width(R[i].btn, 1, 0);
        R[i].word = lv_obj_get_child(R[i].btn, 0);
        lv_obj_set_style_text_font(R[i].word, g_compact ? F.small : F.body, 0);
        lv_obj_set_style_pad_hor(R[i].btn, 2, 0);
        lv_label_set_long_mode(R[i].word, LV_LABEL_LONG_CLIP);
        R[i].fix = 0;
        shown(b, false);
    }
    s_none = ui_label(p, F.body, T->text, "Nothing needs your attention.");
    lv_label_set_long_mode(s_none, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(s_none, LV_PCT(100));
    s_early = ui_label(p, F.label, T->text, ui_up("Earlier"));
    lv_obj_set_style_pad_top(s_early, g_compact ? 3 : 8, 0);
    for (int i = 0; i < ROWS; i++) {
        P[i].row = ui_row(p, g_compact ? 8 : 14);
        lv_obj_set_width(P[i].row, LV_PCT(100));
        P[i].at = ui_label(P[i].row, F.small, T->accent2, "");
        lv_obj_set_width(P[i].at, g_compact ? 40 : 52);
        P[i].what = one_line(P[i].row, F.small);
        lv_obj_set_width(P[i].what, 1);
        lv_obj_set_flex_grow(P[i].what, 1);
        shown(P[i].row, false);
    }
    s_quiet = lv_obj_get_child(ui_nav_btn(rail, g_compact ? "Quiet" : "Quiet 5 min", quiet_cb, NULL, false), 0);
    ui_nav_btn(rail, g_compact ? "Read" : "Read aloud", read_cb, NULL, false);
}

void alerts_update(void) {
    if (!s_list || !lv_obj_is_valid(s_list)) return;
    char b[72];
    int n = 0, past = 0;
    for (int i = 0; i < ROWS; i++) {
        const char *s = vmfd_get_s((uint16_t)(VF_ALERT_0 + i));   // "2|fix|title"
        const char *a = s ? strchr(s, '|') : NULL, *t = a ? strchr(a + 1, '|') : NULL;
        shown(R[i].box, t != NULL);
        if (!t) { R[i].fix = 0; continue; }
        n++;
        uint32_t col = atoi(s) >= 2 ? T->warning : T->caution;
        lv_obj_set_style_border_color(R[i].box, C(col), 0);
        ui_set_color(R[i].icon, col);
        ui_set_text(R[i].name, t + 1);
        const char *note = vmfd_get_s((uint16_t)(VF_ALERT_NOTE_0 + i));
        ui_set_text(R[i].note, note ? note : "");
        int fix = atoi(a + 1);
        const char *w = fix_word(fix);
        R[i].fix = w ? fix : 0;
        shown(R[i].btn, w != NULL);
        if (w) {
            ui_set_text(R[i].word, ui_up(w));
            lv_obj_set_style_border_color(R[i].btn, C(fix == 4 ? T->ok : col), 0);
        }
    }
    for (int i = 0; i < ROWS; i++) {
        const char *s = vmfd_get_s((uint16_t)(VF_ALERT_PAST_0 + i)), *t = s ? strchr(s, '|') : NULL;   // "21:07|what"
        shown(P[i].row, t != NULL);
        if (!t) continue;
        past++;
        snprintf(b, sizeof b, "%.*s", (int)(t - s), s);
        ui_set_text(P[i].at, b);
        ui_set_text(P[i].what, t + 1);
    }
    shown(s_none, n == 0);
    shown(s_early, past > 0);
    snprintf(b, sizeof b, n == 0 ? "All clear" : n == 1 ? "1 thing" : "%d things", n);
    ui_set_text(s_count, ui_up(b));
    int q = vmfd_i(VF_ALERT_QUIET, 0);
    if (q > 0) snprintf(b, sizeof b, "Quiet %d:%02d", q / 60, q % 60);
    else snprintf(b, sizeof b, g_compact ? "Quiet" : "Quiet 5 min");
    ui_set_text(s_quiet, ui_up(b));
}
