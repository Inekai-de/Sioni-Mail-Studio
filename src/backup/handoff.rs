use super::{digest_stream, AtomicBool, File, Path, Result};
use std::{collections::BTreeMap, fs};

pub(crate) type WrittenFiles = BTreeMap<String, WrittenFile>;
pub(crate) struct WrittenFile {
    pub(super) digest: String,
    pub(super) stamp: Option<Stamp>,
}

impl WrittenFile {
    pub(crate) fn new(path: &Path, digest: String) -> Result<Self> {
        let metadata = fs::symlink_metadata(path)?;
        Ok(Self { digest, stamp: stamp(path, &metadata) })
    }
}

/// Evidence kept only by the process which actually extracted the archive.
/// A fresh launch, a modified manifest or a file without a reliable change
/// identity always goes through the checksum reader.
pub(crate) struct PreparedRestore {
    manifest_digest: String,
    pub(super) files: WrittenFiles,
}

impl PreparedRestore {
    pub(super) fn new(dir: &Path, files: WrittenFiles) -> Result<Self> {
        Ok(Self { manifest_digest: manifest_digest(dir)?, files })
    }

    pub(super) fn matches_manifest(&self, dir: &Path) -> Result<bool> {
        Ok(self.manifest_digest == manifest_digest(dir)?)
    }
}

fn manifest_digest(dir: &Path) -> Result<String> {
    digest_stream(File::open(dir.join("manifest.json"))?, std::io::sink(), &AtomicBool::new(false))
}

#[derive(Eq, PartialEq)]
pub(super) struct Stamp {
    device: u64,
    file: u64,
    size: u64,
    change: i64,
    fraction: i64,
}

pub(super) fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))] {
        metadata.file_type().is_symlink()
    }
}

#[cfg(unix)]
pub(super) fn stamp(_path: &Path, meta: &fs::Metadata) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    if !meta.is_file() || meta.ino() == 0 { return None; }
    Some(Stamp { device: meta.dev(), file: meta.ino(), size: meta.len(),
        change: meta.ctime(), fraction: meta.ctime_nsec() })
}

#[cfg(windows)]
pub(super) fn stamp(path: &Path, meta: &fs::Metadata) -> Option<Stamp> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES,
    };
    if !meta.is_file() || linked(meta) { return None; }
    // A metadata handle also identifies replacements and writes which restore
    // the previous modification time. No mail payload is read by these calls.
    let handle = fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).ok()?;
    let mut identity: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let mut basic: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    unsafe {
        if GetFileInformationByHandle(handle.as_raw_handle(), &mut identity) == 0 ||
            GetFileInformationByHandleEx(handle.as_raw_handle(), FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(), std::mem::size_of_val(&basic) as u32) == 0 {
            return None;
        }
    }
    let id = (u64::from(identity.nFileIndexHigh) << 32) | u64::from(identity.nFileIndexLow);
    if id == 0 || basic.ChangeTime == 0 { return None; }
    Some(Stamp { device: u64::from(identity.dwVolumeSerialNumber), file: id,
        size: (u64::from(identity.nFileSizeHigh) << 32) | u64::from(identity.nFileSizeLow),
        change: basic.ChangeTime, fraction: basic.LastWriteTime })
}
