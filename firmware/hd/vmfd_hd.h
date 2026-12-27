// Drawing at twice the size, for screens with the pixels and the power for it (the Android app).
#pragma once
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
// Gives the drawing somewhere to go: a picture of 2w x 2h, RGB565. Call after lv_init().
void vmfd_hd_init(uint16_t *fb, int w, int h);
#ifdef __cplusplus
}
#endif
