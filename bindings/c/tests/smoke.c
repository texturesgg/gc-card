/*
 * C99 (with -Dbool=int) and C++17 ABI smoke & conformance test for gc_card.h.
 * Ports the full test suite from host/tests/sdk_card.c and verifies ABI struct
 * layouts, unmount/remount, format, rollback guard, and async delivery order.
 */
#define _CRT_SECURE_NO_WARNINGS
#include "gc_card.h"

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifdef _WIN32
#include <direct.h>
#include <process.h>
#define getpid _getpid
#define make_dir(p) _mkdir(p)
#else
#include <sys/stat.h>
#include <unistd.h>
#define make_dir(p) mkdir((p), 0700)
#endif

/* Compile-time ABI layout assertions matching origin/main:host/sdk/include/dolphin/card.h 1:1. */
#define GC_STATIC_ASSERT(name, cond) typedef char gc_static_assert_##name[(cond) ? 1 : -1]

GC_STATIC_ASSERT(card_file_info_size, sizeof(CARDFileInfo) == 0x14);
GC_STATIC_ASSERT(card_file_info_chan, offsetof(CARDFileInfo, chan) == 0x00);
GC_STATIC_ASSERT(card_file_info_file_no, offsetof(CARDFileInfo, fileNo) == 0x04);
GC_STATIC_ASSERT(card_file_info_offset, offsetof(CARDFileInfo, offset) == 0x08);
GC_STATIC_ASSERT(card_file_info_length, offsetof(CARDFileInfo, length) == 0x0C);
GC_STATIC_ASSERT(card_file_info_iblock, offsetof(CARDFileInfo, iBlock) == 0x10);

GC_STATIC_ASSERT(card_dir_size, sizeof(CARDDir) == 0x40);
GC_STATIC_ASSERT(card_dir_time, offsetof(CARDDir, time) == 0x28);
GC_STATIC_ASSERT(card_dir_comment_addr, offsetof(CARDDir, commentAddr) == 0x3C);

GC_STATIC_ASSERT(card_stat_size, sizeof(CARDStat) == 0x6C);
GC_STATIC_ASSERT(card_stat_length, offsetof(CARDStat, length) == 0x20);
GC_STATIC_ASSERT(card_stat_time, offsetof(CARDStat, time) == 0x24);
GC_STATIC_ASSERT(card_stat_game_name, offsetof(CARDStat, gameName) == 0x28);
GC_STATIC_ASSERT(card_stat_company, offsetof(CARDStat, company) == 0x2C);
GC_STATIC_ASSERT(card_stat_banner_format, offsetof(CARDStat, bannerFormat) == 0x2E);
GC_STATIC_ASSERT(card_stat_icon_addr, offsetof(CARDStat, iconAddr) == 0x30);
GC_STATIC_ASSERT(card_stat_icon_format, offsetof(CARDStat, iconFormat) == 0x34);
GC_STATIC_ASSERT(card_stat_icon_speed, offsetof(CARDStat, iconSpeed) == 0x36);
GC_STATIC_ASSERT(card_stat_comment_addr, offsetof(CARDStat, commentAddr) == 0x38);
GC_STATIC_ASSERT(card_stat_offset_banner, offsetof(CARDStat, offsetBanner) == 0x3C);
GC_STATIC_ASSERT(card_stat_offset_banner_tlut, offsetof(CARDStat, offsetBannerTlut) == 0x40);
GC_STATIC_ASSERT(card_stat_offset_icon, offsetof(CARDStat, offsetIcon) == 0x44);
GC_STATIC_ASSERT(card_stat_offset_icon_tlut, offsetof(CARDStat, offsetIconTlut) == 0x64);
GC_STATIC_ASSERT(card_stat_offset_data, offsetof(CARDStat, offsetData) == 0x68);

static int g_failures = 0;
static int g_async_posts = 0;
static int g_cb_calls = 0;
static int32_t g_last_chan = -1;
static int32_t g_last_result = -999;
static int g_touch_calls = 0;
static uint8_t g_rollback_active = 0;

static void hook_async_post(void) {
    g_async_posts++;
}

static uint32_t hook_clock_seconds(void) {
    return 123456u;
}

static uint8_t hook_rollback_active(void) {
    return g_rollback_active;
}

static void hook_memory_touch(void* addr, size_t len) {
    (void)addr;
    if (len > 0) {
        g_touch_calls++;
    }
}

static void on_card_cb(int32_t chan, int32_t result) {
    g_cb_calls++;
    g_last_chan = chan;
    g_last_result = result;
}

#define CHECK(cond)                                                               \
    do {                                                                          \
        if (!(cond)) {                                                            \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);       \
            g_failures++;                                                         \
        }                                                                         \
    } while (0)

static long file_size_of(const char* path) {
    FILE* f = fopen(path, "rb");
    if (f == NULL) {
        return -1;
    }
    if (fseek(f, 0, SEEK_END) != 0) {
        fclose(f);
        return -1;
    }
    long sz = ftell(f);
    fclose(f);
    return sz;
}

static void test_gci_lifecycle(const char* tmpdir) {
    GcCardHooks hooks;
    memset(&hooks, 0, sizeof hooks);
    hooks.base_dir = tmpdir;
    hooks.on_async_post = hook_async_post;
    hooks.on_clock_get_time = hook_clock_seconds;
    hooks.on_rollback_active = hook_rollback_active;
    hooks.on_memory_touch = hook_memory_touch;
    gc_card_configure(&hooks);

    CARDInit("GALE", "01");

    /* Slot A is auto-created and ready; Slot B does not exist yet. */
    CHECK(CARDProbe(0) == 1);
    CHECK(CARDProbe(1) == 0);

    int32_t mem_size = 0;
    int32_t sector_size = 0;
    CHECK(CARDProbeEx(0, &mem_size, &sector_size) == CARD_RESULT_READY);
    CHECK(mem_size == 128);
    CHECK(sector_size == 8192);
    CHECK(CARDProbeEx(1, &mem_size, &sector_size) == CARD_RESULT_NOCARD);

    uint16_t mbit = 0;
    uint32_t sec = 0;
    uint16_t enc = 99;
    uint64_t serial = 99;
    CHECK(CARDGetMemSize(0, &mbit) == CARD_RESULT_READY && mbit == 128);
    CHECK(CARDGetSectorSize(0, &sec) == CARD_RESULT_READY && sec == 8192);
    CHECK(CARDGetEncoding(0, &enc) == CARD_RESULT_READY && enc == CARD_ENCODE_ANSI);
    CHECK(CARDGetSerialNo(0, &serial) == CARD_RESULT_READY && serial == 0);

    /* Fast mode toggle. */
    CHECK(CARDGetFastMode() == 0);
    CHECK(CARDSetFastMode(1) == 0);
    CHECK(CARDGetFastMode() == 1);
    CHECK(CARDSetFastMode(0) == 1);

    /* Mount async + deferred delivery. */
    g_cb_calls = 0;
    g_async_posts = 0;
    CHECK(CARDMountAsync(0, NULL, NULL, on_card_cb) == CARD_RESULT_READY);
    CHECK(g_cb_calls == 0);
    CHECK(g_async_posts == 1);
    CHECK(gc_card_deliver() == 1);
    CHECK(g_cb_calls == 1 && g_last_chan == 0 && g_last_result == CARD_RESULT_READY);

    int32_t free_bytes = 0;
    int32_t free_files = 0;
    CHECK(CARDFreeBlocks(0, &free_bytes, &free_files) == CARD_RESULT_READY);
    CHECK(free_bytes == 2043 * 8192);
    CHECK(free_files == 127);

    /* Create a 2-block save file (16384 bytes). */
    CARDFileInfo fi;
    memset(&fi, 0, sizeof fi);
    const char* name = "SuperSmashBros0110290334";
    CHECK(CARDCreateAsync(0, name, 2u * 8192u, &fi, on_card_cb) == CARD_RESULT_READY);
    CHECK(gc_card_deliver() == 1);
    CHECK(g_last_result == CARD_RESULT_READY);
    CHECK(fi.chan == 0 && fi.fileNo == 0 && fi.length == 2 * 8192);

    /* Write pattern & set status. */
    static uint8_t write_buf[2 * 8192];
    size_t i;
    for (i = 0; i < sizeof write_buf; i++) {
        write_buf[i] = (uint8_t)((i * 37u + 13u) & 0xFFu);
    }
    CHECK(CARDWriteAsync(&fi, write_buf, (int32_t)sizeof write_buf, 0, on_card_cb) == CARD_RESULT_READY);
    CHECK(gc_card_deliver() == 1);
    CHECK(g_last_result == CARD_RESULT_READY);
    CHECK(CARDGetXferredBytes(0) == (int32_t)sizeof write_buf);

    CARDStat st;
    CHECK(CARDGetStatus(0, fi.fileNo, &st) == CARD_RESULT_READY);
    CHECK(strcmp(st.fileName, name) == 0);
    CHECK(st.length == 2u * 8192u);
    CHECK(st.time == 123456u);
    CHECK(st.offsetData == 0u);
    CARDSetBannerFormat(&st, CARD_STAT_BANNER_RGB5A3);
    CARDSetIconAddress(&st, 0x40);
    CARDSetIconFormat(&st, 0, CARD_STAT_ICON_RGB5A3);
    CARDSetIconSpeed(&st, 0, CARD_STAT_SPEED_MIDDLE);
    CARDSetCommentAddress(&st, 0x0);
    CHECK(CARDSetStatusAsync(0, fi.fileNo, &st, on_card_cb) == CARD_RESULT_READY);
    CHECK(gc_card_deliver() == 1);
    CHECK(g_last_result == CARD_RESULT_READY);

    /* Verify exact on-disk path and 64-byte big-endian GCI file size. */
    char gci_path[1024];
    snprintf(gci_path, sizeof gci_path, "%s/USA/Card A/01-GALE-%s.gci", tmpdir, name);
    CHECK(file_size_of(gci_path) == 64L + 2L * 8192L);

    /* Read back and verify memory touch hook fired. */
    static uint8_t read_buf[2 * 8192];
    memset(read_buf, 0, sizeof read_buf);
    g_touch_calls = 0;
    CHECK(CARDReadAsync(&fi, read_buf, (int32_t)sizeof read_buf, 0, on_card_cb) == CARD_RESULT_READY);
    CHECK(g_touch_calls == 1);
    CHECK(gc_card_deliver() == 1);
    CHECK(memcmp(write_buf, read_buf, sizeof write_buf) == 0);
    CHECK(CARDClose(&fi) == CARD_RESULT_READY);

    /* Re-open from scratch to verify persistence across restarts. */
    gc_card_set_dir(tmpdir);
    CARDInit("GALE", "01");
    CHECK(CARDFreeBlocks(0, &free_bytes, &free_files) == CARD_RESULT_READY);
    CHECK(free_bytes == 2041 * 8192);
    CHECK(free_files == 126);

    CARDFileInfo fi2;
    CHECK(CARDOpen(0, name, &fi2) == CARD_RESULT_READY);
    CARDStat st2;
    CHECK(CARDGetStatus(0, fi2.fileNo, &st2) == CARD_RESULT_READY);
    CHECK(CARDGetBannerFormat(&st2) == CARD_STAT_BANNER_RGB5A3);
    CHECK(st2.iconAddr == 0x40u);
    CHECK(st2.offsetBanner == 0x40u);
    CHECK(st2.offsetIcon[0] == 0x40u + 96u * 32u * 2u);
    CHECK(st2.offsetData == 0x40u + 96u * 32u * 2u + 32u * 32u * 2u);

    memset(read_buf, 0, sizeof read_buf);
    CHECK(CARDRead(&fi2, read_buf, (int32_t)sizeof read_buf, 0) == CARD_RESULT_READY);
    CHECK(memcmp(write_buf, read_buf, sizeof write_buf) == 0);

    /* Rollback guard rejects mutations while allowing reads. */
    g_rollback_active = 1;
    CHECK(CARDWrite(&fi2, write_buf, 8192, 0) == CARD_RESULT_NOPERM);
    CHECK(CARDDelete(0, name) == CARD_RESULT_NOPERM);
    CHECK(CARDFormat(0) == CARD_RESULT_NOPERM);
    CHECK(CARDRead(&fi2, read_buf, 8192, 0) == CARD_RESULT_READY);
    g_rollback_active = 0;

    CHECK(CARDClose(&fi2) == CARD_RESULT_READY);

    /* Rename and delete. */
    CHECK(CARDRenameAsync(0, name, "RenamedSave", on_card_cb) == CARD_RESULT_READY);
    CHECK(gc_card_deliver() == 1);
    CHECK(g_last_result == CARD_RESULT_READY);
    CHECK(CARDOpen(0, name, &fi2) == CARD_RESULT_NOFILE);
    CHECK(CARDOpen(0, "RenamedSave", &fi2) == CARD_RESULT_READY);
    CHECK(CARDClose(&fi2) == CARD_RESULT_READY);

    /* Unmount clears state; mount rescans cleanly. */
    CHECK(CARDUnmount(0) == CARD_RESULT_READY);
    CHECK(CARDGetResultCode(0) == CARD_RESULT_NOCARD);
    CHECK(CARDMount(0, NULL, NULL) == CARD_RESULT_READY);
    CHECK(CARDOpen(0, "RenamedSave", &fi2) == CARD_RESULT_READY);
    CHECK(CARDClose(&fi2) == CARD_RESULT_READY);

    /* Format removes existing .gci files. */
    CHECK(CARDFormatAsync(0, on_card_cb) == CARD_RESULT_READY);
    CHECK(gc_card_deliver() == 1);
    CHECK(g_last_result == CARD_RESULT_READY);
    CHECK(CARDOpen(0, "RenamedSave", &fi2) == CARD_RESULT_NOFILE);
    CHECK(CARDFreeBlocks(0, &free_bytes, &free_files) == CARD_RESULT_READY);
    CHECK(free_bytes == 2043 * 8192);
    CHECK(free_files == 127);

    /* Empty slot returns NOFILE cleanly. */
    CHECK(CARDGetStatus(0, 42, &st2) == CARD_RESULT_NOFILE);

    gc_card_reset();
}

int main(void) {
    const char* base = getenv("TMPDIR");
#ifdef _WIN32
    if (base == NULL || base[0] == '\0') {
        base = getenv("TEMP");
    }
#endif
    if (base == NULL || base[0] == '\0') {
        base = "/tmp";
    }
    char tmpdir[512];
    snprintf(tmpdir, sizeof tmpdir, "%s/gc-card-c-smoke-%lu-%lu", base,
             (unsigned long)getpid(), (unsigned long)time(NULL));
    (void)make_dir(tmpdir);

    test_gci_lifecycle(tmpdir);

    if (g_failures != 0) {
        fprintf(stderr, "gc_card C smoke: %d failure(s)\n", g_failures);
        return 1;
    }
    printf("gc_card C99/C++17 smoke OK\n");
    return 0;
}
