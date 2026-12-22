//! metal 0.33 constructs a non-null Buffer directly from a nullable Objective-C
//! result. Check the raw result before creating the owning Rust object.
#![allow(unexpected_cfgs)] // objc 0.2 macros check their cargo-clippy feature
use metal::foreign_types::ForeignType;
use metal::objc::{msg_send, sel, sel_impl};
use metal::{
    Buffer, CommandBufferRef, DeviceRef, MTLBuffer, MTLCommandBufferStatus, MTLResourceOptions,
};
use std::ffi::c_void;
use std::ptr::NonNull;

unsafe fn owned(raw: *mut MTLBuffer, options: MTLResourceOptions) -> Option<Buffer> {
    // SAFETY: callers pass a +1 result of a newBuffer... selector.
    let buffer = unsafe { Buffer::from_ptr(NonNull::new(raw)?.as_ptr()) };
    if options == MTLResourceOptions::StorageModeShared && buffer.contents().is_null() {
        return None;
    }
    Some(buffer)
}

pub(super) fn allocate(
    device: &DeviceRef,
    len: u64,
    options: MTLResourceOptions,
) -> Option<Buffer> {
    unsafe {
        owned(
            msg_send![device, newBufferWithLength:len options:options],
            options,
        )
    }
}

// The source must be readable for len bytes during the call.
pub(super) unsafe fn copy(
    device: &DeviceRef,
    bytes: *const c_void,
    len: u64,
    options: MTLResourceOptions,
) -> Option<Buffer> {
    unsafe {
        owned(
            msg_send![device, newBufferWithBytes:bytes length:len options:options],
            options,
        )
    }
}

// Caller owns the pages until all uses finish and the registration is released.
pub(super) unsafe fn register(
    device: &DeviceRef,
    bytes: *const c_void,
    len: u64,
) -> Option<Buffer> {
    let options = MTLResourceOptions::StorageModeShared;
    let none = std::ptr::null::<c_void>();
    unsafe {
        owned(
            msg_send![device, newBufferWithBytesNoCopy:bytes length:len options:options deallocator:none],
            options,
        )
    }
}

pub(super) fn completed(command: &CommandBufferRef) -> Option<()> {
    command.wait_until_completed();
    (command.status() == MTLCommandBufferStatus::Completed).then_some(())
}
