//! How much of the Mac's memory a machine really takes.
//!
//! macOS counts each page of the guest's memory once for the virtual machine, when the guest has used it, and once
//! more for this process, when the monitor has used it itself (what is read from a disk is written there by the
//! monitor). It is one page of the Mac all the same, but the process's footprint, which Activity Monitor shows, can
//! come to twice the guest's memory. The pages counted twice are found here; nothing is estimated from the guest's
//! size, so memory that is lost for real still shows.
use crate::mem::GuestRam;
use std::ffi::{c_char, c_int, c_void};
use std::ops::Range;
use std::sync::Mutex;
use std::time::{Duration, Instant};

type KernReturn = c_int;

/// `vm_region_submap_info_64`, as the kernel's 21 numbers of 32 bits.
type Region = [u32; 21];
const RESIDENT: usize = 6;
const SWAPPED: usize = 8;
const DIRTIED: usize = 9;

/// `TASK_VM_INFO`, as far as it is read here.
const TASK_VM_INFO: u32 = 22;
type Task = [u64; 19];
const INTERNAL: usize = 6;
const COMPRESSED: usize = 15;
const FOOTPRINT: usize = 18;

extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_region_recurse(
        task: u32,
        address: *mut u64,
        size: *mut u64,
        depth: *mut u32,
        info: *mut u32,
        count: *mut u32,
    ) -> KernReturn;
    fn task_info(task: u32, flavor: u32, info: *mut u32, count: *mut u32) -> KernReturn;
    fn sysctlbyname(name: *const c_char, old: *mut c_void, len: *mut usize, new: *const c_void, size: usize) -> c_int;
}

/// What a machine takes, in bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taken {
    /// Of the Mac's memory, compressed or not: each page once.
    pub memory: u64,
    /// What macOS counts for the process beyond that.
    pub twice: u64,
}

/// How long an answer stands, at least. Looking takes some milliseconds for each GB of the guest's memory, and is to
/// take no more than one part in [`SHARE`] of a processor's time.
const FRESH: Duration = Duration::from_secs(3);
const SHARE: u32 = 100;

/// What the machine with this memory takes now, or did a moment ago (see [`FRESH`]). None if macOS does not say. Not for a
/// processor's thread.
pub fn taken(ram: &GuestRam) -> Option<Taken> {
    // One look at a time: how the regions are counted is a setting of the whole process.
    static LAST: Mutex<Option<(Instant, Duration, Taken)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, taken)) = last.filter(|(at, stands, _)| at.elapsed() < *stands) {
        return Some(taken);
    }
    let began = Instant::now();
    let start = ram.host_ptr() as u64;
    let taken = look(start..start + ram.size as u64)?;
    *last = Some((Instant::now(), FRESH.max(began.elapsed() * SHARE), taken));
    Some(taken)
}

fn look(guest: Range<u64>) -> Option<Taken> {
    // SAFETY: always succeeds.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    // All that exist, whoever used them.
    let exist = pages(guest.clone(), |region| region[RESIDENT] as u64 + region[SWAPPED] as u64)?;
    let (own, all) = {
        let _own = OwnOnly::new()?;
        let used = |region: &Region| region[DIRTIED] as u64 + region[SWAPPED] as u64;
        let own = pages(guest.clone(), used)?;
        (own, pages(0..guest.start, used)? + own + pages(guest.end..u64::MAX, used)?)
    };
    let task = task()?;
    let twice = twice(exist * page, own * page, all * page, task[INTERNAL] + task[COMPRESSED]);
    Some(Taken { memory: task[FOOTPRINT].saturating_sub(twice), twice })
}

/// How much of the guest's memory is counted twice, of which `exist` is there, `own` is counted for this process's own
/// map and `all` is all that is counted for that map; `counted` is that together with what is counted for the guest.
/// What the guest never touched, as after a resume, is counted once.
fn twice(exist: u64, own: u64, all: u64, counted: u64) -> u64 {
    let guests = counted.saturating_sub(all).min(exist);
    (own + guests).saturating_sub(exist).min(own).min(guests)
}

/// While it lives, the regions of this process are counted as its footprint is, by what is in its own map. Otherwise
/// they are counted by what memory there is behind them, which the guest may have been alone in using.
struct OwnOnly;

impl OwnOnly {
    fn new() -> Option<OwnOnly> {
        OwnOnly::set(1).then_some(OwnOnly)
    }

    fn set(on: c_int) -> bool {
        // SAFETY: the setting is an int, and is of this process only.
        unsafe {
            let (new, size) = ((&raw const on).cast(), std::mem::size_of_val(&on));
            sysctlbyname(c"vm.self_region_footprint".as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), new, size)
                == 0
        }
    }
}

impl Drop for OwnOnly {
    fn drop(&mut self) {
        OwnOnly::set(0);
    }
}

/// The sum of `count` over the regions of this process that begin in `range`.
///
/// A page that is touched for the first time waits while the kernel counts the region it is in. The kernel makes memory
/// in regions of at most 128 MB, so that is short whatever the guest's size: measured, half a millisecond at most, and
/// on the efficiency cores no longer than touches wait there anyway.
fn pages(range: Range<u64>, count: impl Fn(&Region) -> u64) -> Option<u64> {
    let (mut at, mut sum) = (range.start, 0);
    while at < range.end {
        let (mut size, mut depth, mut region, mut numbers) = (0, 0, Region::default(), Region::default().len() as u32);
        // SAFETY: fills in `region`, whose length it is told.
        let found = unsafe {
            mach_vm_region_recurse(mach_task_self_, &mut at, &mut size, &mut depth, region.as_mut_ptr(), &mut numbers)
        };
        // KERN_INVALID_ADDRESS: there is nothing further up.
        match found {
            0 if at < range.end => sum += count(&region),
            0 | 1 => break,
            _ => return None,
        }
        at = at.checked_add(size)?;
    }
    Some(sum)
}

fn task() -> Option<Task> {
    let mut task = Task::default();
    let mut numbers = (std::mem::size_of::<Task>() / 4) as u32;
    // SAFETY: fills in as many numbers of 32 bits as there is room for, and says how many.
    let done = unsafe { task_info(mach_task_self_, TASK_VM_INFO, task.as_mut_ptr().cast(), &mut numbers) };
    (done == 0 && numbers as usize * 4 == std::mem::size_of::<Task>()).then_some(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    #[test]
    fn a_page_is_taken_off_only_if_it_is_counted_twice() {
        // At rest: the guest has used 540 MB, 160 of them the monitor too, which has 10 MB of its own besides.
        assert_eq!(twice(540 * MB, 160 * MB, 170 * MB, 710 * MB), 160 * MB);
        // After a resume: the monitor wrote all of it, and the guest has used 200 MB of that so far.
        assert_eq!(twice(2048 * MB, 2048 * MB, 2058 * MB, 2258 * MB), 200 * MB);
        // Nothing in common.
        assert_eq!(twice(300 * MB, 100 * MB, 110 * MB, 310 * MB), 0);
        // Memory the monitor loses is in its own map, and changes nothing here: it stays in what is shown.
        assert_eq!(twice(540 * MB, 160 * MB, 5170 * MB, 5710 * MB), 160 * MB);
        // Numbers that were taken a moment apart and do not fit.
        assert_eq!(twice(100 * MB, 200 * MB, 100 * MB, 50 * MB), 0);
    }

    #[test]
    fn what_only_this_process_used_is_counted_once() {
        let ram = GuestRam::new(0x4000_0000, 64 * MB as usize);
        let (start, end) = (ram.host_ptr() as u64, ram.host_ptr() as u64 + 64 * MB);
        for at in (0..16 * MB).step_by(4096) {
            ram.write(ram.base + at, &[1]);
        }
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
        let exist = pages(start..end, |region| region[RESIDENT] as u64 + region[SWAPPED] as u64);
        assert_eq!(exist, Some(16 * MB / page));
        let taken = look(start..end).unwrap();
        // No virtual machine uses it. Other tests may allocate and free in between.
        assert!(taken.twice < 4 * MB, "{taken:?}");
        assert!(taken.memory > 16 * MB, "{taken:?}");
    }
}
