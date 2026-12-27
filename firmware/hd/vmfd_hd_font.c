// The fonts at twice the size, for vmfd_hd_sw.c.
//
// The text is laid out with the usual fonts (LVGL's, whole pixels at 800 x 480), so every letter
// here takes exactly twice the room of the usual one: nothing wraps or moves. Its shape comes from
// the same typeface at twice the size: the font already in the app when there is one (12 and 24,
// 14 and 28 ...), and for the big sizes the typeface itself (fonts/*.ttf, only the letters used).
#include "lvgl.h"
#include "src/font/lv_font_fmt_txt.h"
#include <stdlib.h>
#include <string.h>

#define STBTT_STATIC
#define STB_TRUETYPE_IMPLEMENTATION
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-function"
#include "src/libs/tiny_ttf/stb_truetype_htcw.h"
#pragma GCC diagnostic pop

// The typefaces, put into the program as they are.
#define TTF(n) \
    __asm__(".section .rodata\n.balign 16\n.global vmfd_ttf_" #n "\nvmfd_ttf_" #n ":\n.incbin \"" VMFD_HD_FONTS "/vmfd_" #n ".ttf\"\n.byte 0\n.previous\n"); \
    extern const unsigned char vmfd_ttf_##n[];
TTF(ant)
TTF(aw)
TTF(barlow_c)
TTF(barlow_ci)
TTF(cp)
TTF(exo)
TTF(exoi)
TTF(kode)
TTF(mono)
TTF(orb)
TTF(sofia)
TTF(sq)
TTF(tit)
TTF(wide)
TTF(montserrat)

extern const lv_font_t vmfd_ant_12, vmfd_ant_14, vmfd_ant_16, vmfd_ant_20, vmfd_ant_24, vmfd_ant_28, vmfd_ant_32, vmfd_ant_40, vmfd_ant_48;
extern const lv_font_t vmfd_aw_12, vmfd_aw_14, vmfd_aw_16, vmfd_aw_20, vmfd_aw_24, vmfd_aw_28, vmfd_aw_32, vmfd_aw_40, vmfd_aw_48;
extern const lv_font_t vmfd_barlow_c_12, vmfd_barlow_c_14, vmfd_barlow_c_16, vmfd_barlow_c_20, vmfd_barlow_c_24, vmfd_barlow_c_28, vmfd_barlow_c_32, vmfd_barlow_c_40, vmfd_barlow_c_48;
extern const lv_font_t vmfd_barlow_ci_12, vmfd_barlow_ci_14, vmfd_barlow_ci_16, vmfd_barlow_ci_20, vmfd_barlow_ci_24, vmfd_barlow_ci_28, vmfd_barlow_ci_32, vmfd_barlow_ci_40, vmfd_barlow_ci_48;
extern const lv_font_t vmfd_cp_12, vmfd_cp_14, vmfd_cp_16, vmfd_cp_20, vmfd_cp_24, vmfd_cp_28, vmfd_cp_32, vmfd_cp_40, vmfd_cp_48;
extern const lv_font_t vmfd_exo_12, vmfd_exo_14, vmfd_exo_16, vmfd_exo_20, vmfd_exo_24, vmfd_exo_28, vmfd_exo_32, vmfd_exo_40, vmfd_exo_48;
extern const lv_font_t vmfd_exoi_12, vmfd_exoi_14, vmfd_exoi_16, vmfd_exoi_20, vmfd_exoi_24, vmfd_exoi_28, vmfd_exoi_32, vmfd_exoi_40, vmfd_exoi_48;
extern const lv_font_t vmfd_kode_12, vmfd_kode_14, vmfd_kode_16, vmfd_kode_20, vmfd_kode_24, vmfd_kode_28, vmfd_kode_32, vmfd_kode_40, vmfd_kode_48;
extern const lv_font_t vmfd_mono_12, vmfd_mono_14, vmfd_mono_16, vmfd_mono_20, vmfd_mono_24, vmfd_mono_28, vmfd_mono_32, vmfd_mono_40, vmfd_mono_48;
extern const lv_font_t vmfd_orb_12, vmfd_orb_14, vmfd_orb_16, vmfd_orb_20, vmfd_orb_24, vmfd_orb_28, vmfd_orb_32, vmfd_orb_40, vmfd_orb_48;
extern const lv_font_t vmfd_sofia_12, vmfd_sofia_14, vmfd_sofia_16, vmfd_sofia_20, vmfd_sofia_24, vmfd_sofia_28, vmfd_sofia_32, vmfd_sofia_40, vmfd_sofia_48;
extern const lv_font_t vmfd_sq_12, vmfd_sq_14, vmfd_sq_16, vmfd_sq_20, vmfd_sq_24, vmfd_sq_28, vmfd_sq_32, vmfd_sq_40, vmfd_sq_48;
extern const lv_font_t vmfd_tit_12, vmfd_tit_14, vmfd_tit_16, vmfd_tit_20, vmfd_tit_24, vmfd_tit_28, vmfd_tit_32, vmfd_tit_40, vmfd_tit_48;
extern const lv_font_t vmfd_wide_12, vmfd_wide_14, vmfd_wide_16, vmfd_wide_20, vmfd_wide_24, vmfd_wide_28, vmfd_wide_32, vmfd_wide_40, vmfd_wide_48;

typedef struct hd_font {
    lv_font_t font;            // what LVGL sees
    const lv_font_t *small;    // the usual one: which letters, and how much room each takes
    const lv_font_t *big;      // twice its size, or
    const unsigned char *ttf;  // the typeface, at px
    int px;
    stbtt_fontinfo *info;
    float scale;
    struct hd_font *next;
} hd_font_t;

static const struct { const lv_font_t *small, *big; const unsigned char *ttf; int px; } PAIRS[] = {
#define FAMILY(n) \
    {&vmfd_##n##_12, &vmfd_##n##_24, NULL, 0}, {&vmfd_##n##_14, &vmfd_##n##_28, NULL, 0}, {&vmfd_##n##_16, &vmfd_##n##_32, NULL, 0}, \
    {&vmfd_##n##_20, &vmfd_##n##_40, NULL, 0}, {&vmfd_##n##_24, &vmfd_##n##_48, NULL, 0}, {&vmfd_##n##_28, NULL, vmfd_ttf_##n, 56}, \
    {&vmfd_##n##_32, NULL, vmfd_ttf_##n, 64}, {&vmfd_##n##_40, NULL, vmfd_ttf_##n, 80}, {&vmfd_##n##_48, NULL, vmfd_ttf_##n, 96},
    FAMILY(ant)
    FAMILY(aw)
    FAMILY(barlow_c)
    FAMILY(barlow_ci)
    FAMILY(cp)
    FAMILY(exo)
    FAMILY(exoi)
    FAMILY(kode)
    FAMILY(mono)
    FAMILY(orb)
    FAMILY(sofia)
    FAMILY(sq)
    FAMILY(tit)
    FAMILY(wide)
    {&lv_font_montserrat_10, &lv_font_montserrat_20, NULL, 0}, {&lv_font_montserrat_12, &lv_font_montserrat_24, NULL, 0},
    {&lv_font_montserrat_14, &lv_font_montserrat_28, NULL, 0}, {&lv_font_montserrat_16, &lv_font_montserrat_32, NULL, 0},
    {&lv_font_montserrat_20, &lv_font_montserrat_40, NULL, 0}, {&lv_font_montserrat_24, &lv_font_montserrat_48, NULL, 0},
    {&lv_font_montserrat_28, NULL, vmfd_ttf_montserrat, 56}, {&lv_font_montserrat_32, NULL, vmfd_ttf_montserrat, 64},
    {&lv_font_montserrat_40, NULL, vmfd_ttf_montserrat, 80}, {&lv_font_montserrat_48, NULL, vmfd_ttf_montserrat, 96},
};

// Where a letter's shape comes from (kept in the glyph's `entry`, which nothing else uses here).
enum { FROM_BIG = 1, FROM_TTF, FROM_SMALL };

static bool glyph_dsc(const lv_font_t *f, lv_font_glyph_dsc_t *out, uint32_t letter, uint32_t next) {
    const hd_font_t *h = f->dsc;
    lv_font_glyph_dsc_t s = {0};
    if (!h->small->get_glyph_dsc(h->small, &s, letter, next)) return false;
    int adv = s.adv_w * 2;
    if (h->big) {
        lv_font_glyph_dsc_t b = {0};
        if (h->big->get_glyph_dsc(h->big, &b, letter, next) && !b.is_placeholder) {
            *out = b;
            // Its own width is a hair off twice the small one's: centred in that.
            out->ofs_x = (int16_t)(b.ofs_x + (adv - b.adv_w) / 2);
            out->adv_w = (uint16_t)adv;
            out->entry = (lv_cache_entry_t *)(uintptr_t)FROM_BIG;
            return true;
        }
    }
    if (h->info) {
        int g = stbtt_FindGlyphIndex(h->info, (int)letter), x0, y0, x1, y1, aw, lsb;
        if (g) {
            stbtt_GetGlyphHMetrics(h->info, g, &aw, &lsb);
            stbtt_GetGlyphBitmapBox(h->info, g, h->scale, h->scale, &x0, &y0, &x1, &y1);
            memset(out, 0, sizeof *out);
            out->adv_w = (uint16_t)adv;
            out->box_w = (uint16_t)(x1 - x0);
            out->box_h = (uint16_t)(y1 - y0);
            out->ofs_x = (int16_t)(x0 + (adv - (int)(aw * h->scale + 0.5f)) / 2);
            out->ofs_y = (int16_t)-y1;
            out->format = LV_FONT_GLYPH_FORMAT_A8;
            out->gid.index = (uint32_t)g;
            out->entry = (lv_cache_entry_t *)(uintptr_t)FROM_TTF;
            return true;
        }
    }
    // No bigger one (a symbol): the small one, its pixels doubled and smoothed.
    *out = s;
    out->adv_w = (uint16_t)adv;
    out->box_w = (uint16_t)(s.box_w * 2);
    out->box_h = (uint16_t)(s.box_h * 2);
    out->ofs_x = (int16_t)(s.ofs_x * 2);
    out->ofs_y = (int16_t)(s.ofs_y * 2);
    out->format = LV_FONT_GLYPH_FORMAT_A8;
    out->entry = (lv_cache_entry_t *)(uintptr_t)FROM_SMALL;
    return true;
}

static const void *glyph_bitmap(lv_font_glyph_dsc_t *g, lv_draw_buf_t *buf) {
    const hd_font_t *h = g->resolved_font->dsc;
    int from = (int)(uintptr_t)g->entry;
    lv_font_glyph_dsc_t c = *g;
    c.entry = NULL;
    if (from == FROM_BIG) {
        c.resolved_font = h->big;
        return h->big->get_glyph_bitmap(&c, buf);
    }
    if (from == FROM_TTF) {
        lv_draw_buf_clear(buf, NULL);
        stbtt_MakeGlyphBitmap(h->info, buf->data, g->box_w, g->box_h, (int)buf->header.stride, h->scale, h->scale, (int)g->gid.index);
        return buf;
    }
    int w = g->box_w / 2, hh = g->box_h / 2;
    c.resolved_font = h->small;
    c.box_w = (uint16_t)w;
    c.box_h = (uint16_t)hh;
    lv_draw_buf_t *sm = lv_draw_buf_create((uint32_t)w, (uint32_t)(hh < 8 ? 8 : hh), LV_COLOR_FORMAT_A8, 0);
    if (!sm) return NULL;
    const lv_draw_buf_t *got = h->small->get_glyph_bitmap(&c, sm);
    if (got) {
        const uint8_t *p = got->data;
        int st = (int)got->header.stride;
        for (int y = 0; y < g->box_h; y++) {
            uint8_t *o = buf->data + (size_t)y * buf->header.stride;
            // Half-way between the pixels either side, both ways.
            int y0 = (y - 1) >> 1, fy = (y & 1) ? 1 : 3;
            for (int x = 0; x < g->box_w; x++) {
                int x0 = (x - 1) >> 1, fx = (x & 1) ? 1 : 3;
                #define AT(xx, yy) ((xx) < 0 || (yy) < 0 || (xx) >= w || (yy) >= hh ? 0 : p[(yy) * st + (xx)])
                int a = AT(x0, y0) * (4 - fx) + AT(x0 + 1, y0) * fx, b = AT(x0, y0 + 1) * (4 - fx) + AT(x0 + 1, y0 + 1) * fx;
                #undef AT
                int v = (a * (4 - fy) + b * fy) / 16;
                // A little contrast back: smooth, but not blurred.
                v = (v - 64) * 2;
                o[x] = (uint8_t)(v < 0 ? 0 : v > 255 ? 255 : v);
            }
        }
    }
    lv_draw_buf_destroy(sm);
    return got ? buf : NULL;
}

static hd_font_t *volatile s_fonts;

const lv_font_t *vmfd_hd_font(const lv_font_t *f) {
    if (!f) return NULL;
    for (hd_font_t *h = s_fonts; h; h = h->next) if (h->small == f) return &h->font;
    hd_font_t *h = calloc(1, sizeof *h);
    if (!h) return f;
    h->small = f;
    for (size_t i = 0; i < sizeof PAIRS / sizeof PAIRS[0]; i++) {
        if (PAIRS[i].small != f) continue;
        h->big = PAIRS[i].big;
        h->ttf = PAIRS[i].ttf;
        h->px = PAIRS[i].px;
    }
    if (h->ttf) {
        h->info = calloc(1, sizeof *h->info);
        if (h->info && stbtt_InitFont(h->info, h->ttf, 0)) h->scale = stbtt_ScaleForMappingEmToPixels(h->info, (float)h->px);
        else { free(h->info); h->info = NULL; }
    }
    h->font = *f;
    h->font.get_glyph_dsc = glyph_dsc;
    h->font.get_glyph_bitmap = glyph_bitmap;
    h->font.release_glyph = NULL;
    h->font.line_height = f->line_height * 2;
    h->font.base_line = f->base_line * 2;
    h->font.underline_position = (int8_t)(f->underline_position * 2);
    h->font.underline_thickness = (int8_t)(f->underline_thickness * 2);
    h->font.dsc = h;
    h->font.fallback = vmfd_hd_font(f->fallback);
    // (Drawing may be on two threads: the same font made twice does no harm.)
    hd_font_t *was;
    do { was = s_fonts; h->next = was; } while (!__sync_bool_compare_and_swap(&s_fonts, was, h));
    return &h->font;
}
