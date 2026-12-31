// Pages for combat, the tracked mission, trade, the wing and the flight recorder.
// A 4 MB board has just 3 MB for all of this: the code that lays pages out is built small there
// (the drawing in vmfd_ui.c and vmfd_ui_planet.c stays fast).
#ifdef VMFD_TIGHT_FLASH
#pragma GCC optimize("Os")
#endif
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "vmfd_ui_int.h"
#include "vmfd_line.h"

// ---- Small helpers ----------------------------------------------------------------------------------

#define FMAX 10
#define FLEN 48
// Splits "a|b|c" into fields. Returns the count.
static int split(const char *s, char out[FMAX][FLEN]) {
    int n = 0;
    if (!s) return 0;
    while (n < FMAX) {
        const char *bar = strchr(s, '|');
        size_t len = bar ? (size_t)(bar - s) : strlen(s);
        if (len >= FLEN) len = FLEN - 1;
        memcpy(out[n], s, len);
        out[n][len] = 0;
        n++;
        if (!bar) break;
        s = bar + 1;
    }
    return n;
}

static void show(lv_obj_t *o, bool on) {
    if (!o) return;
    if (on) lv_obj_remove_flag(o, LV_OBJ_FLAG_HIDDEN);
    else lv_obj_add_flag(o, LV_OBJ_FLAG_HIDDEN);
}

static lv_obj_t *s_content, *s_rail;

static lv_obj_t *columns(lv_obj_t *parent, int gap) {
    lv_obj_t *row = ui_box(parent);
    lv_obj_set_size(row, LV_PCT(100), LV_PCT(100));
    if (ui_portrait()) {
        // A tall screen: the columns one above another, each the full width (ui_portrait_fix).
        lv_obj_set_flex_flow(row, LV_FLEX_FLOW_COLUMN);
        lv_obj_set_style_pad_row(row, gap, 0);
        lv_obj_add_flag(row, LV_OBJ_FLAG_USER_1);
    } else {
        lv_obj_set_flex_flow(row, LV_FLEX_FLOW_ROW);
        lv_obj_set_style_pad_column(row, gap, 0);
    }
    return row;
}

static lv_obj_t *stack(lv_obj_t *parent, int grow) {
    lv_obj_t *c = ui_box(parent);
    lv_obj_set_height(c, LV_PCT(100));
    lv_obj_set_flex_grow(c, grow);
    lv_obj_set_width(c, 1);
    lv_obj_set_flex_flow(c, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(c, UI_PAD, 0);
    return c;
}

// A themed panel that grows in its row (or column) and lays its content out in a column.
static lv_obj_t *panel(lv_obj_t *parent, const char *title, int grow, bool in_column) {
    lv_obj_t *c = ui_panel(parent, title);
    lv_obj_t *p = lv_obj_get_parent(c);
    if (in_column) {
        lv_obj_set_width(p, LV_PCT(100));
        lv_obj_set_height(p, 1);
    } else {
        lv_obj_set_height(p, LV_PCT(100));
        lv_obj_set_width(p, 1);
    }
    lv_obj_set_flex_grow(p, grow);
    lv_obj_set_flex_flow(c, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(c, g_compact ? 2 : 4, 0);
    return c;
}

static lv_obj_t *wrap_label(lv_obj_t *parent, const lv_font_t *f, uint32_t col, const char *t) {
    lv_obj_t *l = ui_label(parent, f, col, t);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(l, LV_PCT(100));
    return l;
}

// One line that ends in an ellipsis: LVGL only cuts a label short when its height is fixed.
// A heading in the first of its forms that fits its column ("Wanted", then "Want"). Before the
// page is laid out, the first.
static void text_fit(lv_obj_t *l, const char *const *forms, int n) {
    int w = lv_obj_get_content_width(l);
    const lv_font_t *f = lv_obj_get_style_text_font(l, 0);
    int ls = lv_obj_get_style_text_letter_space(l, 0);
    for (int i = 0; i < n; i++) {
        const char *t = ui_up(forms[i]);
        lv_point_t sz;
        lv_text_get_size(&sz, t, f, ls, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
        if (w <= 0 || sz.x <= w || i == n - 1) { ui_set_text(l, t); return; }
    }
}

static void one_line(lv_obj_t *l) {
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_height(l, lv_font_get_line_height(lv_obj_get_style_text_font(l, 0)));
}

static lv_obj_t *line_label(lv_obj_t *parent, const lv_font_t *f, uint32_t col, const char *t) {
    lv_obj_t *l = ui_label(parent, f, col, t);
    lv_obj_set_width(l, LV_PCT(100));
    one_line(l);
    return l;
}

// A two-part row: name on the left, value on the right.
static lv_obj_t *kv(lv_obj_t *parent, const lv_font_t *f, lv_obj_t **value) {
    lv_obj_t *r = ui_box(parent);
    lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(r, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(r, 6, 0);
    lv_obj_t *k = ui_label(r, f, T->dim, "");
    lv_obj_set_flex_grow(k, 1);
    lv_obj_set_width(k, 1);
    one_line(k);
    *value = ui_label(r, f, T->text, "");
    return k;
}

static void small_btn_style(lv_obj_t *b, int w, int h) {
    lv_obj_set_size(b, w, h);
}

static lv_obj_t *cmd_btn(lv_obj_t *parent, const char *text, lv_event_cb_t cb, void *user, int w, int h) {
    lv_obj_t *b = ui_nav_btn(parent, text, cb, user, false);
    small_btn_style(b, w, h);
    return b;
}

// Hides the children of a column that would run past its bottom edge (call after layout).
static void hide_overflow(lv_obj_t *col) {
    lv_obj_update_layout(col);
    lv_area_t a;
    lv_obj_get_content_coords(col, &a);
    for (uint32_t i = 0; i < lv_obj_get_child_count(col); i++) {
        lv_obj_t *c = lv_obj_get_child(col, (int32_t)i);
        lv_area_t ca;
        lv_obj_get_coords(c, &ca);
        if (ca.y2 > a.y2 + 1) lv_obj_add_flag(c, LV_OBJ_FLAG_HIDDEN);
    }
}

static float fclamp(float v, float a, float b) { return v < a ? a : v > b ? b : v; }

// ---- Threat history (kept whatever page is on screen) ------------------------------------------------

#define HIST 120   // two samples a second: one minute
static int8_t s_h_shield[HIST], s_h_hull[HIST];   // 0..100, -1 unknown
static uint8_t s_h_mark[HIST];                     // bit 0 hit, bit 1 missile
static int s_h_head;
static uint32_t s_h_last;
static int32_t s_h_hitseq = -1;
static uint32_t s_h_gen;   // changes with each sample

void more_tick(void) {
    uint32_t now = vmfd_millis();
    if (now - s_h_last < 500) return;
    s_h_last = now;
    bool veh = vmfd_b(VF_VEH_PRESENT) && vmfd_link() == VMFD_LINK_LIVE;
    float sh = vmfd_f(VF_SHIELD_LEVEL, -1), hu = vmfd_f(VF_HULL, -1);
    int32_t hs = vmfd_i(VF_HIT_SEQ, 0);
    int m = vmfd_i(VF_ANN_MISL, 1);
    uint8_t mark = 0;
    if (s_h_hitseq >= 0 && hs != s_h_hitseq) mark |= 1;
    if (m >= 3) mark |= 2;
    s_h_hitseq = hs;
    s_h_head = (s_h_head + 1) % HIST;
    s_h_shield[s_h_head] = (int8_t)(veh && sh >= 0 ? (int)(sh * 100) : -1);
    s_h_hull[s_h_head] = (int8_t)(veh && hu >= 0 ? (int)(hu * 100) : -1);
    s_h_mark[s_h_head] = veh ? mark : 0;
    s_h_gen++;
}

static void timeline_draw_cb(lv_event_t *e) {
    lv_obj_t *o = lv_event_get_target(e);
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_content_coords(o, &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a);
    if (w < 10 || h < 8) return;
    lv_draw_line_dsc_t l;
    lv_draw_line_dsc_init(&l);
    // Grid: 50 % line.
    l.color = C(T->line);
    l.opa = LV_OPA_50;
    l.width = 1;
    l.p1.x = a.x1; l.p2.x = a.x2;
    l.p1.y = l.p2.y = a.y1 + h / 2;
    lv_draw_line(layer, &l);
    // Marks first, then the two traces.
    for (int i = 0; i < HIST; i++) {
        int idx = (s_h_head + 1 + i) % HIST;
        int x = a.x1 + i * (w - 1) / (HIST - 1);
        if (s_h_mark[idx]) {
            lv_draw_rect_dsc_t r;
            lv_draw_rect_dsc_init(&r);
            r.bg_color = C((s_h_mark[idx] & 2) ? T->caution : T->warning);
            r.bg_opa = LV_OPA_70;
            lv_area_t m = {x - 1, (s_h_mark[idx] & 1) ? a.y1 : a.y2 - h / 4, x + 1, a.y2};
            lv_draw_rect(layer, &r, &m);
        }
    }
    for (int trace = 0; trace < 2; trace++) {
        int8_t *v = trace == 0 ? s_h_shield : s_h_hull;
        l.color = C(trace == 0 ? T->accent : T->text);
        l.opa = LV_OPA_COVER;
        l.width = 2;
        int px = -1, py = -1;
        for (int i = 0; i < HIST; i++) {
            int idx = (s_h_head + 1 + i) % HIST;
            if (v[idx] < 0) { px = -1; continue; }
            int x = a.x1 + i * (w - 1) / (HIST - 1);
            int y = a.y2 - v[idx] * (h - 3) / 100 - 1;
            if (px >= 0 && (px != x || py != y)) {
                l.p1.x = px; l.p1.y = py; l.p2.x = x; l.p2.y = y;
                lv_draw_line(layer, &l);
            }
            px = x; py = y;
        }
    }
}

// The hit ring: the four sides around your ship; each lights with its shield and flashes on hits.
static void hitring_draw_cb(lv_event_t *e) {
    lv_obj_t *o = lv_event_get_target(e);
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_content_coords(o, &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a);
    int r = (w < h ? w : h) / 2 - 2;
    if (r < 10) return;
    int cx = a.x1 + w / 2, cy = a.y1 + h / 2;
    float faces[4] = {-1, -1, -1, -1}, hits[4] = {0};
    int nf = vmfd_get_f4(VF_SHIELD_FACES, faces);
    vmfd_get_f4(VF_HIT_FACES, hits);
    static const int16_t ang[4][2] = {{230, 310}, {50, 130}, {140, 220}, {320, 40}};
    static const char *lab[4] = {"F", "B", "L", "R"};
    int aw = r / 4 < 5 ? 5 : r / 4;
    for (int i = 0; i < 4; i++) {
        lv_draw_arc_dsc_t d;
        lv_draw_arc_dsc_init(&d);
        d.center.x = cx; d.center.y = cy;
        d.radius = (uint16_t)r;
        d.width = (uint16_t)aw;
        d.start_angle = ang[i][0]; d.end_angle = ang[i][1];
        d.color = C(T->line);
        d.opa = LV_OPA_40;
        lv_draw_arc(layer, &d);
        float f = nf == 4 ? faces[i] : nf == 2 ? faces[i < 2 ? i : 0] : nf == 1 ? faces[0] : -1;
        if (nf == 2 && i >= 2) f = (faces[0] + faces[1]) / 2;
        if (f > 0) {
            d.color = C(f < 0.25f ? T->warning : f < 0.5f ? T->caution : T->accent);
            d.opa = (lv_opa_t)(LV_OPA_30 + f * 150);
            lv_draw_arc(layer, &d);
        }
        if (hits[i] > 0.03f) {
            d.color = C(0xFFFFFF);
            d.opa = (lv_opa_t)(hits[i] * 230);
            d.width = (uint16_t)(aw + 4);
            d.radius = (uint16_t)(r + 2);
            lv_draw_arc(layer, &d);
        }
        // Side letter just inside the ring.
        float mid = ((ang[i][0] + ((ang[i][1] - ang[i][0] + 360) % 360) / 2) % 360) * 0.0174533f;
        lv_draw_label_dsc_t t;
        lv_draw_label_dsc_init(&t);
        t.font = F.small;
        t.color = C(T->dim);
        t.text = lab[i];
        int lr = r - aw - lv_font_get_line_height(F.small) / 2 - 2;
        int lx = cx + (int)(lr * cosf(mid)), ly = cy + (int)(lr * sinf(mid));
        lv_area_t ta = {lx - 8, ly - lv_font_get_line_height(F.small) / 2, lx + 8, ly + lv_font_get_line_height(F.small) / 2};
        t.align = LV_TEXT_ALIGN_CENTER;
        lv_draw_label(layer, &t, &ta);
    }
}

// ---- Page state ----------------------------------------------------------------------------------------

#define RD_STATIONS 16   // the most radio stations shown
enum { TRADE_ROWS = 90, TRADE_SEEN = 20 };   // what a terminal can trade; rows on screen at most
static struct {
    // combat
    lv_obj_t *t_none, *t_body, *t_name, *t_maker, *t_holo, *t_range, *t_close, *t_aspect, *t_hull, *t_sub[6], *t_note;
    lv_obj_t *ring, *ring_lbl, *timeline, *log[8], *kd;
    uint32_t tl_gen;
    // threat board (shown while there's no target)
    lv_obj_t *th_status, *th_radar, *th_rate, *th_trend, *th_fight, *th_names[4], *th_name_lbl[4];
    // mission
    lv_obj_t *m_none, *m_body, *m_title, *m_giver, *m_prog, *m_due, *m_age, *m_obj, *m_place, *m_place_row, *m_prev[4];
    lv_obj_t *pl_head, *pl_t[4], *pl_s[4];
    lv_obj_t *m_it[8], *m_done_h, *m_diff, *m_mins, *m_rep, *m_buy, *m_paid, *m_law, *m_haul, *m_bp, *w_crew, *w_op, *w_op_title, *w_op_when, *w_op_todo, *w_ready, *w_done, *w_more[6];
    lv_obj_t *m_needs, *m_brief_h, *m_brief, *m_en_h, *m_en[3], *m_opens;
    lv_obj_t *op, *cpw, *r_box, *r_where, *r_ghead, *r_gath, *r_head[4], *r_list[4], *r_none, *r_lhead, *r_loot;   // the resources, big
    // trade
    lv_obj_t *tr_msg, *tr_where, *tr_age, *tr_cargo, *tr_rows[TRADE_SEEN][5], *tr_list, *tr_here, *tr_hb, *tr_tabs, *tr_tab[4], *tr_holdl, *tr_moneyl, *mo_bal, *mo_day, *mo_bars, *mo_fort, *mo_row[6][3], *hd_row[8][3], *hd_sum, *hd_sell, *hd_go, *tr_sysl, *tr_sys[8][3], *tr_sysn, *tr_routes[6][3], *tr_body, *tr_rh, *tr_hh, *tr_chain, *tr_run, *tr_run_t, *tr_run_do;
    bool tr_one;         // no room for the tabs side by side: one, that goes round
    uint8_t tr_can;      // the tabs there are
    // wing
    lv_obj_t *w_msg, *w_state, *w_cards[6], *w_handle[6], *w_seen[6], *w_ship[6], *w_place[6], *w_bars[6], *w_hull[6], *w_shd[6],
        *w_bell[6], *w_pingall, *w_note;
    lv_obj_t *c_box, *c_title, *c_rows[4], *c_note;
    char w_names[6][FLEN];
    // recorder
    lv_obj_t *r_state, *r_name, *r_time, *r_bar, *r_play, *r_flights[6], *r_dbf[8][2], *r_rec, *r_path, *r_dbox;
    bool r_big;
    int r_selected;
    uint32_t r_last_seek;
    // radio
    lv_obj_t *rd_box, *rd_art, *rd_disc, *rd_station, *rd_title, *rd_status, *rd_wave, *rd_show, *rd_txt;
    bool rd_ask;   // the page was built with a Request button
    uint32_t rd_fit;
    enum { RD_PLAYED = 8 };
    // What's just played: the rows there's room for, the star of the one that's on, the heading.
    bool rd_has;                       // the PC's StarScreen keeps the list
    lv_obj_t *rp_star, *rp_line, *rp_none, *rp_row[RD_PLAYED], *rp_time[RD_PLAYED], *rp_name[RD_PLAYED], *rp_by[RD_PLAYED], *rp_fav[RD_PLAYED];
    int rp_n;
    int32_t rd_art_gen;
    // The row of stations under the waveform.
    lv_obj_t *rd_strip, *rd_tile[RD_STATIONS], *rd_logo[RD_STATIONS], *rd_name[RD_STATIONS];
    char rd_names[130];
    int rd_n, rd_at, rd_size;
    int32_t rd_logos_gen;
    // comms
    lv_obj_t *cm_row[6], *cm_kind[6], *cm_text[6], *cm_age[6], *cm_none;
} M;

// ---- Combat ---------------------------------------------------------------------------------------------

static const char *SUB_NAMES[6] = {"PWR", "WPN", "THR", "SHD", "QDR", "CLR"};


static void val_set(lv_obj_t *o, const char *text, int sev);
static void price(char *out, size_t n, const char *v);

// ---- Threat board: where fire comes from, how hard, and who Game.log names ------------------------

static void threat_radar_cb(lv_event_t *e) {
    lv_obj_t *o = lv_event_get_target(e);
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_content_coords(o, &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a);
    int r = (w < h ? w : h) / 2 - 2;
    if (r < 12) return;
    int cx = a.x1 + w / 2, cy = a.y1 + h / 2;
    float dir[4] = {0};
    vmfd_get_f4(VF_THR_DIR, dir);
    lv_draw_rect_dsc_t bg;
    lv_draw_rect_dsc_init(&bg);
    bg.radius = LV_RADIUS_CIRCLE;
    bg.bg_color = C(T->panel2);
    bg.bg_opa = LV_OPA_60;
    bg.border_color = C(T->line);
    bg.border_width = 1;
    lv_area_t c = {cx - r, cy - r, cx + r, cy + r};
    lv_draw_rect(layer, &bg, &c);
    // Sectors: front at the top, as on the hologram.
    static const int16_t ang[4][2] = {{225, 315}, {45, 135}, {135, 225}, {315, 45}};
    for (int i = 0; i < 4; i++) {
        lv_draw_arc_dsc_t d;
        lv_draw_arc_dsc_init(&d);
        d.center.x = cx; d.center.y = cy;
        d.start_angle = ang[i][0]; d.end_angle = ang[i][1];
        d.radius = (uint16_t)(r - 1);
        d.width = (uint16_t)(r * 2 / 3);
        d.color = C(T->warning);
        d.opa = (lv_opa_t)(dir[i] * 200);
        if (dir[i] > 0.02f) lv_draw_arc(layer, &d);
    }
    for (int k = 1; k <= 2; k++) {
        lv_draw_rect_dsc_t rg;
        lv_draw_rect_dsc_init(&rg);
        rg.radius = LV_RADIUS_CIRCLE;
        rg.bg_opa = LV_OPA_TRANSP;
        rg.border_color = C(T->line);
        rg.border_width = 1;
        rg.border_opa = LV_OPA_50;
        int rr = r * k / 3;
        lv_area_t q = {cx - rr, cy - rr, cx + rr, cy + rr};
        lv_draw_rect(layer, &rg, &q);
    }
    // You, in the middle, nose up.
    lv_draw_triangle_dsc_t t;
    lv_draw_triangle_dsc_init(&t);
    t.bg_color = C(T->text);
    t.bg_opa = LV_OPA_COVER;
    int s = r / 7 + 3;
    t.p[0].x = cx; t.p[0].y = cy - s;
    t.p[1].x = cx - s * 2 / 3; t.p[1].y = cy + s * 2 / 3;
    t.p[2].x = cx + s * 2 / 3; t.p[2].y = cy + s * 2 / 3;
    lv_draw_triangle(layer, &t);
}

static void threat_name_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    if (i < 0 || i > 3) return;
    // The name as the row shows it now: the first field of "name|ship|what|time".
    const char *l = vmfd_get_s((uint16_t)(VF_THR0 + i));
    char who[40];
    size_t n = 0;
    while (l && l[n] && l[n] != '|' && n < sizeof who - 1) { who[n] = l[n]; n++; }
    who[n] = 0;
    if (!who[0]) return;
    const char *mark = vmfd_get_s(VF_THR_MARK);
    bool same = mark && !strcmp(mark, who);
    if (vmfd_b(VF_CREW_ON)) {
        vmfd_send_crew(1, same ? "" : who);
        ui_toast(same ? "Mark cleared" : "Marked for the crew", SEV_NONE);
    } else {
        ui_toast("Crew mode is off: marks go to your crew", SEV_NONE);
    }
}

static void build_threats(lv_obj_t *box) {
    lv_obj_set_flex_align(box, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    lv_obj_set_style_pad_row(box, g_compact ? 2 : 4, 0);
    M.th_status = ui_label(box, g_compact ? F.body : F.value, T->text, "");
    one_line(M.th_status);
    lv_obj_set_width(M.th_status, LV_PCT(100));
    lv_obj_t *row = ui_box(box);
    lv_obj_set_width(row, LV_PCT(100));
    lv_obj_set_flex_grow(row, 1);
    lv_obj_set_height(row, 1);
    lv_obj_set_flex_flow(row, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(row, UI_PAD, 0);
    M.th_radar = ui_box(row);
    lv_obj_set_size(M.th_radar, 60, 60);
    lv_obj_add_event_cb(M.th_radar, threat_radar_cb, LV_EVENT_DRAW_MAIN, NULL);
    lv_obj_t *col = ui_box(row);
    lv_obj_set_height(col, LV_PCT(100));
    lv_obj_set_flex_grow(col, 1);
    lv_obj_set_width(col, 1);
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_flex_align(col, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    const lv_font_t *kf = g_compact ? F.small : F.body;
    lv_obj_t *k;
    k = kv(col, kf, &M.th_rate); ui_set_text(k, ui_up(g_compact ? "/min" : "Hits / min"));
    k = kv(col, kf, &M.th_trend); ui_set_text(k, ui_up("Trend"));
    if (!g_compact) { k = kv(col, kf, &M.th_fight); ui_set_text(k, ui_up("Fight")); }
    int nn = g_compact ? 1 : 4;
    for (int i = 0; i < nn; i++) {
        M.th_names[i] = lv_button_create(box);
        lv_obj_remove_style_all(M.th_names[i]);
        lv_obj_set_size(M.th_names[i], LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_style_pad_ver(M.th_names[i], g_compact ? 2 : 5, 0);
        lv_obj_set_style_pad_hor(M.th_names[i], 6, 0);
        lv_obj_set_style_bg_color(M.th_names[i], C(T->panel2), 0);
        lv_obj_set_style_bg_opa(M.th_names[i], LV_OPA_COVER, 0);
        lv_obj_set_style_border_side(M.th_names[i], LV_BORDER_SIDE_LEFT, 0);
        lv_obj_set_style_border_width(M.th_names[i], 3, 0);
        lv_obj_set_style_border_color(M.th_names[i], C(T->caution), 0);
        lv_obj_set_style_radius(M.th_names[i], T->radius > 4 ? 4 : T->radius, 0);
        lv_obj_add_event_cb(M.th_names[i], threat_name_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        M.th_name_lbl[i] = ui_label(M.th_names[i], F.small, T->text, "");
        lv_obj_set_width(M.th_name_lbl[i], LV_PCT(100));
        one_line(M.th_name_lbl[i]);
        ui_set_text(M.th_name_lbl[i], "-");
    }
    // The radar takes the height its row has.
    lv_obj_update_layout(s_content);
    int rs = lv_obj_get_content_height(row), rw = lv_obj_get_content_width(row) / 2;
    if (rs > rw) rs = rw;
    if (rs > 150) rs = 150;
    if (rs < 24) rs = 24;
    lv_obj_set_size(M.th_radar, rs, rs);
    // Measured with the name rows in place; they show once Game.log names someone.
    for (int i = 0; i < nn; i++) lv_obj_add_flag(M.th_names[i], LV_OBJ_FLAG_HIDDEN);
}

static void update_threats(void) {
    if (!M.th_status) return;
    float dir[4] = {0};
    vmfd_get_f4(VF_THR_DIR, dir);
    float rate = vmfd_f(VF_THR_RATE, 0), fight = vmfd_f(VF_THR_FIGHT_S, NAN);
    int top = 0;
    for (int i = 1; i < 4; i++) if (dir[i] > dir[top]) top = i;
    float second = 0;
    for (int i = 0; i < 4; i++) if (i != top && dir[i] > second) second = dir[i];
    // A side is named only when the hits clearly came from it.
    bool clear = dir[top] > 0.05f && dir[top] >= second * 1.5f;
    static const char *SIDE[4] = {"front", "behind", "left", "right"};
    char b[64];
    if (rate > 0.1f) {
        static const char *LONG_[4] = {"Under fire from the front", "Under fire from behind", "Under fire from the left", "Under fire from the right"};
        static const char *SHORT_[4] = {"Fire: front", "Fire: behind", "Fire: left", "Fire: right"};
        snprintf(b, sizeof b, "%s", ui_up(clear ? (g_compact ? SHORT_[top] : LONG_[top]) : "Under fire"));
        ui_set_text(M.th_status, b);
        ui_set_color(M.th_status, T->warning);
    } else if (isfinite(fight)) {
        ui_set_text(M.th_status, ui_up("Fire stopped"));
        ui_set_color(M.th_status, T->caution);
    } else {
        ui_set_text(M.th_status, ui_up(g_compact ? "Quiet" : "Quiet: no incoming fire"));
        ui_set_color(M.th_status, T->dim);
    }
    (void)SIDE;
    snprintf(b, sizeof b, "%.0f", rate);
    val_set(M.th_rate, b, rate > 20 ? SEV_WARNING : rate > 5 ? SEV_CAUTION : SEV_NONE);
    int tr = vmfd_i(VF_THR_TREND, 0);
    static const char *TR[4] = {"--", "Easing", "Steady", "Rising"};
    val_set(M.th_trend, TR[tr & 3], tr == 3 ? SEV_WARNING : tr == 1 ? SEV_GOOD : SEV_NONE);
    if (isfinite(fight)) snprintf(b, sizeof b, "%d:%02d, %d hits", (int)fight / 60, (int)fight % 60, (int)vmfd_i(VF_THR_HITS, 0));
    else snprintf(b, sizeof b, "--");
    if (g_compact && isfinite(fight)) snprintf(b, sizeof b, "%d:%02d", (int)fight / 60, (int)fight % 60);
    if (M.th_fight) val_set(M.th_fight, b, SEV_NONE);
    lv_obj_invalidate(M.th_radar);
    // Names from Game.log: "name|ship|what|unix s".
    const char *mark = vmfd_get_s(VF_THR_MARK);
    for (int i = 0; i < 4; i++) {
        if (!M.th_names[i]) continue;
        const char *l = vmfd_get_s((uint16_t)(VF_THR0 + i));
        if (!l || !*l) { show(M.th_names[i], false); continue; }
        char who[40] = "", ship[40] = "", what[40] = "";
        const char *p = l;
        char *outs[3] = {who, ship, what};
        for (int f = 0; f < 3; f++) {
            const char *q = strchr(p, '|');
            size_t n = q ? (size_t)(q - p) : strlen(p);
            if (n > 39) n = 39;
            memcpy(outs[f], p, n);
            outs[f][n] = 0;
            if (!q) break;
            p = q + 1;
        }
        bool marked = mark && *mark && !strcmp(mark, who);
        char line[160];
        snprintf(line, sizeof line, "%s%s%s%s  %s", marked ? "> " : "", who, *ship ? ", " : "", ship, what);
        ui_set_text(M.th_name_lbl[i], line);
        bool hostile = strstr(what, "you") && strncmp(what, "killed by", 9) != 0;
        lv_obj_set_style_border_color(M.th_names[i], C(marked ? T->accent : hostile ? T->warning : T->caution), 0);
        show(M.th_names[i], true);
    }
}

static void build_cmbt(void) {
    int gap = UI_PAD;
    lv_obj_t *cols = columns(s_content, gap);
    lv_obj_t *tp = panel(cols, "threats", 3, false);
    M.t_none = ui_box(tp);
    lv_obj_set_size(M.t_none, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(M.t_none, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_flex_align(M.t_none, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    // No target data in the game's telemetry yet: the threat board takes this space.
    M.t_note = NULL;
    build_threats(M.t_none);

    M.t_body = ui_box(tp);
    lv_obj_set_size(M.t_body, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(M.t_body, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(M.t_body, g_compact ? 2 : 4, 0);
    lv_obj_t *head = ui_box(M.t_body);
    lv_obj_set_size(head, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(head, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(head, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(head, 6, 0);
    M.t_name = ui_label(head, F.value, T->text, "");
    lv_obj_set_flex_grow(M.t_name, 1);
    lv_obj_set_width(M.t_name, 1);
    one_line(M.t_name);
    M.t_maker = ui_chip(head, "----");

    lv_obj_t *mid = ui_box(M.t_body);
    lv_obj_set_width(mid, LV_PCT(100));
    lv_obj_set_flex_grow(mid, 1);
    lv_obj_set_height(mid, 1);
    lv_obj_set_flex_flow(mid, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(mid, gap, 0);
    M.t_holo = ui_holo_target(mid, 40, 40);
    lv_obj_t *nums = ui_box(mid);
    lv_obj_set_height(nums, LV_PCT(100));
    lv_obj_set_flex_grow(nums, 1);
    lv_obj_set_width(nums, 1);
    lv_obj_set_flex_flow(nums, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(nums, g_compact ? 1 : 3, 0);
    if (g_compact) {
        // Small screen: one line each, name and value.
        lv_obj_t *k;
        k = kv(nums, F.small, &M.t_range); ui_set_text(k, ui_up("Range"));
        k = kv(nums, F.small, &M.t_close); ui_set_text(k, ui_up("Closing"));
        k = kv(nums, F.small, &M.t_aspect); ui_set_text(k, ui_up("Aspect"));
    } else {
        M.t_range = ui_readout(nums, "range", F.value);
        M.t_close = ui_readout(nums, "closing", F.value);
        M.t_aspect = ui_readout(nums, "aspect", F.body);
    }
    M.t_hull = ui_barrow(M.t_body, "hull");

    lv_obj_t *subs = ui_box(M.t_body);
    lv_obj_set_size(subs, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(subs, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_column(subs, 4, 0);
    lv_obj_set_style_pad_row(subs, 2, 0);
    for (int i = 0; i < 6; i++) M.t_sub[i] = ui_chip(subs, SUB_NAMES[i]);

    lv_obj_t *right = stack(cols, ui_narrow() ? 4 : 2);
    lv_obj_t *hp = panel(right, "hits", ui_narrow() ? 4 : 3, true);
    lv_obj_t *ringrow = ui_box(hp);
    lv_obj_set_width(ringrow, LV_PCT(100));
    lv_obj_set_flex_grow(ringrow, 1);
    lv_obj_set_height(ringrow, 1);
    lv_obj_set_flex_flow(ringrow, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(ringrow, gap, 0);
    M.ring = ui_box(ringrow);
    lv_obj_set_size(M.ring, 40, 40);
    lv_obj_add_event_cb(M.ring, hitring_draw_cb, LV_EVENT_DRAW_MAIN, NULL);
    lv_obj_t *kcol = ui_box(ringrow);
    lv_obj_set_height(kcol, LV_PCT(100));
    lv_obj_set_flex_grow(kcol, 1);
    lv_obj_set_width(kcol, 1);
    lv_obj_set_flex_flow(kcol, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_flex_align(kcol, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    {
        lv_obj_t *k;
        const lv_font_t *kf = g_compact ? F.small : F.body;
        k = kv(kcol, kf, &M.ring_lbl); ui_set_text(k, ui_up(g_compact ? "Hits" : "Hits taken"));
        k = kv(kcol, kf, &M.kd); ui_set_text(k, ui_up(g_compact ? "K / D" : "Kills / deaths"));
    }
    if (!g_compact) {
        M.timeline = ui_box(hp);
        lv_obj_set_size(M.timeline, LV_PCT(100), 46);
        lv_obj_add_event_cb(M.timeline, timeline_draw_cb, LV_EVENT_DRAW_MAIN, NULL);
    }
    lv_obj_t *lp = panel(right, "combat log", 3, true);
    for (int i = 0; i < (g_compact ? 4 : 6); i++) M.log[i] = line_label(lp, F.small, T->text, "");
    // The ring takes the height its row has.
    lv_obj_update_layout(s_content);
    int rs = lv_obj_get_content_height(ringrow);
    int rw = lv_obj_get_content_width(ringrow) / 2;
    if (rs > rw) rs = rw;
    if (rs > 120) rs = 120;
    if (rs < 30) rs = 30;
    lv_obj_set_size(M.ring, rs, rs);
    // The target hologram takes the height of its row; log lines that don't fit are left out.
    int hs = lv_obj_get_content_height(mid);
    int hw = lv_obj_get_content_width(mid) * 45 / 100;
    if (hs > hw) hs = hw;
    if (hs > 190) hs = 190;
    if (hs < 30) hs = 30;
    lv_obj_set_size(M.t_holo, hs, hs);
    hide_overflow(lp);
    hide_overflow(nums);

    ui_action_btn(s_rail, "Cycle target", "v_target_cycle_hostile_fwd", NULL, BTN_TAP);
    ui_action_btn(s_rail, "Decoy", "v_weapon_countermeasure_decoy_launch", NULL, BTN_TAP);
    ui_action_btn(s_rail, "Noise", "v_weapon_countermeasure_noise_launch", NULL, BTN_TAP);
}

static float subsys(const char *s, const char *name) {
    if (!s) return -1;
    const char *p = strstr(s, name);
    if (!p) return -1;
    p = strchr(p, ':');
    return p ? (float)atof(p + 1) : -1;
}

// Sets a readout, or on the small screen the value label of a name/value row.
static void val_set(lv_obj_t *o, const char *text, int sev) {
    if (!o) return;
    if (lv_obj_check_type(o, &lv_label_class)) {
        ui_set_text(o, text);
        ui_set_color(o, sev == SEV_CAUTION ? T->caution : sev == SEV_WARNING ? T->warning : T->text);
    } else {
        ui_readout_set(o, text, sev);
    }
}

static void update_cmbt(void) {
    bool tgt = vmfd_b(VF_TGT_PRESENT);
    show(M.t_none, !tgt);
    show(M.t_body, tgt);
    if (M.t_note) show(M.t_note, vmfd_i(VF_TGT_SOURCE, 0) == 0);
    if (!tgt) update_threats();
    char b[48];
    if (tgt) {
        // The name the game shows, and the ship it is when that's a pilot's name: "AEGS_Gladius" ->
        // "Gladius" (the maker is on the chip beside it).
        const char *n = vmfd_get_s(VF_TGT_NAME), *cls = vmfd_get_s(VF_TGT_CLASS);
        char ship[40] = "";
        if (cls && *cls) {
            const char *u = strchr(cls, '_');
            snprintf(ship, sizeof ship, "%s", u && u - cls <= 4 ? u + 1 : cls);
            for (char *q = ship; *q; q++) if (*q == '_') *q = ' ';
        }
        char nm[80];
        if (n && *ship && !strstr(n, ship)) snprintf(nm, sizeof nm, "%s, %s", n, ship);
        else snprintf(nm, sizeof nm, "%s", n ? n : (*ship ? ship : "--"));
        ui_set_text(M.t_name, ui_up(nm));
        const char *mk = vmfd_get_s(VF_TGT_MAKER_CODE);
        ui_chip_set(M.t_maker, mk ? mk : "----", SEV_NONE);
        float d = vmfd_f(VF_TGT_DIST, NAN), cl = vmfd_f(VF_TGT_CLOSURE, NAN);
        if (isfinite(d)) ui_fmt_distance(b, sizeof b, d); else snprintf(b, sizeof b, "--");
        val_set(M.t_range, b, d < 800 ? SEV_CAUTION : SEV_NONE);
        if (isfinite(cl)) snprintf(b, sizeof b, "%+.0f m/s", cl); else snprintf(b, sizeof b, "--");
        val_set(M.t_close, b, cl > 150 ? SEV_CAUTION : SEV_NONE);
        float asp = vmfd_f(VF_TGT_ASPECT, NAN);
        const char *what = !isfinite(asp) ? "--" : fabsf(asp) < 30 ? "head on" : fabsf(asp) > 150 ? "tail" : asp < 0 ? "left side" : "right side";
        if (isfinite(asp)) snprintf(b, sizeof b, "%s %.0f%s", what, fabsf(asp), "\xC2\xB0"); else snprintf(b, sizeof b, "--");
        val_set(M.t_aspect, b, SEV_NONE);
        float hu = vmfd_f(VF_TGT_HULL, -1);
        if (hu >= 0) {
            snprintf(b, sizeof b, "%.0f%%", hu * 100);
            ui_barrow_set(M.t_hull, hu, b, hu < 0.25f ? SEV_GOOD : hu < 0.5f ? SEV_CAUTION : SEV_NONE);
        }
        const char *ss = vmfd_get_s(VF_TGT_SUBSYS);
        for (int i = 0; i < 6; i++) {
            float v = subsys(ss, SUB_NAMES[i]);
            if (v < 0) { ui_chip_set(M.t_sub[i], SUB_NAMES[i], SEV_NONE); continue; }
            snprintf(b, sizeof b, "%s %.0f", SUB_NAMES[i], v * 100);
            ui_chip_set(M.t_sub[i], b, v < 0.25f ? SEV_WARNING : v < 0.6f ? SEV_CAUTION : SEV_OK);
        }
        // Keep the hologram within its row (the row settles after the first layout).
        lv_obj_t *mid = lv_obj_get_parent(M.t_holo);
        int room = lv_obj_get_content_height(mid), cur = lv_obj_get_height(M.t_holo);
        int wroom = lv_obj_get_content_width(mid) * 45 / 100;
        if (room > wroom) room = wroom;
        if (room > 190) room = 190;
        if (room >= 30 && room != cur) lv_obj_set_size(M.t_holo, room, room);
        ui_holo_update(M.t_holo);
    }
    lv_obj_invalidate(M.ring);
    snprintf(b, sizeof b, "%d", (int)vmfd_i(VF_HIT_SEQ, 0));
    val_set(M.ring_lbl, b, SEV_NONE);
    snprintf(b, sizeof b, "%d / %d", (int)vmfd_i(VF_KILLS, 0), (int)vmfd_i(VF_DEATHS, 0));
    val_set(M.kd, b, SEV_NONE);
    if (M.timeline && M.tl_gen != s_h_gen) {
        M.tl_gen = s_h_gen;
        lv_obj_invalidate(M.timeline);
    }
    for (int i = 0; i < 8 && M.log[i]; i++) {
        char f[FMAX][FLEN];
        int n = split(vmfd_get_s((uint16_t)(VF_CLOG0 + i)), f);
        if (n < 3) { ui_set_text(M.log[i], ""); continue; }
        char line[120];
        snprintf(line, sizeof line, "%s  %s", f[0], f[2]);
        ui_set_text(M.log[i], line);
        char k = f[1][0];
        ui_set_color(M.log[i], k == 'K' || k == 'V' ? T->ok : k == 'D' || k == 'M' ? T->warning : k == 'H' || k == 'E' ? T->caution : T->text);
    }
}

// ---- Mission ----------------------------------------------------------------------------------------------

static void map_cb(lv_event_t *e) {
    (void)e;
    ui_show_page_later(PG_MAP);
}

// ---- Resources here: what can be harvested on this body, from the game's data -----------------------

static const char *const RES_HEADS[4] = {"By ship", "By ground vehicle", "By hand", "Plants and more"};

// One kind's whole list: its two fields joined. False when there's none.
static bool res_text(int i, char *out, size_t n, bool *salvage) {
    const char *a = vmfd_get_s((uint16_t)(VF_RES_SHIP + i));
    const char *b = vmfd_get_s((uint16_t)(VF_RES_SHIP2 + i));
    if (!a || !*a) return false;
    *salvage = i == 3 && a[0] == '!';
    snprintf(out, n, "%s%s", *salvage ? a + 1 : a, b ? b : "");
    return true;
}

// The big view: a heading and the full list for each kind (the RES page, and MSN with no contract).
static void res_block(lv_obj_t *parent) {
    M.r_box = ui_box(parent);
    lv_obj_set_size(M.r_box, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(M.r_box, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(M.r_box, g_compact ? 2 : 4, 0);
    M.r_where = wrap_label(M.r_box, g_compact ? F.body : F.value, T->text, "");
    // What's on your gathering list here, and where to go for the rest of it.
    M.r_ghead = line_label(M.r_box, F.label, T->accent, "");
    M.r_gath = wrap_label(M.r_box, F.body, T->text, "");
    for (int i = 0; i < 4; i++) {
        M.r_head[i] = line_label(M.r_box, F.label, T->accent, ui_up(RES_HEADS[i]));
        M.r_list[i] = wrap_label(M.r_box, F.body, T->text, "");
    }
    // The loot at the place you're at (its crates, lockers and racks), from the game's data.
    M.r_lhead = line_label(M.r_box, F.label, T->accent, ui_up("Loot here"));
    M.r_loot = wrap_label(M.r_box, F.body, T->text, "");
    M.r_none = wrap_label(M.r_box, F.body, T->dim, "Nothing known to harvest here.");
}

static bool res_block_update(void) {
    if (!M.r_box) return false;
    const char *body = vmfd_get_s(VF_LOC_BODY), *place = vmfd_get_s(VF_LOC_PLACE);
    char b[160];
    snprintf(b, sizeof b, "%s", body && *body ? body : place && *place ? place : "");
    ui_set_text(M.r_where, b);
    show(M.r_where, b[0] != 0);
    {
        char g[340], h[48];
        size_t o = 0;
        int in = 0, all = 0;
        const char *sum = vmfd_get_s(VF_GATH_SUM), *here = vmfd_get_s(VF_GATH_HERE);
        g[0] = 0;
        bool on = sum && sscanf(sum, "%d|%d", &in, &all) == 2 && all > 0;
        if (on && here && *here) o += (size_t)snprintf(g, sizeof g, "Here: %s", here);
        for (int i = 0; on && i < (g_compact ? 2 : 3) && o < sizeof g; i++) {
            const char *p = vmfd_get_s((uint16_t)(VF_GATH_0 + i)), *bar = p ? strchr(p, '|') : NULL;
            if (bar) o += (size_t)snprintf(g + o, sizeof g - o, "%s%.*s: %s", o ? "\n" : "", (int)(bar - p), p, bar + 1);
        }
        if (on && in == all) snprintf(h, sizeof h, "Gathering list: all in");
        else snprintf(h, sizeof h, "Gathering list: %d of %d in", in, all);
        show(M.r_ghead, on);
        show(M.r_gath, on && g[0]);
        if (on) { ui_set_text(M.r_ghead, ui_up(h)); ui_set_text(M.r_gath, g); }
    }
    bool any = false;
    for (int i = 0; i < 4; i++) {
        bool salvage = false;
        bool has = res_text(i, b, sizeof b, &salvage);
        show(M.r_head[i], has);
        show(M.r_list[i], has);
        if (!has) continue;
        any = true;
        ui_set_text(M.r_head[i], ui_up(salvage ? "Salvage" : RES_HEADS[i]));
        ui_set_text(M.r_list[i], b);
    }
    {
        const char *at = vmfd_get_s(VF_RES_LOOT_AT), *a = vmfd_get_s(VF_RES_LOOT), *b2 = vmfd_get_s(VF_RES_LOOT2);
        bool loot = a && *a;
        show(M.r_lhead, loot);
        show(M.r_loot, loot);
        if (loot) {
            char h[96];
            snprintf(h, sizeof h, "Loot at %s", at && *at ? at : "this place");
            ui_set_text(M.r_lhead, ui_up(h));
            snprintf(b, sizeof b, "%s%s", a, b2 ? b2 : "");
            ui_set_text(M.r_loot, b);
            any = true;
        }
    }
    show(M.r_none, !any);
    return any;
}

static void build_res(void) {
    lv_obj_t *cols = columns(s_content, UI_PAD);
    lv_obj_t *p = panel(cols, "resources here", 1, false);
    lv_obj_add_flag(p, LV_OBJ_FLAG_SCROLLABLE | LV_OBJ_FLAG_CLICKABLE);
    lv_obj_set_scroll_dir(p, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(p, LV_SCROLLBAR_MODE_ACTIVE);
    res_block(p);
    ui_action_btn(s_rail, "mobiGlas", "mobiglas", NULL, BTN_TAP);
    ui_action_btn(s_rail, "Star map", "v_starmap", NULL, BTN_TAP);
#ifndef VMFD_LV_BUILTIN_MEM
    ui_nav_btn(s_rail, "Gathering", ui_list_cb, (void *)(intptr_t)LIST_GATHER, false);
    ui_nav_btn(s_rail, "Crafting", ui_list_cb, (void *)(intptr_t)LIST_CRAFT, false);
    ui_nav_btn(s_rail, "Wikelo", ui_list_cb, (void *)(intptr_t)LIST_WIKELO, false);
#endif
}

static void update_res(void) { res_block_update(); }

// The mission page: what the contract asks for, line by line, and where it goes, with the terms
// beside it and the brief below. Small type, so all of it is on one screen. (Where you are is on NAV.)
static void msn_scrolls(lv_obj_t *o) {
    lv_obj_add_flag(o, LV_OBJ_FLAG_SCROLLABLE | LV_OBJ_FLAG_CLICKABLE);
    lv_obj_set_scroll_dir(o, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(o, LV_SCROLLBAR_MODE_ACTIVE);
}

// A small heading with its value beside it on the right.
static lv_obj_t *msn_pair(lv_obj_t *parent, const char *name) {
    lv_obj_t *r = ui_box(parent);
    lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(r, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(r, 6, 0);
    ui_label(r, F.small, T->dim, ui_up(name));
    lv_obj_t *v = ui_label(r, F.small, T->text, "");
    lv_obj_set_flex_grow(v, 1);
    lv_obj_set_width(v, 1);
    lv_label_set_long_mode(v, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(v, LV_TEXT_ALIGN_RIGHT, 0);
    return v;
}
static void msn_pair_set(lv_obj_t *v, const char *text, int sev) {
    if (!v) return;
    show(lv_obj_get_parent(v), text && *text);
    if (!text || !*text) return;
    ui_set_text(v, text);
    ui_set_color(v, sev == SEV_CAUTION ? T->caution : sev == SEV_WARNING ? T->warning : sev == SEV_GOOD ? T->ok : T->text);
}

static void build_msn(void) {
    int gap = UI_PAD;
    lv_obj_t *cols = columns(s_content, gap);
    lv_obj_t *cp = panel(cols, "contract", 2, false);
    M.m_none = wrap_label(cp, F.body, T->dim, "No tracked contract. Track one in your mobiGlas contract manager.");
    // The contract planner, while none is tracked: your contracts, best pay for your time first.
    M.pl_head = line_label(cp, F.label, T->accent, ui_up("Your contracts, best first"));
    for (int i = 0; i < (g_compact ? 2 : 4); i++) {
        M.pl_t[i] = line_label(cp, F.body, T->text, "");
        M.pl_s[i] = line_label(cp, F.small, T->dim, "");
    }
    // It can hold more than a small screen fits (terms, blueprints, what it opens): let it scroll.
    msn_scrolls(cp);
    M.m_body = ui_box(cp);
    lv_obj_set_size(M.m_body, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(M.m_body, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(M.m_body, g_compact ? 1 : 3, 0);
    M.m_title = wrap_label(M.m_body, F.body, T->text, "");
    M.m_giver = wrap_label(M.m_body, F.small, T->accent, "");
    M.m_prog = ui_barrow(M.m_body, "objectives");
    M.m_due = msn_pair(M.m_body, "Time left");
    M.m_age = msn_pair(M.m_body, "Tracked for");
    M.m_diff = msn_pair(M.m_body, "Difficulty");
    M.m_mins = msn_pair(M.m_body, "Usually takes");
    M.m_rep = msn_pair(M.m_body, "Reputation");
    M.m_buy = msn_pair(M.m_body, "Buy-in");
    M.m_paid = msn_pair(M.m_body, "Paid before");
    M.m_law = msn_pair(M.m_body, "Terms");
    // From Game.log: hauling steps done, and the blueprints this contract can give you.
    M.m_haul = msn_pair(M.m_body, "Cargo");
    M.m_opens = wrap_label(M.m_body, F.small, T->dim, "");   // the next contract in its chain
    M.m_bp = wrap_label(M.m_body, F.small, T->dim, "");
    M.m_needs = wrap_label(M.m_body, F.small, T->accent, "");   // a Wikelo trade: what's still to bring

    // No contract tracked: the resources here, in full, in the room the contract would use.
    res_block(cp);
    lv_obj_t *op = panel(cols, "objectives", 3, false);
    M.op = lv_obj_get_parent(op);   // the whole column, heading included
    M.cpw = lv_obj_get_parent(cp);
    lv_obj_set_style_pad_row(op, g_compact ? 2 : 4, 0);
    M.m_obj = wrap_label(op, F.body, T->accent, "");
    // Each thing it asks for: a box (ticked when done), how many, what, and where it's found.
    for (int i = 0; i < 8; i++) {
        lv_obj_t *r = M.m_it[i] = ui_box(op);
        lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(r, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_column(r, g_compact ? 5 : 8, 0);
        lv_obj_t *box = ui_box(r);
        int bs = g_compact ? 9 : 12;
        lv_obj_set_size(box, bs, bs);
        lv_obj_set_style_border_width(box, 2, 0);
        lv_obj_set_style_border_color(box, C(T->accent), 0);
        lv_obj_set_style_radius(box, 2, 0);
        lv_obj_t *n = ui_label(r, F.body, T->accent, "");
        lv_obj_set_style_text_align(n, LV_TEXT_ALIGN_RIGHT, 0);
        lv_obj_t *l = ui_label(r, F.body, T->text, "");
        lv_obj_set_flex_grow(l, 1);
        lv_obj_set_width(l, 1);
        lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
        ui_label(r, F.small, T->dim, "");
        lv_obj_add_flag(r, LV_OBJ_FLAG_HIDDEN);
    }
    M.m_place_row = ui_box(op);
    lv_obj_set_size(M.m_place_row, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(M.m_place_row, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(M.m_place_row, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(M.m_place_row, 6, 0);
    M.m_place = ui_label(M.m_place_row, F.body, T->text, "");
    lv_obj_set_flex_grow(M.m_place, 1);
    lv_obj_set_width(M.m_place, 1);
    lv_label_set_long_mode(M.m_place, LV_LABEL_LONG_WRAP);
    cmd_btn(M.m_place_row, "Map", map_cb, NULL, g_compact ? 56 : 80, g_compact ? 26 : 34);
    M.m_done_h = line_label(op, F.small, T->dim, ui_up("Done"));
    for (int i = 0; i < 4; i++) {
        M.m_prev[i] = line_label(op, F.small, T->dim, "");
        lv_obj_set_style_text_decor(M.m_prev[i], LV_TEXT_DECOR_STRIKETHROUGH, 0);
    }
    // From the game's data: who you'll meet, and the contract's brief (it can be long: scroll).
    M.m_en_h = line_label(op, F.small, T->accent, ui_up("Enemies"));
    for (int i = 0; i < 3; i++) {
        M.m_en[i] = ui_box(op);
        lv_obj_set_size(M.m_en[i], LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(M.m_en[i], LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(M.m_en[i], LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_t *l = ui_label(M.m_en[i], F.small, T->text, "");
        lv_obj_set_flex_grow(l, 1);
        lv_obj_set_width(l, 1);
        one_line(l);
        ui_label(M.m_en[i], F.small, T->text, "");
    }
    M.m_brief_h = line_label(op, F.small, T->accent, ui_up("Brief"));
    M.m_brief = wrap_label(op, F.small, T->dim, "");
    lv_obj_set_flex_align(op, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    msn_scrolls(op);
    ui_action_btn(s_rail, "mobiGlas", "mobiglas", NULL, BTN_TAP);
    ui_action_btn(s_rail, "Star map", "v_starmap", NULL, BTN_TAP);
}

static bool s_pl_any;
static void update_msn(void) {
    {
        // Planner rows: "title|pay|minutes|per min|blueprint %|note".
        bool tracked = vmfd_b(VF_HAS_CONTRACT);
        bool any = false;
        for (int i = 0; i < 4 && M.pl_t[i]; i++) {
            char f[FMAX][FLEN];
            int k = tracked ? 0 : split(vmfd_get_s((uint16_t)(VF_CON0 + i)), f);
            show(M.pl_t[i], k >= 1);
            show(M.pl_s[i], k >= 1);
            if (k < 1) continue;
            any = true;
            ui_set_text(M.pl_t[i], f[0]);
            char sub[160] = "", t[32];
            size_t n = 0;
            if (k > 1 && f[1][0]) { price(t, sizeof t, f[1]); n += snprintf(sub + n, sizeof sub - n, "~%s", t); }
            if (k > 2 && f[2][0] && n < sizeof sub) n += snprintf(sub + n, sizeof sub - n, "%s%s min", n ? ", " : "", f[2]);
            if (k > 3 && f[3][0] && n < sizeof sub) { price(t, sizeof t, f[3]); n += snprintf(sub + n, sizeof sub - n, "%s%s/min", n ? ", " : "", t); }
            if (k > 4 && f[4][0] && n < sizeof sub) n += snprintf(sub + n, sizeof sub - n, "%sBP %s%%", n ? ", " : "", f[4]);
            if (k > 5 && f[5][0] && n < sizeof sub) snprintf(sub + n, sizeof sub - n, "%s%s", n ? ", " : "", f[5]);
            ui_set_text(M.pl_s[i], sub);
            ui_set_color(M.pl_t[i], i == 0 ? T->text : T->dim);
        }
        show(M.pl_head, any);
        s_pl_any = any;
    }

    bool has = vmfd_b(VF_HAS_CONTRACT);
    {
        // The tracked contract's enemies ("label|count") and brief, from the game's data.
        bool anyen = false;
        for (int i = 0; i < 3 && M.m_en[i]; i++) {
            const char *e = has ? vmfd_get_s((uint16_t)(VF_CONTRACT_ENEMY0 + i)) : NULL;
            show(M.m_en[i], e && *e);
            if (!e || !*e) continue;
            anyen = true;
            char lab[72];
            snprintf(lab, sizeof lab, "%s", e);
            char *bar = strrchr(lab, '|');
            const char *cnt = "";
            if (bar) { *bar = 0; cnt = bar + 1; }
            ui_set_text(lv_obj_get_child(M.m_en[i], 0), lab);
            ui_set_text(lv_obj_get_child(M.m_en[i], 1), cnt);
        }
        show(M.m_en_h, anyen);
        char brief[800] = "";
        size_t bn = 0;
        for (int i = 0; i < 12 && has; i++) {
            const char *p = vmfd_get_s((uint16_t)(i < 4 ? VF_CONTRACT_BRIEF0 + i : VF_CONTRACT_BRIEF4 + i - 4));
            if (p && *p && bn < sizeof brief) bn += snprintf(brief + bn, sizeof brief - bn, "%s%s", bn ? " " : "", p);
        }
        if (M.m_brief) {
            ui_set_text(M.m_brief, brief);
            show(M.m_brief, bn > 0);
            show(M.m_brief_h, bn > 0);
        }
    }
    // No contract and no planner: the resources take the contract's and objective's room.
    bool idle = !has && !s_pl_any;
    show(M.r_box, idle);
    show(M.op, !idle);
    if (M.cpw) lv_obj_set_flex_grow(M.cpw, idle ? 1 : 2);
    if (idle) res_block_update();
    show(M.m_none, idle);
    show(M.m_body, has);
    char b[64];
    const char *t = vmfd_get_s(VF_CONTRACT_TITLE);
    ui_set_text(M.m_title, has && t ? t : "");
    const char *g = vmfd_get_s(VF_CONTRACT_GIVER);
    {
        // The giver, then what the game's data says of it: "stars|buy-in|minutes|rep|illegal|
        // shareable|paid before". A line each, only the ones it has.
        ui_set_text(M.m_giver, has && g ? g : "");
        show(M.m_giver, has && g && *g);
        char d[FMAX][FLEN], v[40];
        int nf = has ? split(vmfd_get_s(VF_CONTRACT_INFO), d) : 0;
        for (int i = nf; i < 7; i++) d[i][0] = 0;
        v[0] = 0; if (atoi(d[0]) > 0) snprintf(v, sizeof v, "%d of 5", atoi(d[0]));
        msn_pair_set(M.m_diff, v, atoi(d[0]) >= 4 ? SEV_CAUTION : SEV_NONE);
        v[0] = 0; if (atoi(d[2]) > 0) snprintf(v, sizeof v, g_compact ? "~%d min" : "about %d min", atoi(d[2]));
        msn_pair_set(M.m_mins, v, SEV_NONE);
        v[0] = 0; if (atoi(d[3])) snprintf(v, sizeof v, "%+d", atoi(d[3]));
        msn_pair_set(M.m_rep, v, SEV_NONE);
        v[0] = 0; if (atol(d[1]) > 0) { ui_fmt_thousands(v, sizeof v - 6, atol(d[1])); strcat(v, " aUEC"); }
        msn_pair_set(M.m_buy, v, SEV_NONE);
        v[0] = 0; if (atol(d[6]) > 0) { ui_fmt_thousands(v, sizeof v - 6, atol(d[6])); strcat(v, " aUEC"); }
        msn_pair_set(M.m_paid, v, SEV_NONE);
        snprintf(v, sizeof v, "%s%s%s", atoi(d[4]) ? "ILLEGAL" : "", atoi(d[4]) && atoi(d[5]) ? ", " : "", atoi(d[5]) ? "shareable" : "");
        msn_pair_set(M.m_law, v, atoi(d[4]) ? SEV_WARNING : SEV_NONE);
        if (M.m_opens) {
            const char *op = has ? vmfd_get_s(VF_CONTRACT_OPENS) : NULL;
            char ob[96];
            snprintf(ob, sizeof ob, "Opens up: %s", op ? op : "");
            ui_set_text(M.m_opens, ob);
            show(M.m_opens, op && *op);
        }
    }
    int done = vmfd_i(VF_OBJ_DONE, 0), total = vmfd_i(VF_OBJ_TOTAL, 0);
    snprintf(b, sizeof b, "%d / %d", done, total);
    ui_barrow_set(M.m_prog, total > 0 ? (float)done / total : 0, b, SEV_NONE);
    int64_t now = 0, ends = 0, since = 0;
    vmfd_get_l(VF_GAME_TIME_MS, &now);
    if (vmfd_get_l(VF_CONTRACT_ENDS_MS, &ends) && now) {
        float left = (float)(ends - now) / 1000.0f;
        ui_fmt_duration(b, sizeof b, left > 0 ? left : 0);
        msn_pair_set(M.m_due, b, left < 300 ? SEV_WARNING : left < 900 ? SEV_CAUTION : SEV_NONE);
    } else {
        msn_pair_set(M.m_due, "no limit", SEV_NONE);
    }
    if (vmfd_get_l(VF_CONTRACT_SINCE_MS, &since) && now) {
        ui_fmt_duration(b, sizeof b, (float)(now - since) / 1000.0f);
        msn_pair_set(M.m_age, b, SEV_NONE);
    }
    const char *o = vmfd_get_s(VF_CONTRACT_OBJECTIVE);
    ui_set_text(M.m_obj, has ? (o && *o ? o : "No objective shown") : "");
    // What it asks for: "o|3x|Pouchweed|microTech".
    bool items = false;
    int nw = 0;
    char f[FMAX][FLEN];
    for (int i = 0; i < 8; i++) {
        const char *it = has ? vmfd_get_s((uint16_t)(VF_OBJ_ITEM0 + i)) : NULL;
        int k = it && *it ? split(it, f) : 0;
        show(M.m_it[i], k >= 3);
        if (k < 3) continue;
        items = true;
        bool ok = f[0][0] == 'x';
        lv_obj_t *r = M.m_it[i], *box = lv_obj_get_child(r, 0), *n = lv_obj_get_child(r, 1), *l = lv_obj_get_child(r, 2), *w = lv_obj_get_child(r, 3);
        lv_obj_set_style_bg_opa(box, ok ? LV_OPA_COVER : LV_OPA_TRANSP, 0);
        lv_obj_set_style_bg_color(box, C(T->ok), 0);
        lv_obj_set_style_border_color(box, C(ok ? T->ok : T->accent), 0);
        ui_set_text(n, f[1]);
        show(n, f[1][0] != 0);
        ui_set_color(n, ok ? T->dim : T->accent);
        ui_set_text(l, f[2]);
        ui_set_color(l, ok ? T->dim : T->text);
        lv_obj_set_style_text_decor(l, ok ? LV_TEXT_DECOR_STRIKETHROUGH : LV_TEXT_DECOR_NONE, 0);
        char on[FLEN + 8];
        snprintf(on, sizeof on, "on %s", k > 3 ? f[3] : "");
        ui_set_text(w, k > 3 && f[3][0] ? on : "");
        lv_point_t sz;
        lv_text_get_size(&sz, f[1], F.body, 0, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
        if (sz.x > nw) nw = sz.x;
    }
    // The counts line up.
    for (int i = 0; i < 8; i++) if (nw > 0) lv_obj_set_width(lv_obj_get_child(M.m_it[i], 1), nw + 2);
    const char *pl = vmfd_get_s(VF_MSN_PLACE);
    bool place = has && pl && *pl;
    show(M.m_place_row, place);
    if (place) {
        char pb[96];
        snprintf(pb, sizeof pb, "%s %s%s", LV_SYMBOL_GPS, items ? "Deliver to " : "", pl);
        ui_set_text(M.m_place, pb);
    }
    show(M.m_done_h, has && vmfd_get_s(VF_OBJ_PREV0) && *vmfd_get_s(VF_OBJ_PREV0));
    for (int i = 0; i < 4; i++) {
        const char *p = vmfd_get_s((uint16_t)(VF_OBJ_PREV0 + i));
        ui_set_text(M.m_prev[i], has && p ? p : "");
        show(M.m_prev[i], has && p && *p);   // empty lines would push the enemies and brief down
    }
    // Hauling: "pickups done|pickups|drop-offs done|drop-offs".
    const char *h = vmfd_get_s(VF_HAUL);
    int pd, pt, dd, dt;
    bool haul = has && h && sscanf(h, "%d|%d|%d|%d", &pd, &pt, &dd, &dt) == 4;
    if (!haul) msn_pair_set(M.m_haul, NULL, SEV_NONE);
    if (haul) {
        snprintf(b, sizeof b, "picked up %d/%d  delivered %d/%d", pd, pt, dd, dt);
        msn_pair_set(M.m_haul, b, pd + dd == pt + dt ? SEV_GOOD : SEV_NONE);
    }
    // Blueprints: "missing|total|chance %|names".
    const char *bp = vmfd_get_s(VF_BP_CONTRACT);
    int miss, tot, pct;
    char names[64] = "";
    char line[160];
    if (has && bp && sscanf(bp, "%d|%d|%d|%63[^\n]", &miss, &tot, &pct, names) >= 3) {
        if (miss > 0) snprintf(line, sizeof line, "Blueprints: %d of %d not yours yet, %d%% chance%s%s", miss, tot, pct, names[0] ? ": " : "", names);
        else snprintf(line, sizeof line, "Blueprints: you have all %d it gives", tot);
    } else {
        int owned = vmfd_i(VF_BP_OWNED, 0);
        if (owned > 0) snprintf(line, sizeof line, "Blueprints owned: %d", owned); else line[0] = 0;
    }
    ui_set_text(M.m_bp, line);
    const char *nd = vmfd_get_s(VF_CONTRACT_NEEDS);
    show(M.m_needs, has && nd && *nd);
    if (has && nd && *nd) {
        bool all = !strcmp(nd, "All gathered");
        snprintf(line, sizeof line, all ? "Wikelo: everything gathered" : "Still to bring: %s", nd);
        ui_set_text(M.m_needs, line);
        ui_set_color(M.m_needs, all ? T->ok : T->accent);
    }
}

// ---- Trade ---------------------------------------------------------------------------------------------------

static void refresh_cb(lv_event_t *e) {
    (void)e;
    vmfd_send_trade_refresh();
    ui_toast("Fetching prices", SEV_NONE);
}

// Every commodity a terminal trades, up to ninety: only the rows in view exist (a board has little
// memory to spare), and a finger moves the list through them, a flick carrying it on.
static const int TR_COLS[5] = {7, 3, 4, 3, 3};
static const char *trade_row_field(int i) {
    return vmfd_get_s((uint16_t)(i < 8 ? VF_TRADE0 + i : i < 14 ? VF_TRADE8 + (i - 8) : VF_TRADE14 + (i - 14)));
}

static int16_t s_tr_top, s_tr_n, s_tr_fit, s_tr_dy, s_tr_v;
static uint8_t s_tr_tab;   // 0 runs from here, 1 in the system, 2 what's in your hold, 3 your money
static void update_trade(void);
static void tr_move(int d) {
    int last = s_tr_n > s_tr_fit ? s_tr_n - s_tr_fit : 0, t = s_tr_top + d;
    t = t < 0 ? 0 : t > last ? last : t;
    if (t == s_tr_top) return;
    s_tr_top = (int16_t)t;
    update_trade();
    lv_obj_invalidate(M.tr_list);
}
static void tr_drag_cb(lv_event_t *e) {
    lv_event_code_t c = lv_event_get_code(e);
    if (c == LV_EVENT_PRESSED) { s_tr_dy = s_tr_v = 0; return; }
    if (!M.tr_rows[0][0]) return;
    int h = lv_obj_get_height(lv_obj_get_parent(M.tr_rows[0][0])) + lv_obj_get_style_pad_row(M.tr_list, 0);
    if (h < 6) return;
    if (c == LV_EVENT_PRESSING) {
        lv_point_t v;
        lv_indev_get_vect(lv_indev_active(), &v);
        s_tr_dy += v.y;
        s_tr_v = (int16_t)((s_tr_v + v.y) / 2);
        int n = s_tr_dy / h;
        if (!n) return;
        s_tr_dy -= n * h;
        tr_move(-n);
    } else if (LV_ABS(s_tr_v) > h / 4) {
        tr_move(-s_tr_v * 6 / h);
    }
}
// Where in the list the rows in view are, at its right edge.
static void tr_bar_cb(lv_event_t *e) {
    if (s_tr_n <= s_tr_fit || s_tr_fit < 1) return;
    lv_area_t o;
    lv_obj_get_coords(lv_event_get_target(e), &o);
    int H = lv_area_get_height(&o), h = H * s_tr_fit / s_tr_n;
    if (h < 14) h = 14;
    lv_draw_rect_dsc_t d;
    lv_draw_rect_dsc_init(&d);
    d.bg_color = C(T->accent);
    d.radius = 2;
    lv_area_t b = {o.x2 - 3, o.y1 + (H - h) * s_tr_top / (s_tr_n - s_tr_fit), o.x2, 0};
    b.y2 = b.y1 + h - 1;
    lv_draw_rect(lv_event_get_layer(e), &d, &b);
}

static void price(char *out, size_t n, const char *v) {
    long x = atol(v);
    if (x <= 0) { snprintf(out, n, "-"); return; }
    ui_fmt_thousands(out, n, x);
}

static lv_obj_t *grid_row(lv_obj_t *parent, int ncols, const int *pct, lv_obj_t **cells, uint32_t col) {
    lv_obj_t *r = ui_box(parent);
    lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(r, 4, 0);
    for (int c = 0; c < ncols; c++) {
        lv_obj_t *l = ui_label(r, F.small, col, "");
        lv_obj_set_flex_grow(l, pct[c]);
        lv_obj_set_width(l, 1);
        one_line(l);
        if (c > 0) lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_RIGHT, 0);
        if (cells) cells[c] = l;
    }
    return r;
}

static void wing_op_cb(lv_event_t *e);

// Best runs: from the terminal you're at, or anywhere in the system you're in (the bridge works
// both out). Kept while the panel's on.
static void tr_tab_cb(lv_event_t *e) {
    int t = (int)(intptr_t)lv_event_get_user_data(e);
    // One button where there's no room for them all: on to the next.
    if (M.tr_one) for (int k = 1; k <= 4; k++) if (M.tr_can >> ((t + k) & 3) & 1) { t = (t + k) & 3; break; }
    s_tr_tab = (uint8_t)t;
    update_trade();
}
static void tr_sys_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    const char *on = vmfd_get_s(VF_RUN_STOP);
    char f[FMAX][FLEN];
    // (A run that's done doesn't stand in the way.)
    if (on && split(on, f) >= 5 && f[3][0] != '1') { ui_toast("Stop the run you're on first", SEV_NONE); return; }
    char act[32];
    snprintf(act, sizeof act, "starscreen_run_sys%d", i);
    vmfd_send_action(act, 0);
    ui_toast("Run started: Navigation is set", SEV_OK);
}

static const int TR_COLS3[3] = {8, 3, 4};

// Your hold: what you've taken aboard that the game doesn't tell of, a SCU up or down at a tap (ten
// when held), and where it sells.
static void hold_cb(lv_event_t *e) {
    int v = (int)(intptr_t)lv_event_get_user_data(e);
    char act[40];
    snprintf(act, sizeof act, "starscreen_hold_%s%s%d", lv_event_get_code(e) == LV_EVENT_LONG_PRESSED ? "ten" : "", v & 16 ? "up" : "down", v & 15);
    vmfd_send_action(act, 0);
}
static void hold_go_cb(lv_event_t *e) {
    (void)e;
    vmfd_send_action("starscreen_hold_go", 0);
    ui_toast("Navigation is set", SEV_OK);
}
static void update_hold(void) {
    char f[FMAX][FLEN], b[200], p[24];
    for (int i = 0; i < 8; i++) {
        bool on = split(vmfd_get_s((uint16_t)(VF_HOLD_0 + i)), f) >= 3;
        if (!on) { if (M.hd_row[i][0]) show(lv_obj_get_parent(M.hd_row[i][0]), false); continue; }
        if (!M.hd_row[i][0]) {
            lv_obj_t *r = ui_row(M.tr_holdl, g_compact ? 3 : 5);
            lv_obj_set_width(r, LV_PCT(100));
            lv_obj_set_flex_align(r, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
            M.hd_row[i][0] = ui_label(r, F.small, T->text, "");
            lv_obj_set_flex_grow(M.hd_row[i][0], 1);
            lv_obj_set_width(M.hd_row[i][0], 1);
            one_line(M.hd_row[i][0]);
            M.hd_row[i][1] = ui_label(r, F.small, T->dim, "");
            for (int k = 0; k < 2; k++) {
                if (k) {
                    M.hd_row[i][2] = ui_label(r, F.body, T->text, "");
                    lv_obj_set_width(M.hd_row[i][2], g_compact ? 40 : 58);
                    lv_obj_set_style_text_align(M.hd_row[i][2], LV_TEXT_ALIGN_CENTER, 0);
                }
                lv_obj_t *k1 = ui_nav_btn(r, k ? "+" : "-", hold_cb, (void *)(intptr_t)(i | (k ? 16 : 0)), false);
                lv_obj_remove_event_cb(k1, hold_cb);
                lv_obj_add_event_cb(k1, hold_cb, LV_EVENT_SHORT_CLICKED, (void *)(intptr_t)(i | (k ? 16 : 0)));
                lv_obj_add_event_cb(k1, hold_cb, LV_EVENT_LONG_PRESSED, (void *)(intptr_t)(i | (k ? 16 : 0)));
                lv_obj_set_size(k1, g_compact ? 32 : 44, g_compact ? 26 : 36);
            }
            lv_obj_move_to_index(r, i + 1);
        }
        show(lv_obj_get_parent(M.hd_row[i][0]), true);
        ui_set_text(M.hd_row[i][0], i == 0 ? "RMC" : f[0]);
        bool any = strcmp(f[1], "0") != 0;
        ui_set_color(M.hd_row[i][0], any ? T->text : T->dim);
        ui_set_color(M.hd_row[i][2], any ? T->text : T->dim);
        ui_set_text(M.hd_row[i][2], f[1]);
        long w = atol(f[2]);
        if (any && w > 0) price(p, sizeof p, f[2]); else p[0] = 0;
        ui_set_text(M.hd_row[i][1], p);
        show(M.hd_row[i][1], p[0] != 0);
    }
    int n = split(vmfd_get_s(VF_HOLD_SUM), f);
    bool any = n >= 2 && strcmp(f[0], "0") != 0;
    if (any) { price(p, sizeof p, f[1]); snprintf(b, sizeof b, atol(f[1]) > 0 ? "%s SCU, worth %s" : "%s SCU", f[0], p); }
    else snprintf(b, sizeof b, "Tap + for each SCU you take aboard; hold it for ten.");
    ui_set_text(M.hd_sum, b);
    bool sell = any && split(vmfd_get_s(VF_HOLD_SELL), f) >= 3;
    size_t l = 0;
    b[0] = 0;
    if (sell) {
        price(p, sizeof p, f[1]);
        l = (size_t)snprintf(b, sizeof b, "Sells best at %s: %s%s", f[0], p, f[2][0] == '1' ? "" : " for part of it");
        if (split(vmfd_get_s(VF_HOLD_SPLIT), f) >= 3) { price(p, sizeof p, f[1]); snprintf(b + l, sizeof b - l, "\nOver %s stops: %s (%s)", f[0], p, f[2]); }
    } else if (any) snprintf(b, sizeof b, "Nobody in this system buys it right now.");
    ui_set_text(M.hd_sell, b);
    show(M.hd_sell, b[0] != 0);
    show(M.hd_go, sell);
}

// Your aUEC: what you have, today, the last two weeks and the newest changes.
static void money_bars_cb(lv_event_t *e) {
    const char *d = vmfd_get_s(VF_MONEY_DAYS);
    if (!d) return;
    int n = (int)strlen(d) / 2;
    if (n < 1) return;
    lv_area_t o;
    lv_obj_get_coords(lv_event_get_target(e), &o);
    int w = lv_area_get_width(&o), half = (lv_area_get_height(&o) - 1) / 2, mid = o.y1 + half;
    lv_draw_rect_dsc_t r;
    lv_draw_rect_dsc_init(&r);
    for (int i = 0; i < n; i++) {
        int x1 = o.x1 + i * w / n + 1, x2 = o.x1 + (i + 1) * w / n - 2;
        int in = (d[i * 2] - '0') * (half - 1) / 63, out = (d[i * 2 + 1] - '0') * (half - 1) / 63;
        if (d[i * 2] > '0' && in < 2) in = 2;
        if (d[i * 2 + 1] > '0' && out < 2) out = 2;
        if (in > 0) { r.bg_color = C(T->ok); lv_area_t a = {x1, mid - in, x2, mid - 1}; lv_draw_rect(lv_event_get_layer(e), &r, &a); }
        if (out > 0) { r.bg_color = C(T->warning); lv_area_t a = {x1, mid + 1, x2, mid + out}; lv_draw_rect(lv_event_get_layer(e), &r, &a); }
    }
    r.bg_color = C(T->line);
    lv_area_t a = {o.x1, mid, o.x2, mid};
    lv_draw_rect(lv_event_get_layer(e), &r, &a);
}

static void build_money(lv_obj_t *l) {
    M.mo_bal = line_label(l, F.value, T->text, "");
    M.mo_day = wrap_label(l, F.small, T->dim, "");
    M.mo_bars = lv_obj_create(l);
    lv_obj_remove_style_all(M.mo_bars);
    lv_obj_remove_flag(M.mo_bars, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_set_size(M.mo_bars, LV_PCT(100), g_compact ? 36 : 72);
    lv_obj_add_event_cb(M.mo_bars, money_bars_cb, LV_EVENT_DRAW_MAIN, NULL);
    M.mo_fort = wrap_label(l, F.small, T->dim, "");
}

static void aeuc(char *b, size_t n, const char *v, bool sign) {
    char p[24];
    bool neg = v[0] == '-';
    ui_fmt_thousands(p, sizeof p, atol(neg ? v + 1 : v));
    snprintf(b, n, "%s%s", neg ? "-" : sign ? "+" : "", p);
}

static void update_money(void) {
    char f[FMAX][FLEN], b[120], p[24], q[24];
    if (split(vmfd_get_s(VF_MONEY_SUM), f) >= 5) {
        aeuc(p, sizeof p, f[0], false);
        snprintf(b, sizeof b, "%s aUEC", p);
        ui_set_text(M.mo_bal, b);
        aeuc(p, sizeof p, f[1], false);
        aeuc(q, sizeof q, f[2], false);
        if (atol(f[1]) || atol(f[2])) snprintf(b, sizeof b, "Today: %s in, %s out", p, q);
        else snprintf(b, sizeof b, "Nothing in or out today");
        ui_set_text(M.mo_day, b);
        aeuc(p, sizeof p, f[3], false);
        aeuc(q, sizeof q, f[4], false);
        snprintf(b, sizeof b, "14 days: %s in, %s out", p, q);
        ui_set_text(M.mo_fort, b);
    }
    lv_obj_invalidate(M.mo_bars);
    for (int i = 0; i < 6; i++) {
        bool on = split(vmfd_get_s((uint16_t)(VF_MONEY_0 + i)), f) >= 3;
        if (!on) { if (M.mo_row[i][0]) show(lv_obj_get_parent(M.mo_row[i][0]), false); continue; }
        if (!M.mo_row[i][0]) {
            lv_obj_t *r = ui_row(M.tr_moneyl, g_compact ? 4 : 8);
            lv_obj_set_width(r, LV_PCT(100));
            lv_obj_set_style_pad_top(r, g_compact ? 1 : 3, 0);
            lv_obj_set_style_border_width(r, 1, 0);
            lv_obj_set_style_border_side(r, LV_BORDER_SIDE_TOP, 0);
            lv_obj_set_style_border_color(r, C(T->line), 0);
            for (int c = 0; c < 3; c++) M.mo_row[i][c] = ui_label(r, F.small, c == 2 ? T->dim : T->text, "");
            lv_obj_set_flex_grow(M.mo_row[i][1], 1);
            lv_obj_set_width(M.mo_row[i][1], 1);
            one_line(M.mo_row[i][1]);
        }
        show(lv_obj_get_parent(M.mo_row[i][0]), true);
        aeuc(p, sizeof p, f[0], true);
        ui_set_text(M.mo_row[i][0], p);
        ui_set_color(M.mo_row[i][0], f[0][0] == '-' ? T->warning : T->ok);
        ui_set_text(M.mo_row[i][1], f[1]);
        ui_set_text(M.mo_row[i][2], f[2]);
        show(M.mo_row[i][2], !g_compact);
    }
}

static void update_trade_system(int st) {
    char f[FMAX][FLEN], b[200];
    int n = 0;
    while (n < 8 && split(vmfd_get_s((uint16_t)(VF_SYSR0 + n)), f) >= 6) n++;
    const char *name = vmfd_get_s(VF_SYSR_NAME);
    bool sys = name && *name && (st == 2 || st == 3), only = st != 2, hold = vmfd_get_s(VF_HOLD_SUM) != NULL;
    bool money = vmfd_get_s(VF_MONEY_SUM) != NULL;
    int tab = s_tr_tab == 3 && money ? 3 : s_tr_tab == 2 && hold ? 2 : only ? (sys ? 1 : 2) : sys && s_tr_tab == 1 ? 1 : 0;
    show(M.tr_tabs, (sys && !only) || ((hold || money) && (sys || !only)) || (hold && money));
    M.tr_can = (uint8_t)((only ? 0 : 1) | (sys ? 2 : 0) | (hold ? 4 : 0) | (money ? 8 : 0));
    M.tr_one = !lv_obj_has_flag(M.tr_tabs, LV_OBJ_FLAG_HIDDEN) && lv_obj_get_content_width(M.tr_tabs) > 0 && lv_obj_get_content_width(M.tr_tabs) < __builtin_popcount(M.tr_can) * (g_compact ? 40 : 52);
    for (int i = 0; i < 4; i++) show(M.tr_tab[i], M.tr_one ? i == tab : (M.tr_can >> i & 1) != 0);
    // (A small panel gives the hold all its width: the buttons need it.)
    show(M.tr_here, !only && !(tab >= 2 && g_compact));
    show(M.tr_hb, tab == 0);
    show(M.tr_sysl, tab == 1);
    show(M.tr_holdl, tab == 2);
    show(M.tr_moneyl, tab == 3);
    for (int i = 0; i < 4; i++) {
        lv_obj_t *l = lv_obj_get_child(M.tr_tab[i], 0);
        bool on = i == tab;
        lv_obj_set_style_bg_color(M.tr_tab[i], C(on ? T->accent : T->panel2), 0);
        lv_obj_set_style_bg_opa(M.tr_tab[i], LV_OPA_COVER, 0);
        if (l) lv_obj_set_style_text_color(l, C(on ? T->on_accent : T->text), 0);
    }
    if (tab == 2) update_hold();
    if (tab == 3) update_money();
    if (!sys) return;
    if (!g_compact && lv_obj_get_child(M.tr_tab[1], 0)) {
        char all[48], one[40];
        snprintf(b, sizeof b, "All of %s", name);
        snprintf(all, sizeof all, "%s", ui_up(b));
        snprintf(one, sizeof one, "%s", ui_up(name));
        const char *forms[2] = {all, one};
        text_fit(lv_obj_get_child(M.tr_tab[1], 0), forms, 2);
    }
    if (tab != 1) return;
    if (n) snprintf(b, sizeof b, "Profit, and per hour with getting there. Tap a run to start it.");
    else snprintf(b, sizeof b, vmfd_i(VF_CARGO_SCU, 0) > 0 ? "No run in %s pays with your hold and wallet right now." : "Sit in the ship you're hauling with: its hold isn't known yet.", name);
    ui_set_text(M.tr_sysn, b);
    for (int i = 0; i < 8; i++) {
        bool on = i < n;
        if (!on) { if (M.tr_sys[i][0]) show(lv_obj_get_parent(M.tr_sys[i][0]), false); continue; }
        if (!M.tr_sys[i][0]) {
            lv_obj_t *r = lv_button_create(M.tr_sysl);
            lv_obj_remove_style_all(r);
            lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
            lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
            lv_obj_set_style_pad_column(r, 4, 0);
            lv_obj_set_style_pad_ver(r, g_compact ? 3 : 5, 0);
            lv_obj_set_style_border_width(r, 1, 0);
            lv_obj_set_style_border_side(r, LV_BORDER_SIDE_BOTTOM, 0);
            lv_obj_set_style_border_color(r, C(T->line), 0);
            lv_obj_set_style_bg_color(r, C(T->panel2), LV_STATE_PRESSED);
            lv_obj_set_style_bg_opa(r, LV_OPA_COVER, LV_STATE_PRESSED);
            lv_obj_add_event_cb(r, tr_sys_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
            for (int c = 0; c < 3; c++) {
                lv_obj_t *l = M.tr_sys[i][c] = ui_label(r, F.small, c == 2 ? T->ok : T->text, "");
                lv_obj_set_flex_grow(l, (uint8_t)TR_COLS3[c]);
                lv_obj_set_width(l, 1);
                one_line(l);
                if (c) lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_RIGHT, 0);
                else {
                    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
                    lv_obj_set_height(l, LV_SIZE_CONTENT);
                }
            }
        }
        show(lv_obj_get_parent(M.tr_sys[i][0]), true);
        split(vmfd_get_s((uint16_t)(VF_SYSR0 + i)), f);
        // "From → To|goods|profit|minutes|per hour|SCU"
        char *to = strstr(f[0], "\xE2\x86\x92");
        if (to) { *to = 0; to += 3; while (*to == ' ') to++; }
        for (size_t k = strlen(f[0]); k && f[0][k - 1] == ' '; ) f[0][--k] = 0;
        snprintf(b, sizeof b, "%s %s\n%s\n" LV_SYMBOL_RIGHT " %s, %s min", f[5], f[1], f[0], to ? to : "", f[3]);
        ui_set_text(M.tr_sys[i][0], b);
        for (int c = 0; c < 2; c++) {
            const char *v = f[c ? 4 : 2];
            char full[24], sh[16];
            const char *forms[2] = {full, sh};
            price(full, sizeof full, v);
            snprintf(sh, sizeof sh, atol(v) >= 1000000 ? "%.1fM" : "%.0fk", atol(v) / (atol(v) >= 1000000 ? 1e6 : 1e3));
            text_fit(M.tr_sys[i][1 + c], forms, atol(v) >= 10000 ? 2 : 1);
        }
    }
}

static void build_trade(void) {
    int gap = UI_PAD;
    lv_obj_t *col = ui_box(s_content);
    lv_obj_set_size(col, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(col, gap, 0);
    lv_obj_t *head = ui_box(col);
    lv_obj_set_size(head, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(head, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(head, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(head, ui_narrow() ? 3 : 6, 0);
    M.tr_where = ui_label(head, F.value, T->text, "--");
    lv_obj_set_flex_grow(M.tr_where, 1);
    lv_obj_set_width(M.tr_where, 1);
    one_line(M.tr_where);
    M.tr_cargo = ui_chip(head, "--- SCU");
    M.tr_age = ui_chip(head, "--");
#ifndef VMFD_LV_BUILTIN_MEM
    cmd_btn(head, "My list", ui_list_cb, (void *)(intptr_t)LIST_SHOPPING, ui_narrow() ? 50 : g_compact ? 62 : 84, g_compact ? 26 : 32);
#endif
    cmd_btn(head, LV_SYMBOL_REFRESH, refresh_cb, NULL, ui_narrow() ? 26 : g_compact ? 34 : 44, g_compact ? 26 : 32);
    M.tr_msg = wrap_label(col, F.body, T->dim, "");

    // The trade run you're on: the stop, what to sell and buy there, and your two answers.
    M.tr_run = ui_box(col);
    lv_obj_set_size(M.tr_run, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(M.tr_run, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(M.tr_run, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(M.tr_run, 6, 0);
    {
        lv_obj_t *tx = ui_box(M.tr_run);
        lv_obj_set_height(tx, LV_SIZE_CONTENT);
        lv_obj_set_width(tx, 1);
        lv_obj_set_flex_grow(tx, 1);
        lv_obj_set_flex_flow(tx, LV_FLEX_FLOW_COLUMN);
        lv_obj_set_style_pad_row(tx, 1, 0);
        M.tr_run_t = line_label(tx, F.body, T->accent, "");
        M.tr_run_do = wrap_label(tx, F.small, T->text, "");
        cmd_btn(M.tr_run, g_compact ? "Next" : "Done here", wing_op_cb, (void *)"starscreen_run_done", g_compact ? 54 : 96, g_compact ? 26 : 34);
        cmd_btn(M.tr_run, "Stop", wing_op_cb, (void *)"starscreen_run_stop", g_compact ? 46 : 64, g_compact ? 26 : 34);
    }
    lv_obj_add_flag(M.tr_run, LV_OBJ_FLAG_HIDDEN);

    M.tr_body = ui_box(col);
    lv_obj_set_width(M.tr_body, LV_PCT(100));
    lv_obj_set_flex_grow(M.tr_body, 1);
    lv_obj_set_height(M.tr_body, 1);
    bool slim = ui_narrow();   // what's traded here above the runs, each the full width
    lv_obj_set_flex_flow(M.tr_body, slim ? LV_FLEX_FLOW_COLUMN : LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(M.tr_body, gap, 0);
    if (slim) lv_obj_set_style_pad_row(M.tr_body, gap, 0);
    lv_obj_t *here = panel(M.tr_body, slim ? NULL : "here", 1, slim);
    M.tr_here = lv_obj_get_parent(here);
    // The name gets the room: prices and stock are a few digits.
    // Prices are per SCU; stock is what it sells, wanted what it buys.
    lv_obj_t *hr = M.tr_hh = grid_row(here, 5, TR_COLS, NULL, T->dim);
    static const char *h5[5] = {"Commodity", "Buy", "Sell", "Stock", "Wanted"};   // prices per SCU, stock in SCU
    for (int c = 0; c < 5; c++) ui_set_text(lv_obj_get_child(hr, c), ui_up(h5[c]));
    // Every commodity the terminal trades: the list scrolls, with its bar at the right.
    lv_obj_t *list = ui_box(here);
    lv_obj_set_width(list, LV_PCT(100));
    lv_obj_set_flex_grow(list, 1);
    lv_obj_set_height(list, 1);
    lv_obj_set_flex_flow(list, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(list, lv_obj_get_style_pad_row(here, 0), 0);
    lv_obj_add_flag(list, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_PRESS_LOCK | LV_OBJ_FLAG_USER_1);
    lv_obj_add_event_cb(list, tr_bar_cb, LV_EVENT_DRAW_POST, NULL);
    static const lv_event_code_t ev[] = {LV_EVENT_PRESSED, LV_EVENT_PRESSING, LV_EVENT_RELEASED};
    for (int k = 0; k < 3; k++) lv_obj_add_event_cb(list, tr_drag_cb, ev[k], NULL);
    s_tr_top = 0;
    lv_obj_set_style_pad_right(list, g_compact ? 5 : 8, 0);
    lv_obj_set_style_pad_right(hr, g_compact ? 5 : 8, 0);
    M.tr_list = list;
    grid_row(list, 5, TR_COLS, M.tr_rows[0], T->text);   // (the others when the page has its size)
    lv_obj_t *rp = panel(M.tr_body, slim ? NULL : g_compact ? "runs" : "runs, hold, money", 1, slim);
    M.tr_tabs = ui_row(rp, 4);
    static const char *tabs[4] = {"From here", "System", "Hold", "Money"}, *small[4] = {"Here", "All", "Hold", "Money"};
    for (int i = 0; i < 4; i++) {
        M.tr_tab[i] = ui_nav_btn(M.tr_tabs, g_compact ? small[i] : tabs[i], tr_tab_cb, (void *)(intptr_t)i, false);
        lv_obj_set_width(M.tr_tab[i], 1);
        lv_obj_set_flex_grow(M.tr_tab[i], 1);
        lv_obj_set_height(M.tr_tab[i], g_compact ? 24 : 32);
        lv_obj_t *l = lv_obj_get_child(M.tr_tab[i], 0);
        if (g_compact) lv_obj_set_style_pad_hor(M.tr_tab[i], 0, 0);
        if (l && g_compact) lv_obj_set_style_text_letter_space(l, 0, 0);
        if (l) { lv_obj_set_style_text_font(l, F.small, 0); lv_label_set_long_mode(l, LV_LABEL_LONG_DOT); lv_obj_set_width(l, LV_PCT(100)); lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0); }
    }
    M.tr_sysl = ui_box(rp);
    lv_obj_t *runs = M.tr_hb = ui_box(rp);
    M.tr_holdl = ui_box(rp);
    M.tr_moneyl = ui_box(rp);
    for (int i = 0; i < 4; i++) {
        lv_obj_t *o = i == 3 ? M.tr_moneyl : i == 2 ? M.tr_holdl : i ? runs : M.tr_sysl;
        lv_obj_set_width(o, LV_PCT(100));
        lv_obj_set_height(o, 1);
        lv_obj_set_flex_grow(o, 1);
        lv_obj_set_flex_flow(o, LV_FLEX_FLOW_COLUMN);
        lv_obj_set_style_pad_row(o, lv_obj_get_style_pad_row(rp, 0), 0);
    }
    ui_scrolls(M.tr_sysl);
    lv_obj_set_scroll_dir(M.tr_sysl, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(M.tr_sysl, LV_SCROLLBAR_MODE_AUTO);
    lv_obj_set_style_pad_right(M.tr_sysl, g_compact ? 5 : 8, 0);
    M.tr_sysn = wrap_label(M.tr_sysl, F.small, T->dim, "");
    ui_scrolls(M.tr_holdl);
    lv_obj_set_scroll_dir(M.tr_holdl, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(M.tr_holdl, LV_SCROLLBAR_MODE_AUTO);
    lv_obj_set_style_pad_right(M.tr_holdl, g_compact ? 5 : 8, 0);
    M.hd_sum = wrap_label(M.tr_holdl, F.small, T->text, "");
    M.hd_sell = wrap_label(M.tr_holdl, F.small, T->text, "");
    M.hd_go = ui_nav_btn(M.tr_holdl, "Guide me there", hold_go_cb, NULL, false);
    lv_obj_set_size(M.hd_go, LV_PCT(100), g_compact ? 26 : 36);
    ui_scrolls(M.tr_moneyl);
    lv_obj_set_scroll_dir(M.tr_moneyl, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(M.tr_moneyl, LV_SCROLLBAR_MODE_AUTO);
    lv_obj_set_style_pad_right(M.tr_moneyl, g_compact ? 5 : 8, 0);
    build_money(M.tr_moneyl);
    lv_obj_add_flag(M.tr_moneyl, LV_OBJ_FLAG_HIDDEN);
    lv_obj_add_flag(M.tr_holdl, LV_OBJ_FLAG_HIDDEN);
    lv_obj_add_flag(M.tr_sysl, LV_OBJ_FLAG_HIDDEN);
    static const int pc3[3] = {8, 3, 4};
    lv_obj_t *rh = M.tr_rh = grid_row(runs, 3, pc3, NULL, T->dim);
    static const char *h3[3] = {"Run", "aUEC/SCU", "Full hold"};
    for (int c = 0; c < 3; c++) ui_set_text(lv_obj_get_child(rh, c), ui_up(h3[c]));
    // Each run takes two lines: the commodity, and where to take it underneath.
    for (int i = 0; i < (g_compact ? 2 : 4); i++) {
        lv_obj_t *r = grid_row(runs, 3, pc3, M.tr_routes[i], T->text);
        lv_obj_set_style_pad_bottom(r, g_compact ? 1 : 3, 0);
        // the commodity, where to, and what the figures assume (on two lines where there's room)
        lv_obj_set_height(M.tr_routes[i][0], 4 * lv_font_get_line_height(lv_obj_get_style_text_font(M.tr_routes[i][0], 0)));
    }
    M.tr_chain = wrap_label(runs, F.small, T->dim, "Prices: UEX, reported by players");
    // As many runs as the panel has room for (themes with taller frames fit fewer): first the
    // figures go back to one line, then runs go.
    lv_obj_update_layout(runs);
    if (lv_obj_get_scroll_bottom(runs) > 0)
        for (int i = 0; i < (g_compact ? 2 : 4); i++)
            lv_obj_set_height(M.tr_routes[i][0], 3 * lv_font_get_line_height(lv_obj_get_style_text_font(M.tr_routes[i][0], 0)));
    lv_obj_update_layout(runs);
    for (int i = (g_compact ? 2 : 4) - 1; i > 0 && lv_obj_get_scroll_bottom(runs) > 0; i--) {
        lv_obj_delete(lv_obj_get_parent(M.tr_routes[i][0]));
        for (int c = 0; c < 3; c++) M.tr_routes[i][c] = NULL;
        lv_obj_update_layout(runs);
    }
}

// The trade run: "stop|of|made|over|place", and up to six things to do, "S or B|name|SCU|done|boxes".
static void update_run(void) {
    char f[FMAX][FLEN], b[400], m[24];
    int k = split(vmfd_get_s(VF_RUN_STOP), f);
    show(M.tr_run, k >= 5);
    if (k < 5) return;
    long made = atol(f[2]);
    price(m, sizeof m, f[2][0] == '-' ? f[2] + 1 : f[2]);
    bool over = f[3][0] == '1';
    char won[40] = "";
    if (made) snprintf(won, sizeof won, ", %s%s aUEC", made < 0 ? "-" : "+", m);
    if (over) snprintf(b, sizeof b, "Trade run done%s", won);
    else snprintf(b, sizeof b, "Stop %s of %s: %s%s", f[0], f[1], f[4], won);
    ui_set_text(M.tr_run_t, b);
    size_t l = 0;
    b[0] = 0;
    for (int i = 0; i < 6 && l < sizeof b - 80; i++) {
        if (split(vmfd_get_s((uint16_t)(VF_RUN_DO0 + i)), f) < 4) continue;
        long want = atol(f[2]), got = atol(f[3]);
        bool done = got >= want;
        l += snprintf(b + l, sizeof b - l, "%s%s%s ", l ? "\n" : "", done ? LV_SYMBOL_OK " " : "", f[0][0] == 'S' ? "Sell" : "Buy");
        if (!done && got > 0) l += snprintf(b + l, sizeof b - l, "%ld of %ld %s", got, want, f[1]);
        else l += snprintf(b + l, sizeof b - l, "%ld %s", done ? got : want, f[1]);
        // The boxes to ask for, while there's something left to buy.
        if (!done && f[0][0] == 'B' && f[4][0]) l += snprintf(b + l, sizeof b - l, " (%s)", f[4]);
    }
    ui_set_text(M.tr_run_do, b);
    show(M.tr_run_do, b[0] != 0);
}

static void update_trade(void) {
    update_run();
    int st = vmfd_i(VF_TRADE_STATE, 0);
    const char *msg = NULL;
    switch (st) {
        case 0: msg = "Trade prices are off. Start the bridge with --trade to fetch them from UEX."; break;
        case 1: msg = "Fetching prices..."; break;
        case 3: msg = "No UEX trade terminal found where you are."; break;
        case 4: msg = "Couldn't reach UEX. The bridge will try again when you move."; break;
        default: break;
    }
    ui_set_text(M.tr_msg, msg ? msg : "");
    char anyr[FMAX][FLEN];
    bool sysr = st == 3 && split(vmfd_get_s(VF_SYSR0), anyr) >= 6;   // out in space: the system's runs all the same
    bool hold = st != 1 && vmfd_get_s(VF_HOLD_SUM) != NULL;
    show(M.tr_msg, msg != NULL && !sysr && !(hold && st == 3));
    show(M.tr_body, st == 2 || sysr || hold);
    if (st == 2 || sysr || hold) update_trade_system(st);
    const char *w = vmfd_get_s(VF_TRADE_WHERE);
    ui_set_text(M.tr_where, w && *w ? w : "--");
    char b[176];
    int scu = vmfd_i(VF_CARGO_SCU, -1);
    {
        // Whose hold: "Hull A, 64 SCU", "(last ship)" on foot.
        char hs[FMAX][FLEN];
        int hn = split(vmfd_get_s(VF_TRD_HOLD_SHIP), hs);
        if (scu > 0 && hn >= 2) snprintf(b, sizeof b, "%s, %d SCU%s", hs[0], scu, atoi(hs[1]) ? " (last ship)" : "");
        else if (scu > 0) snprintf(b, sizeof b, "%d SCU", scu);
        else snprintf(b, sizeof b, "No hold known");
    }
    ui_chip_set(M.tr_cargo, b, SEV_NONE);
    int age = vmfd_i(VF_TRADE_AGE_MIN, -1);
    if (age >= 0) { if (age < 120) snprintf(b, sizeof b, "%d min old", age); else snprintf(b, sizeof b, "%d h old", age / 60); }
    else snprintf(b, sizeof b, "--");
    ui_chip_set(M.tr_age, b, age > 720 ? SEV_CAUTION : SEV_NONE);
    if (st != 2) return;
    bool narrow = false;
    {
        lv_obj_t *l = M.tr_rows[0][2];
        lv_point_t sz;
        lv_text_get_size(&sz, "888,888", lv_obj_get_style_text_font(l, 0), lv_obj_get_style_text_letter_space(l, 0), 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
        int w = lv_obj_get_content_width(l);
        narrow = w > 0 && sz.x > w;
    }
    // How many there are, and how many rows the list has room for.
    s_tr_n = 0;
    while (s_tr_n < TRADE_ROWS) {
        const char *t = trade_row_field(s_tr_n);
        if (!t || !*t) break;
        s_tr_n++;
    }
    {
        lv_obj_t *r0 = lv_obj_get_parent(M.tr_rows[0][0]);
        lv_obj_remove_flag(r0, LV_OBJ_FLAG_HIDDEN);
        lv_obj_update_layout(M.tr_list);
        int gap = lv_obj_get_style_pad_row(M.tr_list, 0), h = lv_obj_get_height(r0) + gap, H = lv_obj_get_content_height(M.tr_list) + gap;
        s_tr_fit = (int16_t)(h > 6 && H > h ? H / h : 1);
        if (s_tr_fit > TRADE_SEEN) s_tr_fit = TRADE_SEEN;
        int last = s_tr_n > s_tr_fit ? s_tr_n - s_tr_fit : 0;
        if (s_tr_top > last) s_tr_top = (int16_t)last;
    }
    for (int i = 0; i < TRADE_SEEN; i++) {
        char f[FMAX][FLEN];
        int n = i < s_tr_fit ? split(trade_row_field(s_tr_top + i), f) : 0;
        if (!M.tr_rows[i][0]) {
            if (n < 5) break;
            grid_row(M.tr_list, 5, TR_COLS, M.tr_rows[i], T->text);
        }
        lv_obj_t *row = lv_obj_get_parent(M.tr_rows[i][0]);
        if (n < 5) { for (int c = 0; c < 5; c++) ui_set_text(M.tr_rows[i][c], ""); lv_obj_add_flag(row, LV_OBJ_FLAG_HIDDEN); continue; }
        lv_obj_remove_flag(row, LV_OBJ_FLAG_HIDDEN);
        ui_set_text(M.tr_rows[i][0], f[0]);
        for (int c = 1; c < 3; c++) {
            // Millions as "1.30M"; where the column hasn't room for six figures, thousands as "410k",
            // the whole list alike.
            long v = atol(f[c]);
            if (v >= 1000000) snprintf(b, sizeof b, narrow ? "%.1fM" : "%.2fM", v / 1e6);
            else if (narrow && v >= 10000) snprintf(b, sizeof b, "%.0fk", v / 1e3);
            else price(b, sizeof b, f[c]);
            ui_set_text(M.tr_rows[i][c], b);
        }
        for (int c = 0; c < 2; c++) {
            long v = atol(f[3 + c]);
            if (v > 0) ui_fmt_thousands(b, sizeof b, v); else snprintf(b, sizeof b, "-");
            ui_set_text(M.tr_rows[i][3 + c], b);
        }
        ui_set_color(M.tr_rows[i][1], atol(f[1]) > 0 ? T->accent : T->dim);
        ui_set_color(M.tr_rows[i][2], atol(f[2]) > 0 ? T->ok : T->dim);
    }
    // The trade copilot (runs by profit per hour, with a time for each) when the bridge has it.
    const char *best = vmfd_get_s(VF_TRD_BEST);
    bool co = best && *best;
    // Headings in their long forms where they fit, short ones where they don't.
    if (M.tr_hh) {
        static const char *const f5[5][2] = {{"Commodity", "Item"}, {"Buy", "Buy"}, {"Sell", "Sell"}, {"Stock", "Stk"}, {"Wanted", "Want"}};
        for (int c = 0; c < 5; c++) text_fit(lv_obj_get_child(M.tr_hh, c), f5[c], 2);
    }
    if (M.tr_rh) {
        static const char *const h3[3][2] = {{"Run", "Run"}, {"aUEC/SCU", "/SCU"}, {"Full hold", "Hold"}};
        static const char *const hc[3][2] = {{"Run (time)", "Run"}, {"Profit", "Profit"}, {"Per hour", "/h"}};
        for (int c = 0; c < 3; c++) text_fit(lv_obj_get_child(M.tr_rh, c), co ? hc[c] : h3[c], 2);
    }
    if (M.tr_chain) {
        const char *ch = vmfd_get_s(VF_TRD_CHAIN), *fit = vmfd_get_s(VF_TRD_FIT);
        if (co && ch && *ch) {
            const char *bar = strrchr(ch, '|');
            char ph[24] = "";
            if (bar) price(ph, sizeof ph, bar + 1);
            int wl = bar ? (int)(bar - ch) : (int)strlen(ch);
            snprintf(b, sizeof b, "Round trip: %.*s, %s/h%s%s", wl, ch, ph, fit && *fit ? ". Fits " : "", fit && *fit ? fit : "");
        } else snprintf(b, sizeof b, "Prices: UEX, reported by players");
        ui_set_text(M.tr_chain, b);
        ui_set_color(M.tr_chain, co ? T->text : T->dim);
    }
    for (int i = 0; co && i < 6 && M.tr_routes[i][0]; i++) {
        // "From → To|commodity|profit|minutes|per hour|SCU"
        char f[FMAX][FLEN];
        int n = i < 4 ? split(vmfd_get_s((uint16_t)(VF_TRD_BEST + i)), f) : 0;
        if (n < 5) { for (int c = 0; c < 3; c++) ui_set_text(M.tr_routes[i][c], ""); continue; }
        const char *to = strstr(f[0], "\xE2\x86\x92");
        char run[200], why[96] = "";
        // What the figures assume: "SCU|limit|cost|buy|sell|margin|demand".
        char d[FMAX][FLEN];
        if (split(vmfd_get_s((uint16_t)(VF_TRD_DET0 + i)), d) >= 6) {
            const char *lim = d[1][0] == 'h' ? "hold full" : d[1][0] == 's' ? "all in stock" : d[1][0] == 'd' ? "all they want"
                            : d[1][0] == 'w' ? "what you can afford" : "all on offer";
            char cost[24], mg[24];
            price(cost, sizeof cost, d[2]);
            price(mg, sizeof mg, d[5]);
            if (atol(d[0]) <= 0) snprintf(why, sizeof why, "Costs more than you have");
            else if (g_compact) snprintf(why, sizeof why, "%s SCU, %s", d[0], lim);
            else snprintf(why, sizeof why, "%s SCU, %s, costs %s, +%s/SCU", d[0], lim, cost, mg);
        }
        snprintf(run, sizeof run, "%s\n" LV_SYMBOL_RIGHT " %s, %s min\n%s", f[1], to ? to + 4 : f[0], f[3], why);
        ui_set_text(M.tr_routes[i][0], run);
        price(b, sizeof b, f[2]); ui_set_text(M.tr_routes[i][1], b);
        price(b, sizeof b, f[4]); ui_set_text(M.tr_routes[i][2], b);
        ui_set_color(M.tr_routes[i][2], T->ok);
    }
    for (int i = 0; !co && i < 6 && M.tr_routes[i][0]; i++) {
        char f[FMAX][FLEN];
        int n = split(vmfd_get_s((uint16_t)(VF_ROUTE0 + i)), f);
        if (n < 5) { for (int c = 0; c < 3; c++) ui_set_text(M.tr_routes[i][c], ""); continue; }
        char run[100];
        snprintf(run, sizeof run, "%s\n" LV_SYMBOL_RIGHT " %s", f[0], f[1]);
        ui_set_text(M.tr_routes[i][0], run);
        price(b, sizeof b, f[2]); ui_set_text(M.tr_routes[i][1], b);
        price(b, sizeof b, f[3]); ui_set_text(M.tr_routes[i][2], b);
        ui_set_color(M.tr_routes[i][2], T->ok);
    }
}

// ---- Wing -----------------------------------------------------------------------------------------------------

static void ping_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    vmfd_send_wing_ping(i < 0 ? "" : M.w_names[i]);
    ui_toast(i < 0 ? "Pinged the wing" : "Ping sent", SEV_NONE);
}

static lv_obj_t *mini_bar(lv_obj_t *parent, uint32_t col) {
    lv_obj_t *b = lv_bar_create(parent);
    lv_obj_set_height(b, g_compact ? 4 : 6);
    lv_obj_set_flex_grow(b, 1);
    lv_obj_set_width(b, 1);
    lv_bar_set_range(b, 0, 100);
    lv_obj_set_style_radius(b, 0, 0);
    lv_obj_set_style_radius(b, 0, LV_PART_INDICATOR);
    lv_obj_set_style_bg_color(b, C(T->panel2), 0);
    lv_obj_set_style_bg_opa(b, LV_OPA_COVER, 0);
    lv_obj_set_style_bg_color(b, C(col), LV_PART_INDICATOR);
    return b;
}

static void crew_call_cb(lv_event_t *e) {
    const char *t = lv_event_get_user_data(e);
    vmfd_send_crew(2, t);
    ui_toast("Sent to your crew", SEV_NONE);
}

static void update_crew(void) {
    bool on = vmfd_b(VF_CREW_ON);
    show(M.c_box, on);
    if (!on) return;
    const char *seat = vmfd_get_s(VF_CREW_SEAT);
    char b[128];
    snprintf(b, sizeof b, "%s %s", ui_up("Crew, your seat:"), seat && *seat ? ui_up(seat) : "--");
    ui_set_text(M.c_title, b);
    int64_t gms = 0;
    vmfd_get_l(VF_GAME_TIME_MS, &gms);
    long nowu = (long)(gms / 1000);
    for (int i = 0; i < 4; i++) {
        if (!M.c_rows[i]) continue;
        char f[FMAX][FLEN];
        int k = split(vmfd_get_s((uint16_t)(VF_CREW0 + i)), f);
        if (k < 2) { show(M.c_rows[i], false); continue; }
        long ts = k >= 4 ? atol(f[3]) : 0;
        long ago = nowu > 0 && ts > 0 ? nowu - ts : -1;
        if (k >= 3 && f[2][0] && ago >= 0 && ago < 600) snprintf(b, sizeof b, "%s (%s): %s, %lds ago", f[0], f[1], f[2], ago);
        else if (k >= 3 && f[2][0]) snprintf(b, sizeof b, "%s (%s): %s", f[0], f[1], f[2]);
        else snprintf(b, sizeof b, "%s (%s)", f[0], f[1]);
        ui_set_text(M.c_rows[i], b);
        show(M.c_rows[i], true);
    }
    const char *note = vmfd_get_s(VF_CREW_NOTE);
    ui_set_text(M.c_note, note ? note : "");
    show(M.c_note, note && *note);
}

// Ready, or an objective done: your own answers, sent to your fleet through Starglance.
static void wing_op_cb(lv_event_t *e) {
    vmfd_send_action((const char *)lv_event_get_user_data(e), 0);
}

static void update_op(bool sg) {
    char f[FMAX][FLEN], b[128];
    int k = sg ? split(vmfd_get_s(VF_WING_OP), f) : 0;
    show(M.w_op, k >= 2);
    if (k < 2) return;
    int st = atoi(f[0]);
    snprintf(b, sizeof b, "%s%s%s", f[1], k >= 3 && f[2][0] ? ": " : "", k >= 3 ? f[2] : "");
    ui_set_text(M.w_op_title, b);
    int s = vmfd_i(VF_WING_OP_WHEN, 0);
    char t[24];
    if (s >= 3600) snprintf(t, sizeof t, "%d h %02d min", s / 3600, s / 60 % 60);
    else snprintf(t, sizeof t, "%d min", s / 60);
    if (st == 0) snprintf(b, sizeof b, s > 0 ? "in %s" : "about to start", t);
    else snprintf(b, sizeof b, "%s, %s", st == 1 ? "forming" : "running", t);
    ui_set_text(M.w_op_when, b);
    ui_set_color(M.w_op_when, st == 2 ? T->ok : T->dim);
    const char *todo = vmfd_get_s(VF_WING_OP_TODO);
    const char *bar = todo ? strchr(todo, '|') : NULL;
    int ready = vmfd_i(VF_WING_OP_READY, 0);
    if (ready == 1) snprintf(b, sizeof b, "Ready check: are you ready?");
    else if (bar) snprintf(b, sizeof b, "Next: %s (%.*s)", bar + 1, (int)(bar - todo), todo);
    else snprintf(b, sizeof b, "%s", ready == 2 ? "You're ready." : "");
    ui_set_text(M.w_op_todo, b);
    ui_set_color(M.w_op_todo, ready == 1 ? T->caution : T->text);
    show(M.w_op_todo, b[0] != 0);
    show(M.w_ready, ready == 1);
    show(M.w_done, st > 0 && bar && ready != 1);
}

static void build_wing(void) {
    int gap = UI_PAD;
    ui_content_taller();
    lv_obj_t *col = ui_box(s_content);
    lv_obj_set_size(col, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(col, gap, 0);
    // Crew mode, an operation and six wingmates are more than a small screen holds: the page scrolls.
    ui_scrolls(col);
    lv_obj_set_scroll_dir(col, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(col, LV_SCROLLBAR_MODE_AUTO);
    lv_obj_set_style_pad_right(col, g_compact ? 6 : 10, 0);   // the bar's own room
    lv_obj_t *head = ui_box(col);
    lv_obj_set_size(head, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(head, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(head, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(head, 6, 0);
    M.w_state = ui_label(head, F.value, T->text, "--");
    lv_obj_set_flex_grow(M.w_state, 1);
    lv_obj_set_width(M.w_state, 1);
    one_line(M.w_state);
    M.w_pingall = cmd_btn(head, "Ping all", ping_cb, (void *)(intptr_t)-1, g_compact ? 84 : 110, g_compact ? 26 : 34);
    M.w_msg = wrap_label(col, F.body, T->dim, "");

    // Crew mode: seats, calls and the crew's note; the call buttons send what you press.
    M.c_box = ui_box(col);
    lv_obj_set_size(M.c_box, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(M.c_box, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(M.c_box, 2, 0);
    M.c_title = line_label(M.c_box, F.label, T->accent, "");
    for (int i = 0; i < (g_compact ? 2 : 4); i++) M.c_rows[i] = line_label(M.c_box, F.small, T->text, "");
    M.c_note = wrap_label(M.c_box, F.small, T->caution, "");
    lv_obj_t *calls = ui_box(M.c_box);
    lv_obj_set_size(calls, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(calls, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_column(calls, 4, 0);
    lv_obj_set_style_pad_row(calls, 4, 0);
    static const char *CALLS[4] = {"Shields ready", "Need repairs", "Target down", "On my way"};
    for (int i = 0; i < (g_compact ? 2 : 4); i++) cmd_btn(calls, CALLS[i], crew_call_cb, (void *)CALLS[i], g_compact ? 110 : 140, g_compact ? 26 : 34);
    lv_obj_add_flag(M.c_box, LV_OBJ_FLAG_HIDDEN);

    // Your fleet's operation (Starglance): what it is and when, your team's next objective, and your
    // two answers.
    M.w_op = ui_box(col);
    lv_obj_set_size(M.w_op, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(M.w_op, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(M.w_op, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(M.w_op, 6, 0);
    {
        lv_obj_t *tx = ui_box(M.w_op);
        lv_obj_set_height(tx, LV_SIZE_CONTENT);
        lv_obj_set_width(tx, 1);
        lv_obj_set_flex_grow(tx, 1);
        lv_obj_set_flex_flow(tx, LV_FLEX_FLOW_COLUMN);
        lv_obj_set_style_pad_row(tx, 1, 0);
        lv_obj_t *r = ui_box(tx);
        lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(r, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_column(r, 6, 0);
        M.w_op_title = ui_label(r, F.body, T->accent, "");
        lv_obj_set_width(M.w_op_title, 1);
        lv_obj_set_flex_grow(M.w_op_title, 1);
        one_line(M.w_op_title);
        M.w_op_when = ui_label(r, F.small, T->dim, "");
        lv_obj_set_width(M.w_op_when, LV_SIZE_CONTENT);
        M.w_op_todo = line_label(tx, F.small, T->text, "");
        M.w_ready = cmd_btn(M.w_op, "Ready", wing_op_cb, (void *)"starscreen_wing_ready", g_compact ? 64 : 90, g_compact ? 26 : 34);
        M.w_done = cmd_btn(M.w_op, "Done", wing_op_cb, (void *)"starscreen_wing_done", g_compact ? 64 : 90, g_compact ? 26 : 34);
    }
    lv_obj_add_flag(M.w_op, LV_OBJ_FLAG_HIDDEN);

    lv_obj_t *grid = ui_box(col);
    lv_obj_set_size(grid, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(grid, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_column(grid, gap, 0);
    lv_obj_set_style_pad_row(grid, gap, 0);
    lv_obj_update_layout(s_content);
    int cw = (lv_obj_get_content_width(grid) - gap) / 2;
    for (int i = 0; i < 6; i++) {
        lv_obj_t *card = ui_panel(grid, NULL);
        lv_obj_t *outer = lv_obj_get_parent(card);
        lv_obj_set_size(outer, cw, LV_SIZE_CONTENT);
        lv_obj_set_flex_grow(card, 0);  // as tall as what's in it
        lv_obj_set_height(card, LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(card, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(card, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_column(card, 6, 0);
        M.w_cards[i] = outer;
        lv_obj_t *names = ui_box(card);
        lv_obj_set_height(names, LV_SIZE_CONTENT);
        lv_obj_set_flex_grow(names, 1);
        lv_obj_set_width(names, 1);
        lv_obj_set_flex_flow(names, LV_FLEX_FLOW_COLUMN);
        lv_obj_set_style_pad_row(names, 1, 0);
        lv_obj_t *top = ui_box(names);
        lv_obj_set_size(top, LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(top, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(top, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_column(top, 4, 0);
        M.w_handle[i] = ui_label(top, F.body, T->text, "");
        lv_obj_set_flex_grow(M.w_handle[i], 1);
        lv_obj_set_width(M.w_handle[i], 1);
        one_line(M.w_handle[i]);
        M.w_seen[i] = ui_label(top, F.small, T->dim, "");
        lv_obj_set_width(M.w_seen[i], LV_SIZE_CONTENT);
        M.w_ship[i] = line_label(names, F.small, T->text, "");
        M.w_place[i] = line_label(names, F.small, T->dim, "");
        M.w_more[i] = line_label(names, F.small, T->text, "");
        M.w_bars[i] = ui_box(names);
        lv_obj_set_size(M.w_bars[i], LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(M.w_bars[i], LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(M.w_bars[i], LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_column(M.w_bars[i], 4, 0);
        lv_obj_set_style_pad_top(M.w_bars[i], 2, 0);
        M.w_shd[i] = mini_bar(M.w_bars[i], T->accent);
        M.w_hull[i] = mini_bar(M.w_bars[i], T->ok);
        M.w_bell[i] = cmd_btn(card, LV_SYMBOL_BELL, ping_cb, (void *)(intptr_t)i, g_compact ? 34 : 44, g_compact ? 26 : 32);
    }
    friends_build(col);
    M.w_note = wrap_label(col, F.small, T->dim, "");
    M.w_crew = wrap_label(col, F.body, T->text, "");
}

static void update_wing(void) {
    update_crew();
    friends_update();
    int fr = vmfd_i(VF_FRIENDS_ON, 0);
    int st = vmfd_i(VF_WING_STATE, 0);
    int src = vmfd_i(VF_WING_SRC, 0);
    bool sg = src == 2;
    const char *name = vmfd_get_s(VF_WING_NAME);
    int n = vmfd_i(VF_WING_N, 0);
    char b[176];
    static const char *relay_states[4] = {"off", "connecting", "online", "relay unreachable"};
    static const char *sg_states[4] = {"off", "connecting", "online", "Starglance"};
    if (sg && st == 3) snprintf(b, sizeof b, "%s", ui_up("Starglance"));
    else snprintf(b, sizeof b, "%s  %s  %d", name && *name ? ui_up(name) : ui_up("Wing"), (sg ? sg_states : relay_states)[st & 3], n);
    ui_set_text(M.w_state, b);
    const char *msg = NULL;
    if (st == 0) msg = "Nobody to show yet. In the StarScreen app, Options, Wing: start a group with your friends, or show your Starglance wing.";
    else if (sg && st == 3) msg = name && *name ? name : "Starglance isn't answering.";
    else if (n == 0) msg = sg ? "No one in your wing is online." : fr ? "None of your friends is online." : "No wingmates online.";
    ui_set_text(M.w_msg, msg ? msg : "");
    show(M.w_msg, msg != NULL);
    show(M.w_pingall, !sg && !fr);
    update_op(sg);
    const char *e0 = sg ? vmfd_get_s(VF_WING_EV0) : NULL, *e1 = sg ? vmfd_get_s(VF_WING_EV1) : NULL;
    char ev[140] = "";
    if (e0 && *e0) {
        const char *p0 = strchr(e0, '|'), *p1 = e1 ? strchr(e1, '|') : NULL;
        if (p0) snprintf(ev, sizeof ev, "%.*s  %s", (int)(p0 - e0), e0, p0 + 1);
        size_t l = strlen(ev);
        if (p0 && p1 && !g_compact) snprintf(ev + l, sizeof ev - l, "\n%.*s  %s", (int)(p1 - e1), e1, p1 + 1);
    }
    ui_set_text(M.w_note, ev[0] ? ev : sg ? "From Starglance on this PC: what your wingmates share with your fleet."
                             : fr ? "Your friends get your name, that you're online, and what you share. Nothing from the game."
                             : "Your wing sees your handle and your pings, nothing from the game.");
    {
        // Your party and who's aboard, from the game's own notices (Game.log).
        const char *party = vmfd_get_s(VF_CREW_PARTY), *ab = vmfd_get_s(VF_CREW_ABOARD);
        char c[176] = "";
        size_t n = 0;
        if (party && *party) n += snprintf(c + n, sizeof c - n, "Party: %s", party);
        if (ab && *ab && n < sizeof c) {
            const char *bar = strchr(ab, '|');
            int ship = bar ? (int)(bar - ab) : (int)strlen(ab);
            snprintf(c + n, sizeof c - n, "%sAboard %.*s%s%s", n ? "\n" : "", ship, ab, bar && bar[1] ? ": " : "", bar ? bar + 1 : "");
        }
        ui_set_text(M.w_crew, c);
        show(M.w_crew, c[0] != 0);
    }
    for (int i = 0; i < 6; i++) {
        char f[FMAX][FLEN];
        int k = split(vmfd_get_s((uint16_t)(VF_WING0 + i)), f);
        show(M.w_cards[i], k >= 2);
        if (k < 2) { M.w_names[i][0] = 0; continue; }
        snprintf(M.w_names[i], FLEN, "%s", f[0]);
        ui_set_text(M.w_handle[i], f[0]);
        int age = atoi(f[1]);
        char d[FMAX][FLEN];
        int dk = sg ? split(vmfd_get_s((uint16_t)(VF_WINGB0 + i)), d) : 0;
        show(M.w_bell[i], !sg && !fr);
        show(M.w_ship[i], dk >= 1 && d[0][0]);
        show(M.w_place[i], dk >= 2 && d[1][0]);
        if (dk >= 1) ui_set_text(M.w_ship[i], d[0]);
        if (dk >= 2) {
            if (d[1][0] == '>') snprintf(b, sizeof b, LV_SYMBOL_RIGHT " %s", d[1] + 1);
            else snprintf(b, sizeof b, "%s", d[1]);
            ui_set_text(M.w_place[i], b);
        }
        const char *more = sg ? vmfd_get_s((uint16_t)(VF_WINGC0 + i)) : NULL;
        ui_set_text(M.w_more[i], more ? more : "");
        show(M.w_more[i], more && *more);
        bool has_hull = dk >= 3 && d[2][0], has_shd = dk >= 4 && d[3][0];
        show(M.w_bars[i], has_hull || has_shd);
        if (has_hull) {
            float h = fclamp((float)atof(d[2]), 0, 1);
            lv_bar_set_value(M.w_hull[i], (int)(h * 100), LV_ANIM_OFF);
            lv_obj_set_style_bg_color(M.w_hull[i], C(h < 0.35f ? T->warning : h < 0.7f ? T->caution : T->ok), LV_PART_INDICATOR);
        }
        show(M.w_hull[i], has_hull);
        if (has_shd) lv_bar_set_value(M.w_shd[i], (int)(fclamp((float)atof(d[3]), 0, 1) * 100), LV_ANIM_OFF);
        show(M.w_shd[i], has_shd);
        const char *status = dk >= 5 ? d[4] : "";
        const char *alarm = dk >= 6 ? d[5] : "";
        uint32_t scol = T->ok;
        if (sg && status[0]) {
            snprintf(b, sizeof b, "%s", status);
            if (!strcmp(status, "STALE") || !strcmp(status, "OFF")) scol = T->dim;
            else if (!strcmp(status, "DOWN")) scol = T->warning;
            else if (!strcmp(status, "QT")) scol = T->accent;
        } else if (age < 10) {
            snprintf(b, sizeof b, "%s", sg ? "" : "online");
        } else {
            snprintf(b, sizeof b, "%ds", age);
            scol = T->dim;
        }
        if (sg && age >= 10 && status[0]) snprintf(b + strlen(b), sizeof b - strlen(b), " %ds", age > 999 ? 999 : age);
        ui_set_text(M.w_seen[i], b);
        ui_set_color(M.w_seen[i], scol);
        lv_obj_t *card = lv_obj_get_child(M.w_cards[i], 0);
        uint32_t border = !strcmp(alarm, "major") ? T->warning : !strcmp(alarm, "minor") ? T->caution : T->line;
        if (card) lv_obj_set_style_border_color(card, C(border), 0);
        ui_set_color(M.w_more[i], !strcmp(alarm, "major") ? T->warning : !strcmp(alarm, "minor") ? T->caution : T->text);
        lv_obj_set_style_border_color(M.w_cards[i], C(border), 0);
    }
}

// ---- Flight recorder ----------------------------------------------------------------------------------------

static void rec_cb(lv_event_t *e) {
    int op = (int)(intptr_t)lv_event_get_user_data(e);
    if (op == 1) vmfd_send_recorder(1, (uint8_t)(M.r_selected < 0 ? 0 : M.r_selected), 0);
    else if (op == 2) vmfd_send_recorder(vmfd_i(VF_REC_STATE, 0) == 2 ? 2 : 3, 0, 0);
    else if (op == 0) vmfd_send_recorder(5, 0, 0);
    else vmfd_send_recorder((uint8_t)op, 0, 0);
}

static void flight_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    M.r_selected = i;
    vmfd_send_recorder(7, (uint8_t)i, 0);
    for (int k = 0; k < 6; k++)
        if (M.r_flights[k]) lv_obj_set_style_border_width(M.r_flights[k], k == i ? 2 : 1, 0);
}

static void scrub_cb(lv_event_t *e) {
    lv_indev_t *in = lv_indev_active();
    if (!in) return;
    int st = vmfd_i(VF_REC_STATE, 0);
    float len = vmfd_f(VF_REC_LEN_S, 0);
    if (st < 2 || len <= 0) return;
    lv_point_t p;
    lv_indev_get_point(in, &p);
    lv_area_t a;
    lv_obj_get_content_coords(lv_event_get_target(e), &a);
    float x = fclamp((float)(p.x - a.x1) / (float)lv_area_get_width(&a), 0, 1);
    uint32_t now = vmfd_millis();
    if (lv_event_get_code(e) == LV_EVENT_RELEASED || now - M.r_last_seek > 150) {
        M.r_last_seek = now;
        vmfd_send_recorder(5, 0, x * len);
    }
}

static void bar_draw_cb(lv_event_t *e) {
    lv_obj_t *o = lv_event_get_target(e);
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_content_coords(o, &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a);
    lv_draw_rect_dsc_t r;
    lv_draw_rect_dsc_init(&r);
    r.bg_color = C(T->lamp_off);
    r.border_color = C(T->line);
    r.border_width = 1;
    r.radius = T->radius ? h / 2 : 0;
    lv_draw_rect(layer, &r, &a);
    int st = vmfd_i(VF_REC_STATE, 0);
    float pos = vmfd_f(VF_REC_POS_S, 0), len = vmfd_f(VF_REC_LEN_S, 0);
    float x = st >= 2 && len > 0 ? fclamp(pos / len, 0, 1) : st == 1 ? 1 : 0;
    if (x > 0) {
        lv_area_t f = a;
        f.x2 = a.x1 + (int)(x * (w - 1));
        r.bg_color = C(st == 1 ? T->warning : T->accent);
        r.bg_opa = st == 1 ? LV_OPA_30 : LV_OPA_60;
        r.border_width = 0;
        lv_draw_rect(layer, &r, &f);
    }
    // Event marks.
    const char *marks = vmfd_get_s(VF_REC_MARKS);
    while (marks && *marks) {
        int p = atoi(marks);
        const char *colon = strchr(marks, ':');
        char k = colon ? colon[1] : 'C';
        int mx = a.x1 + p * (w - 1) / 999;
        lv_draw_rect_dsc_t m;
        lv_draw_rect_dsc_init(&m);
        m.bg_color = C(k == 'C' || k == 'D' ? T->warning : k == 'Q' ? T->accent2 : T->ok);
        lv_area_t ma = {mx - 1, a.y1 - 2, mx + 1, a.y2 + 2};
        lv_draw_rect(layer, &m, &ma);
        const char *comma = strchr(marks, ',');
        marks = comma ? comma + 1 : NULL;
    }
}

// The path of the flight shown, from above with north up: what's been flown so far brighter while it
// plays back, dashes over a quantum jump. A tap gives it all the room, or gives it back.
#define PATH_PTS 210
static bool path_pt(int i, int *x, int *y) {
    const char *s = vmfd_get_s((uint16_t)(VF_PATH_0 + i / 21));
    int k = i % 21 * 3;
    if (!s || (int)strlen(s) < k + 3) return false;
    uint32_t v = (uint32_t)(s[k] - '0') | (uint32_t)(s[k + 1] - '0') << 6 | (uint32_t)(s[k + 2] - '0') << 12;
    *x = (int)(v & 511);
    *y = (int)(v >> 9 & 511);
    return *x != 511;
}

static void path_draw_cb(lv_event_t *e) {
    char f[FMAX][FLEN];
    if (split(vmfd_get_s(VF_PATH_INFO), f) < 3) return;
    int n = atoi(f[0]);
    if (n < 2 || n > PATH_PTS) return;
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_coords(lv_event_get_target(e), &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a) - lv_font_get_line_height(F.small) - 2;
    // As big as it goes: a long flight east and west fills the width.
    int lo = 511, hi = 0, l = 511, r = 0, x, y;
    for (int i = 0; i < n; i++) if (path_pt(i, &x, &y)) {
        if (x < l) l = x;
        if (x > r) r = x;
        if (y < lo) lo = y;
        if (y > hi) hi = y;
    }
    if (r < l) return;
    int pad = g_compact ? 5 : 9;
    float kx = (float)(w - 2 * pad) / (float)(r - l > 8 ? r - l : 8), ky = (float)(h - 2 * pad) / (float)(hi - lo > 8 ? hi - lo : 8);
    float k = kx < ky ? kx : ky;
    float cx = (float)(a.x1 + a.x2) / 2, cy = (float)a.y1 + (float)h / 2, mx = (float)(l + r) / 2, my = (float)(lo + hi) / 2;
    int st = vmfd_i(VF_REC_STATE, 0);
    float len = vmfd_f(VF_REC_LEN_S, 0);
    int at = st >= 2 && len > 0 ? (int)(fclamp(vmfd_f(VF_REC_POS_S, 0) / len, 0, 1) * (float)(n - 1) + 0.5f) : -1;
    lv_draw_line_dsc_t d;
    lv_draw_line_dsc_init(&d);
    d.width = g_compact ? 2 : 3;
    d.round_start = d.round_end = 1;
    lv_draw_rect_dsc_t o;
    lv_draw_rect_dsc_init(&o);
    o.radius = LV_RADIUS_CIRCLE;
    int R = g_compact ? 3 : 5;
    bool had = false, gap = false;
    float px = 0, py = 0, nowx = 0, nowy = 0, sx = 0, sy = 0;
    bool started = false, now = false;
    for (int i = 0; i < n; i++) {
        if (!path_pt(i, &x, &y)) { gap = had; continue; }
        float X = cx + ((float)x - mx) * k, Y = cy - ((float)y - my) * k;
        if (!started) { sx = X; sy = Y; started = true; }
        if (had && (X != px || Y != py)) {
            d.color = C(gap ? T->accent2 : at < 0 || i <= at ? T->accent : T->dim);
            d.width = gap ? 1 : g_compact ? 2 : 3;
            // (LVGL dashes only level and upright lines: these are cut by hand.)
            float far = sqrtf((X - px) * (X - px) + (Y - py) * (Y - py));
            int cuts = gap && far > 5 ? (int)(far / 5) | 1 : 1;
            for (int c = 0; c < cuts; c += 2) {
                float t0 = (float)c / (float)cuts, t1 = (float)(c + 1) / (float)cuts;
                d.p1.x = (lv_value_precise_t)(px + (X - px) * t0); d.p1.y = (lv_value_precise_t)(py + (Y - py) * t0);
                d.p2.x = (lv_value_precise_t)(px + (X - px) * t1); d.p2.y = (lv_value_precise_t)(py + (Y - py) * t1);
                lv_draw_line(layer, &d);
            }
        }
        px = X; py = Y;
        had = true; gap = false;
        if (at >= 0 && i <= at) { nowx = X; nowy = Y; now = true; }
    }
    // Where it began, where it ended, and where the playback is.
    for (int i = 0; i < 3; i++) {
        if (i == 2 && !now) break;
        float X = i == 0 ? sx : i == 1 ? px : nowx, Y = i == 0 ? sy : i == 1 ? py : nowy;
        int q = i == 2 ? R + 2 : R;
        o.bg_color = C(i == 0 ? T->ok : i == 1 ? T->caution : T->text);
        lv_area_t c = {(int)X - q, (int)Y - q, (int)X + q, (int)Y + q};
        lv_draw_rect(layer, &o, &c);
    }
    char b[64];
    int jumps = atoi(f[2]);
    // (Legs either side of a jump are set side by side: no one scale fits them.)
    if (jumps > 0) snprintf(b, sizeof b, "%d quantum jump%s", jumps, jumps == 1 ? "" : "s");
    else snprintf(b, sizeof b, "%s km across", f[1]);
    lv_draw_label_dsc_t t;
    lv_draw_label_dsc_init(&t);
    t.font = F.small;
    t.color = C(T->dim);
    t.text = b;
    t.text_local = 1;
    lv_area_t c = {a.x1, a.y2 - lv_font_get_line_height(F.small), a.x2, a.y2};
    lv_draw_label(layer, &t, &c);
}

static void path_fit(void) {
    bool have = vmfd_get_s(VF_PATH_INFO) != NULL;
    if (!have) M.r_big = false;
    show(M.r_path, have);
    for (int i = 0; i < 8; i++) show(lv_obj_get_parent(M.r_dbf[i][0]), !M.r_big);
}
static void path_tap_cb(lv_event_t *e) { (void)e; M.r_big = !M.r_big; path_fit(); }

static void build_log(void) {
    int gap = UI_PAD;
    M.r_selected = -1;
    lv_obj_t *col = ui_box(s_content);
    lv_obj_set_size(col, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(col, gap, 0);
    lv_obj_t *head = ui_box(col);
    lv_obj_set_size(head, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(head, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(head, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(head, 6, 0);
    M.r_state = ui_chip(head, "IDLE");
    M.r_name = ui_label(head, F.body, T->text, "");
    lv_obj_set_flex_grow(M.r_name, 1);
    lv_obj_set_width(M.r_name, 1);
    one_line(M.r_name);
    M.r_time = ui_label(head, F.body, T->dim, "");
    M.r_bar = ui_box(col);
    lv_obj_set_size(M.r_bar, LV_PCT(100), g_compact ? 16 : 22);
    lv_obj_add_flag(M.r_bar, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_remove_flag(M.r_bar, LV_OBJ_FLAG_SCROLL_CHAIN | LV_OBJ_FLAG_GESTURE_BUBBLE);
    lv_obj_add_event_cb(M.r_bar, bar_draw_cb, LV_EVENT_DRAW_MAIN, NULL);
    lv_obj_add_event_cb(M.r_bar, scrub_cb, LV_EVENT_PRESSING, NULL);
    lv_obj_add_event_cb(M.r_bar, scrub_cb, LV_EVENT_RELEASED, NULL);
    lv_obj_t *btns = ui_box(col);
    lv_obj_set_size(btns, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(btns, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(btns, gap, 0);
    int bh = g_compact ? 26 : 34;
    lv_obj_t *b;
    b = cmd_btn(btns, LV_SYMBOL_PREV, rec_cb, (void *)(intptr_t)0, 1, bh); lv_obj_set_flex_grow(b, 1);
    M.r_play = cmd_btn(btns, LV_SYMBOL_PLAY " Play", rec_cb, (void *)(intptr_t)1, 1, bh); lv_obj_set_flex_grow(M.r_play, 2);
    b = cmd_btn(btns, LV_SYMBOL_PAUSE, rec_cb, (void *)(intptr_t)2, 1, bh); lv_obj_set_flex_grow(b, 1);
    b = cmd_btn(btns, "Live", rec_cb, (void *)(intptr_t)4, 1, bh); lv_obj_set_flex_grow(b, 2);
    M.r_rec = cmd_btn(btns, "Rec", rec_cb, (void *)(intptr_t)6, 1, bh); lv_obj_set_flex_grow(M.r_rec, 2);

    lv_obj_t *body = ui_box(col);
    lv_obj_set_width(body, LV_PCT(100));
    lv_obj_set_flex_grow(body, 1);
    lv_obj_set_height(body, 1);
    bool slim = ui_narrow();   // the flights above their figures
    lv_obj_set_flex_flow(body, slim ? LV_FLEX_FLOW_COLUMN : LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(body, gap, 0);
    if (slim) lv_obj_set_style_pad_row(body, gap, 0);
    lv_obj_t *fl = panel(body, slim ? NULL : "flights", 2, slim);
    ui_scrolls(fl);
    lv_obj_set_scrollbar_mode(fl, LV_SCROLLBAR_MODE_OFF);
    for (int i = 0; i < 6; i++) {
        M.r_flights[i] = ui_nav_btn(fl, "", flight_cb, (void *)(intptr_t)i, false);
        lv_obj_set_height(M.r_flights[i], g_compact ? 24 : 30);
        lv_obj_t *l = lv_obj_get_child(M.r_flights[i], 0);
        if (l) { lv_obj_set_width(l, LV_PCT(100)); lv_obj_set_style_text_font(l, F.small, 0); one_line(l); }
    }
    lv_obj_t *db = panel(body, slim ? NULL : "debrief", 3, slim);
    if (slim) lv_obj_set_style_pad_right(db, 6, 0);
    ui_scrolls(db);
    lv_obj_set_scrollbar_mode(db, LV_SCROLLBAR_MODE_AUTO);
    // The flight's path over its figures (on a small screen the figures scroll under it).
    M.r_big = false;
    M.r_dbox = db;
    M.r_path = lv_obj_create(db);
    lv_obj_remove_style_all(M.r_path);
    lv_obj_set_width(M.r_path, LV_PCT(100));
    lv_obj_set_flex_grow(M.r_path, 1);
    lv_obj_set_style_min_height(M.r_path, 70, 0);
    lv_obj_add_flag(M.r_path, LV_OBJ_FLAG_CLICKABLE | LV_OBJ_FLAG_HIDDEN);
    lv_obj_add_event_cb(M.r_path, path_draw_cb, LV_EVENT_DRAW_MAIN, NULL);
    lv_obj_add_event_cb(M.r_path, path_tap_cb, LV_EVENT_CLICKED, NULL);
    for (int i = 0; i < 8; i++) M.r_dbf[i][0] = kv(db, F.small, &M.r_dbf[i][1]);
}

static void update_log(void) {
    int st = vmfd_i(VF_REC_STATE, 0);
    path_fit();
    lv_obj_invalidate(M.r_path);
    static const char *names[4] = {"IDLE", "REC", "PLAYBACK", "PAUSED"};
    static const int sevs[4] = {SEV_NONE, SEV_WARNING, SEV_GOOD, SEV_CAUTION};
    ui_chip_set(M.r_state, names[st & 3], sevs[st & 3]);
    const char *n = vmfd_get_s(VF_REC_NAME);
    ui_set_text(M.r_name, n && *n ? n : (st == 0 ? "Not recording" : ""));
    char b[48], c[24];
    float pos = vmfd_f(VF_REC_POS_S, 0), len = vmfd_f(VF_REC_LEN_S, 0);
    ui_fmt_duration(b, sizeof b, pos);
    if (st >= 2) {
        ui_fmt_duration(c, sizeof c, len);
        strncat(b, " / ", sizeof b - strlen(b) - 1);
        strncat(b, c, sizeof b - strlen(b) - 1);
    }
    ui_set_text(M.r_time, st ? b : "");
    lv_obj_invalidate(M.r_bar);
    for (int i = 0; i < 6; i++) {
        char f[FMAX][FLEN];
        int k = split(vmfd_get_s((uint16_t)(VF_FLIGHT0 + i)), f);
        show(M.r_flights[i], k >= 4);
        if (k < 4) continue;
        char t[176];
        snprintf(t, sizeof t, "%s  %s  %s min", f[2], f[1], f[3]);
        lv_obj_t *l = lv_obj_get_child(M.r_flights[i], 0);
        if (l) ui_set_text(l, t);
    }
    for (int i = 0; i < 8; i++) {
        char f[FMAX][FLEN];
        int k = split(vmfd_get_s((uint16_t)(VF_DBF0 + i)), f);
        ui_set_text(M.r_dbf[i][0], k >= 2 ? f[0] : "");
        ui_set_text(M.r_dbf[i][1], k >= 2 ? f[1] : "");
    }
}

// ---- Radio -------------------------------------------------------------------------------------------------
// The station, the track and its cover (or a record when it has none), and the music's waveform,
// in step with the speakers.

static void rd_disc_cb(lv_event_t *e) {
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_coords(lv_event_get_target_obj(e), &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a), r = (w < h ? w : h) / 2 - 2;
    int cx = (a.x1 + a.x2) / 2, cy = (a.y1 + a.y2) / 2;
    lv_draw_arc_dsc_t d;
    lv_draw_arc_dsc_init(&d);
    d.center.x = cx;
    d.center.y = cy;
    d.start_angle = 0;
    d.end_angle = 360;
    // A record: grooves, a label, and a bright arc that turns while it plays.
    for (int k = r; k > r / 3; k -= (r / 9 > 2 ? r / 9 : 2)) {
        d.radius = (uint16_t)k;
        d.width = 1;
        d.color = C(T->dim);
        d.opa = LV_OPA_50;
        lv_draw_arc(layer, &d);
    }
    d.radius = (uint16_t)(r / 3);
    d.width = (uint16_t)(r / 3);
    d.color = C(T->accent);
    d.opa = LV_OPA_COVER;
    lv_draw_arc(layer, &d);
    uint32_t spin = (vmfd_millis() / 8) % 360;
    d.radius = (uint16_t)(r - 2);
    d.width = 3;
    d.start_angle = (lv_value_precise_t)spin;
    d.end_angle = (lv_value_precise_t)((spin + 40) % 360);
    d.color = C(T->accent2);
    lv_draw_arc(layer, &d);
}

// 64 bands in colour: style 3 the rainbow, each band its own, the lows red and the highs violet;
// style 4 the cover's colours, along the bands and up each bar, so quiet music shows them all too.
static void rd_eq64(lv_layer_t *layer, const lv_area_t *a, bool rainbow) {
    enum { NE = 64 };
    typedef struct { float shown[NE], peak[NE]; uint32_t at[NE], last; } eq_t;
    static eq_t *q;              // (made when it's first shown: the smallest boards have little to spare)
    if (!q && !(q = calloc(1, sizeof *q))) return;
    uint32_t now = vmfd_millis();
    float dt = q->last ? (float)(uint32_t)(now - q->last) / 1000.0f : 0;
    if (dt > 0.2f) dt = 0.2f;
    q->last = now;
    const char *half[2] = {vmfd_get_s(VF_RADIO_EQ), vmfd_get_s(VF_RADIO_EQ_HI)};
    bool on = vmfd_b(VF_RADIO_ON) && half[0] && half[1] && strlen(half[0]) == 32 && strlen(half[1]) == 32;
    float fall = 1 - expf(-dt * 9.0f);
    for (int k = 0; k < NE; k++) {
        float want = on ? (float)((half[k / 32][k % 32] - '0') & 63) / 63.0f : 0;
        if (want > q->shown[k]) q->shown[k] = want;
        else q->shown[k] -= (q->shown[k] - want) * fall + dt * 0.15f;
        if (q->shown[k] < 0) q->shown[k] = 0;
        if (q->shown[k] >= q->peak[k]) { q->peak[k] = q->shown[k]; q->at[k] = now; }
        else if ((uint32_t)(now - q->at[k]) > 600) q->peak[k] -= dt * 0.6f;
        if (q->peak[k] < q->shown[k]) q->peak[k] = q->shown[k];
    }
    int w = lv_area_get_width(a), h = lv_area_get_height(a);
    int gap = w / NE >= 6 ? 2 : w / NE >= 2 ? 1 : 0, bw = (w - gap * (NE - 1)) / NE;
    if (bw < 1) bw = 1;
    int x0 = a->x1 + (w - (bw * NE + gap * (NE - 1))) / 2;
    int segs = h / 6 < 6 ? 6 : h / 6 > 24 ? 24 : h / 6, sh = h / segs, sgap = sh > 3 ? 1 : 0;
    if (sh < 1) return;
    // The cover's colours up the bar; until they're here, the theme's.
    enum { NC = 32 };
    lv_color_t mix[NC];
    #define COVER(k, g) mix[((k) * (NC * 6 / 10) / (NE - 1) + (g) * (NC * 6 / 10) / (segs - 1)) < NC ? ((k) * (NC * 6 / 10) / (NE - 1) + (g) * (NC * 6 / 10) / (segs - 1)) : NC - 1]
    if (!rainbow) {
        uint32_t c[5];
        int n = 0;
        const char *s = vmfd_get_s(VF_RADIO_COLORS);
        for (size_t l = s ? strlen(s) : 0; n < 5 && (size_t)(n + 1) * 6 <= l; n++) {
            char x[7];
            memcpy(x, s + n * 6, 6);
            x[6] = 0;
            c[n] = (uint32_t)strtoul(x, NULL, 16);
        }
        if (n < 2) { c[0] = T->accent; c[1] = T->accent2; n = 2; }
        for (int g = 0; g < NC; g++) {
            float f = (float)g * (float)(n - 1) / (float)(NC - 1);
            int i = (int)f;
            if (i > n - 2) i = n - 2;
            mix[g] = lv_color_mix(lv_color_hex(c[i + 1]), lv_color_hex(c[i]), (uint8_t)((f - (float)i) * 255.0f));
        }
    }
    lv_draw_rect_dsc_t d;
    lv_draw_rect_dsc_init(&d);
    // The unlit part, faint: eight bands to a piece, it's a lot of little boxes otherwise.
    d.bg_opa = LV_OPA_10;
    for (int k = 0; k < NE; k += 8) {
        if (rainbow) d.bg_color = lv_color_hsv_to_rgb((uint16_t)((k + 4) * 290 / NE), 80, 100);
        int x = x0 + k * (bw + gap);
        for (int g = 0; g < segs; g++) {
            if (!rainbow) d.bg_color = COVER(k + 4, g);
            int y2 = a->y2 - g * sh;
            lv_area_t r = {x, y2 - sh + 1 + sgap, x + 8 * (bw + gap) - gap - 1, y2};
            lv_draw_rect(layer, &d, &r);
        }
    }
    d.bg_opa = LV_OPA_COVER;
    for (int k = 0; k < NE; k++) {
        int x = x0 + k * (bw + gap), lit = (int)(q->shown[k] * (float)segs + 0.5f);
        if (rainbow) d.bg_color = lv_color_hsv_to_rgb((uint16_t)(k * 290 / (NE - 1)), 80, 100);
        for (int g = 0; g < lit; g++) {
            if (!rainbow) d.bg_color = COVER(k, g);
            int y2 = a->y2 - g * sh;
            lv_area_t r = {x, y2 - sh + 1 + sgap, x + bw - 1, y2};
            lv_draw_rect(layer, &d, &r);
        }
        int pg = (int)(q->peak[k] * (float)segs + 0.5f) - 1;
        if (pg >= 0 && pg >= lit - 1) {
            int top = a->y2 - pg * sh - sh + 1 + sgap;
            d.bg_color = C(T->text);
            lv_area_t cap = {x, top, x + bw - 1, top + (sh > 5 ? sh / 3 : 1) - 1};
            lv_draw_rect(layer, &d, &cap);
        }
    }
    #undef COVER
}

// Style 5, 128 bands: soft colours running into each other from light pink through white and light
// blue, with a pale violet only just reached at the right-hand edge.
static lv_color_t rd_pastel(int k, int n) {
    static const uint32_t c[4] = {0xFFAED6, 0xFFFFFF, 0x9FD3FF, 0xC9B2FF};
    static const float at[4] = {0, 0.38f, 0.87f, 1.09f};
    float x = (float)k / (float)(n - 1);
    int i = x < at[1] ? 0 : x < at[2] ? 1 : 2;
    float f = (x - at[i]) / (at[i + 1] - at[i]);
    f = f * f * (3 - 2 * f);
    return lv_color_mix(lv_color_hex(c[i + 1]), lv_color_hex(c[i]), (uint8_t)(f * 255.0f));
}
static void rd_eq128(lv_layer_t *layer, const lv_area_t *a) {
    enum { NE = 128 };
    typedef struct { float shown[NE], peak[NE]; uint32_t at[NE], last; } eq_t;
    static eq_t *q;
    if (!q && !(q = calloc(1, sizeof *q))) return;
    uint32_t now = vmfd_millis();
    float dt = q->last ? (float)(uint32_t)(now - q->last) / 1000.0f : 0;
    if (dt > 0.2f) dt = 0.2f;
    q->last = now;
    const char *part[4] = {vmfd_get_s(VF_RADIO_EQ), vmfd_get_s(VF_RADIO_EQ_HI), vmfd_get_s(VF_RADIO_EQ_3), vmfd_get_s(VF_RADIO_EQ_4)};
    bool on = vmfd_b(VF_RADIO_ON);
    for (int i = 0; i < 4; i++) on = on && part[i] && strlen(part[i]) == 32;
    float fall = 1 - expf(-dt * 9.0f);
    for (int k = 0; k < NE; k++) {
        float want = on ? (float)((part[k / 32][k % 32] - '0') & 63) / 63.0f : 0;
        if (want > q->shown[k]) q->shown[k] = want;
        else q->shown[k] -= (q->shown[k] - want) * fall + dt * 0.15f;
        if (q->shown[k] < 0) q->shown[k] = 0;
        if (q->shown[k] >= q->peak[k]) { q->peak[k] = q->shown[k]; q->at[k] = now; }
        else if ((uint32_t)(now - q->at[k]) > 600) q->peak[k] -= dt * 0.6f;
        if (q->peak[k] < q->shown[k]) q->peak[k] = q->shown[k];
    }
    int w = lv_area_get_width(a), h = lv_area_get_height(a);
    // Bars with a gap where there's room for one; on a small screen they join up. Narrower than
    // the bands, each bar is the higher of two.
    int n = w < NE ? NE / 2 : NE, by = NE / n, gap = w / n >= 3 ? 1 : 0;
    int segs = h / 5 < 6 ? 6 : h / 5 > 32 ? 32 : h / 5, sh = h / segs;
    if (sh < 1) return;
    #define BAR_X(k) (a->x1 + (k) * w / n)
    lv_draw_rect_dsc_t d;
    lv_draw_rect_dsc_init(&d);
    // The unlit part, faint; then each bar in one piece, cut into steps by lines right across: a
    // box for every step would be over a thousand of them.
    d.bg_opa = LV_OPA_10;
    for (int k = 0; k < n; k += 4) {
        d.bg_color = rd_pastel(k + 2, n);
        lv_area_t r = {BAR_X(k), a->y2 - segs * sh + 1, BAR_X(k + 4) - 1, a->y2};
        lv_draw_rect(layer, &d, &r);
    }
    d.bg_opa = LV_OPA_COVER;
    for (int k = 0; k < n; k++) {
        float v = q->shown[k * by];
        if (by > 1 && q->shown[k * by + 1] > v) v = q->shown[k * by + 1];
        int lit = (int)(v * (float)segs + 0.5f);
        if (lit < 1) continue;
        d.bg_color = rd_pastel(k, n);
        lv_area_t r = {BAR_X(k), a->y2 - lit * sh + 1, BAR_X(k + 1) - 1 - gap, a->y2};
        lv_draw_rect(layer, &d, &r);
    }
    if (sh > 3) {
        d.bg_color = C(T->bg);
        d.bg_opa = LV_OPA_70;
        for (int g = 1; g <= segs; g++) {
            int y = a->y2 - g * sh + 1;
            lv_area_t r = {a->x1, y, a->x2, y};
            lv_draw_rect(layer, &d, &r);
        }
        d.bg_opa = LV_OPA_COVER;
    }
    for (int k = 0; k < n; k++) {
        float v = q->peak[k * by];
        if (by > 1 && q->peak[k * by + 1] > v) v = q->peak[k * by + 1];
        int pg = (int)(v * (float)segs + 0.5f);
        if (pg < 1) continue;
        int top = a->y2 - pg * sh + 1 + (sh > 3 ? 1 : 0);
        d.bg_color = lv_color_mix(lv_color_white(), rd_pastel(k, n), LV_OPA_60);
        lv_area_t cap = {BAR_X(k), top, BAR_X(k + 1) - 1 - gap, top};
        lv_draw_rect(layer, &d, &cap);
    }
    #undef BAR_X
}

static void rd_wave_cb(lv_event_t *e) {
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_coords(lv_event_get_target_obj(e), &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a), style = vmfd_i(VF_RADIO_WAVE_STYLE, 0);
    if (style == 3 || style == 4) { rd_eq64(layer, &a, style == 3); return; }
    if (style == 5) { rd_eq128(layer, &a); return; }
    lv_draw_rect_dsc_t d;
    lv_draw_rect_dsc_init(&d);
    d.bg_color = C(T->line);
    d.bg_opa = LV_OPA_40;
    lv_area_t axis = {a.x1, (a.y1 + a.y2) / 2, a.x2, (a.y1 + a.y2) / 2};
    if (vmfd_i(VF_RADIO_WAVE_STYLE, 0) != 2) lv_draw_rect(layer, &d, &axis);   // the equaliser has no middle line
    int mid = (a.y1 + a.y2) / 2, half = h / 2 - 2;
    if (vmfd_i(VF_RADIO_WAVE_STYLE, 0) == 2) {
        // A 32-band graphic equaliser, 40 Hz to 16 kHz: segmented bars that rise at once and fall
        // smoothly, each with a cap that holds its peak a moment and then drops.
        enum { NE = 32 };
        static float shown[NE], peak[NE];
        static uint32_t peak_at[NE], last;
        uint32_t now = vmfd_millis();
        float dt = last ? (float)(uint32_t)(now - last) / 1000.0f : 0;
        if (dt > 0.2f) dt = 0.2f;
        last = now;
        const char *eq = vmfd_get_s(VF_RADIO_EQ);
        bool on = vmfd_b(VF_RADIO_ON);
        for (int k = 0; k < NE; k++) {
            float want = (on && eq && (int)strlen(eq) > k) ? (float)((eq[k] - '0') & 63) / 63.0f : 0;
            if (want > shown[k]) shown[k] = want;
            else shown[k] -= (shown[k] - want) * (1 - expf(-dt * 9.0f)) + dt * 0.15f;
            if (shown[k] < 0) shown[k] = 0;
            if (shown[k] >= peak[k]) { peak[k] = shown[k]; peak_at[k] = now; }
            else if ((uint32_t)(now - peak_at[k]) > 600) peak[k] -= dt * 0.6f;
            if (peak[k] < shown[k]) peak[k] = shown[k];
        }
        int gap = w / NE > 6 ? 2 : 1;
        int bw = (w - gap * (NE - 1)) / NE;
        if (bw < 1) bw = 1;
        int x0 = a.x1 + (w - (bw * NE + gap * (NE - 1))) / 2;
        int segs = h / 7 < 8 ? 8 : h / 7 > 24 ? 24 : h / 7;
        int sh = h / segs;
        int sgap = sh > 4 ? 1 : 0;
        d.radius = 0;
        for (int k = 0; k < NE; k++) {
            int x = x0 + k * (bw + gap);
            int lit = (int)(shown[k] * segs + 0.5f);
            for (int g = 0; g < segs; g++) {
                int y2 = a.y2 - g * sh, y1 = y2 - sh + 1 + sgap;
                float frac = (float)g / (float)segs;
                bool hot = frac >= 0.75f;
                d.bg_color = C(hot ? T->accent2 : T->accent);
                d.bg_opa = g < lit ? LV_OPA_COVER : LV_OPA_10;
                lv_area_t r = {x, y1, x + bw - 1, y2};
                lv_draw_rect(layer, &d, &r);
            }
            int pg = (int)(peak[k] * segs + 0.5f) - 1;
            if (pg >= 0 && pg >= lit - 1) {
                // The cap: a thin bar along the top of the peak's segment.
                int top = a.y2 - pg * sh - sh + 1 + sgap, ch = sh > 5 ? sh / 3 : 2;
                d.bg_color = C(T->text);
                d.bg_opa = LV_OPA_COVER;
                lv_area_t cap = {x, top, x + bw - 1, top + ch - 1};
                lv_draw_rect(layer, &d, &cap);
            }
        }
        return;
    }
    if (vmfd_i(VF_RADIO_WAVE_STYLE, 0) == 1) {
        // Fine, like a DJ deck's waveform: the last 4 s (160 bars of 25 ms) as one solid shape
        // mirrored about the middle, in three layers from the outside in. The levels come
        // square-rooted (for the bars style), so they're squared back, and the shape is scaled
        // between the quietest and loudest moment on screen: each beat stands up as a spike that
        // falls away, with gaps between, however loud the track is mastered.
        enum { NB = 160 };
        float lv, v[NB], lo = 1e9f, hi = 0;
        if (!fx_radio_level(0, &lv)) return;
        for (int i = 0; i < NB; i++) {
            fx_radio_level((float)(NB - 1 - i), &lv);
            v[i] = lv * lv;
            if (v[i] > hi) hi = v[i];
            if (v[i] > 0.0005f && v[i] < lo) lo = v[i];
        }
        if (hi < 0.002f) return;
        if (lo > hi) lo = 0;
        lo *= 0.85f;
        float span = hi - lo < 0.02f ? 0.02f : hi - lo;
        // With the bridge's lows, mids and highs, each bar is three layers over each other, as on
        // a DJ deck: lows at the back, mids, then highs in front, each as tall as its share (the
        // strongest of the three takes the bar's full height). Without them, three layers inside
        // each other.
        static const float layer_k[3] = {1.0f, 0.68f, 0.38f};
        uint32_t layer_c[3] = {T->accent2, T->accent, T->text};
        static const lv_opa_t layer_o[3] = {LV_OPA_COVER, LV_OPA_COVER, LV_OPA_80};
        d.radius = 0;
        for (int k = 0; k < 3; k++) {
            d.bg_color = C(layer_c[k]);
            d.bg_opa = layer_o[k];
            for (int i = 0; i < NB; i++) {
                if (v[i] <= 0) continue;
                float u = (v[i] - lo) / span;
                if (u < 0) u = 0;
                u = powf(u, 1.4f);                       // more room between the hits
                float share = layer_k[k], bd[3];
                if (fx_radio_bands((float)(NB - 1 - i), bd)) {
                    float e[3], top = 0;
                    for (int j = 0; j < 3; j++) { e[j] = bd[j] * bd[j]; if (e[j] > top) top = e[j]; }
                    share = top > 0 ? sqrtf(e[k] / top) : 0;
                }
                int bh = (int)(u * share * half);
                if (bh < 1) { if (k) continue; bh = 1; }
                int x0 = a.x1 + i * w / NB, x1 = a.x1 + (i + 1) * w / NB - 1;
                if (x1 < x0) x1 = x0;
                lv_area_t r = {x0, mid - bh, x1, mid + bh};
                lv_draw_rect(layer, &d, &r);
            }
        }
        return;
    }
    int bw = w / 90 < 2 ? 2 : w / 90, gap = bw > 3 ? bw / 2 : 1;
    int n = w / (bw + gap);
    // Newest on the right, the last few seconds scrolling left; brighter as it comes in.
    for (int i = 0; i < n; i++) {
        float ago = (float)(n - 1 - i) * 0.5f, lv;
        if (!fx_radio_level(ago, &lv)) return;
        int bh = (int)(lv * half);
        if (bh < 1) bh = 1;
        float fresh = (float)i / (float)n;
        d.bg_color = C(fresh > 0.85f ? T->accent2 : T->accent);
        d.bg_opa = (lv_opa_t)(LV_OPA_COVER * (0.3f + 0.7f * fresh));
        d.radius = bw / 2;
        int x = a.x1 + i * (bw + gap);
        lv_area_t r = {x, mid - bh, x + bw - 1, mid + bh};
        lv_draw_rect(layer, &d, &r);
    }
}

static void rd_wave_tap_cb(lv_event_t *e);

static void rd_station_cb(lv_event_t *e) {
    char a[40];
    snprintf(a, sizeof a, "starscreen_radio_station_%d", (int)(intptr_t)lv_event_get_user_data(e));
    vmfd_send_action(a, 0);
}

// The stations, a logo and a short name each, in a row that swipes sideways.
static void rd_stations(const char *names) {
    snprintf(M.rd_names, sizeof M.rd_names, "%s", names);
    lv_obj_clean(M.rd_strip);
    M.rd_n = 0;
    M.rd_at = -1;
    M.rd_logos_gen = -1;
    const char *p = M.rd_names;
    while (*p && M.rd_n < RD_STATIONS) {
        const char *q = strchr(p, '|');
        int len = q ? (int)(q - p) : (int)strlen(p), i = M.rd_n++;
        char nm[24];
        snprintf(nm, sizeof nm, "%.*s", len, p);
        lv_obj_t *b = lv_button_create(M.rd_strip);
        lv_obj_remove_style_all(b);
        lv_obj_set_flex_flow(b, LV_FLEX_FLOW_COLUMN);
        lv_obj_set_style_pad_row(b, 2, 0);
        lv_obj_remove_flag(b, LV_OBJ_FLAG_GESTURE_BUBBLE);
        lv_obj_add_event_cb(b, rd_station_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        M.rd_tile[i] = b;
#ifdef VMFD_LV_BUILTIN_MEM
        // No pictures on these: the names, as buttons.
        lv_obj_set_size(b, LV_SIZE_CONTENT, LV_PCT(100));
        lv_obj_set_style_pad_hor(b, 8, 0);
        lv_obj_set_flex_align(b, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_border_width(b, 1, 0);
        M.rd_logo[i] = NULL;
        M.rd_name[i] = ui_label(b, F.small, T->text, nm);
#else
        lv_obj_set_size(b, M.rd_size, LV_SIZE_CONTENT);
        lv_obj_t *box = ui_box(b);
        lv_obj_set_size(box, M.rd_size, M.rd_size);
        lv_obj_remove_flag(box, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_set_style_border_width(box, g_compact ? 2 : 3, 0);
        M.rd_logo[i] = lv_image_create(box);
        lv_obj_center(M.rd_logo[i]);
        lv_obj_add_flag(M.rd_logo[i], LV_OBJ_FLAG_HIDDEN);
        M.rd_name[i] = ui_label(b, F.small, T->text, nm);
        lv_obj_set_width(M.rd_name[i], M.rd_size);
        lv_label_set_long_mode(M.rd_name[i], LV_LABEL_LONG_DOT);
        lv_obj_set_height(M.rd_name[i], lv_font_get_line_height(F.small));
#endif
        if (!q) break;
        p = q + 1;
    }
}

static void rd_strip_update(void) {
    if (!M.rd_strip) return;
    char names[130];
    const char *a = vmfd_get_s(VF_RADIO_STATIONS), *b = vmfd_get_s(VF_RADIO_STATIONS2);
    snprintf(names, sizeof names, "%s%s", a ? a : "", b ? b : "");
    if (strcmp(names, M.rd_names)) rd_stations(names);
    // (An older StarScreen on the PC sends no list: no row.)
    if ((M.rd_n == 0) != lv_obj_has_flag(M.rd_strip, LV_OBJ_FLAG_HIDDEN)) {
        if (M.rd_n) lv_obj_remove_flag(M.rd_strip, LV_OBJ_FLAG_HIDDEN);
        else lv_obj_add_flag(M.rd_strip, LV_OBJ_FLAG_HIDDEN);
    }
    if (!M.rd_n) return;
#ifndef VMFD_LV_BUILTIN_MEM
    vmfd_planet_t pp;
    bool has = vmfd_planet(15, &pp) && pp.w > 0;
    int32_t gen = has ? (int32_t)pp.gen : -2;
    if (gen != M.rd_logos_gen) {
        M.rd_logos_gen = gen;
        static lv_image_dsc_t pic[RD_STATIONS];
        for (int i = 0; i < M.rd_n; i++) {
            if (!has || (i + 1) * pp.w > pp.h) { lv_obj_add_flag(M.rd_logo[i], LV_OBJ_FLAG_HIDDEN); continue; }
            memset(&pic[i], 0, sizeof pic[i]);
            pic[i].header.magic = LV_IMAGE_HEADER_MAGIC;
            pic[i].header.cf = LV_COLOR_FORMAT_RGB565;
            pic[i].header.w = pic[i].header.h = (uint32_t)pp.w;
            pic[i].header.stride = (uint32_t)pp.w * 2;
            pic[i].data = (const uint8_t *)(pp.px + (size_t)i * pp.w * pp.w);
            pic[i].data_size = (uint32_t)pp.w * pp.w * 2;
            lv_image_cache_drop(&pic[i]);
            lv_image_set_src(M.rd_logo[i], &pic[i]);
            int in = M.rd_size - 2 * (g_compact ? 2 : 3);
            // Rounded up, so no line of the page shows along an edge.
            lv_image_set_scale(M.rd_logo[i], (uint32_t)((256L * in + pp.w - 1) / pp.w));
            lv_obj_set_size(M.rd_logo[i], in, in);
            lv_image_set_inner_align(M.rd_logo[i], LV_IMAGE_ALIGN_CENTER);
            lv_obj_center(M.rd_logo[i]);
            lv_obj_remove_flag(M.rd_logo[i], LV_OBJ_FLAG_HIDDEN);
        }
    }
#endif
    int32_t at = 0;
    vmfd_get_i(VF_RADIO_STATION_AT, &at);
    if (at == M.rd_at) return;
    bool first = M.rd_at < 0;
    M.rd_at = at;
    for (int i = 0; i < M.rd_n; i++) {
        bool on = i == at;
        lv_obj_t *frame = M.rd_logo[i] ? lv_obj_get_parent(M.rd_logo[i]) : M.rd_tile[i];
        lv_obj_set_style_border_color(frame, C(on ? T->accent : T->line), 0);
        lv_obj_set_style_border_opa(frame, on || !M.rd_logo[i] ? LV_OPA_COVER : LV_OPA_TRANSP, 0);
        lv_obj_set_style_text_color(M.rd_name[i], C(on ? T->accent : T->text), 0);
    }
    // One picked by voice may be off the end of the row.
    if (at < M.rd_n) {
        lv_obj_update_layout(M.rd_strip);
        lv_obj_scroll_to_view(M.rd_tile[at], first ? LV_ANIM_OFF : LV_ANIM_ON);
    }
}

// Song requests go to The People's Radio (always first in the list): no button for them on another station.
static bool rd_takes_requests(void) {
    int32_t at = 0;
    vmfd_get_i(VF_RADIO_STATION_AT, &at);
    return at == 0 && vmfd_get_s(VF_SONG_NOTE) != NULL;
}

// ---- What's just played: beside the waveform, folded away behind a tab, or the whole list ------------

enum { RP_BOX, RP_WAVE, RP_LIST, RP_TAB_W = 26 };
static struct { int row; int32_t seq; uint32_t at; } s_rp_armed = {-1, 0, 0};

// The theme's second accent, or its first where the second is hard to see on the page.
static uint32_t rp_lit(void) {
    static uint32_t a2, bg, p2, best;
    if (!best || a2 != T->accent2 || bg != T->bg || p2 != T->panel2) {
        a2 = T->accent2; bg = T->bg; p2 = T->panel2;
        #define SEEN(c) (vmfd_contrast(c, bg) >= 4.5 && vmfd_contrast(c, p2) >= 4.5)
        best = SEEN(a2) ? a2 : SEEN(T->accent) ? T->accent : T->text;
        #undef SEEN
    }
    return best;
}

static bool rp_known(void) { int32_t v; return vmfd_get_i(VF_RADIO_PLAYED_SEQ, &v); }

static int rp_view(void) {
    int v = g_settings.reserved[0] >> 4 & 3;
    return v > RP_LIST ? RP_BOX : v;
}

static void rp_go_cb(lv_event_t *e) {
    int v = (int)(intptr_t)lv_event_get_user_data(e);
    g_settings.reserved[0] = (uint8_t)((g_settings.reserved[0] & 0x0F) | v << 4);
    ui_save_settings();
    s_rp_armed.row = -1;
    ui_rebuild_soon();
}

// An arrow head in the middle of the tab, or at the end of the heading: 0 left, 1 right, 2 up, 3 down.
static void rp_arrow_cb(lv_event_t *e) {
    int way = (int)(intptr_t)lv_event_get_user_data(e);
    lv_area_t a;
    lv_obj_get_coords(lv_event_get_target_obj(e), &a);
    int cx = (a.x1 + a.x2) / 2, cy = (a.y1 + a.y2) / 2, r = g_compact ? 4 : 6;
    int dx = way == 0 ? -1 : way == 1 ? 1 : 0, dy = way == 2 ? -1 : way == 3 ? 1 : 0;
    lv_draw_line_dsc_t d;
    lv_draw_line_dsc_init(&d);
    d.color = C(rp_lit());
    d.width = g_compact ? 2 : 3;
    d.round_start = d.round_end = 1;
    for (int s = -1; s <= 1; s += 2) {
        d.p1.x = cx + dx * r / 2; d.p1.y = cy + dy * r / 2;
        d.p2.x = cx - dx * r / 2 + (dx ? 0 : s * r); d.p2.y = cy - dy * r / 2 + (dy ? 0 : s * r);
        lv_draw_line(lv_event_get_layer(e), &d);
    }
}

static lv_obj_t *rp_button(lv_obj_t *parent, int view) {
    lv_obj_t *b = lv_button_create(parent);
    lv_obj_remove_style_all(b);
    lv_obj_set_style_bg_color(b, C(T->panel2), 0);
    lv_obj_set_style_bg_opa(b, LV_OPA_COVER, 0);
    lv_obj_set_style_border_color(b, C(rp_lit()), 0);
    lv_obj_set_style_border_width(b, 1, 0);
    lv_obj_set_style_radius(b, 3, 0);
    lv_obj_remove_flag(b, LV_OBJ_FLAG_CLICK_FOCUSABLE);
    ui_click_sound(b);
    lv_obj_set_style_border_width(b, 3, LV_STATE_PRESSED);
    lv_obj_add_event_cb(b, rp_go_cb, LV_EVENT_CLICKED, (void *)(intptr_t)view);
    return b;
}

// The tab that brings the box in from the right, or slides it away again.
static void rp_tab(lv_obj_t *parent, bool in, int32_t w, int32_t h) {
    lv_obj_t *b = rp_button(parent, in ? RP_WAVE : RP_BOX);
    lv_obj_set_size(b, w, h);
    lv_obj_set_ext_click_area(b, 4);
    lv_obj_add_event_cb(b, rp_arrow_cb, LV_EVENT_DRAW_MAIN_END, (void *)(intptr_t)(in ? 1 : 0));
}

static int rp_head_h(void) {
    int h = lv_font_get_line_height(F.small) + 8;
    return h < 26 ? 26 : h;
}

// The heading: opens the whole list, or folds it back. `line`: with the last song on it.
static lv_obj_t *rp_head(lv_obj_t *parent, bool open, bool line) {
    lv_obj_t *b = rp_button(parent, open ? RP_BOX : RP_LIST);
    lv_obj_set_size(b, LV_PCT(100), rp_head_h());
    lv_obj_set_style_pad_hor(b, 6, 0);
    lv_obj_set_style_pad_column(b, 6, 0);
    lv_obj_set_flex_flow(b, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(b, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    // On a narrow line the song says enough by itself.
    if (!line || !ui_portrait()) ui_label(b, F.small, rp_lit(), ui_up("Just played"));
    M.rp_line = ui_label(b, F.small, T->text, "");
    lv_obj_set_width(M.rp_line, 1);
    lv_obj_set_flex_grow(M.rp_line, 1);
    one_line(M.rp_line);
    ui_label(b, F.small, T->text, ui_up(open ? "Less" : "All"));
    lv_obj_t *a = ui_box(b);
    lv_obj_remove_flag(a, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_set_size(a, g_compact ? 12 : 16, LV_PCT(100));
    lv_obj_add_event_cb(a, rp_arrow_cb, LV_EVENT_DRAW_MAIN, (void *)(intptr_t)(open ? 2 : 3));
    return b;
}

// "14:36|title|artist|flags".
static int rp_get(int i, char t[8], char name[64], char by[64]) {
    const char *s = vmfd_get_s((uint16_t)(VF_RADIO_PLAYED_0 + i));
    const char *a = s ? strchr(s, '|') : NULL, *b = a ? strchr(a + 1, '|') : NULL, *c = b ? strchr(b + 1, '|') : NULL;
    if (!c) return -1;
    snprintf(t, 8, "%.*s", (int)(a - s), s);
    snprintf(name, 64, "%.*s", (int)(b - a - 1), a + 1);
    snprintf(by, 64, "%.*s", (int)(c - b - 1), b + 1);
    return atoi(c + 1);
}

// A star: filled for an artist you follow. Row -1 is the one that's on.
static void rp_star_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    char t[8], n[64], b[64];
    int fl = i < 0 ? (vmfd_i(VF_RADIO_FAV, 0) == 2) : rp_get(i, t, n, b);
    if (fl < 0) return;
    bool on = fl & 1;
    lv_layer_t *layer = lv_event_get_layer(e);
    lv_area_t a;
    lv_obj_get_coords(lv_event_get_target_obj(e), &a);
    int w = lv_area_get_width(&a), h = lv_area_get_height(&a), r = (w < h ? w : h) * 3 / 8;
    if (r > 12) r = 12;
    int cx = (a.x1 + a.x2) / 2, cy = (a.y1 + a.y2) / 2 + 1;
    // The ten corners, a thousandth of the radius: whole numbers (the ESP32's compiler trips over
    // sums with fractions in loops like this).
    static const int16_t P[10][2] = {{0, -1000}, {247, -340}, {951, -309}, {400, 130}, {588, 809}, {0, 420}, {-588, 809}, {-400, 130}, {-951, -309}, {-247, -340}};
    int x[10], y[10];
    for (int k = 0; k < 10; k++) { x[k] = cx + P[k][0] * r / 1000; y[k] = cy + P[k][1] * r / 1000; }
    uint32_t col = on ? rp_lit() : T->dim;
    if (on) {
        // Filled line by line, between the edges each line crosses.
        lv_draw_rect_dsc_t d;
        lv_draw_rect_dsc_init(&d);
        d.bg_color = C(col);
        for (int yy = cy - r; yy <= cy + r; yy++) {
            int at[10], m = 0;
            for (int k = 0; k < 10; k++) {
                int q = (k + 1) % 10;
                if ((y[k] <= yy) == (y[q] <= yy)) continue;
                int v = x[k] + (x[q] - x[k]) * (yy - y[k]) / (y[q] - y[k]), j = m++;
                for (; j > 0 && at[j - 1] > v; j--) at[j] = at[j - 1];
                at[j] = v;
            }
            for (int k = 0; k + 1 < m; k += 2) {
                lv_area_t ln = {at[k], yy, at[k + 1], yy};
                lv_draw_rect(layer, &d, &ln);
            }
        }
    }
    lv_draw_line_dsc_t l;
    lv_draw_line_dsc_init(&l);
    l.color = C(col);
    l.width = 2;
    l.round_start = l.round_end = 1;
    for (int k = 0; k < 10; k++) {
        int q = (k + 1) % 10;
        l.p1.x = x[k]; l.p1.y = y[k]; l.p2.x = x[q]; l.p2.y = y[q];
        lv_draw_line(layer, &l);
    }
}

static void rp_send(const char *what, int row, int32_t seq) {
    char a[48];
    snprintf(a, sizeof a, "starscreen_radio_%s_%d_%ld", what, row, (long)seq);
    vmfd_send_action(a, 0);
}

static void rp_star_tap_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    if (i < 0) vmfd_send_action("starscreen_radio_star", 0);
    else rp_send("star", i, vmfd_i(VF_RADIO_PLAYED_SEQ, 0));
}

static lv_obj_t *rp_star(lv_obj_t *parent, int i, int size) {
    lv_obj_t *b = lv_button_create(parent);
    lv_obj_remove_style_all(b);
    lv_obj_set_size(b, size, i < 0 ? size : LV_PCT(100));
    lv_obj_add_event_cb(b, rp_star_cb, LV_EVENT_DRAW_MAIN, (void *)(intptr_t)i);
    lv_obj_add_event_cb(b, rp_star_tap_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
    return b;
}

static bool rp_tpr(void) { return vmfd_i(VF_RADIO_STATION_AT, 0) == 0; }

static void rp_row_cb(lv_event_t *e) {
    int i = (int)(intptr_t)lv_event_get_user_data(e);
    char t[8], n[64], b[64];
    int fl = rp_get(i, t, n, b);
    if (fl < 0) return;
    if (!rp_tpr()) { ui_toast("Only The People's Radio takes requests", SEV_NONE); return; }
    if (fl & 2) { ui_toast("Requested already", SEV_NONE); return; }
    // It goes on the air: a second tap makes sure.
    int32_t seq = vmfd_i(VF_RADIO_PLAYED_SEQ, 0);
    if (s_rp_armed.row >= 0 && s_rp_armed.row + (seq - s_rp_armed.seq) == i) {
        s_rp_armed.row = -1;
        rp_send("ask", i, seq);
    } else {
        s_rp_armed.row = i;
        s_rp_armed.seq = seq;
        s_rp_armed.at = vmfd_millis();
    }
}

// As many rows as there's room for: two lines each, a finger high in the whole list.
static void rp_rows(lv_obj_t *box, int room) {
    int lh = lv_font_get_line_height(F.small), least = 2 * lh - lh / 3;   // (the lines may close up a little)
    bool whole = rp_view() == RP_LIST;
    if (whole && least < 36) least = 36;
    int n = room / least;
#ifdef VMFD_LV_BUILTIN_MEM
    int most = 4;
#else
    int most = RD_PLAYED;
#endif
    if (n > most) n = most;
    if (n < 1) n = 1;
    int rh = room / n < least * 5 / 4 ? room / n : least * 5 / 4;
    bool two = rh >= least;
    lv_point_t tw;
    lv_text_get_size(&tw, "00:00 ", F.small, 0, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
    M.rp_n = n;
    for (int i = 0; i < n; i++) {
        lv_obj_t *r = M.rp_row[i] = lv_button_create(box);
        lv_obj_remove_style_all(r);
        lv_obj_set_size(r, LV_PCT(100), rh);
        lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(r, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_column(r, 6, 0);
        lv_obj_set_style_pad_left(r, 4, 0);
        lv_obj_remove_flag(r, LV_OBJ_FLAG_CLICK_FOCUSABLE);
        ui_click_sound(r);
        if (i + 1 < n) {
            lv_obj_set_style_border_side(r, LV_BORDER_SIDE_BOTTOM, 0);
            lv_obj_set_style_border_width(r, 1, 0);
            lv_obj_set_style_border_color(r, C(T->line), 0);
        }
        lv_obj_add_event_cb(r, rp_row_cb, LV_EVENT_CLICKED, (void *)(intptr_t)i);
        M.rp_time[i] = ui_label(r, F.small, T->dim, "");
        lv_obj_set_width(M.rp_time[i], tw.x);
        lv_obj_t *c = ui_box(r);
        lv_obj_remove_flag(c, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_set_width(c, 1);
        lv_obj_set_flex_grow(c, 1);
        lv_obj_set_height(c, LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(c, LV_FLEX_FLOW_COLUMN);
        if (rh < 2 * lh) lv_obj_set_style_pad_row(c, rh - 2 * lh, 0);
        M.rp_name[i] = line_label(c, whole && rh >= lh + lv_font_get_line_height(F.body) + 2 ? F.body : F.small, T->text, "");
        M.rp_by[i] = line_label(c, F.small, T->dim, "");
        if (!two) lv_obj_add_flag(M.rp_by[i], LV_OBJ_FLAG_HIDDEN);
        M.rp_fav[i] = rp_star(r, i, whole && !g_compact ? 44 : 34);
    }
    M.rp_none = wrap_label(box, F.small, T->dim, "Nothing yet. Songs come up here once they've played.");
    lv_obj_add_flag(M.rp_none, LV_OBJ_FLAG_HIDDEN);
}

static void played_list(lv_obj_t *col, int room) {
    lv_obj_t *box = ui_box(col);
    lv_obj_set_width(box, LV_PCT(100));
    lv_obj_set_height(box, 1);
    lv_obj_set_flex_grow(box, 1);
    lv_obj_set_flex_flow(box, LV_FLEX_FLOW_COLUMN);
    rp_head(box, true, false);
    rp_rows(box, room - rp_head_h());
}

static void played_update(void) {
    if (!M.rd_has) return;
    int fav = vmfd_i(VF_RADIO_FAV, 0);
    static int drawn;
    if (M.rp_star) {
        show(M.rp_star, fav > 0);
        if (fav != drawn) { drawn = fav; lv_obj_invalidate(M.rp_star); }
    }
    if (s_rp_armed.row >= 0 && vmfd_millis() - s_rp_armed.at > 6000) s_rp_armed.row = -1;
    int armed = s_rp_armed.row < 0 ? -1 : s_rp_armed.row + (int)(vmfd_i(VF_RADIO_PLAYED_SEQ, 0) - s_rp_armed.seq);
    char t[8], n[64], b[64];
    int first = rp_get(0, t, n, b);
    if (M.rp_line) {
        int v = rp_view();
        char s[132] = "";
        if (v == RP_LIST) snprintf(s, sizeof s, "%s", g_compact || ui_portrait() ? "" : rp_tpr() ? "Touch a song to request it, a star to follow the artist" : "Touch a star to follow the artist");
        else if (!M.rp_n) snprintf(s, sizeof s, "%s%s%s", first < 0 ? "Nothing yet" : n, first >= 0 && b[0] ? " - " : "", first < 0 ? "" : b);
        ui_set_text(M.rp_line, s);
    }
    if (!M.rp_n) return;
    show(M.rp_none, first < 0);
    for (int i = 0; i < M.rp_n; i++) {
        int fl = rp_get(i, t, n, b);
        show(M.rp_row[i], fl >= 0);
        if (fl < 0) continue;
        ui_set_text(M.rp_time[i], t);
        ui_set_text(M.rp_name[i], n);
        bool one = lv_obj_has_flag(M.rp_by[i], LV_OBJ_FLAG_HIDDEN);
        if (one && i == armed) ui_set_text(M.rp_name[i], "Touch again to request");
        ui_set_text(M.rp_by[i], i == armed ? "Touch again to request" : fl & 2 ? "Requested" : b);
        ui_set_color(M.rp_by[i], i == armed || fl & 2 ? T->accent : fl & 1 ? rp_lit() : T->dim);
        // (The star is drawn from the same text: again when that may have changed.)
        lv_obj_t *s = M.rp_fav[i];
        intptr_t was = (intptr_t)lv_obj_get_user_data(s), now = (fl & 1) + 1;
        if (was != now) { lv_obj_set_user_data(s, (void *)now); lv_obj_invalidate(s); }
    }
}

// What came of a touch on the list, and that somebody you follow is on: on whatever page is up.
void ui_radio_note(void) {
    static bool known;
    static int32_t said;
    int32_t v;
    if (!vmfd_get_i(VF_RADIO_SAID, &v)) return;
    if (known && v != said) {
        const char *s = vmfd_get_s(VF_RADIO_NOTE);
        if (s && *s) ui_toast_for(s, !strncmp(s, "Not ", 4) ? SEV_CAUTION : SEV_OK, 4000);
    }
    known = true;
    said = v;
}

static void build_radio(void) {
    lv_obj_t *col = ui_box(s_content);
    lv_obj_set_size(col, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(col, UI_PAD, 0);
    lv_obj_t *top = ui_box(col);
    lv_obj_set_width(top, LV_PCT(100));
    lv_obj_set_height(top, 1);
    lv_obj_set_flex_grow(top, 3);
    lv_obj_set_flex_flow(top, ui_portrait() ? LV_FLEX_FLOW_COLUMN : LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(top, UI_PAD * 2, 0);
    lv_obj_set_style_pad_row(top, UI_PAD, 0);
    lv_obj_set_flex_align(top, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_update_layout(s_content);
    int ch = lv_obj_get_content_height(s_content), cw = lv_obj_get_content_width(s_content);
    // The stations: five and a bit across, so it's plain there are more to swipe to.
#ifdef VMFD_LV_BUILTIN_MEM
    int strip = lv_font_get_line_height(F.small) + 10;
#else
    int across = ui_portrait() ? cw * 10 / 33 : cw * 10 / 56, tall = ui_portrait() ? ch / 6 : ch * 3 / 10;
    M.rd_size = across < tall ? across : tall;
    if (M.rd_size > 144) M.rd_size = 144;   // the logos come 96 across: no bigger than they look good
    int strip = M.rd_size + 2 + lv_font_get_line_height(F.small);
#endif
    ch -= strip + UI_PAD;
    // No taller than its share of the page: a cover past its box made the page's text smaller.
    int side = ui_portrait() ? cw * 2 / 3 : (ch - UI_PAD) * 3 / 5 - 1;
    if (!ui_portrait() && side > cw * 2 / 5) side = cw * 2 / 5;
    if (ui_portrait() && side > ch * 2 / 5) side = ch * 2 / 5;
    if (side < 40) side = 40;
    M.rd_box = ui_box(top);
    lv_obj_set_size(M.rd_box, side, side);
    M.rd_disc = lv_obj_create(M.rd_box);
    lv_obj_remove_style_all(M.rd_disc);
    lv_obj_set_size(M.rd_disc, LV_PCT(100), LV_PCT(100));
    lv_obj_add_event_cb(M.rd_disc, rd_disc_cb, LV_EVENT_DRAW_MAIN, NULL);
    M.rd_art = lv_image_create(M.rd_box);
    lv_obj_center(M.rd_art);
    lv_obj_add_flag(M.rd_art, LV_OBJ_FLAG_HIDDEN);
    lv_obj_t *txt = ui_box(top);
    lv_obj_set_height(txt, LV_SIZE_CONTENT);
    if (ui_portrait()) lv_obj_set_width(txt, LV_PCT(100));
    else { lv_obj_set_width(txt, 1); lv_obj_set_flex_grow(txt, 1); }
    lv_obj_set_flex_flow(txt, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(txt, g_compact ? 2 : 6, 0);
    M.rd_txt = txt;
    M.rd_station = wrap_label(txt, F.label, T->accent, "");
    M.rd_title = wrap_label(txt, g_compact ? F.body : F.value, T->text, "");
    M.rd_status = line_label(txt, F.small, T->dim, "");
    M.rd_show = wrap_label(txt, F.small, T->text, "");
    lv_obj_add_flag(M.rd_show, LV_OBJ_FLAG_HIDDEN);
    if (side < 70) one_line(M.rd_title);   // the smallest screens: three lines is all there's room for
    M.rd_has = rp_known();
    M.rd_names[0] = 0;
    M.rd_n = 0;
    if (M.rd_has) {
        // The star, for the artist that's on: beside the title, or in the corner over the cover.
        M.rp_star = rp_star(top, -1, g_compact ? 28 : 38);
        if (ui_portrait()) {
            lv_obj_add_flag(M.rp_star, LV_OBJ_FLAG_FLOATING);
            lv_obj_align(M.rp_star, LV_ALIGN_TOP_RIGHT, 0, 0);
        }
        lv_obj_add_flag(M.rp_star, LV_OBJ_FLAG_HIDDEN);
    }
    int view = M.rd_has ? rp_view() : RP_WAVE;
    if (view == RP_LIST) {
        // The list where the waveform and the stations are; the top stays as it is.
        lv_obj_set_flex_grow(top, 0);
        lv_obj_set_height(top, (ch - UI_PAD) * 3 / 5);
        played_list(col, (ch - UI_PAD) * 2 / 5 + strip + UI_PAD);
    } else {
        int mh = (ch - UI_PAD) * 2 / 5;
        lv_obj_t *mid = ui_box(col);
        lv_obj_set_width(mid, LV_PCT(100));
        lv_obj_set_height(mid, 1);
        lv_obj_set_flex_grow(mid, 2);
        bool beside = view == RP_WAVE || (!ui_portrait() && !g_compact);
        lv_obj_set_flex_flow(mid, beside ? LV_FLEX_FLOW_ROW : LV_FLEX_FLOW_COLUMN);
        lv_obj_set_style_pad_gap(mid, UI_PAD, 0);
        M.rd_wave = lv_obj_create(mid);
        if (!M.rd_has) {
            // (An older StarScreen on the PC keeps no list: the waveform, as it was.)
        } else if (view == RP_WAVE) {
            rp_tab(mid, false, RP_TAB_W, LV_PCT(100));
        } else if (beside) {
            rp_tab(mid, true, RP_TAB_W, LV_PCT(100));
            lv_obj_t *box = ui_box(mid);
            lv_obj_set_size(box, LV_PCT(46), LV_PCT(100));
            lv_obj_set_flex_flow(box, LV_FLEX_FLOW_COLUMN);
            rp_head(box, false, false);
            rp_rows(box, mh - rp_head_h());
        } else {
            lv_obj_t *line = ui_box(mid);
            // On the smallest screens there's only room for the line.
            bool only = mh < rp_head_h() + UI_PAD + 14;
            lv_obj_set_size(line, LV_PCT(100), only ? LV_PCT(100) : rp_head_h());
            if (only) lv_obj_add_flag(M.rd_wave, LV_OBJ_FLAG_HIDDEN);
            lv_obj_set_flex_flow(line, LV_FLEX_FLOW_ROW);
            lv_obj_set_style_pad_column(line, UI_PAD, 0);
            rp_tab(line, true, RP_TAB_W, LV_PCT(100));
            lv_obj_t *hd = rp_head(line, false, true);
            lv_obj_set_width(hd, 1);
            lv_obj_set_flex_grow(hd, 1);
            if (only) lv_obj_set_height(hd, LV_PCT(100));
        }
        lv_obj_remove_style_all(M.rd_wave);
        if (beside) { lv_obj_set_size(M.rd_wave, 1, LV_PCT(100)); } else { lv_obj_set_size(M.rd_wave, LV_PCT(100), 1); }
        lv_obj_set_flex_grow(M.rd_wave, 1);
        lv_obj_add_event_cb(M.rd_wave, rd_wave_cb, LV_EVENT_DRAW_MAIN, NULL);
        // A tap on the waveform or equaliser: the next style (bars, fine, equaliser), for every panel.
        lv_obj_add_flag(M.rd_wave, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_add_event_cb(M.rd_wave, rd_wave_tap_cb, LV_EVENT_CLICKED, NULL);
        M.rd_strip = ui_box(col);
        lv_obj_set_size(M.rd_strip, LV_PCT(100), strip);
        lv_obj_set_flex_flow(M.rd_strip, LV_FLEX_FLOW_ROW);
        lv_obj_set_style_pad_column(M.rd_strip, g_compact ? 6 : 8, 0);
        ui_scrolls(M.rd_strip);
        lv_obj_remove_flag(M.rd_strip, LV_OBJ_FLAG_GESTURE_BUBBLE | LV_OBJ_FLAG_SCROLL_CHAIN);
        lv_obj_set_scroll_dir(M.rd_strip, LV_DIR_HOR);
        lv_obj_set_scrollbar_mode(M.rd_strip, LV_SCROLLBAR_MODE_OFF);
    }
    M.rd_at = -1;
    ui_action_btn(s_rail, "Play", "starscreen_radio_play", NULL, BTN_TAP);
    ui_action_btn(s_rail, "Stop", "starscreen_radio_stop", NULL, BTN_TAP);
    M.rd_ask = rd_takes_requests();
    if (M.rd_ask) ui_nav_btn(s_rail, "Request", ui_songs_cb, NULL, false);
    ui_action_btn(s_rail, "Vol +", "starscreen_radio_up", NULL, BTN_TAP);
    ui_action_btn(s_rail, "Vol -", "starscreen_radio_down", NULL, BTN_TAP);
    M.rd_art_gen = -1;
}

static void rd_wave_tap_cb(lv_event_t *e) {
    (void)e;
    vmfd_send_action("starscreen_radio_wave", 0);
}

// A long title gives way until everything beside the cover fits: smaller type first, then two lines
// that end in dots, then one; then the station's name goes (its logo is lit below). Before, a three-line title pushed the station's name off the top and
// the next show off the bottom.
static void rd_fit(void) {
    lv_obj_t *top = lv_obj_get_parent(M.rd_txt);
    if (lv_obj_get_height(top) <= 0) lv_obj_update_layout(top);
    int room = lv_obj_get_content_height(top);
    if (ui_portrait()) room -= lv_obj_get_height(M.rd_box) + UI_PAD;
    uint32_t h = (uint32_t)room * 31u + (lv_obj_has_flag(M.rd_show, LV_OBJ_FLAG_HIDDEN) ? 1u : 2u);
    if (M.rp_star && !lv_obj_has_flag(M.rp_star, LV_OBJ_FLAG_HIDDEN)) h += 4u;   // it takes some of the width
    lv_obj_t *all[] = {M.rd_station, M.rd_title, M.rd_show};
    for (int i = 0; i < 3; i++) {
        // (A title already cut short holds its dots, so it's the bridge's own text that's compared.)
        const char *a = i == 1 ? vmfd_get_s(VF_RADIO_TITLE) : lv_label_get_text(all[i]), *b = i == 1 ? vmfd_get_s(VF_RADIO_TITLE2) : NULL;
        for (const char *p = a ? a : ""; *p; p++) h = h * 33u ^ (uint8_t)*p;
        for (const char *p = b ? b : ""; *p; p++) h = h * 33u ^ (uint8_t)*p;
        h = h * 33u + 7u;
    }
    if (room <= 0 || h == M.rd_fit) return;
    M.rd_fit = h;
    const lv_font_t *small = F.value == F.body || g_compact ? F.label : F.body;
    bool tiny = lv_obj_get_width(M.rd_box) < 70;   // a one-line title from the start
    lv_obj_remove_flag(M.rd_station, LV_OBJ_FLAG_HIDDEN);
    for (int step = tiny ? 3 : 0; step < 4; step++) {
        const lv_font_t *f = tiny ? F.body : step ? small : g_compact ? F.body : F.value;
        lv_obj_set_style_text_font(M.rd_title, f, 0);
        if (step < 2) {
            lv_label_set_long_mode(M.rd_title, LV_LABEL_LONG_WRAP);
            lv_obj_set_height(M.rd_title, LV_SIZE_CONTENT);
        } else {
            int n = 4 - step;
            lv_obj_set_height(M.rd_title, n * lv_font_get_line_height(f) + (n - 1) * lv_obj_get_style_text_line_space(M.rd_title, 0));
            lv_label_set_long_mode(M.rd_title, LV_LABEL_LONG_DOT);
        }
        lv_obj_update_layout(M.rd_txt);
        if (lv_obj_get_height(M.rd_txt) <= room) return;
    }
    lv_obj_add_flag(M.rd_station, LV_OBJ_FLAG_HIDDEN);
}

static void update_radio(void) {
    if (!M.rd_txt) return;
    const char *st = vmfd_get_s(VF_RADIO_STATION), *tt = vmfd_get_s(VF_RADIO_TITLE);
    ui_set_text(M.rd_station, ui_up(st && *st ? st : "Radio"));
    const char *t2 = vmfd_get_s(VF_RADIO_TITLE2);
    char full[132];
    snprintf(full, sizeof full, "%s%s", tt ? tt : "", t2 ? t2 : "");
    ui_set_text(M.rd_title, full);
    float lv;
    bool on = vmfd_b(VF_RADIO_ON);
    const char *fq = vmfd_get_s(VF_RADIO_FREQ);
    char air[40];
    if (fq && *fq) snprintf(air, sizeof air, "%s, on the air", fq);
    else snprintf(air, sizeof air, "On the air");
    ui_set_text(M.rd_status, !on ? (M.rd_n || !M.rd_strip ? "Off. Tap Play or a station." : "Off. Tap Play to listen.") : fx_radio_level(0, &lv) ? air : "Tuning in...");
    rd_strip_update();
    played_update();
    if (M.rd_has != rp_known()) { M.rd_has = !M.rd_has; ui_rebuild_soon(); }
    if (M.rd_ask != rd_takes_requests()) {   // built again, so the buttons that stay share the room
        M.rd_ask = !M.rd_ask;
        ui_rebuild_soon();
    }
    {
        // The People's Radio's shows: the one on now, and the next.
        char a[FMAX][FLEN], b[FMAX][FLEN], s[176] = "";
        bool now = split(vmfd_get_s(VF_RADIO_SHOW), a) >= 2, next = split(vmfd_get_s(VF_RADIO_NEXT), b) >= 2;
        size_t l = 0;
        if (now) l = (size_t)snprintf(s, sizeof s, "On now: %s, %s", a[0], a[1]);
        if (next) snprintf(s + l, sizeof s - l, "%sNext: %s at %s", l ? "\n" : "", b[0], b[1]);
        ui_set_text(M.rd_show, s);
        // A small screen has no line to spare: the show takes the status line's place.
        show(M.rd_show, s[0] != 0 && !g_compact);
        if (g_compact && on && now) { snprintf(s, sizeof s, "%s %s", a[0], a[1]); ui_set_text(M.rd_status, s); }
    }
    rd_fit();
    // The cover, scaled to the box, when the bridge has one for this track.
    static lv_image_dsc_t pic;
    vmfd_planet_t pp;
    bool has = vmfd_planet(6, &pp) && pp.w > 0 && pp.h > 0;
    // (The box has no size yet on a page just built, as after a seat change or coming back to
    // Radio: lay it out first, or the cover is scaled to nothing and never redone.)
    if (has && (int32_t)pp.gen != M.rd_art_gen && lv_obj_get_width(M.rd_box) <= 0) lv_obj_update_layout(M.rd_box);
    if (has && (int32_t)pp.gen != M.rd_art_gen && lv_obj_get_width(M.rd_box) > 0) {
        M.rd_art_gen = (int32_t)pp.gen;
        memset(&pic, 0, sizeof pic);
        pic.header.magic = LV_IMAGE_HEADER_MAGIC;
        pic.header.cf = LV_COLOR_FORMAT_RGB565;
        pic.header.w = (uint32_t)pp.w;
        pic.header.h = (uint32_t)pp.h;
        pic.header.stride = (uint32_t)pp.w * 2;
        pic.data = (const uint8_t *)pp.px;
        pic.data_size = (uint32_t)pp.w * pp.h * 2;
        lv_image_cache_drop(&pic);
        lv_image_set_src(M.rd_art, &pic);
        int side = lv_obj_get_width(M.rd_box);
        uint32_t sc = (uint32_t)(256L * side / (pp.w > pp.h ? pp.w : pp.h));
        lv_image_set_scale(M.rd_art, sc);
        lv_obj_set_size(M.rd_art, (int32_t)((long)pp.w * sc / 256), (int32_t)((long)pp.h * sc / 256));
        lv_image_set_inner_align(M.rd_art, LV_IMAGE_ALIGN_CENTER);
        lv_obj_center(M.rd_art);
    }
    if (has == lv_obj_has_flag(M.rd_art, LV_OBJ_FLAG_HIDDEN)) {
        if (has) { lv_obj_remove_flag(M.rd_art, LV_OBJ_FLAG_HIDDEN); lv_obj_add_flag(M.rd_disc, LV_OBJ_FLAG_HIDDEN); }
        else { lv_obj_add_flag(M.rd_art, LV_OBJ_FLAG_HIDDEN); lv_obj_remove_flag(M.rd_disc, LV_OBJ_FLAG_HIDDEN); }
    }
    static uint32_t moved;
    if (!ui_may_move(&moved, 50)) return;
    if (!has) lv_obj_invalidate(M.rd_disc);
    if (M.rd_wave) lv_obj_invalidate(M.rd_wave);
}

// ---- Comms: what Game.log records (party, friends, the hangar, contract givers, the law) -------------------

static void comms_atc_cb(lv_event_t *e) {
    (void)e;
    vmfd_send_action("v_atc_request", 0);
}

static void build_comms(void) {
    int gap = UI_PAD;
    lv_obj_t *col = ui_box(s_content);
    lv_obj_set_size(col, LV_PCT(100), LV_PCT(100));
    lv_obj_set_flex_flow(col, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(col, g_compact ? 2 : 4, 0);
    lv_obj_t *list = panel(col, "messages", 1, true);
    M.cm_none = ui_label(list, F.body, T->dim, "No messages yet. Party invites, the hangar queue, contract givers and the law show up here.");
    lv_obj_set_width(M.cm_none, LV_PCT(100));
    lv_label_set_long_mode(M.cm_none, LV_LABEL_LONG_WRAP);
    for (int i = 0; i < 6; i++) {
        lv_obj_t *r = ui_box(list);
        M.cm_row[i] = r;
        lv_obj_set_size(r, LV_PCT(100), LV_SIZE_CONTENT);
        lv_obj_set_flex_flow(r, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(r, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_column(r, 8, 0);
        lv_obj_set_style_pad_ver(r, g_compact ? 2 : 5, 0);
        lv_obj_set_style_border_side(r, LV_BORDER_SIDE_BOTTOM, 0);
        lv_obj_set_style_border_width(r, 1, 0);
        lv_obj_set_style_border_color(r, lv_color_hex(T->line), 0);
        M.cm_kind[i] = ui_chip(r, "");
        lv_obj_set_width(M.cm_kind[i], g_compact ? 64 : 92);
        M.cm_text[i] = ui_label(r, g_compact ? F.small : F.body, T->text, "");
        lv_obj_set_flex_grow(M.cm_text[i], 1);
        lv_obj_set_width(M.cm_text[i], 1);
        one_line(M.cm_text[i]);
        M.cm_age[i] = ui_label(r, F.small, T->dim, "");
        lv_obj_add_flag(r, LV_OBJ_FLAG_HIDDEN);
    }
    lv_obj_t *btns = ui_box(col);
    lv_obj_set_size(btns, LV_PCT(100), LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(btns, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(btns, gap, 0);
    lv_obj_t *atc = cmd_btn(btns, "Request landing", comms_atc_cb, NULL, 1, g_compact ? 26 : 34);
    lv_obj_set_width(atc, g_compact ? 150 : 230);
}

static void update_comms(void) {
    static const struct { char k; const char *name; int sev; } KINDS[] = {
        {'A', "HANGAR", SEV_OK}, {'P', "PARTY", SEV_GOOD}, {'F', "FRIEND", SEV_GOOD},
        {'C', "CONTRACT", SEV_OK}, {'L', "LAW", SEV_WARNING}, {'M', "MEDICAL", SEV_CAUTION},
    };
    static const uint16_t ROWS[6] = {VF_COMMS_1, VF_COMMS_2, VF_COMMS_3, VF_COMMS_4, VF_COMMS_5, VF_COMMS_6};
    int shown = 0;
    for (int i = 0; i < 6; i++) {
        const char *v = vmfd_get_s(ROWS[i]);
        const char *bar = v ? strchr(v, '|') : NULL;
        if (!v || !*v || !bar) { lv_obj_add_flag(M.cm_row[i], LV_OBJ_FLAG_HIDDEN); continue; }
        lv_obj_remove_flag(M.cm_row[i], LV_OBJ_FLAG_HIDDEN);
        shown++;
        const char *name = "NOTE";
        int sev = SEV_NONE;
        for (size_t k = 0; k < sizeof KINDS / sizeof KINDS[0]; k++)
            if (KINDS[k].k == v[0]) { name = KINDS[k].name; sev = KINDS[k].sev; }
        ui_chip_set(M.cm_kind[i], name, sev);
        char age[8] = "";
        size_t n = (size_t)(bar - v - 1);
        if (n >= sizeof age) n = sizeof age - 1;
        memcpy(age, v + 1, n);
        age[n] = 0;
        ui_set_text(M.cm_age[i], age);
        ui_set_text(M.cm_text[i], bar + 1);
    }
    if (shown) lv_obj_add_flag(M.cm_none, LV_OBJ_FLAG_HIDDEN);
    else lv_obj_remove_flag(M.cm_none, LV_OBJ_FLAG_HIDDEN);
    hide_overflow(lv_obj_get_parent(M.cm_row[0]));   // small screens: whole rows only
}

// ---- Entry points -------------------------------------------------------------------------------------------

void more_build(int page, lv_obj_t *content, lv_obj_t *rail) {
    s_content = content;
    s_rail = rail;
    memset(&M, 0, sizeof M);
    M.r_selected = -1;
    switch (page) {
        case PG_CMBT: build_cmbt(); break;
        case PG_MSN: build_msn(); break;
        case PG_RES: build_res(); break;
        case PG_TRADE: build_trade(); break;
        case PG_WING: build_wing(); break;
        case PG_LOG: build_log(); break;
        case PG_RADIO: build_radio(); break;
        case PG_COMMS: build_comms(); break;
        default: break;
    }
}

void more_update(int page) {
    switch (page) {
        case PG_CMBT: update_cmbt(); break;
        case PG_MSN: update_msn(); break;
        case PG_RES: update_res(); break;
        case PG_TRADE: update_trade(); break;
        case PG_WING: update_wing(); break;
        case PG_LOG: update_log(); break;
        case PG_RADIO: update_radio(); break;
        case PG_COMMS: update_comms(); break;
        default: break;
    }
}
