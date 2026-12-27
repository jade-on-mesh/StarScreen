// Compares vmfd_blend.h with LVGL's own blending, bit for bit, on random pictures.
//   cc -O2 -DLV_CONF_INCLUDE_SIMPLE -I firmware/include -I <lvgl> sim/blend_test.c -o blend_test && ./blend_test
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "lvgl.h"
#include "src/draw/sw/blend/lv_draw_sw_blend_private.h"
#include "vmfd_blend.h"

// LVGL 9.2's own sums (lv_color.c, lv_draw_sw_blend_to_rgb565.c).
static uint16_t mix16(uint16_t c1, uint16_t c2, uint8_t mix) {
    if (mix == 255) return c1;
    if (mix == 0) return c2;
    if (c1 == c2) return c1;
    mix = (uint32_t)((uint32_t)mix + 4) >> 3;
    uint32_t bg = (uint32_t)(c2 | ((uint32_t)c2 << 16)) & 0x7E0F81F, fg = (uint32_t)(c1 | ((uint32_t)c1 << 16)) & 0x7E0F81F;
    uint32_t r = ((((fg - bg) * mix) >> 5) + bg) & 0x7E0F81F;
    return (uint16_t)((r >> 16) | r);
}
static uint16_t mix24(const uint8_t *c1, uint16_t c2, uint8_t mix) {
    if (mix == 0) return c2;
    if (mix == 255) return (uint16_t)(((c1[2] & 0xF8) << 8) + ((c1[1] & 0xFC) << 3) + ((c1[0] & 0xF8) >> 3));
    uint8_t inv = 255 - mix;
    return (uint16_t)(((((c1[2] >> 3) * mix + ((c2 >> 11) & 0x1F) * inv) << 3) & 0xF800) + ((((c1[1] >> 2) * mix + ((c2 >> 5) & 0x3F) * inv) >> 3) & 0x07E0) +
                      (((c1[0] >> 3) * mix + (c2 & 0x1F) * inv) >> 8));
}
uint16_t lv_color_to_u16(lv_color_t c) { return (uint16_t)(((c.red & 0xF8) << 8) + ((c.green & 0xFC) << 3) + ((c.blue & 0xF8) >> 3)); }

enum { W = 61, H = 9, PAD = 4 };
int main(void) {
    static uint16_t a[H][W + PAD], b[H][W + PAD];
    static uint8_t mask[H][W + PAD];
    static uint32_t img[H][W + PAD];
    int bad = 0;
    for (int t = 0; t < 40000; t++) {
        for (int y = 0; y < H; y++) for (int x = 0; x < W + PAD; x++) {
            a[y][x] = b[y][x] = (uint16_t)(rand() % 3 ? 0x1234 : rand());
            int r = rand() % 4;
            mask[y][x] = r == 0 ? 0 : r == 1 ? 255 : (uint8_t)rand();
            if ((t & 3) == 0 && x > 8 && x < 40) mask[y][x] = 0;
            img[y][x] = ((uint32_t)rand() & 0xFFFFFF) | (uint32_t)(r == 0 ? 0 : r == 1 ? 255 : rand() & 255) << 24;
        }
        int ox = rand() % PAD, mx = rand() % PAD, w = 1 + rand() % W;
        uint8_t opa = (uint8_t)(rand() % LV_OPA_MAX);
        lv_color_t col = {(uint8_t)rand(), (uint8_t)rand(), (uint8_t)rand()};
        if (rand() % 5 == 0) { col.red = 0x10; col.green = 0x44; col.blue = 0xA0; }   // the background's own colour
        uint16_t c = lv_color_to_u16(col);
        lv_draw_sw_blend_fill_dsc_t f = {0};
        f.dest_buf = &b[0][ox]; f.dest_w = w; f.dest_h = H; f.dest_stride = sizeof b[0];
        f.color = col; f.opa = opa; f.mask_buf = &mask[0][mx]; f.mask_stride = sizeof mask[0];
        lv_draw_sw_blend_image_dsc_t im = {0};
        im.dest_buf = f.dest_buf; im.dest_w = w; im.dest_h = H; im.dest_stride = sizeof b[0];
        im.src_buf = &img[0][mx]; im.src_stride = sizeof img[0]; im.opa = 255;
        int kind = t % 4;
        if (kind == 0) LV_DRAW_SW_COLOR_BLEND_TO_RGB565_WITH_OPA(&f);
        if (kind == 1) LV_DRAW_SW_COLOR_BLEND_TO_RGB565_WITH_MASK(&f);
        if (kind == 2) LV_DRAW_SW_COLOR_BLEND_TO_RGB565_MIX_MASK_OPA(&f);
        if (kind == 3) LV_DRAW_SW_ARGB8888_BLEND_NORMAL_TO_RGB565(&im);
        for (int y = 0; y < H; y++) for (int x = 0; x < w; x++) {
            uint16_t *p = &a[y][ox + x];
            uint8_t m = mask[y][mx + x];
            *p = kind == 0 ? mix16(c, *p, opa) : kind == 1 ? mix16(c, *p, m) : kind == 2 ? mix16(c, *p, (uint8_t)LV_OPA_MIX2(m, opa))
                           : mix24((const uint8_t *)&img[y][mx + x], *p, (uint8_t)(img[y][mx + x] >> 24));
        }
        if (memcmp(a, b, sizeof a)) { bad++; if (bad < 5) printf("differs: kind %d, w %d\n", kind, w); }
    }
    printf(bad ? "%d of 40000 differ\n" : "blending matches LVGL's\n", bad);
    return bad != 0;
}
