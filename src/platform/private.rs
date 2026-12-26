use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use rand::{distributions::Alphanumeric, Rng};

#[derive(Debug)]
pub(crate) enum ProtectError {
    Cancelled,
    Permissions { detail: String },
}

impl ProtectError {
    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Cancelled => "cancelled".into(),
            Self::Permissions { detail } => detail.clone(),
        }
    }
}

pub(crate) fn random_token() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(40)
        .map(char::from)
        .collect()
}

pub(crate) fn protect_directory(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<(), ProtectError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(ProtectError::Cancelled);
    }
    protect(path).map_err(|error| ProtectError::Permissions {
        detail: crate::platform::logging::io_error(&error),
    })
}

#[cfg(unix)]
fn protect(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(windows)]
fn protect(path: &Path) -> std::io::Result<()> {
    use std::{
        io,
        mem::{size_of, size_of_val},
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        ptr::{addr_of_mut, null_mut},
    };
    use windows_sys::Win32::{
        Security::{
            AddAccessAllowedAceEx, GetLengthSid, GetTokenInformation, InitializeAcl,
            InitializeSecurityDescriptor, SetFileSecurityW, SetSecurityDescriptorDacl, TokenUser,
            ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, CONTAINER_INHERIT_ACE,
            DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE, PROTECTED_DACL_SECURITY_INFORMATION,
            SECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::FILE_ALL_ACCESS,
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut user = [0_usize; 512];
    let mut length = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let sid = unsafe { (*(user.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    let acl_size = size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>()
        + unsafe { GetLengthSid(sid) } as usize;
    let mut storage = vec![0_usize; acl_size.div_ceil(size_of::<usize>())];
    let acl = storage.as_mut_ptr().cast::<ACL>();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let descriptor_ptr = addr_of_mut!(descriptor).cast();
    let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let success = unsafe {
        InitializeAcl(acl, acl_size as u32, ACL_REVISION) != 0
            && AddAccessAllowedAceEx(
                acl,
                ACL_REVISION,
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                FILE_ALL_ACCESS,
                sid,
            ) != 0
            && InitializeSecurityDescriptor(descriptor_ptr, 1) != 0
            && SetSecurityDescriptorDacl(descriptor_ptr, 1, acl, 0) != 0
            && SetFileSecurityW(
                name.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor_ptr,
            ) != 0
    };
    if success {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(windows, unix)))]
fn protect(_: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("Private directories are unsupported"))
}
