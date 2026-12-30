//! A folder that is used from the Mac and from the guest at the same time: what each does is seen by the other, and
//! neither spoils what the other wrote.
use super::server::tests::{allocate, ask, create, limited, named, scratch, truncate, write};
use super::server::{le32, le64, Bytes, Server, FILE_MAX, ROOT};
use std::path::Path;

const LINUX_ESTALE: i32 = 116;
const L_APPEND: u32 = 0o2000;

fn share(dir: &Path) -> Server {
    Server::new(&dir.join("share"), false).unwrap()
}

fn lookup(s: &mut Server, parent: u64, name: &str) -> (i32, u64) {
    let (error, entry) = ask(s, 1, parent, &named(Bytes::default(), name));
    (error, le64(&entry, 0))
}

fn read(s: &mut Server, file: (u64, u64)) -> (i32, Vec<u8>) {
    ask(s, 15, file.0, &Bytes::default().u64(file.1).u64(0).u32(1000).u32(0).u64(0).u64(0).0)
}

/// GETATTR by the handle, or as `fstat` asks in a Linux guest, by the node alone: the inode and the length.
fn attributes(s: &mut Server, file: (u64, u64), by_handle: bool) -> (i32, u64, u64) {
    let (error, a) = ask(s, 3, file.0, &Bytes::default().u32(by_handle.into()).u32(0).u64(file.1).0);
    (error, le64(&a, 16), le64(&a, 24))
}

/// SETATTR of the permissions and the time of the last change, by the node.
fn set_mode_and_time(s: &mut Server, node: u64, mode: u32, time: u64) -> i32 {
    let body = Bytes::default().u32(1 | 32).u32(0).u64(0).u64(0).u64(0).u64(0).u64(time).u64(0);
    ask(s, 4, node, &body.u32(0).u32(0).u32(0).u32(mode).0).0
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
fn what_was_moved_out_of_the_folder_is_out_of_reach() {
    let dir = scratch("moved-out");
    std::fs::create_dir(dir.join("share/sub")).unwrap();
    std::fs::write(dir.join("share/sub/f"), "shared").unwrap();
    let mut s = share(&dir);
    let sub = lookup(&mut s, ROOT, "sub").1;
    let node = lookup(&mut s, sub, "f").1;
    let handle = le64(&ask(&mut s, 14, node, &Bytes::default().u32(2).u32(0).0).1, 0);
    let file = (node, handle);
    assert_eq!(read(&mut s, file), (0, b"shared".to_vec()));

    let refused = |s: &mut Server, at: &Path| {
        std::fs::write(at, "private").unwrap();
        assert_eq!(read(s, file), (-LINUX_ESTALE, Vec::new()));
        assert_eq!(write(s, file, 0, b"x"), -LINUX_ESTALE);
        assert_eq!(append(s, file, 0, b"x", false), -LINUX_ESTALE);
        assert_eq!(truncate(s, file, 0), -LINUX_ESTALE);
        assert_eq!(allocate(s, file, 0, 100), -LINUX_ESTALE);
        assert!(attributes(s, file, true).0 < 0 && attributes(s, file, false).0 < 0);
        assert!(set_mode_and_time(s, node, 0o777, 1) < 0);
        assert!(ask(s, 14, node, &Bytes::default().u32(0).u32(0).0).0 < 0);
        assert_eq!(std::fs::read(at).unwrap(), b"private");
    };
    // The file by itself, then with the folder it is in.
    std::fs::rename(dir.join("share/sub/f"), dir.join("f")).unwrap();
    refused(&mut s, &dir.join("f"));
    std::fs::rename(dir.join("f"), dir.join("share/sub/f")).unwrap();
    assert_eq!(read(&mut s, file).0, 0, "it is back");
    std::fs::rename(dir.join("share/sub"), dir.join("sub")).unwrap();
    refused(&mut s, &dir.join("sub/f"));
    // Also once something else has its name.
    std::fs::create_dir(dir.join("share/sub")).unwrap();
    std::fs::write(dir.join("share/sub/f"), "another").unwrap();
    lookup(&mut s, sub, "f");
    assert_eq!(read(&mut s, file), (-LINUX_ESTALE, Vec::new()));
    // It can be closed all the same.
    assert_eq!(ask(&mut s, 18, node, &Bytes::default().u64(handle).0).0, 0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Of a deleted file it cannot be told where it was then. It may have been private by that time.
#[test]
fn what_was_changed_outside_the_folder_is_not_shown_when_it_is_deleted() {
    let dir = scratch("deleted-out");
    let mut s = share(&dir);
    for (name, changed, refused) in [("a", true, true), ("b", false, false)] {
        let file = create(&mut s, name);
        assert_eq!(write(&mut s, file, 0, b"shared"), 0);
        std::fs::rename(dir.join("share").join(name), dir.join("out")).unwrap();
        if changed {
            std::fs::write(dir.join("out"), "private").unwrap();
        }
        std::fs::remove_file(dir.join("out")).unwrap();
        // Nor by naming another file as the one that is written to.
        let other = create(&mut s, "other");
        assert_eq!(write(&mut s, (file.0, other.1), 0, b"x"), 0);
        let expected = if refused { (-LINUX_ESTALE, Vec::new()) } else { (0, b"shared".to_vec()) };
        assert_eq!(read(&mut s, file), expected);
        assert_eq!(write(&mut s, file, 0, b"x") < 0, refused);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_suspend_takes_nothing_along_that_was_moved_out_of_the_folder() {
    use crate::virtio::Persist;
    use notvm_core::state::{Reader, Writer};
    let dir = scratch("suspend-out");
    let mut s = share(&dir);
    let file = create(&mut s, "f");
    assert_eq!(write(&mut s, file, 0, b"shared"), 0);
    // Out of the folder, changed there, and another in its place, which the guest has seen.
    std::fs::rename(dir.join("share/f"), dir.join("f")).unwrap();
    std::fs::write(dir.join("f"), "private").unwrap();
    std::fs::write(dir.join("share/f"), "another").unwrap();
    assert_ne!(lookup(&mut s, ROOT, "f").1, file.0);
    let mut w = Writer::default();
    s.save(&mut w).unwrap();
    assert!(!w.0.windows(7).any(|w| w == b"private"));
    let mut after = share(&dir);
    after.restore(&mut Reader::new(&w.0)).unwrap();
    assert!(read(&mut after, file).0 < 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_open_file_goes_on_wherever_it_is_in_the_folder_and_after_it_is_deleted() {
    let dir = scratch("moved-within");
    std::fs::create_dir(dir.join("share/sub")).unwrap();
    let mut s = share(&dir);
    let file = create(&mut s, "f");
    assert_eq!(write(&mut s, file, 0, b"mine"), 0);
    let goes_on = |s: &mut Server| {
        assert_eq!(read(s, file), (0, b"mine".to_vec()));
        assert_eq!(write(s, file, 0, b"mine"), 0);
        for by_handle in [true, false] {
            let (error, _, length) = attributes(s, file, by_handle);
            assert_eq!((error, length), (0, 4), "by handle: {by_handle}");
        }
        assert_eq!(set_mode_and_time(s, file.0, 0o640, 1_000_000), 0);
    };
    goes_on(&mut s);
    std::fs::rename(dir.join("share/f"), dir.join("share/sub/g")).unwrap();
    goes_on(&mut s);
    // The whole folder may be moved.
    std::fs::rename(dir.join("share"), dir.join("elsewhere")).unwrap();
    goes_on(&mut s);
    // A second name outside does not take it away, neither with the first name nor when that is deleted.
    std::fs::hard_link(dir.join("elsewhere/sub/g"), dir.join("second")).unwrap();
    std::fs::read(dir.join("second")).unwrap();
    goes_on(&mut s);
    std::fs::remove_file(dir.join("second")).unwrap();
    goes_on(&mut s);
    std::fs::remove_file(dir.join("elsewhere/sub/g")).unwrap();
    goes_on(&mut s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_the_guest_deleted_can_have_its_permissions_and_times_changed() {
    let dir = scratch("deleted-mode");
    let mut s = share(&dir);
    let file = create(&mut s, "t");
    assert_eq!(ask(&mut s, 10, ROOT, b"t\0").0, 0);
    std::fs::write(dir.join("share/t"), "newcomer").unwrap();
    assert_eq!(set_mode_and_time(&mut s, file.0, 0o611, 77), 0);
    let (_, a) = ask(&mut s, 3, file.0, &[0; 16]);
    assert_eq!((le64(&a, 16 + 32), le32(&a, 16 + 60) & 0o777), (77, 0o611));
    assert_ne!(std::os::unix::fs::MetadataExt::mtime(&dir.join("share/t").metadata().unwrap()), 77);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_the_mac_puts_in_place_of_another_is_another() {
    let dir = scratch("replaced");
    let mut s = share(&dir);
    let file = create(&mut s, "doc");
    assert_eq!(write(&mut s, file, 0, b"old"), 0);
    let inode = attributes(&mut s, file, true).1;
    // As editors save: a new file, renamed over the old one.
    std::fs::write(dir.join("share/new"), "longer than before").unwrap();
    std::fs::rename(dir.join("share/new"), dir.join("share/doc")).unwrap();
    // The one that is open is what it was, however it is asked for.
    assert_eq!(read(&mut s, file), (0, b"old".to_vec()));
    assert_eq!(attributes(&mut s, file, true), (0, inode, 3));
    assert_eq!(attributes(&mut s, file, false), (0, inode, 3));
    // What the guest remembered by the name is not opened as something else: Linux asks for the name anew.
    assert_eq!(ask(&mut s, 14, file.0, &Bytes::default().u32(0).u32(0).0).0, -LINUX_ESTALE);
    let (error, now) = lookup(&mut s, ROOT, "doc");
    assert_eq!(error, 0);
    assert_ne!(now, file.0);
    let handle = le64(&ask(&mut s, 14, now, &Bytes::default().u32(0).u32(0).0).1, 0);
    assert_eq!(read(&mut s, (now, handle)).1, b"longer than before");
    assert_eq!(attributes(&mut s, file, false), (0, inode, 3));
    assert_eq!(read(&mut s, file), (0, b"old".to_vec()));
    // Looked up again it is the same one.
    assert_eq!(lookup(&mut s, ROOT, "doc").1, now);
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

/// Without it Linux goes on showing what it read before, for as long as the file is open or mapped, when the Mac
/// changes a file and its length stays the same.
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

#[test]
fn a_file_the_guest_makes_longer_loses_nothing_the_mac_adds_meanwhile() {
    const LINES: usize = 100_000;
    let dir = scratch("allocate");
    let mut s = share(&dir);
    let file = create(&mut s, "log");
    let path = dir.join("share/log");
    let mac = std::thread::spawn(move || {
        let mut log = std::fs::File::options().append(true).open(path).unwrap();
        (0..LINES).for_each(|_| std::io::Write::write_all(&mut log, b"mac\n").unwrap());
    });
    while !mac.is_finished() {
        let (_, _, length) = attributes(&mut s, file, true);
        assert_eq!(allocate(&mut s, file, length, 1), 0);
        assert!(attributes(&mut s, file, true).2 > length);
    }
    mac.join().unwrap();
    let found = std::fs::read(dir.join("share/log")).unwrap().windows(4).filter(|w| w == b"mac\n").count();
    assert_eq!(found, LINES);
    std::fs::remove_dir_all(dir).unwrap();
}
