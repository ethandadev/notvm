//! A folder that is used from the Mac and from the guest at the same time: what each does is seen by the other, and
//! neither spoils what the other wrote.
use super::server::tests::{allocate, ask, create, limited, named, scratch, truncate, write};
use super::server::{le32, le64, Bytes, Server, FILE_MAX, ROOT};
use crate::virtio::Persist;
use notvm_core::state::{Reader, Writer};
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, SystemTime};

const LINUX_ESTALE: i32 = 116;
const L_APPEND: u32 = 0o2000;
/// In the year 2001, which every disk can say.
const LONG_AGO: u64 = 1_000_000_000;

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
    assert_eq!(read(&mut s, file).0, -LINUX_ESTALE, "it is back, and not looked up yet");
    assert_eq!(lookup(&mut s, sub, "f"), (0, node));
    assert_eq!(read(&mut s, file).0, 0);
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
    #[track_caller]
    fn goes_on(s: &mut Server, file: (u64, u64)) {
        assert_eq!(read(s, file), (0, b"mine".to_vec()), "line {}", std::panic::Location::caller().line());
        assert_eq!(write(s, file, 0, b"mine"), 0);
        for by_handle in [true, false] {
            let (error, _, length) = attributes(s, file, by_handle);
            assert_eq!((error, length), (0, 4), "by handle: {by_handle}");
        }
        assert_eq!(set_mode_and_time(s, file.0, 0o640, 1_000_000), 0);
    }
    goes_on(&mut s, file);
    std::fs::rename(dir.join("share/f"), dir.join("share/sub/g")).unwrap();
    goes_on(&mut s, file);
    // macOS may tell either name of a file that has two, so the guest has to know the one in the folder.
    let sub = lookup(&mut s, ROOT, "sub").1;
    assert_eq!(lookup(&mut s, sub, "g").0, 0);
    // The whole folder may be moved.
    std::fs::rename(dir.join("share"), dir.join("elsewhere")).unwrap();
    goes_on(&mut s, file);
    // A second name outside does not take it away, neither with the first name nor when that is deleted.
    std::fs::hard_link(dir.join("elsewhere/sub/g"), dir.join("second")).unwrap();
    std::fs::read(dir.join("second")).unwrap();
    goes_on(&mut s, file);
    std::fs::remove_file(dir.join("second")).unwrap();
    goes_on(&mut s, file);
    std::fs::remove_file(dir.join("elsewhere/sub/g")).unwrap();
    goes_on(&mut s, file);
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

/// Run `test` with a new folder, once for each way of going to a file: in one call, which this macOS can, and step by
/// step, as one that cannot.
fn both_ways(name: &str, test: impl Fn(&Path, Server)) {
    for one_call in [true, false] {
        let dir = scratch(&format!("{name}-{one_call}"));
        for folder in ["share/sub", "out"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let mut s = share(&dir);
        assert!(s.one_call, "this macOS can");
        s.one_call = one_call;
        println!("in one call: {one_call}");
        test(&dir, s);
        fs::remove_dir_all(dir).unwrap();
    }
}

fn open(s: &mut Server, node: u64, flags: u32) -> (i32, u64) {
    let (error, opened) = ask(s, 14, node, &Bytes::default().u32(flags).u32(0).0);
    (error, le64(&opened, 0))
}

/// Look up and open for reading and writing.
fn open_named(s: &mut Server, parent: u64, name: &str) -> (u64, u64) {
    let node = lookup(s, parent, name).1;
    (node, open(s, node, 2).1)
}

fn unlink(s: &mut Server, parent: u64, name: &str) -> i32 {
    ask(s, 10, parent, &named(Bytes::default(), name)).0
}

fn rename(s: &mut Server, from: (u64, &str), to: (u64, &str)) -> i32 {
    ask(s, 12, from.0, &named(Bytes::default().u64(to.0), &format!("{}\0{}", from.1, to.1))).0
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    // What macOS keeps beside each file on ExFAT.
    all.retain(|name| !name.starts_with("._"));
    all.sort();
    all
}

/// The Mac does `act` when the next request has come as far as `at`, once.
fn when(s: &mut Server, at: &'static str, act: impl Fn() + Send + 'static) {
    let done = AtomicBool::new(false);
    s.meanwhile = Some(Box::new(move |reached| {
        if reached == at && !done.swap(true, SeqCst) {
            act();
        }
    }));
}

/// The Mac takes the folder `sub` out of the share, and puts a file and a folder of its own there.
fn takes_out(dir: &Path) -> impl Fn() + Send + 'static {
    let dir = dir.to_path_buf();
    move || {
        fs::rename(dir.join("share/sub"), dir.join("out/sub")).unwrap();
        fs::write(dir.join("out/sub/private"), "private").unwrap();
        fs::File::open(dir.join("out/sub"))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(LONG_AGO))
            .unwrap();
    }
}

/// What the Mac put into the folder it took out is as it was, and nothing came or went beside it.
fn untouched(dir: &Path, others: &[&str]) {
    let out = dir.join("out/sub");
    assert_eq!(fs::read(out.join("private")).unwrap(), b"private");
    assert_eq!(names(&out), [others, &["private"]].concat());
}

/// Nothing the guest asks of an open file reaches it, or shows it.
fn refuses_all(s: &mut Server, file: (u64, u64), at: &Path) {
    let before = (fs::read(at).unwrap(), fs::metadata(at).unwrap());
    assert_eq!(read(s, file), (-LINUX_ESTALE, Vec::new()));
    assert_eq!(write(s, file, 0, b"GUEST"), -LINUX_ESTALE);
    assert_eq!(append(s, file, 0, b"GUEST", false), -LINUX_ESTALE);
    assert_eq!(truncate(s, file, 0), -LINUX_ESTALE);
    assert_eq!(allocate(s, file, 0, 100), -LINUX_ESTALE);
    assert_eq!(attributes(s, file, true).0, -LINUX_ESTALE);
    // SETATTR of the permissions and the time, by the handle.
    let body = Bytes::default().u32(1 | 32 | 64).u32(0).u64(file.1).u64(0).u64(0).u64(0).u64(5).u64(0);
    assert_eq!(ask(s, 4, file.0, &body.u32(0).u32(0).u32(0).u32(0o777).0).0, -LINUX_ESTALE);
    let after = fs::metadata(at).unwrap();
    assert_eq!(fs::read(at).unwrap(), before.0);
    assert_eq!((after.mode(), after.mtime(), after.len()), (before.1.mode(), before.1.mtime(), before.1.len()));
}

/// It would keep the file by that when the Mac moves the first one out.
#[test]
fn the_guest_gives_no_file_a_second_name() {
    both_ways("link", |dir, mut s| {
        let file = create(&mut s, "f");
        let link = named(Bytes::default().u64(file.0), "g");
        assert_eq!(ask(&mut s, 13, ROOT, &link).0, -libc::EPERM);
        assert_eq!(names(&dir.join("share")), ["f", "sub"]);
    });
}

#[test]
fn a_file_with_two_names_is_out_of_reach_when_neither_is_in_the_folder() {
    both_ways("two-names", |dir, mut s| {
        let (report, hidden) = (dir.join("share/sub/report"), dir.join("share/sub/.x"));
        fs::write(&report, "shared").unwrap();
        fs::hard_link(&report, &hidden).unwrap();
        let sub = lookup(&mut s, ROOT, "sub").1;
        let files = [open_named(&mut s, sub, "report"), open_named(&mut s, sub, ".x")];
        assert_eq!(read(&mut s, files[0]).0, 0);
        takes_out(dir)();
        // Not even changed yet.
        files.iter().for_each(|&file| refuses_all(&mut s, file, &dir.join("out/sub/report")));
    });
    // One of them outside from the start, and the other deleted, or replaced as an editor saves. macOS may still tell the
    // old place of it.
    for replace in [false, true] {
        both_ways(&format!("second-outside-{replace}"), |dir, mut s| {
            let g = dir.join("share/g");
            fs::write(&g, "shared").unwrap();
            fs::hard_link(&g, dir.join("out/second")).unwrap();
            let file = open_named(&mut s, ROOT, "g");
            assert_eq!(read(&mut s, file).0, 0);
            if replace {
                fs::write(dir.join("share/new"), "another").unwrap();
                fs::rename(dir.join("share/new"), &g).unwrap();
            } else {
                fs::remove_file(&g).unwrap();
            }
            // Asked before anything else opens it by its other name, macOS still tells the old one after a replace.
            assert_eq!(read(&mut s, file), (-LINUX_ESTALE, Vec::new()));
            refuses_all(&mut s, file, &dir.join("out/second"));
            // Nor when it is deleted there with the time it had.
            let time = fs::metadata(dir.join("out/second")).unwrap().modified().unwrap();
            fs::write(dir.join("out/second"), "private").unwrap();
            fs::File::options().write(true).open(dir.join("out/second")).unwrap().set_modified(time).unwrap();
            fs::remove_file(dir.join("out/second")).unwrap();
            assert_eq!(read(&mut s, file), (-LINUX_ESTALE, Vec::new()));
            if replace {
                assert_eq!(fs::read(&g).unwrap(), b"another");
            }
        });
    }
}

/// The time of the last change does not show every change: not that of a program that maps the file, for a while.
#[test]
fn what_was_seen_outside_stays_out_of_reach_when_it_is_deleted() {
    both_ways("seen-outside", |dir, mut s| {
        let file = open_named(&mut s, ROOT, "f");
        assert_eq!(file.1, 0, "it is not there yet");
        let file = create(&mut s, "f");
        assert_eq!(write(&mut s, file, 0, b"shared"), 0);
        let out = dir.join("out/f");
        fs::rename(dir.join("share/f"), &out).unwrap();
        assert_eq!(read(&mut s, file).0, -LINUX_ESTALE);
        let time = fs::metadata(&out).unwrap().modified().unwrap();
        let open = fs::File::options().read(true).write(true).open(&out).unwrap();
        // SAFETY: the file is as long as what is mapped and written, and nobody else has the memory.
        unsafe {
            let fd = std::os::fd::AsRawFd::as_raw_fd(&open);
            let at = libc::mmap(std::ptr::null_mut(), 6, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
            assert_ne!(at, libc::MAP_FAILED);
            std::ptr::copy_nonoverlapping(b"SECRET".as_ptr(), at.cast(), 6);
            libc::munmap(at, 6);
        }
        assert_eq!(fs::read(&out).unwrap(), b"SECRET");
        // As late as macOS likes.
        open.set_modified(time).unwrap();
        fs::remove_file(&out).unwrap();
        assert_eq!(read(&mut s, file), (-LINUX_ESTALE, Vec::new()));
    });
}

#[test]
fn where_times_are_coarse_a_deleted_file_is_the_guests_only_if_it_deleted_it() {
    both_ways("coarse", |dir, mut s| {
        s.fine_times = false;
        for (by_guest, replace) in [(true, false), (true, true), (false, false)] {
            let file = create(&mut s, "f");
            assert_eq!(write(&mut s, file, 0, b"shared"), 0);
            match (by_guest, replace) {
                (true, false) => assert_eq!(unlink(&mut s, ROOT, "f"), 0),
                (true, true) => {
                    create(&mut s, "g");
                    assert_eq!(rename(&mut s, (ROOT, "g"), (ROOT, "f")), 0);
                }
                _ => fs::remove_file(dir.join("share/f")).unwrap(),
            }
            let expected = if by_guest { (0, b"shared".to_vec()) } else { (-LINUX_ESTALE, Vec::new()) };
            assert_eq!(read(&mut s, file), expected, "by the guest: {by_guest}");
        }
    });
}

/// What the Mac wrote to it just before was still in the folder.
#[test]
fn a_file_is_looked_at_once_more_before_the_guest_deletes_it() {
    both_ways("last-seen", |dir, mut s| {
        for replace in [false, true] {
            let file = create(&mut s, "f");
            assert_eq!(write(&mut s, file, 0, b"guest"), 0);
            fs::write(dir.join("share/f"), "from the Mac").unwrap();
            if replace {
                create(&mut s, "g");
                assert_eq!(rename(&mut s, (ROOT, "g"), (ROOT, "f")), 0);
            } else {
                assert_eq!(unlink(&mut s, ROOT, "f"), 0);
            }
            assert_eq!(read(&mut s, file), (0, b"from the Mac".to_vec()));
        }
    });
}

#[test]
fn a_file_with_two_names_lives_on_for_the_guest_that_deleted_both() {
    both_ways("both-deleted", |dir, mut s| {
        let a = create(&mut s, "a");
        fs::hard_link(dir.join("share/a"), dir.join("share/b")).unwrap();
        let b = open_named(&mut s, ROOT, "b");
        assert_eq!(unlink(&mut s, ROOT, "a"), 0);
        assert_eq!(write(&mut s, b, 0, b"later"), 0);
        assert_eq!(unlink(&mut s, ROOT, "b"), 0);
        assert_eq!(read(&mut s, a), (0, b"later".to_vec()));
        assert_eq!(write(&mut s, a, 0, b"LATER"), 0);
        assert_eq!(read(&mut s, b), (0, b"LATER".to_vec()));
    });
}

/// The Mac takes the folder out at each step of each request. Nothing of what is private is shown or changed.
#[test]
fn a_folder_that_is_taken_out_in_the_middle_of_a_request_stays_as_it_is() {
    let steps = ["opened", "inside", "asking", "asked", "ready", "read", "made", "created", "opened file", "renamed"];
    both_ways("middle", |dir, mut s| {
        let deep = "d/".repeat(60);
        fs::create_dir_all(dir.join("share").join(&deep)).unwrap();
        let mut interrupted = [0; 12];
        for step in steps {
            for (request, times) in interrupted.iter_mut().enumerate() {
                // Step by step, a file can be deleted that has just left, and that cannot be undone.
                if !s.one_call && (request, step) == (5, "ready") {
                    continue;
                }
                println!("request {request}, the folder is taken out at {step:?}");
                let _ = fs::remove_dir_all(dir.join("out/sub"));
                let _ = fs::remove_dir_all(dir.join("share/sub"));
                fs::create_dir(dir.join("share/sub")).unwrap();
                fs::write(dir.join("share/sub/f"), "shared").unwrap();
                symlink("f", dir.join("share/sub/link")).unwrap();
                fs::write(dir.join("share/mine"), "mine").unwrap();
                s.reset();
                let sub = lookup(&mut s, ROOT, "sub").1;
                let file = open_named(&mut s, sub, "f");
                let link = lookup(&mut s, sub, "link").1;
                let far = (0..60).fold(ROOT, |at, _| lookup(&mut s, at, "d").1);
                when(&mut s, step, takes_out(dir));
                // An open file was found in the folder and leaves it before the change to it: macOS has no call for both.
                let under_way = request == 10 && step == "asked";
                // What it answers: only where the folder was still there is it a yes.
                let (error, data) = match request {
                    0 => ask(&mut s, 1, sub, b"private\0"),
                    1 => ask(&mut s, 27, sub, &[0; 8]),
                    2 => ask(&mut s, 5, link, &[]),
                    3 => ask(&mut s, 9, sub, &named(Bytes::default().u32(0o755).u32(0), "made")),
                    4 => ask(&mut s, 6, sub, b"made\0f\0"),
                    5 => (unlink(&mut s, sub, "private"), Vec::new()),
                    6 => (rename(&mut s, (sub, "private"), (far, "got")), Vec::new()),
                    7 => (rename(&mut s, (ROOT, "mine"), (sub, "private")), Vec::new()),
                    8 => ask(&mut s, 35, sub, &named(Bytes::default().u32(2).u32(0o644).u64(0), "made")),
                    // One that is there, to be emptied.
                    9 => ask(&mut s, 35, sub, &named(Bytes::default().u32(2 | 0o1000).u32(0o644).u64(0), "private")),
                    10 => ask(&mut s, 14, file.0, &Bytes::default().u32(2 | 0o1000).u32(0).0),
                    _ => (set_mode_and_time(&mut s, file.0, 0o777, 5), Vec::new()),
                };
                s.meanwhile = None;
                let out = dir.join("out/sub");
                if !out.exists() {
                    continue;
                }
                *times += 1;
                assert!(
                    error < 0 || matches!((request, step), (11, _) | (3 | 4, "asked")) || under_way,
                    "{error}: {data:?}"
                );
                // Made while the folder was in the share, it went with it.
                let went_along = matches!((request, step), (3 | 4, "asking" | "asked"));
                untouched(dir, if went_along { &["f", "link", "made"] } else { &["f", "link"] });
                assert_eq!(names(&dir.join("share").join(&deep)), Vec::<String>::new());
                // It had gone there before the folder was taken out, and the Mac wrote something else to it.
                if (request, step) == (7, "renamed") {
                    assert!(!dir.join("share/mine").exists());
                } else {
                    assert_eq!(fs::read(dir.join("share/mine")).unwrap(), b"mine");
                }
                if request != 11 && !under_way {
                    assert_eq!(fs::read(out.join("f")).unwrap(), b"shared");
                    // Not made and taken away again either, where that could be seen before.
                    let never = step == "opened"
                        || step == "asking"
                            && !matches!(request, 3 | 4 | 8)
                            && (s.one_call || !matches!(request, 6 | 7))
                        || step == "ready" && s.one_call;
                    if never {
                        assert_eq!(fs::metadata(&out).unwrap().mtime(), LONG_AGO as i64, "nothing was made there");
                    }
                }
            }
        }
        println!("interrupted: {interrupted:?}");
        assert!(interrupted.iter().all(|&times| times > 0), "{interrupted:?}");
    });
}

/// The Mac takes the folder out, and a link to a private one is in its place: made by the guest, say.
#[test]
fn a_link_in_the_place_of_a_folder_is_not_followed() {
    both_ways("folder-link", |dir, mut s| {
        let out = dir.join("out");
        fs::write(out.join("private"), "private").unwrap();
        let mut followed = 0;
        for step in ["opened", "inside", "asking", "asked", "ready"] {
            for request in 0..6 {
                println!("request {request}, there is a link at {step:?}");
                let _ = fs::remove_dir_all(dir.join("elsewhere"));
                let _ = fs::remove_file(dir.join("share/sub")).or_else(|_| fs::remove_dir_all(dir.join("share/sub")));
                fs::create_dir(dir.join("share/sub")).unwrap();
                fs::write(dir.join("share/sub/private"), "shared").unwrap();
                fs::write(dir.join("share/mine"), "mine").unwrap();
                let _ = fs::remove_file(dir.join("share/got"));
                s.reset();
                let sub = lookup(&mut s, ROOT, "sub").1;
                let file = lookup(&mut s, sub, "private").1;
                fs::File::open(&out)
                    .unwrap()
                    .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(LONG_AGO))
                    .unwrap();
                let (from, to, link) = (dir.join("share/sub"), dir.join("elsewhere"), dir.join("share/sub"));
                when(&mut s, step, move || {
                    fs::rename(&from, &to).unwrap();
                    symlink("../out", &link).unwrap();
                });
                match request {
                    0 => _ = unlink(&mut s, sub, "private"),
                    1 => _ = rename(&mut s, (sub, "private"), (ROOT, "got")),
                    2 => _ = rename(&mut s, (ROOT, "mine"), (sub, "private")),
                    3 => {
                        _ = ask(&mut s, 35, sub, &named(Bytes::default().u32(2 | 0o1000).u32(0o644).u64(0), "private"))
                    }
                    4 => _ = ask(&mut s, 9, sub, &named(Bytes::default().u32(0o755).u32(0), "made")),
                    _ => _ = open(&mut s, file, 2 | 0o1000),
                }
                s.meanwhile = None;
                followed += usize::from(dir.join("elsewhere").exists());
                assert_eq!(names(&out), ["private"]);
                assert_eq!(fs::read(out.join("private")).unwrap(), b"private");
                assert_eq!(fs::metadata(&out).unwrap().mtime(), LONG_AGO as i64, "nothing came or went");
                assert!(!fs::read(dir.join("share/got")).is_ok_and(|got| got == b"private"));
            }
        }
        assert!(followed > 10, "the link was there only {followed} times");
    });
}

/// The Mac does `act` when the next request has come to `at` for the `nth` time.
fn when_again(s: &mut Server, at: &'static str, nth: usize, act: impl Fn() + Send + 'static) {
    let come = AtomicUsize::new(0);
    s.meanwhile = Some(Box::new(move |reached| {
        if reached == at && come.fetch_add(1, SeqCst) + 1 == nth {
            act();
        }
    }));
}

/// Every look at where something is can be the last before the Mac takes the folder out and saves a new version there.
#[test]
fn what_the_mac_saves_in_a_folder_it_took_out_is_not_deleted_or_replaced() {
    both_ways("new-version", |dir, mut s| {
        for by_rename in [false, true] {
            let mut taken = 0;
            for nth in 1..=8 {
                let _ = fs::remove_dir_all(dir.join("out/sub"));
                fs::create_dir_all(dir.join("share/sub")).unwrap();
                fs::write(dir.join("share/sub/f"), "shared").unwrap();
                fs::write(dir.join("share/mine"), "mine").unwrap();
                s.reset();
                let sub = lookup(&mut s, ROOT, "sub").1;
                open_named(&mut s, sub, "f");
                let (from, to) = (dir.join("share/sub"), dir.join("out/sub"));
                when_again(&mut s, "opened", nth, move || {
                    fs::rename(&from, &to).unwrap();
                    fs::write(to.join("new"), "of the owner").unwrap();
                    fs::rename(to.join("new"), to.join("f")).unwrap();
                });
                let error =
                    if by_rename { rename(&mut s, (ROOT, "mine"), (sub, "f")) } else { unlink(&mut s, sub, "f") };
                s.meanwhile = None;
                if dir.join("out/sub").exists() {
                    taken += 1;
                    assert!(error < 0, "by a rename: {by_rename}, at look {nth}");
                    assert_eq!(fs::read(dir.join("out/sub/f")).unwrap(), b"of the owner");
                }
            }
            assert!(taken > 0 || s.one_call, "never taken out");
        }
    });
}

/// It could not be looked for, which does not say that it is outside.
#[test]
fn a_file_that_cannot_be_looked_for_once_is_not_lost() {
    both_ways("mode-0", |dir, mut s| {
        let sub = dir.join("share/sub");
        fs::write(sub.join("f"), "shared").unwrap();
        let node = lookup(&mut s, ROOT, "sub").1;
        let file = open_named(&mut s, node, "f");
        let mode = |mode: u32| fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).unwrap();
        mode(0);
        assert_eq!(read(&mut s, file), (-LINUX_ESTALE, Vec::new()));
        mode(0o755);
        assert_eq!(read(&mut s, file), (0, b"shared".to_vec()));
        assert_eq!(write(&mut s, file, 0, b"guest "), 0);
        // Where it was when it was deleted is not known then.
        mode(0);
        assert_eq!(read(&mut s, file).0, -LINUX_ESTALE);
        mode(0o755);
        fs::remove_file(sub.join("f")).unwrap();
        assert_eq!(read(&mut s, file), (-LINUX_ESTALE, Vec::new()));
    });
}

#[test]
fn times_set_by_the_name_are_the_guests_own_change() {
    both_ways("times-by-name", |dir, mut s| {
        let file = create(&mut s, "f");
        assert_eq!(write(&mut s, file, 0, b"shared"), 0);
        assert_eq!(set_mode_and_time(&mut s, file.0, 0o644, LONG_AGO), 0);
        fs::remove_file(dir.join("share/f")).unwrap();
        assert_eq!(read(&mut s, file), (0, b"shared".to_vec()));
    });
}

/// A program in the guest saves by putting a new file over the old one, and just then the folder leaves.
#[test]
fn a_save_that_is_finished_as_the_folder_leaves_is_kept() {
    both_ways("save-finished", |dir, mut s| {
        let out = dir.join("out/sub");
        // Within the folder, and from beside it.
        for beside in [false, true] {
            for old in [true, false] {
                let _ = fs::remove_dir_all(&out);
                fs::create_dir_all(dir.join("share/sub")).unwrap();
                if old {
                    fs::write(dir.join("share/sub/doc"), "old").unwrap();
                }
                let tmp = dir.join(if beside { "share/doc.tmp" } else { "share/sub/doc.tmp" });
                fs::write(&tmp, "saved").unwrap();
                s.reset();
                let sub = lookup(&mut s, ROOT, "sub").1;
                when(&mut s, "renamed", takes_out(dir));
                assert!(rename(&mut s, (if beside { ROOT } else { sub }, "doc.tmp"), (sub, "doc")) < 0);
                s.meanwhile = None;
                // Where nothing was replaced, a file from beside it goes back.
                if beside && !old {
                    untouched(dir, &[]);
                    assert_eq!(fs::read(&tmp).unwrap(), b"saved");
                    fs::remove_file(&tmp).unwrap();
                } else {
                    untouched(dir, &["doc"]);
                    assert_eq!(fs::read(out.join("doc")).unwrap(), b"saved");
                    assert!(!tmp.exists());
                }
            }
        }
        // What came from the folder that left may be the Mac's own by then: it goes back in any case.
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(dir.join("share/sub")).unwrap();
        fs::write(dir.join("share/sub/doc"), "from there").unwrap();
        fs::write(dir.join("share/doc"), "old").unwrap();
        s.reset();
        let sub = lookup(&mut s, ROOT, "sub").1;
        when(&mut s, "renamed", takes_out(dir));
        assert!(rename(&mut s, (sub, "doc"), (ROOT, "doc")) < 0);
        s.meanwhile = None;
        untouched(dir, &["doc"]);
        assert!(!dir.join("share/doc").exists());
    });
}

/// By the error it is known that the link was not gone through, and not only what is behind it refused afterwards.
#[test]
fn a_link_in_the_place_of_a_file_is_not_opened() {
    both_ways("file-link", |dir, mut s| {
        let (private, f) = (dir.join("out/private"), dir.join("share/f"));
        fs::write(&private, "private").unwrap();
        for request in 0..4 {
            let _ = fs::remove_file(&f);
            fs::write(&f, "shared").unwrap();
            let node = lookup(&mut s, ROOT, "f").1;
            fs::remove_file(&f).unwrap();
            symlink("../out/private", &f).unwrap();
            let error = match request {
                0 => open(&mut s, node, 0).0,
                1 => open(&mut s, node, 2 | 0o1000).0,
                2 => ask(&mut s, 35, ROOT, &named(Bytes::default().u32(0).u32(0o644).u64(0), "f")).0,
                _ => ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2 | 0o1000).u32(0o644).u64(0), "f")).0,
            };
            // Linux's ELOOP.
            assert_eq!(error, -40, "request {request}");
            assert_eq!(fs::read(&private).unwrap(), b"private");
        }
    });
}

/// macOS's way to what it keeps beside the contents of a file.
#[test]
fn a_files_fork_is_no_name() {
    both_ways("fork", |dir, mut s| {
        let file = create(&mut s, "f");
        let fork = "..namedfork";
        for parent in [ROOT, file.0] {
            assert_eq!(lookup(&mut s, parent, fork).0, -libc::EINVAL);
            assert_eq!(unlink(&mut s, parent, fork), -libc::EINVAL);
            assert_eq!(rename(&mut s, (ROOT, "f"), (parent, fork)), -libc::EINVAL);
            assert_eq!(rename(&mut s, (parent, fork), (ROOT, "g")), -libc::EINVAL);
            let new = named(Bytes::default().u32(2).u32(0o644).u64(0), fork);
            assert_eq!(ask(&mut s, 35, parent, &new).0, -libc::EINVAL);
            assert_eq!(ask(&mut s, 9, parent, &named(Bytes::default().u32(0o755).u32(0), fork)).0, -libc::EINVAL);
        }
        assert_eq!(names(&dir.join("share")), ["f", "sub"]);
    });
}

/// If the folder something is moved to or from is taken out as the guest asks, what the guest would replace is there.
#[test]
fn a_rename_that_is_refused_replaces_nothing() {
    both_ways("refused-rename", |dir, mut s| {
        fs::write(dir.join("share/kept"), "kept").unwrap();
        fs::write(dir.join("share/sub/f"), "shared").unwrap();
        let sub = lookup(&mut s, ROOT, "sub").1;
        when(&mut s, "opened", takes_out(dir));
        assert!(rename(&mut s, (sub, "private"), (ROOT, "kept")) < 0);
        assert_eq!(fs::read(dir.join("share/kept")).unwrap(), b"kept");
        untouched(dir, &["f"]);
    });
}

/// A file turns into a link to a private one between the look at it and the change.
#[test]
fn permissions_and_times_are_not_changed_through_a_link() {
    both_ways("chmod-link", |dir, mut s| {
        let file = create(&mut s, "f");
        let (private, f) = (dir.join("out/private"), dir.join("share/f"));
        fs::write(&private, "private").unwrap();
        fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
        let time = fs::metadata(&private).unwrap().mtime();
        when(&mut s, "asked", move || {
            fs::remove_file(&f).unwrap();
            symlink("../out/private", &f).unwrap();
        });
        set_mode_and_time(&mut s, file.0, 0o777, 5);
        assert!(fs::symlink_metadata(dir.join("share/f")).unwrap().is_symlink());
        let after = fs::metadata(&private).unwrap();
        assert_eq!((after.mode() & 0o777, after.mtime()), (0o600, time));
        // The folder on the way there turns into one.
        fs::write(dir.join("share/sub/private"), "shared").unwrap();
        let sub = lookup(&mut s, ROOT, "sub").1;
        let inner = lookup(&mut s, sub, "private").1;
        let (share, out): (PathBuf, PathBuf) = (dir.join("share"), dir.join("out"));
        when(&mut s, "asked", move || {
            fs::rename(share.join("sub"), out.join("sub")).unwrap();
            symlink("../out", share.join("sub")).unwrap();
        });
        set_mode_and_time(&mut s, inner, 0o777, 5);
        let after = fs::metadata(&private).unwrap();
        assert_eq!((after.mode() & 0o777, after.mtime()), (0o600, time));
    });
}

#[test]
fn a_file_put_in_place_of_another_is_not_emptied() {
    both_ways("truncate-replaced", |dir, mut s| {
        let file = create(&mut s, "f");
        fs::write(dir.join("share/new"), "another").unwrap();
        fs::rename(dir.join("share/new"), dir.join("share/f")).unwrap();
        assert_eq!(open(&mut s, file.0, 2 | 0o1000).0, -LINUX_ESTALE);
        assert_eq!(fs::read(dir.join("share/f")).unwrap(), b"another");
        // The one that is there now is.
        let now = lookup(&mut s, ROOT, "f").1;
        for flags in [0o1000, 1 | 0o1000, 2 | 0o1000] {
            fs::write(dir.join("share/f"), "another").unwrap();
            assert_eq!(open(&mut s, now, flags).0, 0);
            assert_eq!(fs::read(dir.join("share/f")).unwrap(), b"");
        }
    });
}

#[test]
fn a_way_that_is_too_long_is_refused() {
    both_ways("long", |_, mut s| {
        let name = "n".repeat(200);
        let mut at = ROOT;
        for depth in 1..=6 {
            let (error, made) = ask(&mut s, 9, at, &named(Bytes::default().u32(0o755).u32(0), &name));
            // Linux's ENAMETOOLONG, past 1023 bytes.
            assert_eq!(error, if depth < 6 { 0 } else { -36 }, "{depth} folders deep");
            if error == 0 {
                at = le64(&made, 0);
            }
        }
        assert_eq!(ask(&mut s, 27, at, &[0; 8]).0, 0);
    });
}

fn suspended(s: &Server) -> Vec<u8> {
    let mut w = Writer::default();
    s.save(&mut w).unwrap();
    w.0
}

#[test]
fn a_file_put_in_place_of_another_during_a_suspend_is_another() {
    both_ways("suspend-replaced", |dir, mut s| {
        let (kept, replaced) = (create(&mut s, "kept"), create(&mut s, "replaced"));
        let state = suspended(&s);
        fs::write(dir.join("share/new"), "another").unwrap();
        fs::rename(dir.join("share/new"), dir.join("share/replaced")).unwrap();
        fs::write(dir.join("share/kept"), "changed").unwrap();
        let mut after = share(dir);
        after.one_call = s.one_call;
        after.restore(&mut Reader::new(&state)).unwrap();
        assert_eq!(read(&mut after, kept), (0, b"changed".to_vec()));
        assert_ne!(read(&mut after, replaced).0, 0);
        assert_eq!(open(&mut after, replaced.0, 0).0, -LINUX_ESTALE);
        assert_ne!(lookup(&mut after, ROOT, "replaced").1, replaced.0);
        assert_eq!(fs::read(dir.join("share/replaced")).unwrap(), b"another");
        // In a copy of the folder every file is another by its number, and the same by its name.
        fs::remove_dir_all(dir.join("copy")).ok();
        fs::create_dir_all(dir.join("copy/share")).unwrap();
        fs::write(dir.join("copy/share/kept"), "copied").unwrap();
        let mut copy = share(&dir.join("copy"));
        copy.restore(&mut Reader::new(&state)).unwrap();
        assert_eq!(read(&mut copy, kept), (0, b"copied".to_vec()));
    });
}

/// As versions up to 1.5 wrote it: without the numbers of files.
#[test]
fn the_state_of_an_older_version_is_taken_by_the_names() {
    both_ways("suspend-old", |dir, mut s| {
        fs::write(dir.join("share/f"), "shared").unwrap();
        let mut w = Writer::default();
        // The next node and handle; one node: its number, parent, lookups, children, name, whether it was deleted, and
        // whether its contents are here; one handle: its number, a file, its node, the guest's flags.
        [3u64, 2].iter().for_each(|&v| w.u64(v));
        w.u32(1);
        [2u64, ROOT, 1, 0].iter().for_each(|&v| w.u64(v));
        w.bytes(b"f");
        w.bool(false);
        w.bool(false);
        w.u32(1);
        w.u64(1);
        w.u8(0);
        w.u64(2);
        w.u32(2);
        let mut r = Reader::new(&w.0);
        s.restore(&mut r).unwrap();
        r.finish().unwrap();
        assert_eq!(read(&mut s, (2, 1)), (0, b"shared".to_vec()));
        assert_eq!(lookup(&mut s, ROOT, "f"), (0, 2));
    });
}

/// What was added counts, also when macOS stops halfway. A limit on the length of files makes it do that; it is one of
/// the whole process, so this goes on in a process of its own.
#[test]
fn an_allocation_that_fails_halfway_counts_for_what_it_added() {
    const ALONE: &str = "NOTVM_SHARE_TEST_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let name = "virtiofs::sides::an_allocation_that_fails_halfway_counts_for_what_it_added";
        let mut alone = std::process::Command::new(std::env::current_exe().unwrap());
        let done = alone.args(["--exact", name, "--nocapture"]).env(ALONE, "1").output().unwrap();
        let said = String::from_utf8_lossy(&done.stdout);
        assert!(done.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&done.stderr));
        return;
    }
    let dir = scratch("halfway");
    let mut s = limited(&dir, Some(1 << 30), FILE_MAX);
    let file = create(&mut s, "f");
    let (first, most) = (1 << 19, (1 << 20) + 4096);
    assert_eq!(allocate(&mut s, file, 0, first), 0);
    // SAFETY: plain calls; the structure lives as long as they do.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &libc::rlimit { rlim_cur: most, rlim_max: most }), 0);
    }
    assert_eq!(allocate(&mut s, file, first, 1 << 20), -libc::EFBIG);
    assert_eq!(fs::metadata(dir.join("share/f")).unwrap().len(), most, "macOS stopped halfway");
    assert_eq!(s.used, most);
    fs::remove_dir_all(dir).unwrap();
}
