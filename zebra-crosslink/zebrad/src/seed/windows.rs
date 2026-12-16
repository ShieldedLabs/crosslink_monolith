//! Windows seed files use a protected DACL granting access only to the current user.
#![allow(unsafe_code)]

use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Globalization::{CompareStringOrdinal, CSTR_EQUAL},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, SetKernelObjectSecurity, TokenUser, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateDirectoryW, CreateFileW, MoveFileExW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL,
        FILE_SHARE_DELETE, FILE_SHARE_READ, MOVEFILE_WRITE_THROUGH,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

struct LocalMemory(*mut c_void);
impl Drop for LocalMemory {
    fn drop(&mut self) {
        // These pointers are allocated by the security conversion APIs using LocalAlloc.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut value: Vec<_> = path.as_os_str().encode_wide().collect();
    if value.contains(&0) {
        return Err(io::Error::other("path contains NUL"));
    }
    value.push(0);
    Ok(value)
}

pub(super) fn is_within(path: &Path, directory: &Path) -> bool {
    let mut parts = path.components();
    directory.components().all(|part| {
        parts.next().is_some_and(|candidate| {
            let a: Vec<_> = part.as_os_str().encode_wide().collect();
            let b: Vec<_> = candidate.as_os_str().encode_wide().collect();
            // Windows paths are shorter than i32::MAX UTF-16 code units. Compare components
            // using Windows' ordinal case folding, not Rust's case-sensitive Path::starts_with.
            unsafe {
                CompareStringOrdinal(
                    a.as_ptr(),
                    i32::try_from(a.len()).expect("path length fits i32"),
                    b.as_ptr(),
                    i32::try_from(b.len()).expect("path length fits i32"),
                    1,
                ) == CSTR_EQUAL
            }
        })
    })
}

fn descriptor(directory: bool) -> io::Result<LocalMemory> {
    // The token stays alive while its SID is copied. An aligned buffer holds TOKEN_USER
    // and its variable-size SID; both conversion results are freed with LocalFree.
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        let mut needed = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut needed);
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = usize::try_from(needed).map_err(io::Error::other)?;
        let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ))?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sid = null_mut();
        check(ConvertSidToStringSidW(user.User.Sid, &mut sid))?;
        let sid_memory = LocalMemory(sid.cast());
        let mut len = 0;
        while *sid.add(len) != 0 {
            len += 1;
        }
        let sid_text =
            String::from_utf16(std::slice::from_raw_parts(sid, len)).map_err(io::Error::other)?;
        drop(sid_memory);
        let inheritance = if directory { "OICI" } else { "" };
        let sddl: Vec<u16> = format!("O:{sid_text}D:P(A;{inheritance};FA;;;{sid_text})")
            .encode_utf16()
            .chain([0])
            .collect();
        let mut result = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut result,
            null_mut(),
        ))?;
        Ok(LocalMemory(result))
    }
}

fn attributes(descriptor: &LocalMemory) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>())
            .expect("Windows structure size fits u32"),
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    }
}

pub(super) fn create_directory(path: &Path) -> io::Result<()> {
    let path = wide(path)?;
    let descriptor = descriptor(true)?;
    // The descriptor and UTF-16 path remain alive for the duration of CreateDirectoryW.
    unsafe { check(CreateDirectoryW(path.as_ptr(), &attributes(&descriptor))) }
}

pub(super) fn create_file(path: &Path) -> io::Result<File> {
    let path = wide(path)?;
    let descriptor = descriptor(false)?;
    // CREATE_NEW never follows or replaces an existing destination. Allowing delete sharing
    // permits the fully flushed temporary file to be renamed while this handle is held.
    unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            &attributes(&descriptor),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle))
    }
}

pub(super) fn publish(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    // No REPLACE_EXISTING flag: another initializer's seed must win rather than be overwritten.
    unsafe {
        check(MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        ))
    }
}

pub(super) fn protect_file(file: &File) -> io::Result<()> {
    let descriptor = descriptor(false)?;
    // The handle was opened with WRITE_DAC by the seed reader.
    unsafe {
        check(SetKernelObjectSecurity(
            file.as_raw_handle(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor.0,
        ))
    }
}

#[cfg(test)]
#[test]
fn seed_dacl_is_protected_and_grants_only_its_owner() {
    use windows_sys::Win32::Security::{
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        EqualSid, GetAce, GetSecurityDescriptorControl, ACCESS_ALLOWED_ACE,
        OWNER_SECURITY_INFORMATION, SE_DACL_PROTECTED,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seed");
    let file = create_file(&path).unwrap();
    // GetSecurityInfo owns the returned descriptor; its owner and ACL pointers borrow it.
    unsafe {
        let (mut owner, mut dacl, mut sd) = (null_mut(), null_mut(), null_mut());
        assert_eq!(
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut sd
            ),
            0
        );
        let _sd = LocalMemory(sd);
        let (mut control, mut revision) = (0, 0);
        check(GetSecurityDescriptorControl(
            sd,
            &mut control,
            &mut revision,
        ))
        .unwrap();
        assert_ne!(control & SE_DACL_PROTECTED, 0);
        assert!(!dacl.is_null());
        assert_eq!((*dacl).AceCount, 1);
        let mut ace = null_mut();
        check(GetAce(dacl, 0, &mut ace)).unwrap();
        let ace = &*ace.cast::<ACCESS_ALLOWED_ACE>();
        assert_eq!(ace.Header.AceType, 0, "ACCESS_ALLOWED_ACE_TYPE");
        assert_eq!(ace.Mask, FILE_ALL_ACCESS);
        assert_ne!(
            EqualSid(owner, (&ace.SidStart as *const u32).cast_mut().cast()),
            0
        );
    }
}
