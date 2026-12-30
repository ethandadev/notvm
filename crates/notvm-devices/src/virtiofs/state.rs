//! Suspending a shared folder: which files the guest knows by which number, and which it has open. The files stay on
//! the Mac and are opened again; one that was renamed or removed there meanwhile is gone for the guest too. Files the
//! guest itself deleted and still has open exist nowhere else, so their contents go along. One that something else was
//! put in the place of is told by its number on the disk.

use super::server::{stat_open, Entry, Handle, Marks, Node, Server};
use crate::virtio::Persist;
use notvm_core::state::{damaged, Reader, Writer};
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;

/// Most that deleted files still open may hold between them.
const MOST_DELETED: u64 = 256 << 20;

/// Set in the first number, which counts what the guest has looked up and never gets near it, by a version that also
/// saves the numbers of the files. An older one's state is without them, and its files are taken by their names.
const NUMBERED: u64 = 1 << 63;

/// A file with no name, holding `contents`: what a deleted file that is still open is.
fn nameless(contents: &[u8]) -> std::io::Result<File> {
    let mut template = std::env::temp_dir().join("notvm-deleted-XXXXXX").into_os_string().into_encoded_bytes();
    template.push(0);
    // SAFETY: a writable C string ending in the X's that `mkstemp` replaces.
    let fd = unsafe { libc::mkstemp(template.as_mut_ptr().cast()) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: just opened, ours alone; the name is the one just made.
    let mut file = unsafe {
        libc::unlink(template.as_ptr().cast());
        <File as std::os::fd::FromRawFd>::from_raw_fd(fd)
    };
    file.write_all(contents)?;
    Ok(file)
}

impl Server {
    /// Whether the nodes that were saved fit together: each has a parent that is the folder or another of them, and
    /// counts exactly the nodes that name it, which is what takes it away when the last of them goes.
    fn check_nodes(&self) -> Result<(), String> {
        let mut counted: std::collections::HashMap<u64, u64> = std::collections::HashMap::new();
        for (&id, node) in &self.nodes {
            let known = node.parent == super::server::ROOT || self.nodes.contains_key(&node.parent);
            if id <= super::server::ROOT || id >= self.next_node || !known || node.parent == id {
                return Err(damaged());
            }
            *counted.entry(node.parent).or_default() += 1;
        }
        if self.nodes.iter().any(|(id, node)| node.children != counted.get(id).copied().unwrap_or(0)) {
            return Err(damaged());
        }
        Ok(())
    }
}

impl Persist for Server {
    fn save(&self, w: &mut Writer) -> Result<(), String> {
        w.u64(self.next_node | NUMBERED);
        w.u64(self.number());
        w.u64(self.next_handle);
        w.u32(self.nodes.len() as u32);
        let mut deleted = 0;
        for (&id, node) in &self.nodes {
            [id, node.parent, node.lookups, node.children].iter().for_each(|&v| w.u64(v));
            w.bytes(&node.name);
            w.bool(node.deleted);
            w.u64(node.file.map_or(0, |(_, number)| number));
            // One that the Mac moved out of the folder is not the guest's any more.
            let kept = node.kept.as_ref().filter(|file| self.still_shared(file, id).is_ok());
            w.bool(kept.is_some());
            if let Some(file) = kept {
                let length = file.metadata().map_err(|e| e.to_string())?.len();
                deleted += length;
                if deleted > MOST_DELETED {
                    return Err("close the large deleted files the guest has open in the shared folder".into());
                }
                let mut contents = vec![0; length as usize];
                // One opened for writing only cannot be read back, by us or by the guest through that handle.
                let _ = file.read_exact_at(&mut contents, 0);
                w.bytes(&contents);
            }
        }
        w.u32(self.handles.len() as u32);
        for (&id, handle) in &self.handles {
            w.u64(id);
            match handle {
                Handle::File(_, node, flags) => {
                    w.u8(0);
                    w.u64(*node);
                    w.u32(*flags);
                }
                Handle::Dir(entries) => {
                    w.u8(1);
                    w.u32(entries.len() as u32);
                    for e in entries {
                        w.bytes(&e.name);
                        w.u64(e.inode);
                        w.u8(e.kind);
                    }
                }
            }
        }
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.reset();
        let next = r.u64()?;
        let numbered = next & NUMBERED != 0;
        // In a copy of the folder, or on another disk, the numbers are others.
        let same_folder = numbered && r.u64()? == self.number();
        (self.next_node, self.next_handle) = (next & !NUMBERED, r.u64()?);
        for _ in 0..r.u32()? {
            let (id, parent, lookups, children) = (r.u64()?, r.u64()?, r.u64()?, r.u64()?);
            let name = r.bytes()?.to_vec();
            if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
                return Err(damaged());
            }
            let deleted = r.bool()?;
            let number = if numbered { r.u64()? } else { 0 };
            let kept = if r.bool()? { Some(nameless(r.bytes()?).map_err(|e| e.to_string())?) } else { None };
            let marks = kept.as_ref().and_then(|file| stat_open(file).ok()).map(|s| Marks::own(&s)).unwrap_or_default();
            if !deleted {
                self.names.insert((parent, name.clone()), id);
            }
            self.nodes.insert(id, Node { parent, name, lookups, children, deleted, kept, file: None, marks });
            if !deleted && same_folder {
                self.set_file(id, self.numbered(number));
            }
        }
        self.check_nodes()?;
        let handles = r.u32()?;
        if handles as usize > super::server::MAX_HANDLES {
            return Err(damaged());
        }
        for _ in 0..handles {
            let id = r.u64()?;
            let handle = match r.u8()? {
                0 => {
                    let (node, flags) = (r.u64()?, r.u32()?);
                    // Not to be emptied a second time.
                    match self.open(node, flags & !super::server::L_TRUNC) {
                        Ok(file) => {
                            self.identify(node, &file);
                            Some(Handle::File(file, node, flags))
                        }
                        Err(_) => None,
                    }
                }
                1 => {
                    let entries = (0..r.u32()?)
                        .map(|_| Ok(Entry { name: r.bytes()?.to_vec(), inode: r.u64()?, kind: r.u8()? }))
                        .collect::<Result<_, String>>()?;
                    Some(Handle::Dir(entries))
                }
                _ => return Err(damaged()),
            };
            self.handles.extend(handle.map(|h| (id, h)));
        }
        Ok(())
    }
}
