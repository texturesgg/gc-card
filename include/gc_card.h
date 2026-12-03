/*
 * gc_card.h - C99 / C++17 ABI for gc-card
 *
 * Clean-room Dolphin-compatible GameCube memory card (GCI-folder) library
 * providing decoupled host lifecycle hooks (`gc_card_*`) and the Dolphin
 * `CARD*` C ABI.
 *
 * All boolean flags use explicit `uint8_t` or `int32_t` rather than C `bool`
 * so hosts compiled with `-Dbool=int` (such as Melee decomp ports) never
 * hit ABI layout mismatches across C99/C17/C23/C++17/MSVC.
 *
 * SPDX-License-Identifier: MIT
 */

#ifndef GC_CARD_H
#define GC_CARD_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define GC_CARD_VERSION_MAJOR 0
#define GC_CARD_VERSION_MINOR 1
#define GC_CARD_VERSION_PATCH 0

#ifndef GC_CARD_API
#if defined(_WIN32) && !defined(GC_CARD_STATIC)
#if defined(GC_CARD_EXPORTS)
#define GC_CARD_API __declspec(dllexport)
#else
#define GC_CARD_API __declspec(dllimport)
#endif
#else
#define GC_CARD_API
#endif
#endif

/* ------------------------------------------------------------------------- */
/* Host lifecycle & platform hooks (`gc_card_*`)                             */
/* ------------------------------------------------------------------------- */

/* Called whenever a `CARD*Async` function queues a completion callback. */
typedef void (*GcCardAsyncPostFn)(void);

/* Returns current time in seconds since 2000-01-01 00:00:00 (GameCube epoch). */
typedef uint32_t (*GcCardClockSecondsFn)(void);

/* Returns non-zero when rollback/read-only protection is active and mutating
 * memory card operations must be rejected with `CARD_RESULT_NOPERM`. */
typedef uint8_t (*GcCardRollbackActiveFn)(void);

/* Optional hook invoked before `CARDRead` writes into caller memory `addr`. */
typedef void (*GcCardMemoryTouchFn)(void* addr, size_t len);

/* Optional host configuration passed to `gc_card_configure`. Any NULL field
 * falls back to built-in defaults. */
typedef struct GcCardHooks {
    const char* base_dir;
    const char* game_code;
    const char* company_code;
    GcCardAsyncPostFn on_async_post;
    GcCardClockSecondsFn on_clock_get_time;
    GcCardRollbackActiveFn on_rollback_active;
    GcCardMemoryTouchFn on_memory_touch;
} GcCardHooks;

/* Configures host hooks and resets slot initialization state. Pass NULL to
 * clear all hooks back to defaults. */
GC_CARD_API void gc_card_configure(const GcCardHooks* hooks);

/* Sets the base directory override (`<base>/<region>/Card A|B`) and resets
 * slot initialization state. Pass NULL to clear the override. */
GC_CARD_API void gc_card_set_dir(const char* dir);

/* Delivers all queued async `CARDCallback` completions in FIFO order and
 * returns the number of callbacks invoked. */
GC_CARD_API int32_t gc_card_deliver(void);

/* Resets all slots, pending callbacks, and fast-mode state (hooks are kept). */
GC_CARD_API void gc_card_reset(void);

/* ------------------------------------------------------------------------- */
/* Dolphin CARD ABI types, constants, macros, and symbols                    */
/* ------------------------------------------------------------------------- */

#ifndef _DOLPHIN_CARD_H_

#define CARD_FILENAME_MAX 32
#define CARD_MAX_FILE 127
#define CARD_ICON_MAX 8
#define CARD_NUM_CHANS 2

#define CARD_WORKAREA_SIZE (5 * 8 * 1024)
#define CARD_SEG_SIZE 0x200u
#define CARD_PAGE_SIZE 0x80u
#define CARD_MAX_SIZE 0x01000000u
#define CARD_NUM_SYSTEM_BLOCK 5
#define CARD_SYSTEM_BLOCK_SIZE (8 * 1024u)
#define CARD_READ_SIZE 512
#define CARD_COMMENT_SIZE 64
#define CARD_ICON_WIDTH 32
#define CARD_ICON_HEIGHT 32
#define CARD_BANNER_WIDTH 96
#define CARD_BANNER_HEIGHT 32

#define CARD_ATTR_PUBLIC 0x04u
#define CARD_ATTR_NO_COPY 0x08u
#define CARD_ATTR_NO_MOVE 0x10u
#define CARD_ATTR_GLOBAL 0x20u
#define CARD_ATTR_COMPANY 0x40u

#define CARD_STAT_SPEED_END 0
#define CARD_STAT_SPEED_FAST 1
#define CARD_STAT_SPEED_MIDDLE 2
#define CARD_STAT_SPEED_SLOW 3
#define CARD_STAT_SPEED_MASK 3

#define CARD_STAT_ANIM_LOOP 0
#define CARD_STAT_ANIM_BOUNCE 4
#define CARD_STAT_ANIM_MASK 0x4

#define CARD_STAT_ICON_NONE 0
#define CARD_STAT_ICON_C8 1
#define CARD_STAT_ICON_RGB5A3 2
#define CARD_STAT_ICON_MASK 3

#define CARD_STAT_BANNER_NONE 0
#define CARD_STAT_BANNER_C8 1
#define CARD_STAT_BANNER_RGB5A3 2
#define CARD_STAT_BANNER_MASK 3

#define CARD_ENCODE_ANSI 0
#define CARD_ENCODE_SJIS 1

#define CARD_RESULT_UNLOCKED 1
#define CARD_RESULT_READY 0
#define CARD_RESULT_BUSY (-1)
#define CARD_RESULT_WRONGDEVICE (-2)
#define CARD_RESULT_NOCARD (-3)
#define CARD_RESULT_NOFILE (-4)
#define CARD_RESULT_IOERROR (-5)
#define CARD_RESULT_BROKEN (-6)
#define CARD_RESULT_EXIST (-7)
#define CARD_RESULT_NOENT (-8)
#define CARD_RESULT_INSSPACE (-9)
#define CARD_RESULT_NOPERM (-10)
#define CARD_RESULT_LIMIT (-11)
#define CARD_RESULT_NAMETOOLONG (-12)
#define CARD_RESULT_ENCODING (-13)
#define CARD_RESULT_CANCELED (-14)
#define CARD_RESULT_FATAL_ERROR (-128)

typedef void (*CARDCallback)(int32_t chan, int32_t result);

typedef struct CARDFileInfo {
    int32_t chan;
    int32_t fileNo;
    int32_t offset;
    int32_t length;
    uint16_t iBlock;
} CARDFileInfo;

typedef struct CARDDir {
    uint8_t gameName[4];
    uint8_t company[2];
    uint8_t _padding0;
    uint8_t bannerFormat;
    uint8_t fileName[CARD_FILENAME_MAX];
    uint32_t time;
    uint32_t iconAddr;
    uint16_t iconFormat;
    uint16_t iconSpeed;
    uint8_t permission;
    uint8_t copyTimes;
    uint16_t startBlock;
    uint16_t length;
    uint8_t _padding1[2];
    uint32_t commentAddr;
} CARDDir;

typedef struct CARDStat {
    char fileName[CARD_FILENAME_MAX];
    uint32_t length;
    uint32_t time;
    uint8_t gameName[4];
    uint8_t company[2];
    uint8_t bannerFormat;
    uint32_t iconAddr;
    uint16_t iconFormat;
    uint16_t iconSpeed;
    uint32_t commentAddr;
    uint32_t offsetBanner;
    uint32_t offsetBannerTlut;
    uint32_t offsetIcon[CARD_ICON_MAX];
    uint32_t offsetIconTlut;
    uint32_t offsetData;
} CARDStat;

#define CARDGetBannerFormat(stat) (((stat)->bannerFormat) & CARD_STAT_BANNER_MASK)
#define CARDGetIconAnim(stat) (((stat)->bannerFormat) & CARD_STAT_ANIM_MASK)
#define CARDGetIconFormat(stat, n) (((stat)->iconFormat >> (2 * (n))) & CARD_STAT_ICON_MASK)
#define CARDGetIconSpeed(stat, n) (((stat)->iconSpeed >> (2 * (n))) & CARD_STAT_SPEED_MASK)
#define CARDSetBannerFormat(stat, f) \
    ((stat)->bannerFormat = (uint8_t)(((stat)->bannerFormat & ~CARD_STAT_BANNER_MASK) | (f)))
#define CARDSetIconAnim(stat, f) \
    ((stat)->bannerFormat = (uint8_t)(((stat)->bannerFormat & ~CARD_STAT_ANIM_MASK) | (f)))
#define CARDSetIconFormat(stat, n, f) \
    ((stat)->iconFormat = (uint16_t)(((stat)->iconFormat & ~(CARD_STAT_ICON_MASK << (2 * (n)))) | ((f) << (2 * (n)))))
#define CARDSetIconSpeed(stat, n, f) \
    ((stat)->iconSpeed = (uint16_t)(((stat)->iconSpeed & ~(CARD_STAT_SPEED_MASK << (2 * (n)))) | ((f) << (2 * (n)))))
#define CARDSetIconAddress(stat, addr) ((stat)->iconAddr = (uint32_t)(addr))
#define CARDSetCommentAddress(stat, addr) ((stat)->commentAddr = (uint32_t)(addr))
#define CARDGetFileNo(fileInfo) ((fileInfo)->fileNo)

GC_CARD_API void CARDInit(const char* game, const char* maker);
GC_CARD_API void CARDSetGameAndMaker(int32_t chan, const char* game, const char* maker);

GC_CARD_API int32_t CARDProbe(int32_t chan);
GC_CARD_API int32_t CARDProbeEx(int32_t chan, int32_t* memSize, int32_t* sectorSize);
GC_CARD_API int32_t CARDMount(int32_t chan, void* workArea, CARDCallback detachCallback);
GC_CARD_API int32_t CARDMountAsync(int32_t chan, void* workArea, CARDCallback detachCallback,
                                   CARDCallback attachCallback);
GC_CARD_API int32_t CARDUnmount(int32_t chan);

GC_CARD_API int32_t CARDCheck(int32_t chan);
GC_CARD_API int32_t CARDCheckAsync(int32_t chan, CARDCallback callback);
GC_CARD_API int32_t CARDCheckEx(int32_t chan, int32_t* xferBytes);
GC_CARD_API int32_t CARDCheckExAsync(int32_t chan, int32_t* xferBytes, CARDCallback callback);
GC_CARD_API int32_t CARDGetResultCode(int32_t chan);
GC_CARD_API int32_t CARDGetXferredBytes(int32_t chan);
GC_CARD_API int32_t CARDGetSectorSize(int32_t chan, uint32_t* size);
GC_CARD_API int32_t CARDGetMemSize(int32_t chan, uint16_t* size);
GC_CARD_API int32_t CARDGetEncoding(int32_t chan, uint16_t* encode);
GC_CARD_API int32_t CARDGetSerialNo(int32_t chan, uint64_t* serialNo);
GC_CARD_API int32_t CARDFreeBlocks(int32_t chan, int32_t* byteNotUsed, int32_t* filesNotUsed);

GC_CARD_API int32_t CARDFormat(int32_t chan);
GC_CARD_API int32_t CARDFormatAsync(int32_t chan, CARDCallback callback);

GC_CARD_API int32_t CARDCreate(int32_t chan, const char* fileName, uint32_t size,
                               CARDFileInfo* fileInfo);
GC_CARD_API int32_t CARDCreateAsync(int32_t chan, const char* fileName, uint32_t size,
                                    CARDFileInfo* fileInfo, CARDCallback callback);
GC_CARD_API int32_t CARDOpen(int32_t chan, const char* fileName, CARDFileInfo* fileInfo);
GC_CARD_API int32_t CARDFastOpen(int32_t chan, int32_t fileNo, CARDFileInfo* fileInfo);
GC_CARD_API int32_t CARDClose(CARDFileInfo* fileInfo);

GC_CARD_API int32_t CARDRead(const CARDFileInfo* fileInfo, void* addr, int32_t length,
                             int32_t offset);
GC_CARD_API int32_t CARDReadAsync(const CARDFileInfo* fileInfo, void* addr, int32_t length,
                                  int32_t offset, CARDCallback callback);
GC_CARD_API int32_t CARDWrite(const CARDFileInfo* fileInfo, const void* addr, int32_t length,
                              int32_t offset);
GC_CARD_API int32_t CARDWriteAsync(const CARDFileInfo* fileInfo, const void* addr, int32_t length,
                                   int32_t offset, CARDCallback callback);

GC_CARD_API int32_t CARDDelete(int32_t chan, const char* fileName);
GC_CARD_API int32_t CARDDeleteAsync(int32_t chan, const char* fileName, CARDCallback callback);
GC_CARD_API int32_t CARDFastDelete(int32_t chan, int32_t fileNo);
GC_CARD_API int32_t CARDFastDeleteAsync(int32_t chan, int32_t fileNo, CARDCallback callback);
GC_CARD_API int32_t CARDRename(int32_t chan, const char* oldName, const char* newName);
GC_CARD_API int32_t CARDRenameAsync(int32_t chan, const char* oldName, const char* newName,
                                    CARDCallback callback);

GC_CARD_API int32_t CARDGetStatus(int32_t chan, int32_t fileNo, CARDStat* stat);
GC_CARD_API int32_t CARDSetStatus(int32_t chan, int32_t fileNo, const CARDStat* stat);
GC_CARD_API int32_t CARDSetStatusAsync(int32_t chan, int32_t fileNo, const CARDStat* stat,
                                       CARDCallback callback);

GC_CARD_API int32_t CARDSetFastMode(int32_t enable);
GC_CARD_API int32_t CARDGetFastMode(void);
GC_CARD_API int32_t CARDCancel(CARDFileInfo* fileInfo);

#endif /* _DOLPHIN_CARD_H_ */

#ifdef __cplusplus
}
#endif

#endif /* GC_CARD_H */
