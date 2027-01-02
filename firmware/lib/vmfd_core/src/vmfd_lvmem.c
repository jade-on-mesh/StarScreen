// Drawing memory on the classic ESP32 boards (the CYDs). LVGL has its own fixed pool there
// (lv_conf.h), and a full page in some styles needs more than it holds. What doesn't fit is taken
// from the chip's own heap instead of failing: LVGL has no way on when memory runs out.
// The linker sends LVGL's three calls here (-Wl,--wrap, platformio.ini).
#ifdef VMFD_LV_BUILTIN_MEM
#include <stdlib.h>
#include <string.h>
#include "lvgl.h"
#include "vmfd_internal.h"

#ifdef ESP_PLATFORM
#include "esp_heap_caps.h"
#define TAKE(n) heap_caps_malloc(n, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)
#else
// (On a PC, VMFD_HEAP_KB makes it as tight as on a board.)
static size_t s_out;
static void *take(size_t n) {
    const char *kb = getenv("VMFD_HEAP_KB");
    return kb && s_out + n > (size_t)atoi(kb) * 1024 ? NULL : malloc(n);
}
#define TAKE(n) take(n)
#endif

// Each loan: a mark and its size, and in a list, so a pointer is known for what it is.
typedef struct loan { struct loan *next, *prev; size_t size, pad; } loan_t;
static loan_t *s_loans;
static size_t s_out, s_most;

void *__real_lv_malloc_core(size_t size);
void *__real_lv_realloc_core(void *p, size_t size);
void __real_lv_free_core(void *p);

static loan_t *loan_of(const void *p) {
    for (loan_t *l = s_loans; l; l = l->next) if ((const void *)(l + 1) == p) return l;
    return NULL;
}

static void *borrow(size_t size) {
    loan_t *l = TAKE(sizeof *l + size);
    if (!l) return NULL;
    l->size = size;
    l->prev = NULL;
    l->next = s_loans;
    if (s_loans) s_loans->prev = l;
    s_loans = l;
    s_out += size;
    if (s_out > s_most) s_most = s_out;
    return l + 1;
}

static void give_back(loan_t *l) {
    if (l->prev) l->prev->next = l->next; else s_loans = l->next;
    if (l->next) l->next->prev = l->prev;
    s_out -= l->size;
    free(l);
}

void *__wrap_lv_malloc_core(size_t size) {
    void *p = __real_lv_malloc_core(size);
    return p ? p : borrow(size);
}

void *__wrap_lv_realloc_core(void *p, size_t size) {
    loan_t *l = s_loans ? loan_of(p) : NULL;
    if (!l) {
        void *q = __real_lv_realloc_core(p, size);
        if (q || !size) return q;
        q = borrow(size);
        // (The pool knows how long the old piece is.)
        if (q && p) {
            extern size_t lv_tlsf_block_size(void *ptr);
            size_t was = lv_tlsf_block_size(p);
            memcpy(q, p, was < size ? was : size);
            __real_lv_free_core(p);
        }
        return q;
    }
    void *q = __wrap_lv_malloc_core(size);
    if (!q) return NULL;
    memcpy(q, p, l->size < size ? l->size : size);
    give_back(l);
    return q;
}

void __wrap_lv_free_core(void *p) {
    loan_t *l = s_loans ? loan_of(p) : NULL;
    if (l) give_back(l); else __real_lv_free_core(p);
}

size_t vmfd_lvmem_most(void) { return s_most; }
#else
typedef int vmfd_lvmem_not_used;   // the other boards: nothing here
#endif
