use std::{fs::File, io, os::windows::io::AsRawHandle, ptr::null_mut};

use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, GENERIC_EXECUTE, GENERIC_READ},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, IsWellKnownSid, OWNER_SECURITY_INFORMATION,
        PSID, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    },
    Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
    System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
};

use super::{LocalAllocation, with_user_sid};

/// The handle must provide READ_CONTROL. SYSTEM and elevated local administrators already
/// have authority over the gateway user's files, regardless of this discretionary access list.
pub(crate) fn ensure_private_writes(file: &File) -> io::Result<()> {
    with_user_sid(|user| {
        let mut descriptor = LocalAllocation(null_mut());
        let mut owner = null_mut();
        let mut dacl: *mut ACL = null_mut();
        // SAFETY: the live file handle and outputs are valid. The descriptor owns the owner SID
        // and ACL returned by this call, and stays live until after both have been checked.
        let result = unsafe {
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor.0,
            )
        };
        if result != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(result as i32));
        }
        // SAFETY: user, owner, and ACL borrow live buffers for this whole call.
        unsafe { check_acl(user, owner, dacl) }
    })
}

/// `user` is a live SID. `owner` and `dacl` are null or borrow a live Windows descriptor.
unsafe fn check_acl(user: PSID, owner: PSID, dacl: *const ACL) -> io::Result<()> {
    if owner.is_null() || unsafe { EqualSid(user, owner) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Skill storage must be owned by the gateway user",
        ));
    }
    let writable_by_others = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Skill storage must restrict write access to the gateway user",
        )
    };
    if dacl.is_null() {
        return Err(writable_by_others());
    }
    const READ_ACCESS: u32 =
        GENERIC_READ | GENERIC_EXECUTE | FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    // SAFETY: GetSecurityInfo supplied a valid ACL. Each entry remains in its allocation.
    for index in 0..u32::from(unsafe { (*dacl).AceCount }) {
        let mut entry = null_mut();
        if unsafe { GetAce(dacl, index, &mut entry) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let header = unsafe { &*entry.cast::<ACE_HEADER>() };
        match u32::from(header.AceType) {
            ACCESS_DENIED_ACE_TYPE => continue,
            ACCESS_ALLOWED_ACE_TYPE
                if usize::from(header.AceSize) >= size_of::<ACCESS_ALLOWED_ACE>() => {}
            _ => return Err(writable_by_others()),
        }
        let allowed = entry.cast::<ACCESS_ALLOWED_ACE>();
        let trustee = unsafe { &raw mut (*allowed).SidStart }.cast();
        // Check inherited grants too. They can grant access to new children of this directory.
        let trusted = unsafe {
            EqualSid(trustee, owner) != 0
                || IsWellKnownSid(trustee, WinLocalSystemSid) != 0
                || IsWellKnownSid(trustee, WinBuiltinAdministratorsSid) != 0
        };
        if !trusted && unsafe { (*allowed).Mask } & !READ_ACCESS != 0 {
            return Err(writable_by_others());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        GetSecurityDescriptorDacl, GetSecurityDescriptorOwner,
    };

    #[test]
    fn skill_writes_require_owner_and_restricted_grants() {
        let check = |sddl: &str, matching_owner| {
            let sddl: Vec<_> = sddl.encode_utf16().chain([0]).collect();
            let mut descriptor = LocalAllocation(null_mut());
            let mut owner = null_mut();
            let mut dacl = null_mut();
            let mut present = 0;
            let mut defaulted = 0;
            // SAFETY: all pointers are valid, and descriptor owns the memory returned by Windows.
            unsafe {
                assert_ne!(
                    ConvertStringSecurityDescriptorToSecurityDescriptorW(
                        sddl.as_ptr(),
                        SDDL_REVISION_1,
                        &mut descriptor.0,
                        null_mut()
                    ),
                    0
                );
                assert_ne!(
                    GetSecurityDescriptorOwner(descriptor.0, &mut owner, &mut defaulted),
                    0
                );
                assert_ne!(
                    GetSecurityDescriptorDacl(
                        descriptor.0,
                        &mut present,
                        &mut dacl,
                        &mut defaulted
                    ),
                    0
                );
                if matching_owner {
                    check_acl(owner, owner, dacl)
                } else {
                    with_user_sid(|user| check_acl(user, owner, dacl))
                }
            }
        };
        assert!(check("O:WDD:P(A;OICI;FR;;;WD)(A;OICI;FA;;;SY)(A;;FA;;;BA)", true).is_ok());
        assert!(check("O:WDD:P(A;OICIIO;FW;;;BU)", true).is_err());
        assert!(check("O:WDD:P(A;;WD;;;BU)", true).is_err());
        assert!(check("O:WDD:P(A;;FA;;;WD)", false).is_err());
        assert!(check("O:WD", true).is_err());
    }
}
