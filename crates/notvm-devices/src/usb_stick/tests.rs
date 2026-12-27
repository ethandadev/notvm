use super::*;
use std::process::Command;

/// A folder of files to make sticks of, taken away afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("notvm-stick-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self, path: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[3] ^ seed).collect()
}

/// A tree with long names, short ones, empty files, an empty folder, many files in one folder and a file of
/// several clusters.
fn tree(scratch: &Scratch) -> PathBuf {
    let root = scratch.0.join("Dropped folder");
    scratch.file("Dropped folder/README.TXT", b"short name\n");
    scratch.file("Dropped folder/Holiday photos.jpeg", &pattern(300_000, 1));
    scratch.file("Dropped folder/empty", b"");
    scratch.file("Dropped folder/日本語のファイル名.txt", "こんにちは".as_bytes());
    scratch.file(
        "Dropped folder/deeper/still deeper/a name that is rather longer than thirteen characters.bin",
        &pattern(70_001, 2),
    );
    fs::create_dir_all(root.join("empty folder")).unwrap();
    for i in 0..300 {
        scratch.file(&format!("Dropped folder/many/file number {i}.txt"), format!("{i}\n").as_bytes());
    }
    scratch.file("Dropped folder/.DS_Store", b"left out");
    std::os::unix::fs::symlink("README.TXT", root.join("link to readme")).unwrap();
    std::os::unix::fs::symlink("deeper", root.join("link to a folder")).unwrap();
    std::os::unix::fs::symlink("nowhere", root.join("link to nothing")).unwrap();
    root
}

#[test]
fn a_tree_is_gathered_with_links_inside_followed() {
    let scratch = Scratch::new("gather");
    let root = tree(&scratch);
    let loose = scratch.file("loose.txt", b"loose");
    let contents = gather(&[root.clone(), loose], Limits::default()).unwrap();
    assert_eq!(contents.top.len(), 2);
    // The folders, the files and the link to a file; the link to a folder and the one to nothing are left out.
    assert_eq!(contents.entries, 5 + 5 + 300 + 1 + 1);
    assert_eq!(contents.left_out.len(), 2);
    assert_eq!(contents.format(), Format::Fat32);
    let Node::Folder { children, .. } = &contents.top[0] else { panic!() };
    assert!(children.iter().all(|c| c.name() != ".DS_Store"));
    assert!(children.iter().any(|c| matches!(c, Node::File { name, size: 11, .. } if name == "link to readme")));
}

#[test]
fn a_link_out_of_what_was_given_is_refused() {
    let scratch = Scratch::new("escape");
    let secret = scratch.file("secret", b"not given");
    let given = scratch.0.join("given");
    fs::create_dir_all(&given).unwrap();
    std::os::unix::fs::symlink(&secret, given.join("sneaky")).unwrap();
    let why = gather(std::slice::from_ref(&given), Limits::default()).unwrap_err();
    assert!(why.contains("outside what was given"), "{why}");
    // Given as well, the file is the user's to give, but the link is still out of its own folder.
    assert!(gather(&[given, secret], Limits::default()).is_err());
}

#[test]
fn limits_and_names_are_kept_to() {
    let scratch = Scratch::new("limits");
    let a = scratch.file("a", &[0; 1000]);
    let b = scratch.file("b", &[0; 1000]);
    assert!(gather(&[a.clone(), b.clone()], Limits { bytes: 1500, entries: 10 }).unwrap_err().contains("GiB"));
    assert!(gather(&[a.clone(), b.clone()], Limits { bytes: 1 << 20, entries: 1 }).is_err());
    assert!(gather(&[a.clone(), b], Limits { bytes: 1 << 20, entries: 2 }).is_ok());
    let colon = scratch.file("odd:name", b"x");
    assert!(gather(&[colon], Limits::default()).unwrap_err().contains("cannot hold"));
    let dotted = scratch.file("dotted.", b"x");
    assert!(gather(&[dotted], Limits::default()).is_err());
    let other = scratch.0.join("other");
    fs::create_dir_all(&other).unwrap();
    let upper = scratch.file("other/A", b"x");
    // A case-sensitive volume could hold both; the stick cannot. Made apart, as this Mac's may not tell them apart.
    assert!(gather(&[a, upper], Limits::default()).unwrap_err().contains("twice"));
    assert!(gather(&[], Limits::default()).is_err());
}

#[test]
fn a_file_that_cannot_be_read_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("unreadable");
    let file = scratch.0.join("locked.txt");
    fs::write(&file, "x").unwrap();
    let contents = gather(std::slice::from_ref(&file), Limits::default()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it all the same, and then there is nothing to see.
    if File::open(&file).is_err() {
        let why = write(&contents, &scratch.0.join("stick.img"), Format::Fat32, "NOTVM", 0).unwrap_err();
        assert!(why.to_string().contains("locked.txt"), "{why}");
        assert!(!scratch.0.join("stick.img").exists());
    }
}

#[test]
fn a_pipe_that_took_a_files_place_is_not_waited_for() {
    let scratch = Scratch::new("pipe");
    let file = scratch.file("was a file", b"x");
    let contents = gather(std::slice::from_ref(&file), Limits::default()).unwrap();
    fs::remove_file(&file).unwrap();
    assert!(Command::new("/usr/bin/mkfifo").arg(&file).status().unwrap().success());
    // One found while gathering is left out.
    assert_eq!(gather(std::slice::from_ref(&scratch.0), Limits::default()).unwrap().left_out.len(), 1);
    let image = scratch.0.join("stick.img");
    let (told, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || told.send(write(&contents, &image, Format::Fat32, "NOTVM", 0)));
    let why = said.recv_timeout(std::time::Duration::from_secs(20)).expect("waited for the pipe").unwrap_err();
    assert!(why.to_string().contains("no longer a file"), "{why}");
}

#[test]
fn a_big_file_needs_exfat() {
    let scratch = Scratch::new("big");
    let big = scratch.0.join("big.bin");
    // Sparse: it takes no room.
    File::create(&big).unwrap().set_len(FAT32_MOST_FILE + 1).unwrap();
    assert_eq!(gather(std::slice::from_ref(&big), Limits::default()).unwrap().format(), Format::ExFat);
    File::create(&big).unwrap().set_len(FAT32_MOST_FILE).unwrap();
    assert_eq!(gather(&[big], Limits::default()).unwrap().format(), Format::Fat32);
}

#[test]
fn times_are_as_fat_keeps_them() {
    let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_001_230);
    // 2023-11-14 22:13:21.23 UTC.
    let (date, time, hundredths) = dos_time(at, true);
    assert_eq!(date, (2023 - 1980) << 9 | 11 << 5 | 14);
    assert_eq!(time, 22 << 11 | 13 << 5 | 10);
    assert_eq!(hundredths, 123);
    assert_eq!(dos_time(SystemTime::UNIX_EPOCH, true), (1 << 5 | 1, 0, 0));
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// A file from a FAT32 image, found by its long name in the root folder, by a reader of its own.
fn fat32_file(image: &[u8], wanted: &str) -> Vec<u8> {
    let per_cluster = image[13] as usize;
    let cluster = per_cluster * 512;
    let reserved = u16_at(image, 14) as usize;
    let fat_sectors = u32_at(image, 36) as usize;
    let heap = (reserved + 2 * fat_sectors) * 512;
    let fat = |c: usize| u32_at(image, reserved * 512 + 4 * c) as usize;
    let read_chain = |mut c: usize| {
        let mut out = Vec::new();
        while (2..0x0fff_fff8).contains(&c) {
            out.extend_from_slice(&image[heap + (c - 2) * cluster..heap + (c - 1) * cluster]);
            c = fat(c);
        }
        out
    };
    let root = read_chain(u32_at(image, 44) as usize);
    let mut long = Vec::new();
    for e in root.chunks(32) {
        if e[0] == 0 {
            break;
        }
        if e[11] == 0x0f {
            let mut part: Vec<u16> =
                [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().map(|&o| u16_at(e, o)).collect();
            part.retain(|&u| u != 0 && u != 0xffff);
            part.extend(long);
            long = part;
            continue;
        }
        if String::from_utf16(&long).unwrap() == wanted {
            let first = (u16_at(e, 20) as usize) << 16 | u16_at(e, 26) as usize;
            let mut bytes = read_chain(first);
            bytes.truncate(u32_at(e, 28) as usize);
            return bytes;
        }
        long.clear();
    }
    panic!("{wanted} is not in the root folder");
}

/// The same, from an exFAT image.
fn exfat_file(image: &[u8], wanted: &str) -> Vec<u8> {
    let heap = u32_at(image, 88) as usize * 512;
    let cluster = 512usize << image[109];
    let fat = |c: usize| u32_at(image, u32_at(image, 80) as usize * 512 + 4 * c) as usize;
    let read_chain = |mut c: usize| {
        let mut out = Vec::new();
        while (2..0xffff_fff8).contains(&c) {
            out.extend_from_slice(&image[heap + (c - 2) * cluster..heap + (c - 1) * cluster]);
            c = fat(c);
        }
        out
    };
    let root = read_chain(u32_at(image, 96) as usize);
    let entries: Vec<&[u8]> = root.chunks(32).collect();
    for (i, e) in entries.iter().enumerate() {
        if e[0] != 0x85 {
            continue;
        }
        let count = e[1] as usize;
        let set = entries[i..=i + count].concat();
        assert_eq!(u16_at(&set, 2), checksum16(&set, &[2, 3]), "the set's checksum");
        let stream = &set[32..64];
        let length = stream[3] as usize;
        let units: Vec<u16> = set[64..]
            .chunks(32)
            .flat_map(|e| e[2..].chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])))
            .take(length)
            .collect();
        if String::from_utf16(&units).unwrap() == wanted {
            let mut bytes = read_chain(u32_at(stream, 20) as usize);
            bytes.truncate(u64::from_le_bytes(stream[24..32].try_into().unwrap()) as usize);
            return bytes;
        }
    }
    panic!("{wanted} is not in the root folder");
}

fn checksum16(bytes: &[u8], skip: &[usize]) -> u16 {
    bytes
        .iter()
        .enumerate()
        .filter(|(i, _)| !skip.contains(i))
        .fold(0u16, |c, (_, &b)| c.rotate_right(1).wrapping_add(b.into()))
}

fn made(name: &str, format: Format, spare: u64) -> (Scratch, PathBuf) {
    made_with(name, format, spare, |_| None)
}

fn made_with(name: &str, format: Format, spare: u64, more: impl Fn(&Scratch) -> Option<PathBuf>) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(name);
    let root = tree(&scratch);
    let photo = scratch.file("Photo of the cat.heic", &pattern(123_457, 3));
    let paths: Vec<PathBuf> = [root, photo].into_iter().chain(more(&scratch)).collect();
    let contents = gather(&paths, Limits::default()).unwrap();
    let image = scratch.0.join("stick.img");
    write(&contents, &image, format, "NOTVM", spare).unwrap();
    assert!(write(&contents, &image, format, "NOTVM", spare).is_err(), "an image is never written over");
    (scratch, image)
}

#[test]
fn a_fat32_stick_holds_the_files() {
    let (_scratch, image) = made("fat32", Format::Fat32, 0);
    let bytes = fs::read(&image).unwrap();
    assert_eq!(&bytes[82..90], b"FAT32   ");
    assert_eq!(fat32_file(&bytes, "Photo of the cat.heic"), pattern(123_457, 3));
    // Clusters enough to be FAT32 at all.
    let clusters = (u32_at(&bytes, 32) as usize - 32 - 2 * u32_at(&bytes, 36) as usize) / bytes[13] as usize;
    assert!(clusters >= 65_525);
}

#[test]
fn an_exfat_stick_holds_the_files_and_its_checksums_add_up() {
    let (_scratch, image) = made("exfat", Format::ExFat, 1 << 20);
    let bytes = fs::read(&image).unwrap();
    assert_eq!(&bytes[3..11], b"EXFAT   ");
    assert_eq!(exfat_file(&bytes, "Photo of the cat.heic"), pattern(123_457, 3));
    let sum = bytes[..11 * 512]
        .iter()
        .enumerate()
        .filter(|(i, _)| ![106, 107, 112].contains(i))
        .fold(0u32, |c, (_, &b)| c.rotate_right(1).wrapping_add(b.into()));
    assert!(bytes[11 * 512..12 * 512].chunks(4).all(|w| u32_at(w, 0) == sum));
    assert_eq!(bytes[..12 * 512], bytes[12 * 512..24 * 512], "the backup boot region");
}

/// macOS's own check of a FAT32 file system, which reads an image file as it is.
#[test]
fn fsck_msdos_finds_nothing_wrong() {
    let fsck = Path::new("/sbin/fsck_msdos");
    if !fsck.exists() {
        return;
    }
    for spare in [0, 64 << 20] {
        let (_scratch, image) = made(&format!("fsck-fat32-{spare}"), Format::Fat32, spare);
        let out = Command::new(fsck).arg("-n").arg(&image).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
        assert!(!said.contains("FIX") && !said.contains("CORRECT"), "{said}");
    }
}

/// macOS's own check of an exFAT file system, which needs a disk: the image is attached read-only, unmounted, and
/// detached afterwards. Not run by default, as it makes a disk appear: `cargo test -p notvm-devices fsck_exfat --
/// --ignored`.
#[test]
#[ignore]
fn fsck_exfat_finds_nothing_wrong() {
    // A file past what FAT32 holds, sparse on the Mac and on the stick, with a little written at its end.
    let big_file = |scratch: &Scratch| {
        let path = scratch.0.join("big.bin");
        let file = File::create(&path).unwrap();
        // Its full length first: see `image::reach`.
        file.set_len(FAT32_MOST_FILE + 1007).unwrap();
        file.write_all_at(b"the end", FAT32_MOST_FILE + 1000).unwrap();
        Some(path)
    };
    for (name, format, spare, big) in [
        ("fsck-exfat", Format::ExFat, 0, false),
        ("fsck-exfat-spare", Format::ExFat, 300 << 20, false),
        ("fsck-exfat-big", Format::ExFat, 0, true),
        ("fsck-fat32-disk", Format::Fat32, 0, false),
    ] {
        let (_scratch, image) = made_with(name, format, spare, |s| if big { big_file(s) } else { None });
        let attached = Command::new("/usr/bin/hdiutil")
            .args(["attach", "-readonly", "-nomount", "-imagekey", "diskimage-class=CRawDiskImage"])
            .arg(&image)
            .output()
            .unwrap();
        assert!(attached.status.success(), "{}", String::from_utf8_lossy(&attached.stderr));
        let disk = String::from_utf8_lossy(&attached.stdout).split_whitespace().next().unwrap().to_string();
        let tool = if format == Format::ExFat { "/sbin/fsck_exfat" } else { "/sbin/fsck_msdos" };
        let out = Command::new(tool).arg("-n").arg(&disk).output().unwrap();
        let _ = Command::new("/usr/bin/hdiutil").args(["detach", &disk]).output();
        let said = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        eprintln!("{name}: {said}");
        assert!(out.status.success(), "{name}: {said}");
        assert!(format == Format::Fat32 || said.contains("appears to be OK"), "{name}: {said}");
    }
}
