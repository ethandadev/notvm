//! A folder that is used from the Mac and from the guest at the same time: what each does is seen by the other, and
//! neither spoils what the other wrote.
use super::server::tests::{ask, create, limited, named, scratch, write};
use super::server::{le32, Bytes, Server, FILE_MAX, ROOT};
use std::path::Path;

const L_APPEND: u32 = 0o2000;

fn share(dir: &Path) -> Server {
    Server::new(&dir.join("share"), false).unwrap()
}

fn append(s: &mut Server, file: (u64, u64), believed_end: u64, data: &[u8], from_memory: bool) -> i32 {
    let body = Bytes::default().u64(file.1).u64(believed_end).u32(data.len() as u32).u32(from_memory.into());
    let mut body = body.u64(0).u32(L_APPEND).u32(0).0;
    body.extend_from_slice(data);
    ask(s, 16, file.0, &body).0
}

#[test]
fn an_append_goes_behind_what_the_mac_has_added() {
    let dir = scratch("append");
    let log = dir.join("share/log");
    let mut s = share(&dir);
    let file = create(&mut s, "log");
    assert_eq!(append(&mut s, file, 0, b"guest 1\n", false), 0);
    // The guest still believes that the file ends after its own line.
    std::io::Write::write_all(&mut std::fs::File::options().append(true).open(&log).unwrap(), b"mac 1\n").unwrap();
    assert_eq!(append(&mut s, file, 8, b"guest 2\n", false), 0);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "guest 1\nmac 1\nguest 2\n");
    // A log that was emptied on the Mac gets no hole at its start.
    std::fs::write(&log, "").unwrap();
    assert_eq!(append(&mut s, file, 22, b"guest 3\n", false), 0);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "guest 3\n");
    // What the guest changed in memory it mapped goes where it was, also through a file open for appending; and so
    // does an ordinary write after an append.
    assert_eq!(append(&mut s, file, 0, b"GUEST", true), 0);
    assert_eq!(write(&mut s, file, 6, b"4"), 0);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "GUEST 4\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_append_counts_from_the_true_end() {
    let dir = scratch("append-limit");
    let mut s = limited(&dir, Some(100), 50);
    let file = create(&mut s, "log");
    std::fs::write(dir.join("share/log"), [1; 45]).unwrap();
    assert_eq!(append(&mut s, file, 0, &[2; 6], false), -libc::EFBIG);
    assert_eq!(append(&mut s, file, 1 << 45, &[2; 5], false), 0);
    assert_eq!(std::fs::metadata(dir.join("share/log")).unwrap().len(), 50);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn renaming_a_file_to_itself_gives_back_no_room() {
    let dir = scratch("quota-rename");
    let mut s = limited(&dir, Some(100), FILE_MAX);
    let file = create(&mut s, "a");
    assert_eq!(write(&mut s, file, 0, &[1; 100]), 0);
    // To the same name, and to one that differs in capitals: on a Mac's usual disk the same file.
    for names in [b"a\0a\0", b"a\0A\0", b"A\0a\0"] {
        let mut rename = Bytes::default().u64(ROOT).0;
        rename.extend_from_slice(names);
        ask(&mut s, 12, ROOT, &rename);
        let other = create(&mut s, "b");
        assert_eq!(write(&mut s, other, 0, b"x"), -libc::ENOSPC);
        assert_eq!(ask(&mut s, 10, ROOT, b"b\0").0, 0);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_quota_counts_the_folder_wherever_it_was_moved() {
    let dir = scratch("quota-moved");
    std::fs::write(dir.join("share/a"), [1; 100]).unwrap();
    let mut s = limited(&dir, Some(100), FILE_MAX);
    std::fs::rename(dir.join("share"), dir.join("elsewhere")).unwrap();
    s.reset();
    let file = create(&mut s, "b");
    assert_eq!(write(&mut s, file, 0, b"x"), -libc::ENOSPC);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_ordinary_files_are_opened_by_a_create() {
    let dir = scratch("pipe");
    let pipe = std::ffi::CString::new(dir.join("share/pipe").into_os_string().into_encoded_bytes()).unwrap();
    // SAFETY: a C string.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let mut s = share(&dir);
    let made = ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "pipe"));
    assert_eq!(made.0, -libc::EINVAL);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_guest_is_asked_to_read_again_what_has_changed() {
    let dir = scratch("init");
    let mut s = share(&dir);
    let offered = |flags: u32, s: &mut Server| {
        let (error, out) = ask(s, 26, 0, &Bytes::default().u32(7).u32(38).u32(1 << 17).u32(flags).0);
        assert_eq!(error, 0);
        le32(&out, 12)
    };
    assert_ne!(offered(u32::MAX, &mut s) & 1 << 12, 0, "FUSE_AUTO_INVAL_DATA");
    assert_eq!(offered(1, &mut s), 1, "nothing the guest did not offer");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_name_the_macs_disk_cannot_hold_is_said_to_be_that() {
    let dir = scratch("name");
    let mut s = share(&dir);
    let mut body = Bytes::default().u32(2).u32(0o644).u64(0).0;
    body.extend_from_slice(b"caf\xe9\0");
    // Linux's EILSEQ, "Invalid or incomplete multibyte or wide character".
    assert_eq!(ask(&mut s, 35, ROOT, &body).0, -84);
    std::fs::remove_dir_all(dir).unwrap();
}
