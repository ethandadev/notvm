//! Handles, the arrays C passes, errors, and the wall that keeps panics out of C.

use std::panic::{catch_unwind, AssertUnwindSafe};

use ash::vk::{self, Handle};
use notvm_vk::{Error, Id};

/// What the loader looks for at the start of a dispatchable object before it puts its own table
/// there.
const MAGIC: usize = 0x01CD_C0DE;

/// A dispatchable object: its handle is the address of one of these.
#[repr(C)]
pub struct Dispatch<T> {
    loader: usize,
    pub body: T,
}

/// A new dispatchable object, which [`unmake`] ends.
pub fn make<T>(body: T) -> *mut Dispatch<T> {
    Box::into_raw(Box::new(Dispatch { loader: MAGIC, body }))
}

/// # Safety
/// `object` came from [`make`] and is not used again.
pub unsafe fn unmake<T>(object: *mut Dispatch<T>) {
    // SAFETY: the caller's promise.
    drop(unsafe { Box::from_raw(object) });
}

/// The object of a dispatchable handle; `None` for the null handle.
///
/// # Safety
/// The handle is null or one of [`make`] for a `T` that lives as long as the result is used.
pub unsafe fn object<'a, T>(handle: impl Handle) -> Option<&'a T> {
    let object = handle.as_raw() as usize as *const Dispatch<T>;
    // SAFETY: the caller's promise.
    unsafe { object.as_ref() }.map(|object| &object.body)
}

/// The handle of a dispatchable object.
pub fn dispatchable<H: Handle, T>(object: *const Dispatch<T>) -> H {
    H::from_raw(object as usize as u64)
}

/// The id in a non-dispatchable handle. The null handle names nothing.
pub fn id<T>(handle: impl Handle) -> Id<T> {
    Id::from_bits(handle.as_raw())
}

/// The handle of an id.
pub fn handle<H: Handle, T>(id: Id<T>) -> H {
    H::from_raw(id.to_bits())
}

/// The `VkResult` of an error of the core.
pub fn code(error: Error) -> vk::Result {
    match error {
        Error::OutOfMemory => vk::Result::ERROR_OUT_OF_DEVICE_MEMORY,
        Error::OutOfPool => vk::Result::ERROR_OUT_OF_POOL_MEMORY,
        Error::Lost(_) => vk::Result::ERROR_DEVICE_LOST,
        Error::Unsupported(_) => vk::Result::ERROR_FEATURE_NOT_PRESENT,
        Error::Stale | Error::Range | Error::Invalid(_) | Error::Shader(_) => vk::Result::ERROR_UNKNOWN,
    }
}

/// What the driver does not offer.
pub const REFUSED: vk::Result = vk::Result::ERROR_FEATURE_NOT_PRESENT;
/// A handle that names nothing, or an argument that cannot be read.
pub const BAD: vk::Result = vk::Result::ERROR_UNKNOWN;

pub type VkResult<T = ()> = Result<T, vk::Result>;

/// The body of an entry point that answers with a `VkResult`.
pub fn result(body: impl FnOnce() -> VkResult) -> vk::Result {
    status(|| body().map(|()| vk::Result::SUCCESS))
}

/// The same for one with more than one good answer.
pub fn status(body: impl FnOnce() -> VkResult<vk::Result>) -> vk::Result {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(status) | Err(status)) => status,
        Err(_) => vk::Result::ERROR_UNKNOWN,
    }
}

/// The body of an entry point that answers nothing: what goes wrong in it is dropped.
pub fn quietly(body: impl FnOnce() -> Option<()>) {
    let _ = catch_unwind(AssertUnwindSafe(body));
}

/// The body of an entry point that answers with a value.
pub fn or<T>(fallback: T, body: impl FnOnce() -> Option<T>) -> T {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Some(value)) => value,
        _ => fallback,
    }
}

/// An array of C: empty when it has no elements, `None` when it has some and no address.
///
/// # Safety
/// `first` is null or good for `count` values for as long as the result is used.
pub unsafe fn array<'a, T>(first: *const T, count: u32) -> Option<&'a [T]> {
    match count {
        0 => Some(&[]),
        _ if first.is_null() || !first.is_aligned() => None,
        // SAFETY: the caller's promise.
        _ => Some(unsafe { std::slice::from_raw_parts(first, count as usize) }),
    }
}

/// The two-call way of Vulkan: asked without a place, the count; with one, as many as fit.
///
/// # Safety
/// `count` is null or good for a read and a write; `out` is null or good for `*count` values.
pub unsafe fn enumerate<T: Copy>(items: &[T], count: *mut u32, out: *mut T) -> vk::Result {
    // SAFETY: the caller's promise.
    unsafe { fill(items.len(), count, out, |i, place| place.write(items[i])) }
}

/// [`enumerate`] with a writer, for structures whose chains are kept.
///
/// # Safety
/// As [`enumerate`].
pub unsafe fn fill<T>(length: usize, count: *mut u32, out: *mut T, write: impl Fn(usize, *mut T)) -> vk::Result {
    // SAFETY: the caller's promise.
    let Some(count) = (unsafe { count.as_mut() }) else { return BAD };
    if out.is_null() {
        *count = length as u32;
        return vk::Result::SUCCESS;
    }
    let fits = length.min(*count as usize);
    for i in 0..fits {
        // SAFETY: inside the caller's `*count` values.
        write(i, unsafe { out.add(i) });
    }
    *count = fits as u32;
    if fits < length {
        vk::Result::INCOMPLETE
    } else {
        vk::Result::SUCCESS
    }
}

/// The structures of a chain, for reading. It ends after a while, so that a chain that bites its
/// tail is not walked for ever.
///
/// # Safety
/// `first` is null or the start of a chain of good structures.
pub unsafe fn chain(first: *const std::ffi::c_void) -> impl Iterator<Item = *const vk::BaseInStructure<'static>> {
    let mut next = first.cast::<vk::BaseInStructure<'static>>();
    std::iter::from_fn(move || {
        let this = next;
        // SAFETY: the caller's promise.
        next = unsafe { this.as_ref() }?.p_next;
        Some(this)
    })
    .take(256)
}

/// The structure of a chain that is a `T`, if there is one.
///
/// # Safety
/// As [`chain`], and the structure lives as long as the result is used.
pub unsafe fn find<'a, T: vk::TaggedStructure>(first: *const std::ffi::c_void) -> Option<&'a T> {
    // SAFETY: the caller's promise; a structure with this type number is a `T`.
    unsafe { chain(first).find(|one| (**one).s_type == T::STRUCTURE_TYPE).map(|one| &*one.cast::<T>()) }
}
