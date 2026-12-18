// SPDX-License-Identifier: AGPL-3.0-only
use std::io;

pub const AVAILABLE: bool = cfg!(windows);

#[cfg(windows)]
pub fn load() -> io::Result<Option<String>> {
    windows::load(windows::TARGET)
}

#[cfg(windows)]
pub fn save(key: &str) -> io::Result<()> {
    windows::save(windows::TARGET, key)
}

#[cfg(windows)]
pub fn forget() -> io::Result<()> {
    windows::forget(windows::TARGET)
}

#[cfg(not(windows))]
pub fn load() -> io::Result<Option<String>> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn save(_: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(windows))]
pub fn forget() -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(windows)]
mod windows {
    use std::{io, ptr::NonNull, slice};

    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
            CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
        },
    };

    pub(super) const TARGET: &str = "com.github.gmoigneu.motamot/openai-api-key";

    fn target_name(target: &str) -> Vec<u16> {
        target.encode_utf16().chain([0]).collect()
    }

    fn not_found(error: &io::Error) -> bool {
        error.raw_os_error() == Some(ERROR_NOT_FOUND as i32)
    }

    struct OwnedCredential(NonNull<CREDENTIALW>);

    impl Drop for OwnedCredential {
        fn drop(&mut self) {
            // SAFETY: this wrapper owns the allocation returned by CredReadW.
            unsafe { CredFree(self.0.as_ptr().cast()) };
        }
    }

    pub(super) fn load(target: &str) -> io::Result<Option<String>> {
        let target = target_name(target);
        let mut raw = std::ptr::null_mut();
        // SAFETY: target is NUL-terminated and the output pointer is writable.
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
            let error = io::Error::last_os_error();
            return if not_found(&error) {
                Ok(None)
            } else {
                Err(error)
            };
        }
        let owned = OwnedCredential(NonNull::new(raw).ok_or(io::ErrorKind::InvalidData)?);
        // SAFETY: CredReadW succeeded and the owned allocation stays live during decoding.
        let info = unsafe { owned.0.as_ref() };
        if info.CredentialBlobSize == 0
            || info.CredentialBlobSize > CRED_MAX_CREDENTIAL_BLOB_SIZE
            || info.CredentialBlob.is_null()
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: the Windows allocation includes this non-null blob of the reported size.
        let bytes =
            unsafe { slice::from_raw_parts(info.CredentialBlob, info.CredentialBlobSize as usize) };
        let key = std::str::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
        Ok(Some(key.to_owned()))
    }

    pub(super) fn save(target: &str, key: &str) -> io::Result<()> {
        if key.is_empty() || key.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut target = target_name(target);
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: key.len() as u32,
            CredentialBlob: key.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: the input struct and its buffers are live for the call. CredWriteW only reads them.
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn forget(target: &str) -> io::Result<()> {
        let target = target_name(target);
        // SAFETY: target is NUL-terminated and lives for the call.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let error = io::Error::last_os_error();
            if !not_found(&error) {
                return Err(error);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        #[ignore = "requires an interactive Windows user's Credential Manager; uses only a temporary dummy entry"]
        fn save_replace_and_forget_key() -> io::Result<()> {
            let dir = tempfile::tempdir()?;
            let target = format!(
                "{TARGET}/test/{}",
                dir.path().file_name().unwrap().to_string_lossy()
            );
            struct Cleanup<'a>(&'a str);
            impl Drop for Cleanup<'_> {
                fn drop(&mut self) {
                    let _ = forget(self.0);
                }
            }
            let _cleanup = Cleanup(&target);
            assert_eq!(load(&target)?, None);
            save(&target, "dummy-1")?;
            assert_eq!(load(&target)?.as_deref(), Some("dummy-1"));
            save(&target, "dummy-2")?;
            assert_eq!(load(&target)?.as_deref(), Some("dummy-2"));
            forget(&target)?;
            assert_eq!(load(&target)?, None);
            forget(&target)?;
            Ok(())
        }
    }
}
