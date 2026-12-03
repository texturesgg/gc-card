//! Comprehensive pure-Rust tests for `gc-card` (`CardDir`, `CardStat`, `GciFile`,
//! `CardSlot` / `MemoryCard`, filename sanitization, atomic writes, and edge cases).

use std::fs;
use std::path::PathBuf;

use gc_card::{
    CARD_ATTR_PUBLIC, CARD_ENCODE_ANSI, CARD_ENCODE_SJIS, CARD_RESULT_BROKEN, CARD_RESULT_BUSY, CARD_RESULT_CANCELED,
    CARD_RESULT_ENCODING, CARD_RESULT_EXIST, CARD_RESULT_FATAL_ERROR, CARD_RESULT_INSSPACE, CARD_RESULT_IOERROR,
    CARD_RESULT_LIMIT, CARD_RESULT_NAMETOOLONG, CARD_RESULT_NOCARD, CARD_RESULT_NOENT, CARD_RESULT_NOFILE,
    CARD_RESULT_NOPERM, CARD_RESULT_READY, CARD_RESULT_WRONGDEVICE, CARD_STAT_ANIM_BOUNCE, CARD_STAT_BANNER_C8,
    CARD_STAT_BANNER_RGB5A3, CARD_STAT_ICON_C8, CARD_STAT_ICON_RGB5A3, CARD_STAT_SPEED_MIDDLE, CARD_STAT_SPEED_SLOW,
    CardDir, CardError, CardSlot, Encoding, FILENAME_MAX, FreeBlocks, GCI_HEADER_SIZE, GciFile, MAX_FILES, MemoryCard,
    Region, SECTOR_SIZE, format_gci_filename, region_for_game,
};
use tempfile::TempDir;

#[test]
fn gci_header_binary_roundtrip_and_big_endian_layout() {
    let mut dir = CardDir::new(*b"GALE", *b"01", b"SuperSmashBros0110290334", 11, 0x1234_5678).unwrap();
    dir.pad0 = 0xFF;
    dir.banner_format = CARD_STAT_BANNER_RGB5A3 | CARD_STAT_ANIM_BOUNCE;
    dir.icon_addr = 0x0000_0040;
    dir.icon_format = 0x1234;
    dir.icon_speed = 0x5678;
    dir.permission = CARD_ATTR_PUBLIC | 0x08;
    dir.copy_times = 3;
    dir.start_block = 5;
    dir.pad1 = [0xAB, 0xCD];
    dir.comment_addr = 0x0000_0000;

    let raw = dir.encode();
    assert_eq!(raw.len(), GCI_HEADER_SIZE);
    assert_eq!(&raw[0x00..0x04], b"GALE");
    assert_eq!(&raw[0x04..0x06], b"01");
    assert_eq!(raw[0x06], 0xFF);
    assert_eq!(raw[0x07], CARD_STAT_BANNER_RGB5A3 | CARD_STAT_ANIM_BOUNCE);
    assert_eq!(&raw[0x08..0x08 + 24], b"SuperSmashBros0110290334");
    assert_eq!(&raw[0x08 + 24..0x28], &[0u8; 8]);
    assert_eq!(&raw[0x28..0x2C], &[0x12, 0x34, 0x56, 0x78]);
    assert_eq!(&raw[0x2C..0x30], &[0x00, 0x00, 0x00, 0x40]);
    assert_eq!(&raw[0x30..0x32], &[0x12, 0x34]);
    assert_eq!(&raw[0x32..0x34], &[0x56, 0x78]);
    assert_eq!(raw[0x34], CARD_ATTR_PUBLIC | 0x08);
    assert_eq!(raw[0x35], 3);
    assert_eq!(&raw[0x36..0x38], &[0x00, 0x05]);
    assert_eq!(&raw[0x38..0x3A], &[0x00, 0x0B]);
    assert_eq!(&raw[0x3A..0x3C], &[0xAB, 0xCD]);
    assert_eq!(&raw[0x3C..0x40], &[0x00, 0x00, 0x00, 0x00]);

    let decoded = CardDir::decode(&raw);
    assert_eq!(decoded, dir);
}

#[test]
fn error_code_roundtrip_all_variants() {
    let cases = [
        (CardError::Busy, CARD_RESULT_BUSY),
        (CardError::WrongDevice, CARD_RESULT_WRONGDEVICE),
        (CardError::NoCard, CARD_RESULT_NOCARD),
        (CardError::NoFile, CARD_RESULT_NOFILE),
        (CardError::io("boom"), CARD_RESULT_IOERROR),
        (CardError::broken("bad"), CARD_RESULT_BROKEN),
        (CardError::Exist, CARD_RESULT_EXIST),
        (CardError::NoEnt, CARD_RESULT_NOENT),
        (CardError::InsSpace, CARD_RESULT_INSSPACE),
        (CardError::NoPerm, CARD_RESULT_NOPERM),
        (CardError::Limit, CARD_RESULT_LIMIT),
        (CardError::NameTooLong, CARD_RESULT_NAMETOOLONG),
        (CardError::Encoding, CARD_RESULT_ENCODING),
        (CardError::Canceled, CARD_RESULT_CANCELED),
        (CardError::FatalError, CARD_RESULT_FATAL_ERROR),
    ];
    assert_eq!(CardError::from_result_code(CARD_RESULT_READY), Ok(()));
    for (err, code) in cases {
        assert_eq!(err.result_code(), code);
        assert_eq!(CardError::from_result_code(code).unwrap_err().result_code(), code);
    }
}

#[test]
fn filename_sanitization_and_validation() {
    assert_eq!(
        format_gci_filename(b"GALE", b"01", b"SuperSmashBros0110290334").unwrap(),
        "01-GALE-SuperSmashBros0110290334.gci"
    );
    // Forbidden chars and control chars become `_`.
    assert_eq!(
        format_gci_filename(b"GALE", b"01", b"a<b>c:d\"e/f\\g|h?i*j\x01\x1f\x7fk").unwrap(),
        "01-GALE-a_b_c_d_e_f_g_h_i_j___k.gci"
    );
    // Exactly 32 bytes is allowed.
    let max_name = [b'X'; FILENAME_MAX];
    let formatted = format_gci_filename(b"GALE", b"01", &max_name).unwrap();
    assert_eq!(formatted, format!("01-GALE-{}.gci", "X".repeat(FILENAME_MAX)));

    // 33 bytes -> NameTooLong.
    assert_eq!(
        format_gci_filename(b"GALE", b"01", &[b'X'; FILENAME_MAX + 1]),
        Err(CardError::NameTooLong)
    );
    // Empty or embedded NUL -> FatalError.
    assert_eq!(format_gci_filename(b"GALE", b"01", b""), Err(CardError::FatalError));
    assert_eq!(
        format_gci_filename(b"GALE", b"01", b"ab\0c"),
        Err(CardError::FatalError)
    );
    assert_eq!(format_gci_filename(b"GA\0E", b"01", b"ok"), Err(CardError::FatalError));
    assert_eq!(format_gci_filename(b"GALE", b"0\0", b"ok"), Err(CardError::FatalError));

    // Non-UTF-8 (e.g. Shift-JIS) bytes sanitize deterministically without panicking.
    let sjis = [0x82, 0xA0, b'1'];
    let out = format_gci_filename(b"GALJ", b"01", &sjis).unwrap();
    assert_eq!(out, "01-GALJ-__1.gci");
}

#[test]
fn stat_offsets_handle_u32_max_comment_and_icons_without_wraparound() {
    // Fresh file: icon_addr = u32::MAX, comment_addr = u32::MAX -> offset_data MUST be 0 (not 63!).
    let mut dir = CardDir::new(*b"GALE", *b"01", b"Fresh", 1, 100).unwrap();
    let st = dir.stat();
    assert_eq!(st.icon_addr, u32::MAX);
    assert_eq!(st.comment_addr, u32::MAX);
    assert_eq!(st.offset_banner, u32::MAX);
    assert_eq!(st.offset_banner_tlut, u32::MAX);
    assert_eq!(st.offset_icon, [u32::MAX; 8]);
    assert_eq!(st.offset_icon_tlut, u32::MAX);
    assert_eq!(st.offset_data, 0);

    // Near-u32::MAX comment_addr also avoids wraparound.
    dir.comment_addr = u32::MAX - 10;
    assert_eq!(dir.stat().offset_data, 0);

    // Valid comment_addr with no icon -> offset_data = comment_addr + 64.
    dir.comment_addr = 0x20;
    assert_eq!(dir.stat().offset_data, 0x60);

    // RGB5A3 banner + RGB5A3 icon at 0x40 (Melee save layout).
    let mut st = dir.stat();
    st.set_banner_format_kind(CARD_STAT_BANNER_RGB5A3);
    st.icon_addr = 0x40;
    st.set_icon_format_at(0, CARD_STAT_ICON_RGB5A3);
    st.set_icon_speed_at(0, CARD_STAT_SPEED_MIDDLE);
    st.comment_addr = 0;
    st.recompute_offsets();
    assert_eq!(st.offset_banner, 0x40);
    assert_eq!(st.offset_icon[0], 0x40 + 96 * 32 * 2);
    assert_eq!(st.offset_icon_tlut, u32::MAX);
    assert_eq!(st.offset_data, 0x40 + 96 * 32 * 2 + 32 * 32 * 2);

    // C8 banner (with 512B TLUT) + 2 C8 icons (with shared 512B TLUT).
    let mut st_c8 = dir.stat();
    st_c8.icon_addr = 0x40;
    st_c8.set_banner_format_kind(CARD_STAT_BANNER_C8);
    st_c8.set_icon_format_at(0, CARD_STAT_ICON_C8);
    st_c8.set_icon_format_at(1, CARD_STAT_ICON_C8);
    st_c8.set_icon_speed_at(1, CARD_STAT_SPEED_SLOW);
    st_c8.recompute_offsets();
    assert_eq!(st_c8.offset_banner, 0x40);
    assert_eq!(st_c8.offset_banner_tlut, 0x40 + 96 * 32);
    assert_eq!(st_c8.offset_icon[0], 0x40 + 96 * 32 + 512);
    assert_eq!(st_c8.offset_icon[1], 0x40 + 96 * 32 + 512 + 32 * 32);
    assert_eq!(st_c8.offset_icon_tlut, 0x40 + 96 * 32 + 512 + 2 * 32 * 32);
    assert_eq!(st_c8.offset_data, 0x40 + 96 * 32 + 512 + 2 * 32 * 32 + 512);
}

#[test]
fn full_gci_slot_lifecycle_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let card_a = tmp.path().join("USA").join("Card A");
    let card_b = tmp.path().join("USA").join("Card B");

    let mut slot_a = CardSlot::open_or_create_folder(&card_a, *b"GALE", *b"01").unwrap();
    let slot_b = CardSlot::new(&card_b, *b"GALE", *b"01");

    assert!(slot_a.probe());
    assert!(!slot_b.probe());
    assert_eq!(slot_a.probe_ex(), Ok((128, SECTOR_SIZE as i32)));
    assert_eq!(slot_b.probe_ex(), Err(CardError::NoCard));
    assert_eq!(slot_a.encoding(), Encoding::Ansi);
    assert_eq!(slot_a.encoding().as_u16(), CARD_ENCODE_ANSI);
    assert_eq!(region_for_game("GALJ").default_encoding().as_u16(), CARD_ENCODE_SJIS);
    assert_eq!(region_for_game("GALP"), Region::Eur);

    assert_eq!(
        slot_a.free_blocks(),
        Ok(FreeBlocks {
            free_bytes: 2043 * SECTOR_SIZE as i32,
            free_files: MAX_FILES as i32,
        })
    );

    // Create 2-block Melee save.
    let name = "SuperSmashBros0110290334";
    let handle = slot_a.create(name, (2 * SECTOR_SIZE) as u32, 123_456).unwrap();
    assert_eq!(handle.file_no, 0);
    assert_eq!(handle.length, (2 * SECTOR_SIZE) as i32);

    let mut write_buf = vec![0u8; 2 * SECTOR_SIZE];
    for (i, b) in write_buf.iter_mut().enumerate() {
        *b = ((i * 37 + 13) & 0xFF) as u8;
    }
    write_buf[0..12].copy_from_slice(b"Melee Save!\0");
    assert_eq!(slot_a.write(handle.file_no, 0, &write_buf), Ok(write_buf.len()));
    assert_eq!(slot_a.xferred_bytes(), write_buf.len() as i32);

    let mut st = slot_a.get_status(handle.file_no).unwrap();
    assert_eq!(st.file_name_lossy(), name);
    assert_eq!(st.length, (2 * SECTOR_SIZE) as u32);
    assert_eq!(st.offset_data, 0);
    st.set_banner_format_kind(CARD_STAT_BANNER_RGB5A3);
    st.icon_addr = 0x40;
    st.set_icon_format_at(0, CARD_STAT_ICON_RGB5A3);
    st.set_icon_speed_at(0, CARD_STAT_SPEED_MIDDLE);
    st.comment_addr = 0;
    slot_a.set_status(handle.file_no, &st).unwrap();

    // Verify exact on-disk path and byte size.
    let gci_path = card_a.join(format!("01-GALE-{name}.gci"));
    assert_eq!(fs::metadata(&gci_path).unwrap().len(), (64 + 2 * SECTOR_SIZE) as u64);

    let mut read_buf = vec![0u8; 2 * SECTOR_SIZE];
    assert_eq!(slot_a.read(handle.file_no, 0, &mut read_buf), Ok(read_buf.len()));
    assert_eq!(read_buf, write_buf);
    slot_a.close(handle.file_no).unwrap();

    // Re-open from scratch as a save editor (`MemoryCard::open_folder`).
    let mut reopened = MemoryCard::open_folder(&card_a).unwrap();
    reopened.set_game_and_company(*b"GALE", *b"01");
    assert_eq!(
        reopened.free_blocks(),
        Ok(FreeBlocks {
            free_bytes: 2041 * SECTOR_SIZE as i32,
            free_files: (MAX_FILES - 1) as i32,
        })
    );

    let files = reopened.list_files().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].disk_name, format!("01-GALE-{name}.gci"));
    let comment = reopened.read_comment(files[0].file_no).unwrap().unwrap();
    assert_eq!(&comment[..12], b"Melee Save!\0");
    let gci = reopened.read_gci(files[0].file_no).unwrap();
    assert_eq!(gci.comment().unwrap(), &comment);
    assert_eq!(gci.banner_data().unwrap().len(), 96 * 32 * 2);
    assert_eq!(gci.icon_data(0).unwrap().len(), 32 * 32 * 2);

    let h2 = reopened.open(name).unwrap();
    let st2 = reopened.get_status(h2.file_no).unwrap();
    assert_eq!(st2.banner_format_kind(), CARD_STAT_BANNER_RGB5A3);
    assert_eq!(st2.icon_addr, 0x40);
    assert_eq!(st2.offset_banner, 0x40);
    assert_eq!(st2.offset_icon[0], 0x40 + 96 * 32 * 2);
    assert_eq!(st2.offset_data, 0x40 + 96 * 32 * 2 + 32 * 32 * 2);

    read_buf.fill(0);
    reopened.read(h2.file_no, 0, &mut read_buf).unwrap();
    assert_eq!(read_buf, write_buf);
    reopened.close(h2.file_no).unwrap();

    // Rename & delete.
    reopened.rename(name, "RenamedSave").unwrap();
    assert_eq!(reopened.open(name), Err(CardError::NoFile));
    let h3 = reopened.open("RenamedSave").unwrap();
    reopened.close(h3.file_no).unwrap();

    reopened.delete("RenamedSave").unwrap();
    assert_eq!(reopened.open("RenamedSave"), Err(CardError::NoFile));
    assert_eq!(
        reopened.free_blocks(),
        Ok(FreeBlocks {
            free_bytes: 2043 * SECTOR_SIZE as i32,
            free_files: MAX_FILES as i32,
        })
    );
    assert_eq!(reopened.get_status(42), Err(CardError::NoFile));
}

#[test]
fn unmount_external_gci_add_and_remount_rescans_cleanly() {
    let tmp = TempDir::new().unwrap();
    let folder = tmp.path().join("Card A");
    let mut slot = CardSlot::open_or_create_folder(&folder, *b"GALE", *b"01").unwrap();
    assert!(slot.list_files().unwrap().is_empty());

    // Unmount clears slot state.
    slot.unmount();
    assert!(!slot.is_mounted());
    assert_eq!(slot.check(), Err(CardError::NoCard));
    assert_eq!(slot.free_blocks(), Err(CardError::NoCard));

    // Externally drop a valid .gci into the folder while unmounted.
    let ext_dir = CardDir::new(*b"GALE", *b"01", b"ExternalSave", 1, 777).unwrap();
    let ext_gci = GciFile {
        dir: ext_dir,
        data: vec![0x5A; SECTOR_SIZE],
    };
    let ext_path = folder.join(ext_dir.disk_filename().unwrap());
    fs::write(&ext_path, ext_gci.encode()).unwrap();

    // Remount rescans and discovers the new save.
    slot.mount().unwrap();
    assert!(slot.is_mounted());
    let h = slot.open("ExternalSave").unwrap();
    let mut buf = vec![0u8; SECTOR_SIZE];
    slot.read(h.file_no, 0, &mut buf).unwrap();
    assert!(buf.iter().all(|&b| b == 0x5A));
}

#[test]
fn format_clears_only_gci_files_and_preserves_other_entries() {
    let tmp = TempDir::new().unwrap();
    let folder = tmp.path().join("Card A");
    let mut slot = CardSlot::open_or_create_folder(&folder, *b"GALE", *b"01").unwrap();

    let h1 = slot.create("SaveOne", SECTOR_SIZE as u32, 10).unwrap();
    slot.close(h1.file_no).unwrap();
    let h2 = slot.create("SaveTwo", (2 * SECTOR_SIZE) as u32, 20).unwrap();
    slot.close(h2.file_no).unwrap();

    // Place an unrelated file and subdirectory in the folder.
    let readme = folder.join("README.txt");
    fs::write(&readme, b"keep me").unwrap();
    let subdir = folder.join("notes");
    fs::create_dir(&subdir).unwrap();
    let nested_gci = subdir.join("01-GALE-KeepSub.gci");
    fs::write(&nested_gci, b"nested").unwrap();

    assert_eq!(slot.list_files().unwrap().len(), 2);

    slot.format().unwrap();
    assert!(slot.list_files().unwrap().is_empty());
    assert_eq!(slot.open("SaveOne"), Err(CardError::NoFile));
    assert_eq!(
        slot.free_blocks(),
        Ok(FreeBlocks {
            free_bytes: 2043 * SECTOR_SIZE as i32,
            free_files: MAX_FILES as i32,
        })
    );

    // Unrelated files and subdirectories remain intact.
    assert!(readme.exists());
    assert!(nested_gci.exists());
}

#[test]
fn deep_unicode_paths_exceeding_legacy_1088_byte_buffer() {
    let tmp = TempDir::new().unwrap();
    let mut deep = PathBuf::from(tmp.path());
    // macOS APFS enforces PATH_MAX = 1024 bytes; test >1200 bytes on Linux and
    // a deep multi-byte Unicode path within PATH_MAX on other platforms.
    let (segments, min_bytes) = if cfg!(target_os = "linux") {
        (24, 1200)
    } else {
        (6, 250)
    };
    for i in 0..segments {
        deep.push(format!("メモリカード_émoji_{i:02}_abcdefghijklmnopqrstuvwxyz"));
    }
    assert!(deep.to_string_lossy().len() > min_bytes);

    let mut slot = CardSlot::open_or_create_folder(&deep, *b"GALE", *b"01").unwrap();
    let h = slot.create("UnicodeDeepSave", SECTOR_SIZE as u32, 42).unwrap();
    let payload = vec![0xCC; SECTOR_SIZE];
    slot.write(h.file_no, 0, &payload).unwrap();
    let mut back = vec![0u8; SECTOR_SIZE];
    slot.read(h.file_no, 0, &mut back).unwrap();
    assert_eq!(back, payload);
    slot.close(h.file_no).unwrap();
    slot.rename("UnicodeDeepSave", "UnicodeRenamed").unwrap();
    slot.delete("UnicodeRenamed").unwrap();
}

#[test]
fn rejects_corrupt_and_truncated_gci_files_on_scan() {
    let tmp = TempDir::new().unwrap();
    let folder = tmp.path().join("Card A");
    fs::create_dir_all(&folder).unwrap();

    // 1. Shorter than 64-byte header.
    fs::write(folder.join("01-GALE-Short.gci"), vec![0u8; 32]).unwrap();

    // 2. Truncated payload (header says 2 blocks, file only has 1 block).
    let trunc_dir = CardDir::new(*b"GALE", *b"01", b"Truncated", 2, 1).unwrap();
    let mut trunc_bytes = trunc_dir.encode().to_vec();
    trunc_bytes.extend_from_slice(&vec![0u8; SECTOR_SIZE]);
    fs::write(folder.join("01-GALE-Truncated.gci"), trunc_bytes).unwrap();

    // 3. Oversized payload (header says 1 block, file has 2 blocks).
    let over_dir = CardDir::new(*b"GALE", *b"01", b"Oversized", 1, 1).unwrap();
    let mut over_bytes = over_dir.encode().to_vec();
    over_bytes.extend_from_slice(&vec![0u8; 2 * SECTOR_SIZE]);
    fs::write(folder.join("01-GALE-Oversized.gci"), over_bytes).unwrap();

    // 4. Zero block count.
    let zero_dir = CardDir::new(*b"GALE", *b"01", b"ZeroBlocks", 0, 1).unwrap();
    fs::write(folder.join("01-GALE-ZeroBlocks.gci"), zero_dir.encode()).unwrap();

    // 5. Filename mismatch between disk name and header.
    let mismatch_dir = CardDir::new(*b"GALE", *b"01", b"RealName", 1, 1).unwrap();
    let mut mismatch_bytes = mismatch_dir.encode().to_vec();
    mismatch_bytes.extend_from_slice(&vec![0u8; SECTOR_SIZE]);
    fs::write(folder.join("01-GALE-WrongName.gci"), mismatch_bytes).unwrap();

    // 6. One valid save alongside all the corrupt ones.
    let good_dir = CardDir::new(*b"GALE", *b"01", b"ValidSave", 1, 1).unwrap();
    let mut good_bytes = good_dir.encode().to_vec();
    good_bytes.extend_from_slice(&vec![0x77; SECTOR_SIZE]);
    fs::write(folder.join("01-GALE-ValidSave.gci"), good_bytes).unwrap();

    let slot = CardSlot::open_folder(&folder).unwrap();
    let files = slot.list_files().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].dir.file_name_lossy(), "ValidSave");

    // GciFile::decode also rejects truncated/zero-block buffers directly.
    assert!(matches!(GciFile::decode(&[0u8; 10]), Err(CardError::Broken(_))));
    assert!(matches!(GciFile::decode(&zero_dir.encode()), Err(CardError::Broken(_))));
}

#[test]
fn more_than_127_gci_files_reports_broken() {
    let tmp = TempDir::new().unwrap();
    let folder = tmp.path().join("Card A");
    fs::create_dir_all(&folder).unwrap();

    for i in 0..=MAX_FILES {
        let name = format!("Save{i:03}");
        let dir = CardDir::new(*b"GALE", *b"01", name.as_bytes(), 1, i as u32).unwrap();
        let gci = GciFile {
            dir,
            data: vec![0u8; SECTOR_SIZE],
        };
        fs::write(folder.join(dir.disk_filename().unwrap()), gci.encode()).unwrap();
    }

    let mut slot = CardSlot::new(&folder, *b"GALE", *b"01");
    assert!(matches!(slot.mount(), Err(CardError::Broken(_))));
    assert!(matches!(slot.check(), Err(CardError::Broken(_))));
}

#[test]
fn read_only_mode_blocks_mutations_but_allows_reads() {
    let tmp = TempDir::new().unwrap();
    let folder = tmp.path().join("Card A");
    let mut slot = CardSlot::open_or_create_folder(&folder, *b"GALE", *b"01").unwrap();
    let h = slot.create("Protected", SECTOR_SIZE as u32, 100).unwrap();
    slot.write(h.file_no, 0, &vec![0x42; SECTOR_SIZE]).unwrap();

    slot.set_read_only(true);
    assert!(slot.is_read_only());

    // Reads still work.
    let mut buf = vec![0u8; SECTOR_SIZE];
    slot.read(h.file_no, 0, &mut buf).unwrap();
    assert!(buf.iter().all(|&b| b == 0x42));

    // All mutations return NoPerm without touching disk.
    assert_eq!(slot.create("New", SECTOR_SIZE as u32, 100), Err(CardError::NoPerm));
    assert_eq!(slot.write(h.file_no, 0, &[0x99; 16]), Err(CardError::NoPerm));
    let st = slot.get_status(h.file_no).unwrap();
    assert_eq!(slot.set_status(h.file_no, &st), Err(CardError::NoPerm));
    assert_eq!(slot.rename("Protected", "Other"), Err(CardError::NoPerm));
    assert_eq!(slot.delete("Protected"), Err(CardError::NoPerm));
    assert_eq!(slot.fast_delete(h.file_no), Err(CardError::NoPerm));
    assert_eq!(slot.format(), Err(CardError::NoPerm));

    // Confirm data on disk is unchanged.
    buf.fill(0);
    slot.read(h.file_no, 0, &mut buf).unwrap();
    assert!(buf.iter().all(|&b| b == 0x42));
}

#[test]
fn import_gci_supports_multi_game_save_editor_workflow() {
    let tmp = TempDir::new().unwrap();
    let folder = tmp.path().join("Card A");
    let mut card = MemoryCard::open_or_create_folder(&folder, *b"GALE", *b"01").unwrap();

    let melee_gci = GciFile {
        dir: CardDir::new(*b"GALE", *b"01", b"MeleeSave", 1, 100).unwrap(),
        data: vec![0x11; SECTOR_SIZE],
    };
    let zelda_gci = GciFile {
        dir: CardDir::new(*b"GZLE", *b"01", b"gczelda", 2, 200).unwrap(),
        data: vec![0x22; 2 * SECTOR_SIZE],
    };

    let f0 = card.import_gci(&melee_gci).unwrap();
    let f1 = card.import_gci(&zelda_gci).unwrap();
    assert_eq!(card.import_gci(&melee_gci), Err(CardError::Exist));

    // list_files shows saves from ALL games; open() filters by active game_code.
    assert_eq!(card.list_files().unwrap().len(), 2);
    assert!(card.open("MeleeSave").is_ok());
    assert_eq!(card.open("gczelda"), Err(CardError::NoFile));

    // read_gci reads any slot regardless of active game filter.
    assert_eq!(card.read_gci(f0).unwrap(), melee_gci);
    assert_eq!(card.read_gci(f1).unwrap(), zelda_gci);
}
