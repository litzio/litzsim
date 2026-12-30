//! Identify a directory across renames and process restarts. The caller keeps
//! the same handle open while inspecting and removing the directory's contents.
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

pub fn open(path: &Path) -> io::Result<File> {
    let before = path.symlink_metadata()?;
    if !before.is_dir() {
        return Err(io::Error::other("unexpected deletion directory"));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // BACKUP_SEMANTICS | OPEN_REPARSE_POINT. Deny rename and deletion
        // until the last operation on this directory handle.
        options
            .custom_flags(0x02000000 | 0x00200000)
            .access_mode(0x10000 | 0x80) // DELETE | FILE_READ_ATTRIBUTES
            .share_mode(1 | 2);
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    if !opened.is_dir() {
        return Err(io::Error::other("unexpected deletion handle"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (before.dev(), before.ino()) != (opened.dev(), opened.ino()) {
            return Err(io::Error::other("deletion directory was replaced"));
        }
    }
    Ok(file)
}

/// The identity of a directory for display and comparison. It takes no rights
/// that would hold up another program, unlike [`open`].
pub fn read(path: &Path) -> io::Result<String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // BACKUP_SEMANTICS | OPEN_REPARSE_POINT, with FILE_READ_ATTRIBUTES.
        options
            .custom_flags(0x02000000 | 0x00200000)
            .access_mode(0x80);
    }
    identity(&options.open(path)?)
}

#[cfg(windows)]
pub fn identity(file: &File) -> io::Result<String> {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct FileIdInfo {
        volume: u64,
        id: [u8; 16],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            handle: RawHandle,
            class: u32,
            info: &mut FileIdInfo,
            size: u32,
        ) -> i32;
    }
    let mut info = FileIdInfo::default();
    // FileIdInfo (18) writes a FILE_ID_INFO to the supplied buffer.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            18,
            &mut info,
            size_of::<FileIdInfo>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if info.id == [0; 16] {
        return Err(io::Error::other("directory identity unavailable"));
    }
    Ok(format!(
        "{:x}-{:x}",
        info.volume,
        u128::from_le_bytes(info.id)
    ))
}

#[cfg(unix)]
pub fn identity(file: &File) -> io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    Ok(format!("{:x}-{:x}", meta.dev(), meta.ino()))
}
