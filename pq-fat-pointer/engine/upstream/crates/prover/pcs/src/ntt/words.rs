//! A page-aligned owned buffer of words for a kept codeword.
//!
//! A codeword of gigabytes is read back by a GPU hasher where one exists. The GPU shares the
//! memory without a copy only from a page-aligned base with a page-multiple length, which a
//! `Vec` does not promise, so a codeword owns its allocation with that layout and registers
//! it with the hasher. Without a GPU this is an ordinary allocation.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::mem::MaybeUninit;
use std::ops::{Deref, DerefMut};

use primitives::field::F64;

/// Apple silicon's page; a multiple of every other target's page.
const PAGE: usize = 16384;

/// `len` words, page aligned, freed with the buffer. An empty one owns nothing.
pub struct Words {
    ptr: *mut F64,
    len: usize,
}

impl Default for Words {
    fn default() -> Self {
        Self {
            ptr: std::ptr::NonNull::dangling().as_ptr(),
            len: 0,
        }
    }
}

// SAFETY: the buffer is uniquely owned plain memory, like a `Vec<F64>`.
unsafe impl Send for Words {}
unsafe impl Sync for Words {}

impl Words {
    fn layout(len: usize) -> Layout {
        let bytes = (len * size_of::<F64>()).next_multiple_of(PAGE).max(PAGE);
        Layout::from_size_align(bytes, PAGE).expect("a page-aligned layout")
    }

    /// CPU scratch that can double as a committed stack. Asking the allocator
    /// for zeros lets it hand out untouched demand-zero pages on a cold run.
    pub fn zeroed(len: usize) -> Self {
        if len == 0 {
            return Self::default();
        }
        Layout::array::<F64>(len).expect("valid word count");
        let layout = Self::layout(len);
        // SAFETY: the nonempty layout covers every word and zero is a valid F64.
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) }.cast::<F64>();
        if ptr.is_null() {
            handle_alloc_error(layout);
        }
        Self { ptr, len }
    }

    /// `len` words written by `fill`.
    ///
    /// # Safety
    ///
    /// `fill` writes every element.
    pub unsafe fn filled(len: usize, fill: impl FnOnce(&mut [MaybeUninit<F64>])) -> Self {
        // SAFETY: forwarded.
        unsafe { Self::try_filled(len, |data| Ok::<(), ()>(fill(data))) }.expect("an infallible fill")
    }

    /// `len` words written by `fill`, or `fill`'s error, in which case the allocation is freed unread.
    ///
    /// # Safety
    ///
    /// `fill` writes every element when it returns `Ok`.
    pub unsafe fn try_filled<E>(
        len: usize,
        fill: impl FnOnce(&mut [MaybeUninit<F64>]) -> Result<(), E>,
    ) -> Result<Self, E> {
        // SAFETY: forwarded.
        unsafe { Self::try_filled_with(len, true, fill) }
    }

    /// [`Self::try_filled`], shared with the GPU only when `shared`. Memory the GPU never
    /// reads skips the registration, which costs the driver a mapping of every page.
    ///
    /// # Safety
    ///
    /// `fill` writes every element when it returns `Ok`.
    pub unsafe fn try_filled_with<E>(
        len: usize,
        shared: bool,
        fill: impl FnOnce(&mut [MaybeUninit<F64>]) -> Result<(), E>,
    ) -> Result<Self, E> {
        if len == 0 {
            fill(&mut [])?;
            return Ok(Self::default());
        }
        let layout = Self::layout(len);
        // SAFETY: the layout has a nonzero size.
        let ptr = unsafe { alloc(layout) }.cast::<F64>();
        if ptr.is_null() {
            handle_alloc_error(layout);
        }
        if shared {
            crosslink_metal::register(ptr.cast(), layout.size());
        }
        // SAFETY: the allocation holds `len` words, which `fill` initializes by its contract.
        let result = unsafe { fill(std::slice::from_raw_parts_mut(ptr.cast::<MaybeUninit<F64>>(), len)) };
        if let Err(e) = result {
            crosslink_metal::release(ptr.cast());
            // SAFETY: allocated above with this layout and not yet handed out.
            unsafe { dealloc(ptr.cast(), layout) };
            return Err(e);
        }
        Ok(Self { ptr, len })
    }

    /// A copy of `words`.
    pub fn copy_of(words: &[F64]) -> Self {
        // SAFETY: the copy writes every element.
        unsafe {
            Self::filled(words.len(), |out| {
                out.write_copy_of_slice(words);
            })
        }
    }
}

impl Drop for Words {
    fn drop(&mut self) {
        if self.len == 0 {
            return;
        }
        let layout = Self::layout(self.len);
        crosslink_metal::release(self.ptr.cast());
        // SAFETY: allocated in `try_filled` with this layout.
        unsafe { dealloc(self.ptr.cast(), layout) };
    }
}

/// A copy of the vector's words, page aligned.
impl From<Vec<F64>> for Words {
    fn from(v: Vec<F64>) -> Self {
        Self::copy_of(&v)
    }
}

impl Deref for Words {
    type Target = [F64];
    fn deref(&self) -> &[F64] {
        // SAFETY: `len` initialized words from `filled`.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl DerefMut for Words {
    fn deref_mut(&mut self) -> &mut [F64] {
        // SAFETY: as in `deref`, and uniquely owned.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl std::fmt::Debug for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl PartialEq<[F64]> for Words {
    fn eq(&self, other: &[F64]) -> bool {
        **self == *other
    }
}

impl PartialEq<&[F64]> for Words {
    fn eq(&self, other: &&[F64]) -> bool {
        **self == **other
    }
}

impl PartialEq<Vec<F64>> for Words {
    fn eq(&self, other: &Vec<F64>) -> bool {
        **self == other[..]
    }
}
