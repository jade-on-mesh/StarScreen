# Drawing at twice the size (vmfd_hd_sw.c). Include after LVGL_SRC is listed and before the lvgl
# library is made; HD_DIR is this folder.
list(FILTER LVGL_SRC EXCLUDE REGEX "/draw/sw/lv_draw_sw\\.c$")
list(APPEND LVGL_SRC "${HD_DIR}/vmfd_hd_sw.c" "${HD_DIR}/vmfd_hd_font.c")
file(GLOB HD_TTF "${HD_DIR}/fonts/*.ttf")
set_source_files_properties("${HD_DIR}/vmfd_hd_font.c" PROPERTIES COMPILE_DEFINITIONS "VMFD_HD_FONTS=\"${HD_DIR}/fonts\"" OBJECT_DEPENDS "${HD_TTF}")
