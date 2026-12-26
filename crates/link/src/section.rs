use std::{ops::Deref, os::windows::ffi::OsStrExt, path::Path};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, HLOCAL,
            LocalFree,
        },
        Security::{
            Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_TEMPORARY, FILE_CREATION_DISPOSITION, FILE_SHARE_READ,
            FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            Memory::{
                CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
                PAGE_READWRITE, UnmapViewOfFile,
            },
            Threading::CreateMutexW,
        },
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

use crate::Shared;

/// The number changes whenever the layout of [`Shared`] does.
pub const SECTION_FILE: &str = "shared-1.bin";

/// The shared block, mapped into this process.
///
/// It is backed by a file, because Windows 11 runs audio effects in a sandbox
/// that cannot share named memory with other programs.
pub struct Section {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the mapping belongs to the process, and `Shared` is made of atomics.
unsafe impl Send for Section {}
unsafe impl Sync for Section {}

impl Section {
    /// Creates the file. Called once, during setup.
    pub fn create(path: &Path) -> Result<Self> {
        // Full access for the system and administrators, read and write for whoever
        // is signed in, for services, and for sandboxed processes (AC, S-1-15-2-2).
        // Sandboxes have a low integrity level, hence the label.
        let rules = w!(
            "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x12019f;;;IU)(A;;0x12019f;;;LS)(A;;0x12019f;;;AC)(A;;0x12019f;;;S-1-15-2-2)S:(ML;;NW;;;LW)"
        );
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor outlives its use and is freed once.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rules,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            };
            let section = Self::map(path, CREATE_NEW, Some(&attributes));
            LocalFree(Some(HLOCAL(descriptor.0)));
            section
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::map(path, OPEN_EXISTING, None)
    }

    fn map(
        path: &Path,
        disposition: FILE_CREATION_DISPOSITION,
        attributes: Option<*const SECURITY_ATTRIBUTES>,
    ) -> Result<Self> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the path is terminated, and every handle is closed once. The view keeps the file open.
        unsafe {
            let file = Handle(CreateFileW(
                PCWSTR(path.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                attributes,
                disposition,
                FILE_ATTRIBUTE_TEMPORARY,
                None,
            )?);
            // A file that is too short grows to the requested size, filled with zeros.
            let size = size_of::<Shared>() as u32;
            let mapping = Handle(CreateFileMappingW(file.0, None, PAGE_READWRITE, 0, size, None)?);
            let view = MapViewOfFile(mapping.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size_of::<Shared>());
            if view.Value.is_null() { Err(Error::from_thread()) } else { Ok(Self { view }) }
        }
    }
}

impl Deref for Section {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        // SAFETY: the view is page-aligned, large enough, and lives as long as `self`.
        unsafe { &*self.view.Value.cast::<Shared>() }
    }
}

impl Drop for Section {
    fn drop(&mut self) {
        // SAFETY: the view was created in `map` and is released only here.
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Makes sure that two copies of the app do not write at the same time.
pub struct WriterLock {
    _mutex: Handle,
}

// SAFETY: a mutex handle may be closed from any thread.
unsafe impl Send for WriterLock {}

impl WriterLock {
    pub fn acquire() -> Option<Self> {
        Self::named(r"Local\Hollerboard.Writer")
    }

    fn named(name: &str) -> Option<Self> {
        // SAFETY: plain calls, the handle is owned by the returned value.
        unsafe {
            let handle = Handle(CreateMutexW(None, false, &HSTRING::from(name)).ok()?);
            (GetLastError() != ERROR_ALREADY_EXISTS).then_some(Self { _mutex: handle })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reader;

    #[test]
    fn both_sides_see_the_same_memory() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(SECTION_FILE);
        assert!(Section::open(&path).is_err());
        drop(Section::create(&path).unwrap());
        assert!(Section::create(&path).is_err());

        let effect = Section::open(&path).unwrap();
        let app = Section::open(&path).unwrap();
        app.set_mic_gain(1.0);
        let mut reader = Reader::new(&effect, 48_000, 1);
        let mut voice = [0.0; 480];
        for _ in 0..20 {
            app.write(&[[0.5, 0.5]; 480]);
            voice = [0.0; 480];
            reader.mix(&effect, &mut voice);
        }
        assert!((voice[479] - 0.5).abs() < 1e-3);
        assert_eq!(app.processed(), 20);
    }

    #[test]
    fn only_one_writer_at_a_time() {
        let name = format!(r"Local\Hollerboard.Test.{}", std::process::id());
        let first = WriterLock::named(&name).unwrap();
        assert!(WriterLock::named(&name).is_none());
        drop(first);
        assert!(WriterLock::named(&name).is_some());
    }
}
