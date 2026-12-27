// Faster colour blending for 16-bit screens, plugged into LVGL (lv_conf.h: LV_DRAW_SW_ASM_CUSTOM).
//
// LVGL calls a function for every pixel it blends, in another file, so the compiler can't fold it
// into the loop: a fifth to a third of all the drawing went there. These do the same sums, to the
// bit (sim/blend_test.c compares them), with the parts that don't change worked out once and the
// see-through stretches of a mask skipped four pixels at a time.
// (LVGL includes this in several of its files; only the blending ones have the types it needs.)
#if !defined(VMFD_BLEND_H) && defined(LV_DRAW_SW_BLEND_PRIVATE_H)
#define VMFD_BLEND_H
#include <stdint.h>
#include <stdbool.h>

// lv_color_16_16_mix with the colour already spread out (fg) and mix not 0 or 255.
static inline uint16_t vmfd_mix(uint32_t fg, uint16_t c, uint32_t mix) {
    mix = (mix + 4) >> 3;
    uint32_t bg = (c | ((uint32_t)c << 16)) & 0x7E0F81Fu;
    uint32_t r = ((((fg - bg) * mix) >> 5) + bg) & 0x7E0F81Fu;
    return (uint16_t)((r >> 16) | r);
}

static inline uint32_t vmfd_spread(uint16_t c) { return (c | ((uint32_t)c << 16)) & 0x7E0F81Fu; }

// One colour, see-through by the same amount everywhere.
static inline lv_result_t vmfd_blend_opa(lv_draw_sw_blend_fill_dsc_t *d) {
    uint16_t c16 = lv_color_to_u16(d->color), *o = d->dest_buf;
    uint32_t fg = vmfd_spread(c16), mix = d->opa;
    if (mix == 0) return LV_RESULT_OK;
    int32_t w = d->dest_w;
    // Backgrounds are mostly flat: the last answer often does again, for two pixels at once.
    uint32_t last = 0, res = 0;
    bool have = false;
    #define ONE(p) do { uint16_t c_ = *(p); if (c_ != c16) *(p) = vmfd_mix(fg, c_, mix); } while (0)
    for (int32_t y = d->dest_h; y > 0; y--) {
        uint16_t *p = o, *end = o + w;
        if (((uintptr_t)p & 2) && p < end) { ONE(p); p++; }
        for (; p + 2 <= end; p += 2) {
            uint32_t *two = (uint32_t *)(void *)p, c = *two;
            if (!have || c != last) {
                last = c;
                have = true;
                uint16_t lo = (uint16_t)c, hi = (uint16_t)(c >> 16);
                lo = lo == c16 ? c16 : vmfd_mix(fg, lo, mix);
                hi = hi == c16 ? c16 : vmfd_mix(fg, hi, mix);
                res = lo | (uint32_t)hi << 16;
            }
            *two = res;
        }
        if (p < end) ONE(p);
        o = (uint16_t *)((uint8_t *)o + d->dest_stride);
    }
    #undef ONE
    return LV_RESULT_OK;
}

// One colour through a mask (text, lines, rounded corners).
static inline lv_result_t vmfd_blend_mask(lv_draw_sw_blend_fill_dsc_t *d, uint32_t opa) {
    uint16_t c16 = lv_color_to_u16(d->color), *o = d->dest_buf;
    uint32_t fg = vmfd_spread(c16);
    const uint8_t *m = d->mask_buf;
    int32_t w = d->dest_w;
    #define ONE(i) do { \
        uint32_t a_ = m[i]; \
        if (opa != 256) a_ = (a_ * opa) >> 8; \
        if (a_ == 255) o[i] = c16; \
        else if (a_) { uint16_t c_ = o[i]; if (c_ != c16) o[i] = vmfd_mix(fg, c_, a_); } \
    } while (0)
    for (int32_t y = d->dest_h; y > 0; y--) {
        int32_t x = 0;
        while (x < w && ((uintptr_t)(m + x) & 3)) { ONE(x); x++; }
        for (; x + 4 <= w; x += 4) {
            uint32_t four = *(const uint32_t *)(const void *)(m + x);
            if (!four) continue;
            if (opa == 256 && four == 0xFFFFFFFFu) { o[x] = o[x + 1] = o[x + 2] = o[x + 3] = c16; continue; }
            ONE(x); ONE(x + 1); ONE(x + 2); ONE(x + 3);
        }
        for (; x < w; x++) ONE(x);
        o = (uint16_t *)((uint8_t *)o + d->dest_stride);
        m += d->mask_stride;
    }
    #undef ONE
    return LV_RESULT_OK;
}

// A picture with its own see-through parts (the holograms): most of one is empty.
static inline lv_result_t vmfd_blend_argb(lv_draw_sw_blend_image_dsc_t *d) {
    if (((uintptr_t)d->src_buf | (uintptr_t)d->src_stride) & 3) return LV_RESULT_INVALID;
    const uint32_t *s = (const uint32_t *)d->src_buf;
    uint16_t *o = d->dest_buf;
    int32_t w = d->dest_w;
    for (int32_t y = d->dest_h; y > 0; y--) {
        for (int32_t x = 0; x < w; x++) {
            uint32_t p = s[x], a = p >> 24;
            if (!a) continue;
            uint32_t r = (p >> 19) & 0x1F, g = (p >> 10) & 0x3F, b = (p >> 3) & 0x1F;
            if (a != 255) {
                uint32_t c = o[x], n = 255 - a;
                o[x] = (uint16_t)((((r * a + ((c >> 11) & 0x1F) * n) << 3) & 0xF800) + (((g * a + ((c >> 5) & 0x3F) * n) >> 3) & 0x07E0) + ((b * a + (c & 0x1F) * n) >> 8));
            } else {
                o[x] = (uint16_t)(r << 11 | g << 5 | b);
            }
        }
        o = (uint16_t *)((uint8_t *)o + d->dest_stride);
        s = (const uint32_t *)((const uint8_t *)s + d->src_stride);
    }
    return LV_RESULT_OK;
}

#define LV_DRAW_SW_COLOR_BLEND_TO_RGB565_WITH_OPA(dsc) vmfd_blend_opa(dsc)
#define LV_DRAW_SW_COLOR_BLEND_TO_RGB565_WITH_MASK(dsc) vmfd_blend_mask(dsc, 256)
#define LV_DRAW_SW_COLOR_BLEND_TO_RGB565_MIX_MASK_OPA(dsc) vmfd_blend_mask(dsc, (dsc)->opa)
#define LV_DRAW_SW_ARGB8888_BLEND_NORMAL_TO_RGB565(dsc) vmfd_blend_argb(dsc)

#endif
