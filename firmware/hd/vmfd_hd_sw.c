// Drawing at twice the size.
//
// The panel's pages are laid out for 800 x 480, in pixels, and an Android tablet showed that
// stretched to its own screen: soft text and stepped lines. Here everything is still laid out for
// 800 x 480, but each thing LVGL draws (a rectangle, a line, a word, a picture) is doubled as it's
// drawn, into a picture twice the size: text from fonts twice the size, lines and curves with twice
// the steps. Nothing moves, so every page and theme looks the same, only sharp.
//
// This file is compiled in place of LVGL's src/draw/sw/lv_draw_sw.c, which it includes with the
// functions that do the drawing replaced by the ones below.
#include "src/draw/sw/lv_draw_sw.h"
#include "src/draw/sw/lv_draw_sw_private.h"
#include "src/draw/lv_draw_private.h"
#include "src/draw/lv_draw_image_private.h"
#include "src/draw/lv_draw_mask_private.h"
#include "src/draw/lv_draw_buf_private.h"
#include "src/core/lv_global.h"
#include "src/misc/lv_area_private.h"
#include "vmfd_hd.h"
#include <string.h>
#include <stdlib.h>

const lv_font_t *vmfd_hd_font(const lv_font_t *f);   // vmfd_hd_font.c

static lv_draw_buf_t s_out;   // the whole screen, doubled

void vmfd_hd_init(uint16_t *fb, int w, int h) {
    lv_draw_buf_init(&s_out, (uint32_t)w * 2, (uint32_t)h * 2, LV_COLOR_FORMAT_RGB565, (uint32_t)w * 4, fb, (uint32_t)w * 2 * (uint32_t)h * 2 * 2);
}

typedef struct {
    lv_draw_sw_unit_t u;
    lv_layer_t layer;
    lv_area_t clip;
} twice_t;

static lv_area_t dbl(const lv_area_t *a) { return (lv_area_t){a->x1 * 2, a->y1 * 2, a->x2 * 2 + 1, a->y2 * 2 + 1}; }

// The drawing unit as it is, but its layer and clip area doubled.
static lv_draw_unit_t *twice(twice_t *t, lv_draw_unit_t *u) {
    memcpy(&t->u, u, sizeof t->u);
    t->layer = *u->target_layer;
    t->layer.buf_area = dbl(&t->layer.buf_area);
    if (!t->layer.parent) t->layer.draw_buf = &s_out;
    t->clip = dbl(u->clip_area);
    t->u.base_unit.target_layer = &t->layer;
    t->u.base_unit.clip_area = &t->clip;
    return &t->u.base_unit;
}

// Layers of their own (see-through or turned groups) are twice the size too.
static void *hd_alloc(lv_layer_t *layer) {
    if (layer->draw_buf) return layer->draw_buf->data;
    uint32_t w = (uint32_t)lv_area_get_width(&layer->buf_area) * 2, h = (uint32_t)lv_area_get_height(&layer->buf_area) * 2;
    layer->draw_buf = lv_draw_buf_create(w, h, layer->color_format, 0);
    if (!layer->draw_buf) return NULL;
    // (LVGL takes the layer's own height times the stride off this when it frees it.)
    LV_GLOBAL_DEFAULT()->draw_info.used_memory_for_layers_kb += (layer->draw_buf->header.stride * (h / 2) + 1023) / 1024;
    if (lv_color_format_has_alpha(layer->color_format)) lv_draw_buf_clear(layer->draw_buf, NULL);
    return layer->draw_buf->data;
}

static void hd_fill(lv_draw_unit_t *u, lv_draw_fill_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_fill_dsc_t d = *dsc;
    lv_area_t b = dbl(a);
    if (d.radius != LV_RADIUS_CIRCLE) d.radius *= 2;
    lv_draw_sw_fill(twice(&t, u), &d, &b);
}

static void hd_border(lv_draw_unit_t *u, const lv_draw_border_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_border_dsc_t d = *dsc;
    lv_area_t b = dbl(a);
    if (d.radius != LV_RADIUS_CIRCLE) d.radius *= 2;
    d.width *= 2;
    lv_draw_sw_border(twice(&t, u), &d, &b);
}

static void hd_box_shadow(lv_draw_unit_t *u, const lv_draw_box_shadow_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_box_shadow_dsc_t d = *dsc;
    lv_area_t b = dbl(a);
    if (d.radius != LV_RADIUS_CIRCLE) d.radius *= 2;
    d.width *= 2;
    d.spread *= 2;
    d.ofs_x *= 2;
    d.ofs_y *= 2;
    lv_draw_sw_box_shadow(twice(&t, u), &d, &b);
}

static void hd_label(lv_draw_unit_t *u, const lv_draw_label_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_label_dsc_t d = *dsc;
    lv_area_t b = dbl(a);
    d.font = vmfd_hd_font(d.font);
    d.line_space *= 2;
    d.letter_space *= 2;
    d.ofs_x *= 2;
    d.ofs_y *= 2;
    d.hint = NULL;   // measured at the usual size
    lv_draw_sw_label(twice(&t, u), &d, &b);
}

static void hd_arc(lv_draw_unit_t *u, const lv_draw_arc_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_arc_dsc_t d = *dsc;
    lv_area_t b = dbl(a);
    d.center.x *= 2;
    d.center.y *= 2;
    d.radius = (uint16_t)(d.radius * 2);
    d.width *= 2;
    lv_draw_sw_arc(twice(&t, u), &d, &b);
}

static void hd_line(lv_draw_unit_t *u, const lv_draw_line_dsc_t *dsc) {
    twice_t t;
    lv_draw_line_dsc_t d = *dsc;
    d.p1.x *= 2;
    d.p1.y *= 2;
    d.p2.x *= 2;
    d.p2.y *= 2;
    d.width *= 2;
    d.dash_width *= 2;
    d.dash_gap *= 2;
    lv_draw_sw_line(twice(&t, u), &d);
}

static void hd_triangle(lv_draw_unit_t *u, const lv_draw_triangle_dsc_t *dsc) {
    twice_t t;
    lv_draw_triangle_dsc_t d = *dsc;
    for (int i = 0; i < 3; i++) { d.p[i].x *= 2; d.p[i].y *= 2; }
    lv_draw_sw_triangle(twice(&t, u), &d);
}

static void hd_mask_rect(lv_draw_unit_t *u, const lv_draw_mask_rect_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_mask_rect_dsc_t d = *dsc;
    lv_area_t b = dbl(a);
    d.area = dbl(&d.area);
    if (d.radius != LV_RADIUS_CIRCLE) d.radius *= 2;
    lv_draw_sw_mask_rect(twice(&t, u), &d, &b);
}

// A picture: drawn at twice its scale. The area given to LVGL is always the picture's own size,
// scaled about a pivot in it, so it's placed for the scaled picture to land on the doubled area.
static void hd_image(lv_draw_unit_t *u, const lv_draw_image_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_image_dsc_t d = *dsc;
    if (d.tile) {
        // (Tiles can't be scaled: none of the pages use them.)
        lv_area_t b = dbl(a);
        d.image_area = dbl(&d.image_area);
        lv_draw_sw_image(twice(&t, u), &d, &b);
        return;
    }
    int32_t w = lv_area_get_width(a), h = lv_area_get_height(a);
    d.scale_x *= 2;
    d.scale_y *= 2;
    lv_area_t b = {a->x1 * 2 + d.pivot.x, a->y1 * 2 + d.pivot.y, 0, 0};
    b.x2 = b.x1 + w - 1;
    b.y2 = b.y1 + h - 1;
    if (lv_area_get_width(&d.image_area) >= 0) d.image_area = b;
    lv_draw_sw_image(twice(&t, u), &d, &b);
}

// A layer: its own picture is doubled already, so only where it goes is.
static void hd_layer(lv_draw_unit_t *u, const lv_draw_image_dsc_t *dsc, const lv_area_t *a) {
    twice_t t;
    lv_draw_image_dsc_t d = *dsc;
    lv_area_t b = dbl(a);
    d.pivot.x *= 2;
    d.pivot.y *= 2;
    if (lv_area_get_width(&d.image_area) >= 0) d.image_area = dbl(&d.image_area);
    lv_draw_sw_layer(twice(&t, u), &d, &b);
}

#define lv_draw_layer_alloc_buf hd_alloc
#define lv_draw_sw_fill hd_fill
#define lv_draw_sw_border hd_border
#define lv_draw_sw_box_shadow hd_box_shadow
#define lv_draw_sw_label hd_label
#define lv_draw_sw_image hd_image
#define lv_draw_sw_arc hd_arc
#define lv_draw_sw_line hd_line
#define lv_draw_sw_triangle hd_triangle
#define lv_draw_sw_layer hd_layer
#define lv_draw_sw_mask_rect hd_mask_rect
#include "src/draw/sw/lv_draw_sw.c"
