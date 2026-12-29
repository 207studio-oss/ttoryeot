use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

pub fn create_new_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (temporary, file) = create_temporary(path)?;
    let result =
        write_synced(file, bytes).and_then(|()| match std::fs::hard_link(&temporary, path) {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
                ) =>
            {
                let file = File::options().write(true).create_new(true).open(path)?;
                write_synced(file, bytes)
            }
            result => result,
        });
    let _ = std::fs::remove_file(temporary);
    result
}

fn write_synced(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_over(path, bytes, true, || Ok(()))
}

pub fn replace_file_if_unchanged(path: &Path, bytes: &[u8], expected: &[u8]) -> io::Result<()> {
    write_over(path, bytes, true, || match std::fs::read(path) {
        Ok(current) if current == expected => Ok(()),
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "the file changed since it was read",
        )),
    })
}

pub(crate) fn replace_file_unsynced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_over(path, bytes, false, || Ok(()))
}

fn write_over(
    path: &Path,
    bytes: &[u8],
    durable: bool,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let (temporary, mut file) = create_temporary(path)?;
    let written = match std::fs::metadata(path) {
        Ok(metadata) => file.set_permissions(metadata.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
    .and_then(|()| file.write_all(bytes))
    .and_then(|()| if durable { file.sync_all() } else { Ok(()) });
    drop(file);
    written
        .and_then(|()| rename_over(&temporary, path, check))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })
}

fn create_temporary(path: &Path) -> io::Result<(PathBuf, File)> {
    for _ in 0..128 {
        let sequence = NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed);
        let temporary =
            path.with_file_name(format!(".ttoryeot.{}.{sequence}.tmp", std::process::id()));
        if temporary.as_os_str().eq_ignore_ascii_case(path.as_os_str()) {
            continue;
        }
        match File::create_new(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create a unique temporary file",
    ))
}

fn rename_over(from: &Path, to: &Path, check: impl Fn() -> io::Result<()>) -> io::Result<()> {
    static RENAME: Mutex<()> = Mutex::new(());
    let _renaming = RENAME.lock().unwrap_or_else(PoisonError::into_inner);
    let mut wait = Duration::from_millis(1);
    loop {
        match check().and_then(|()| std::fs::rename(from, to)) {
            Err(error) if held_elsewhere(&error) && wait < Duration::from_millis(512) => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            result => return result,
        }
    }
}

fn held_elsewhere(error: &io::Error) -> bool {
    const WINDOWS_SHARING_VIOLATION: i32 = 32;
    error.kind() == io::ErrorKind::PermissionDenied
        || error.raw_os_error() == Some(WINDOWS_SHARING_VIOLATION)
}
