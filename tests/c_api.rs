//! Integration tests for the opt-in C99/C++17 FFI module (`c-api` feature).
#![cfg(feature = "c-api")]

use std::ffi::{CString, c_void};
use std::fs;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU8, AtomicUsize, Ordering};

use gc_card::ffi::{
    CardFileInfo, CardStatC, GcCardHooks, card_cancel, card_check, card_check_async, card_check_ex,
    card_check_ex_async, card_close, card_create, card_create_async, card_delete, card_delete_async, card_fast_delete,
    card_fast_delete_async, card_fast_open, card_format, card_format_async, card_free_blocks, card_get_encoding,
    card_get_fast_mode, card_get_mem_size, card_get_result_code, card_get_sector_size, card_get_serial_no,
    card_get_status, card_get_xferred_bytes, card_init, card_mount, card_mount_async, card_open, card_probe,
    card_probe_ex, card_read, card_read_async, card_rename, card_rename_async, card_set_fast_mode,
    card_set_game_and_maker, card_set_status, card_set_status_async, card_unmount, card_write, card_write_async,
    configure, deliver, reset, set_dir,
};
use gc_card::{
    C_HEADER, CARD_ENCODE_ANSI, CARD_RESULT_FATAL_ERROR, CARD_RESULT_NOCARD, CARD_RESULT_NOFILE, CARD_RESULT_NOPERM,
    CARD_RESULT_READY, CARD_STAT_BANNER_RGB5A3, CARD_STAT_ICON_RGB5A3, CARD_STAT_SPEED_MIDDLE, CardDir, GciFile,
    SECTOR_SIZE,
};
use tempfile::TempDir;

// Serialize FFI tests since the Dolphin CARD ABI uses process-global channel state.
static TEST_LOCK: Mutex<()> = Mutex::new(());

static ASYNC_POSTS: AtomicUsize = AtomicUsize::new(0);
static TOUCH_CALLS: AtomicUsize = AtomicUsize::new(0);
static ROLLBACK_ACTIVE: AtomicU8 = AtomicU8::new(0);
static CB_LOG: Mutex<Vec<(i32, i32)>> = Mutex::new(Vec::new());
static REENTRANT_STAGE: AtomicI32 = AtomicI32::new(0);

unsafe extern "C" fn on_async_post() {
    ASYNC_POSTS.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn on_clock() -> u32 {
    123_456
}

unsafe extern "C" fn on_rollback() -> u8 {
    ROLLBACK_ACTIVE.load(Ordering::SeqCst)
}

unsafe extern "C" fn on_touch(_addr: *mut c_void, len: usize) {
    if len > 0 {
        TOUCH_CALLS.fetch_add(1, Ordering::SeqCst);
    }
}

unsafe extern "C" fn on_card_cb(chan: i32, result: i32) {
    CB_LOG.lock().unwrap().push((chan, result));
}

unsafe extern "C" fn on_reentrant_cb(chan: i32, result: i32) {
    CB_LOG.lock().unwrap().push((chan, result));
    if REENTRANT_STAGE.fetch_add(1, Ordering::SeqCst) == 0 {
        unsafe {
            let _ = card_check_async(chan, Some(on_reentrant_cb));
        }
    }
}

fn setup_hooks(base_dir: &CString) {
    ASYNC_POSTS.store(0, Ordering::SeqCst);
    TOUCH_CALLS.store(0, Ordering::SeqCst);
    ROLLBACK_ACTIVE.store(0, Ordering::SeqCst);
    CB_LOG.lock().unwrap().clear();
    REENTRANT_STAGE.store(0, Ordering::SeqCst);

    let hooks = GcCardHooks {
        base_dir: base_dir.as_ptr(),
        game_code: ptr::null(),
        company_code: ptr::null(),
        on_async_post: Some(on_async_post),
        on_clock_get_time: Some(on_clock),
        on_rollback_active: Some(on_rollback),
        on_memory_touch: Some(on_touch),
    };
    unsafe {
        reset();
        configure(&hooks);
    }
}

#[test]
fn c_header_is_bundled_and_versioned() {
    assert!(C_HEADER.contains("GC_CARD_VERSION_MAJOR 0"));
    assert!(C_HEADER.contains("GC_CARD_VERSION_MINOR 1"));
    assert!(C_HEADER.contains("GC_CARD_VERSION_PATCH 0"));
    assert!(C_HEADER.contains("CARDMountAsync"));
    assert!(C_HEADER.contains("gc_card_configure"));
}

#[test]
fn ffi_port_of_sdk_card_lifecycle_and_async_order() {
    let _guard = TEST_LOCK.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let base = CString::new(tmp.path().to_str().unwrap()).unwrap();
    let game = CString::new("GALE").unwrap();
    let maker = CString::new("01").unwrap();
    let save_name = CString::new("SuperSmashBros0110290334").unwrap();
    let renamed = CString::new("RenamedSave").unwrap();

    setup_hooks(&base);
    unsafe {
        card_init(game.as_ptr(), maker.as_ptr());

        assert_eq!(card_probe(0), 1);
        assert_eq!(card_probe(1), 0);
        assert_eq!(card_probe(2), CARD_RESULT_FATAL_ERROR);

        let (mut mem_size, mut sector_size) = (0, 0);
        assert_eq!(card_probe_ex(0, &mut mem_size, &mut sector_size), CARD_RESULT_READY);
        assert_eq!(mem_size, 128);
        assert_eq!(sector_size, 8192);
        assert_eq!(card_probe_ex(1, &mut mem_size, &mut sector_size), CARD_RESULT_NOCARD);

        // Info queries.
        let mut u32_sector = 0u32;
        let mut u16_mem = 0u16;
        let mut u16_enc = 99u16;
        let mut u64_serial = 99u64;
        assert_eq!(card_get_sector_size(0, &mut u32_sector), CARD_RESULT_READY);
        assert_eq!(u32_sector, 8192);
        assert_eq!(card_get_mem_size(0, &mut u16_mem), CARD_RESULT_READY);
        assert_eq!(u16_mem, 128);
        assert_eq!(card_get_encoding(0, &mut u16_enc), CARD_RESULT_READY);
        assert_eq!(u16_enc, CARD_ENCODE_ANSI);
        assert_eq!(card_get_serial_no(0, &mut u64_serial), CARD_RESULT_READY);
        assert_eq!(u64_serial, 0);
        assert_eq!(card_get_fast_mode(), 0);
        assert_eq!(card_set_fast_mode(1), 0);
        assert_eq!(card_get_fast_mode(), 1);
        assert_eq!(card_set_fast_mode(0), 1);

        // Queue multiple async operations and confirm FIFO delivery order.
        assert_eq!(
            card_mount_async(0, ptr::null_mut(), None, Some(on_card_cb)),
            CARD_RESULT_READY
        );
        let mut xfer = -1;
        assert_eq!(card_check_ex_async(0, &mut xfer, Some(on_card_cb)), CARD_RESULT_READY);
        assert_eq!(xfer, 0);
        assert_eq!(
            card_mount_async(1, ptr::null_mut(), None, Some(on_card_cb)),
            CARD_RESULT_READY
        );
        assert_eq!(ASYNC_POSTS.load(Ordering::SeqCst), 3);
        assert_eq!(deliver(), 3);
        assert_eq!(
            *CB_LOG.lock().unwrap(),
            vec![(0, CARD_RESULT_READY), (0, CARD_RESULT_READY), (1, CARD_RESULT_NOCARD)]
        );
        CB_LOG.lock().unwrap().clear();

        // Reentrant callback queueing during deliver() does not deadlock.
        assert_eq!(card_check_async(0, Some(on_reentrant_cb)), CARD_RESULT_READY);
        assert_eq!(deliver(), 2);
        assert_eq!(
            *CB_LOG.lock().unwrap(),
            vec![(0, CARD_RESULT_READY), (0, CARD_RESULT_READY)]
        );
        CB_LOG.lock().unwrap().clear();

        let (mut free_bytes, mut free_files) = (0, 0);
        assert_eq!(card_free_blocks(0, &mut free_bytes, &mut free_files), CARD_RESULT_READY);
        assert_eq!(free_bytes, 2043 * 8192);
        assert_eq!(free_files, 127);

        let mut fi = CardFileInfo::default();
        assert_eq!(
            card_create_async(0, save_name.as_ptr(), 2 * 8192, &mut fi, Some(on_card_cb)),
            CARD_RESULT_READY
        );
        assert_eq!(deliver(), 1);
        assert_eq!(fi.chan, 0);
        assert_eq!(fi.file_no, 0);
        assert_eq!(fi.length, 2 * 8192);

        let write_buf: Vec<u8> = (0..2 * SECTOR_SIZE).map(|i| ((i * 37 + 13) & 0xFF) as u8).collect();
        assert_eq!(
            card_write_async(
                &fi,
                write_buf.as_ptr().cast(),
                write_buf.len() as i32,
                0,
                Some(on_card_cb)
            ),
            CARD_RESULT_READY
        );
        assert_eq!(deliver(), 1);
        assert_eq!(card_get_xferred_bytes(0), write_buf.len() as i32);

        let mut st = std::mem::zeroed::<CardStatC>();
        assert_eq!(card_get_status(0, fi.file_no, &mut st), CARD_RESULT_READY);
        assert_eq!(st.offset_data, 0);
        assert_eq!(st.time, 123_456);
        st.banner_format = CARD_STAT_BANNER_RGB5A3;
        st.icon_addr = 0x40;
        st.icon_format = CARD_STAT_ICON_RGB5A3;
        st.icon_speed = CARD_STAT_SPEED_MIDDLE;
        st.comment_addr = 0;
        assert_eq!(
            card_set_status_async(0, fi.file_no, &st, Some(on_card_cb)),
            CARD_RESULT_READY
        );
        assert_eq!(deliver(), 1);

        let mut read_buf = vec![0u8; 2 * SECTOR_SIZE];
        TOUCH_CALLS.store(0, Ordering::SeqCst);
        assert_eq!(
            card_read_async(
                &fi,
                read_buf.as_mut_ptr().cast(),
                read_buf.len() as i32,
                0,
                Some(on_card_cb)
            ),
            CARD_RESULT_READY
        );
        assert_eq!(TOUCH_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(deliver(), 1);
        assert_eq!(read_buf, write_buf);
        assert_eq!(card_cancel(&mut fi), CARD_RESULT_READY);
        assert_eq!(card_close(&mut fi), CARD_RESULT_READY);

        // Re-init from scratch to confirm persistence.
        set_dir(base.as_ptr());
        card_init(game.as_ptr(), maker.as_ptr());
        assert_eq!(card_free_blocks(0, &mut free_bytes, &mut free_files), CARD_RESULT_READY);
        assert_eq!(free_bytes, 2041 * 8192);
        assert_eq!(free_files, 126);

        let mut fi2 = CardFileInfo::default();
        assert_eq!(card_open(0, save_name.as_ptr(), &mut fi2), CARD_RESULT_READY);
        let mut st2 = std::mem::zeroed::<CardStatC>();
        assert_eq!(card_get_status(0, fi2.file_no, &mut st2), CARD_RESULT_READY);
        assert_eq!(st2.offset_banner, 0x40);
        assert_eq!(st2.offset_icon[0], 0x40 + 96 * 32 * 2);
        assert_eq!(st2.offset_data, 0x40 + 96 * 32 * 2 + 32 * 32 * 2);
        read_buf.fill(0);
        assert_eq!(
            card_read(&fi2, read_buf.as_mut_ptr().cast(), read_buf.len() as i32, 0),
            CARD_RESULT_READY
        );
        assert_eq!(read_buf, write_buf);
        assert_eq!(card_close(&mut fi2), CARD_RESULT_READY);

        // Fast open + rename + delete.
        assert_eq!(card_fast_open(0, 0, &mut fi2), CARD_RESULT_READY);
        assert_eq!(card_close(&mut fi2), CARD_RESULT_READY);
        assert_eq!(
            card_rename_async(0, save_name.as_ptr(), renamed.as_ptr(), Some(on_card_cb)),
            CARD_RESULT_READY
        );
        assert_eq!(deliver(), 1);
        assert_eq!(card_open(0, save_name.as_ptr(), &mut fi2), CARD_RESULT_NOFILE);
        assert_eq!(card_open(0, renamed.as_ptr(), &mut fi2), CARD_RESULT_READY);
        assert_eq!(card_close(&mut fi2), CARD_RESULT_READY);

        assert_eq!(
            card_delete_async(0, renamed.as_ptr(), Some(on_card_cb)),
            CARD_RESULT_READY
        );
        assert_eq!(deliver(), 1);
        assert_eq!(card_open(0, renamed.as_ptr(), &mut fi2), CARD_RESULT_NOFILE);
        assert_eq!(card_get_status(0, 42, &mut st2), CARD_RESULT_NOFILE);
    }
}

#[test]
fn ffi_unmount_remount_format_and_rollback_guard() {
    let _guard = TEST_LOCK.lock().unwrap();
    let tmp = TempDir::new().unwrap();
    let base = CString::new(tmp.path().to_str().unwrap()).unwrap();
    let game = CString::new("GALE").unwrap();
    let maker = CString::new("01").unwrap();
    let name_a = CString::new("SaveA").unwrap();
    let name_b = CString::new("SaveB").unwrap();
    let ext_name = CString::new("AddedExternally").unwrap();

    setup_hooks(&base);
    unsafe {
        card_init(game.as_ptr(), maker.as_ptr());

        // Create a save, unmount, add an external .gci, remount -> both visible!
        let mut fi = CardFileInfo::default();
        assert_eq!(card_create(0, name_a.as_ptr(), 8192, &mut fi), CARD_RESULT_READY);
        assert_eq!(card_close(&mut fi), CARD_RESULT_READY);

        assert_eq!(card_unmount(0), CARD_RESULT_READY);
        assert_eq!(card_check(0), CARD_RESULT_NOCARD);
        assert_eq!(card_get_result_code(0), CARD_RESULT_NOCARD);

        let card_a_dir = tmp.path().join("USA").join("Card A");
        let ext_gci = GciFile {
            dir: CardDir::new(*b"GALE", *b"01", b"AddedExternally", 1, 555).unwrap(),
            data: vec![0xEE; SECTOR_SIZE],
        };
        fs::write(card_a_dir.join(ext_gci.dir.disk_filename().unwrap()), ext_gci.encode()).unwrap();

        assert_eq!(card_mount(0, ptr::null_mut(), None), CARD_RESULT_READY);
        assert_eq!(card_open(0, ext_name.as_ptr(), &mut fi), CARD_RESULT_READY);

        // Enable rollback/read-only guard -> mutations rejected with CARD_RESULT_NOPERM.
        ROLLBACK_ACTIVE.store(1, Ordering::SeqCst);
        let mut fi_dummy = CardFileInfo::default();
        let data = vec![0x11u8; SECTOR_SIZE];
        let mut st = std::mem::zeroed::<CardStatC>();
        assert_eq!(card_get_status(0, fi.file_no, &mut st), CARD_RESULT_READY);
        assert_eq!(card_create(0, name_b.as_ptr(), 8192, &mut fi_dummy), CARD_RESULT_NOPERM);
        assert_eq!(card_write(&fi, data.as_ptr().cast(), 8192, 0), CARD_RESULT_NOPERM);
        assert_eq!(card_set_status(0, fi.file_no, &st), CARD_RESULT_NOPERM);
        assert_eq!(card_rename(0, ext_name.as_ptr(), name_b.as_ptr()), CARD_RESULT_NOPERM);
        assert_eq!(card_delete(0, ext_name.as_ptr()), CARD_RESULT_NOPERM);
        assert_eq!(card_fast_delete(0, fi.file_no), CARD_RESULT_NOPERM);
        assert_eq!(card_format(0), CARD_RESULT_NOPERM);

        // Reads still succeed during rollback.
        let mut read_buf = vec![0u8; SECTOR_SIZE];
        assert_eq!(card_read(&fi, read_buf.as_mut_ptr().cast(), 8192, 0), CARD_RESULT_READY);
        assert!(read_buf.iter().all(|&b| b == 0xEE));
        assert_eq!(card_close(&mut fi), CARD_RESULT_READY);

        // Disable rollback -> fast_delete and format work.
        ROLLBACK_ACTIVE.store(0, Ordering::SeqCst);
        assert_eq!(
            card_fast_delete_async(0, fi.file_no, Some(on_card_cb)),
            CARD_RESULT_READY
        );
        assert_eq!(deliver(), 1);
        assert_eq!(card_open(0, ext_name.as_ptr(), &mut fi), CARD_RESULT_NOFILE);

        assert_eq!(card_format_async(0, Some(on_card_cb)), CARD_RESULT_READY);
        assert_eq!(deliver(), 1);
        assert_eq!(card_open(0, name_a.as_ptr(), &mut fi), CARD_RESULT_NOFILE);

        let mut free_files = 0;
        assert_eq!(card_free_blocks(0, ptr::null_mut(), &mut free_files), CARD_RESULT_READY);
        assert_eq!(free_files, 127);

        // CARDSetGameAndMaker + CARDCheckEx.
        card_set_game_and_maker(0, game.as_ptr(), maker.as_ptr());
        let mut xfer = -1;
        assert_eq!(card_check_ex(0, &mut xfer), CARD_RESULT_READY);
        assert_eq!(xfer, 0);
    }
}
