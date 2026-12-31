// Friends on the WING page: the places they shared, a few quick messages, and sharing a place of
// your own. The bridge (its friends.rs) keeps it all; what's touched goes back as an action,
// "starscreen_friends_...". Nothing is shared but what's pressed here.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "vmfd_ui_int.h"
#include "vmfd_internal.h"
#include "vmfd_audio.h"

#ifdef VMFD_LV_BUILTIN_MEM
#define ROWS 4
#else
#define ROWS 6
#endif

static struct {
    lv_obj_t *box, *head, *none, *row[ROWS], *what[ROWS], *where[ROWS], *left[ROWS], *acts, *go, *plan, *off;
} P;
static int s_n[ROWS], s_kind[ROWS];
static int s_open = -1;      // the place chosen, by its own number

// The k-th part of an "a|b|c" line.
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
static void shown(lv_obj_t *o, bool on) {
    if (on) lv_obj_remove_flag(o, LV_OBJ_FLAG_HIDDEN); else lv_obj_add_flag(o, LV_OBJ_FLAG_HIDDEN);
}
static void one_line(lv_obj_t *l) {
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_height(l, lv_font_get_line_height(lv_obj_get_style_text_font(l, 0)));
}
static void act(const char *op, int n) {
    char a[48];
    snprintf(a, sizeof a, "starscreen_friends_%s_%d", op, n);
    vmfd_send_action(a, 0);
}

static void row_cb(lv_event_t *e) {
    int n = s_n[(int)(intptr_t)lv_event_get_user_data(e)];
    s_open = s_open == n ? -1 : n;
    friends_update();
    if (s_open > 0) lv_obj_scroll_to_view_recursive(P.acts, LV_ANIM_OFF);
}
static void go_cb(lv_event_t *e) { (void)e; if (s_open > 0) act("go", s_open); }
static void plan_cb(lv_event_t *e) { (void)e; if (s_open > 0) act("plan", s_open); }
static void off_cb(lv_event_t *e) { (void)e; if (s_open > 0) act("off", s_open); s_open = -1; friends_update(); }

static const char *const SAY[] = {"On my way", "Ready", "Need a hand", "Help!"};
static void say_cb(lv_event_t *e) { act("say", (int)(intptr_t)lv_event_get_user_data(e)); }

// ---- Sharing a place --------------------------------------------------------------------------------

static const char *const WHAT[] = {"Meet here", "Good mining", "Loot", "Danger"};
static const char *const HOURS[] = {"1 hour", "Tonight", "A week", "Until I remove it"};
static struct { int place, what, who, hours; } S;   // place: 0 where I stand, 1 the destination; who: 0 everybody, 1.. a group, 5.. a friend online
static lv_obj_t *s_sheet;                // its body while it's open

static void sheet_gone_cb(lv_event_t *e) { if (lv_event_get_target(e) == s_sheet) s_sheet = NULL; }
static void sheet_fill(void);
static void refill(void *p) { (void)p; if (s_sheet) sheet_fill(); }

enum { PICK_PLACE, PICK_WHAT, PICK_WHO, PICK_HOURS };
static void pick_cb(lv_event_t *e) {
    int v = (int)(intptr_t)lv_event_get_user_data(e), k = v & 0xFF;
    switch (v >> 8) {
        case PICK_PLACE: S.place = k; break;
        case PICK_WHAT: S.what = k; break;
        case PICK_WHO: S.who = k; break;
        default: S.hours = k; break;
    }
    lv_async_call(refill, NULL);   // (not while the button being pressed is one of those replaced)
}

static void who_name(int k, char *out, size_t n) {
    if (k == 0) { snprintf(out, n, "Everybody"); return; }
    if (k < 5) { part(vmfd_get_s(VF_FRIENDS_GROUPS), k - 1, out, n); return; }
    if (vmfd_i(VF_WING_SRC, 0) != 1) { *out = 0; return; }   // (Starglance's people, not these)
    part(vmfd_get_s((uint16_t)(VF_WING0 + k - 5)), 0, out, n);
}

static void share_cb(lv_event_t *e) {
    (void)e;
    char who[35] = "", a[68];
    // (A friend by name: who's online may have changed since.)
    if (S.who >= 5) who_name(S.who, who, sizeof who);
    snprintf(a, sizeof a, "starscreen_friends_share_%d%d%d%d%s", S.place, S.what, S.hours, S.who < 5 ? S.who : 9, who);
    vmfd_send_action(a, 0);
    ui_sheet_close();
}
static void cancel_cb(lv_event_t *e) { (void)e; ui_sheet_close(); }

static lv_obj_t *choices(const char *ask) {
    ui_label(s_sheet, F.small, T->dim, ask);
    lv_obj_t *r = ui_row(s_sheet, UI_PAD);
    lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_row(r, UI_PAD, 0);
    return r;
}
static void choice(lv_obj_t *r, const char *t, int kind, int k, int at) {
    lv_obj_t *b = ui_nav_btn(r, t, pick_cb, (void *)(intptr_t)(kind << 8 | k), at == k);
    lv_obj_set_size(b, LV_SIZE_CONTENT, g_compact ? 28 : 40);
    lv_obj_set_style_pad_hor(b, g_compact ? 8 : 16, 0);
}

static void sheet_fill(void) {
    lv_obj_clean(s_sheet);
    const char *to = vmfd_get_s(VF_VG_ROUTE_TO);
    if (S.place == 1 && (!to || !*to)) S.place = 0;
    lv_obj_t *r = choices("Which place?");
    choice(r, "Where I stand", PICK_PLACE, 0, S.place);
    if (vmfd_i(VF_FRIENDS_PLAN, 0) > 0) choice(r, "Tonight's plan", PICK_PLACE, 2, S.place);
    if (to && *to) {
        char t[40];
        snprintf(t, sizeof t, "%.36s", to);
        choice(r, t, PICK_PLACE, 1, S.place);
    }
    if (S.place != 2) {
        r = choices("What is it?");
        for (int i = 0; i < 4; i++) choice(r, WHAT[i], PICK_WHAT, i, S.what);
    }
    r = choices("Who sees it?");
    char n[40], n2[40];
    who_name(1, n, sizeof n);
    who_name(2, n2, sizeof n2);
    // (In one group, everybody is that group.)
    choice(r, n2[0] || !n[0] ? "Everybody" : n, PICK_WHO, 0, S.who);
    for (int k = n2[0] ? 1 : 5; k < 11; k++) {
        who_name(k, n, sizeof n);
        if (!n[0]) { if (S.who == k) { S.who = 0; } continue; }
        if (k >= 5) { snprintf(n2, sizeof n2, "%.24s only", n); choice(r, n2, PICK_WHO, k, S.who); }
        else choice(r, n, PICK_WHO, k, S.who);
    }
    r = choices("For how long?");
    for (int i = 0; i < 4; i++) choice(r, HOURS[i], PICK_HOURS, i, S.hours);
    lv_obj_t *foot = ui_row(s_sheet, UI_PAD);
    lv_obj_set_size(foot, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_style_pad_top(foot, UI_PAD, 0);
    lv_obj_t *b = ui_nav_btn(foot, "Share it", share_cb, NULL, true);
    lv_obj_set_size(b, g_compact ? 110 : 160, g_compact ? 30 : 44);
    b = ui_nav_btn(foot, "Cancel", cancel_cb, NULL, false);
    lv_obj_set_size(b, g_compact ? 80 : 120, g_compact ? 30 : 44);
}

void friends_share(bool dest) {
    memset(&S, 0, sizeof S);
    S.place = dest;
    S.hours = 1;
    s_sheet = ui_sheet_open("Share a place");
    lv_obj_add_event_cb(s_sheet, sheet_gone_cb, LV_EVENT_DELETE, NULL);
    lv_obj_set_flex_flow(s_sheet, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(s_sheet, g_compact ? 3 : 6, 0);
    ui_scrolls(s_sheet);
    lv_obj_set_scroll_dir(s_sheet, LV_DIR_VER);
    sheet_fill();
}
static void share_open_cb(lv_event_t *e) { (void)e; friends_share(vmfd_get_s(VF_VG_ROUTE_TO) && *vmfd_get_s(VF_VG_ROUTE_TO)); }

// ---- On the page ------------------------------------------------------------------------------------

static lv_obj_t *button(lv_obj_t *r, const char *t, lv_event_cb_t cb, int k, bool lit) {
    lv_obj_t *b = ui_nav_btn(r, t, cb, (void *)(intptr_t)k, lit);
    lv_obj_set_size(b, LV_SIZE_CONTENT, g_compact ? 28 : 38);
    lv_obj_set_style_pad_hor(b, g_compact ? 8 : 14, 0);
    return b;
}

void friends_build(lv_obj_t *col) {
    memset(&P, 0, sizeof P);
    s_open = -1;
    P.box = ui_col(col, g_compact ? 3 : 5);
    lv_obj_set_size(P.box, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_t *r = ui_row(P.box, UI_PAD);
    lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_row(r, UI_PAD, 0);
    for (int i = 0; i < 4; i++) button(r, SAY[i], say_cb, i, false);
    button(r, "Share a place", share_open_cb, 0, true);
    P.head = ui_label(P.box, F.label, T->accent, "Shared places");
    P.none = ui_label(P.box, F.small, T->dim, "None yet.");
    for (int i = 0; i < ROWS; i++) {
        lv_obj_t *b = ui_row(P.box, UI_PAD);
        lv_obj_set_size(b, LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_flex_align(b, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_all(b, g_compact ? 4 : 8, 0);
        lv_obj_set_style_radius(b, T->radius, 0);
        lv_obj_set_style_border_width(b, 1, 0);
        lv_obj_set_style_border_color(b, C(T->line), 0);
        lv_obj_add_flag(b, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_add_event_cb(b, row_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        lv_obj_t *t = ui_col(b, 1);
        lv_obj_set_size(t, 1, LV_SIZE_CONTENT);
        lv_obj_set_flex_grow(t, 1);
        P.what[i] = ui_label(t, F.body, T->text, "");
        P.where[i] = ui_label(t, F.small, T->dim, "");
        lv_obj_set_width(P.what[i], LV_PCT(100));
        lv_obj_set_width(P.where[i], LV_PCT(100));
        one_line(P.what[i]);
        one_line(P.where[i]);
        P.left[i] = ui_label(b, F.small, T->text, "");
        P.row[i] = b;
    }
    P.acts = ui_row(P.box, UI_PAD);
    lv_obj_set_size(P.acts, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(P.acts, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_row(P.acts, UI_PAD, 0);
    P.go = button(P.acts, "Set course", go_cb, 0, true);
    P.plan = button(P.acts, "Add to Tonight", plan_cb, 0, false);
    P.off = button(P.acts, "Remove for me", off_cb, 0, false);
}

void friends_update(void) {
    if (!P.box) return;
    bool on = vmfd_i(VF_FRIENDS_ON, 0) > 0;
    shown(P.box, on);
    if (!on) return;
    int any = 0, open = -1;
    for (int i = 0; i < ROWS; i++) {
        const char *s = vmfd_get_s((uint16_t)(VF_FRIEND_PLACE0 + i));
        bool here = s && *s;
        shown(P.row[i], here);
        s_n[i] = -1;
        if (!here) continue;
        any++;
        char b[64], w[40], f[24];
        part(s, 0, b, sizeof b);
        s_n[i] = atoi(b);
        part(s, 1, b, sizeof b);
        s_kind[i] = atoi(b);
        bool sel = s_n[i] == s_open;
        if (sel) open = i;
        uint32_t ink = sel ? T->on_accent : T->text;
        lv_obj_set_style_bg_color(P.row[i], C(T->accent), 0);
        lv_obj_set_style_bg_opa(P.row[i], sel ? LV_OPA_COVER : LV_OPA_TRANSP, 0);
        part(s, 2, b, sizeof b);
        ui_set_text(P.what[i], b);
        part(s, 3, w, sizeof w);
        part(s, 4, f, sizeof f);
        snprintf(b, sizeof b, "%s. From %s", w, s_kind[i] & 1 ? "you" : f);
        ui_set_text(P.where[i], b);
        part(s, 5, w, sizeof w);
        snprintf(b, sizeof b, "%s left", w);
        ui_set_text(P.left[i], b);
        ui_set_color(P.what[i], ink);
        ui_set_color(P.where[i], sel ? T->on_accent : T->dim);
        ui_set_color(P.left[i], ink);
    }
    if (open < 0) s_open = -1;
    shown(P.none, !any);
    shown(P.acts, open >= 0);
    if (open >= 0) {
        // Right under the place they're about.
        int at = lv_obj_get_index(P.row[open]), now = lv_obj_get_index(P.acts);
        if (now != at + 1) lv_obj_move_to_index(P.acts, now < at ? at : at + 1);
        ui_set_text(lv_obj_get_child(P.plan, 0), ui_up(s_kind[open] & 2 ? "Join this plan" : "Add to Tonight"));
        shown(P.plan, s_kind[open] != 3);   // (your own plan is yours already)
        ui_set_text(lv_obj_get_child(P.off, 0), ui_up(s_kind[open] & 1 ? "Take it back" : "Remove for me"));
    }
}

// Somebody's message, or what came of a touch: on whatever page is up.
void friends_tick(void) {
    static int32_t prev = -1;
    int32_t n = vmfd_i(VF_FRIENDS_SAID, 0);
    if (prev >= 0 && n != prev) {
        const char *t = vmfd_get_s(VF_FRIENDS_NOTE);
        if (t && *t) {
            vmfd_audio_play(VMFD_SND_PING);
            ui_toast(t, SEV_GOOD);
        }
    }
    prev = n;
}
