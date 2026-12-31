use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

pub struct InputGuard {
    input: PathBuf,
    folder: PathBuf,
}

impl InputGuard {
    pub fn new(input: &Path, folder: &Path) -> io::Result<Self> {
        let folder = if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        };
        Ok(Self {
            input: input.canonicalize()?,
            folder: folder.canonicalize()?,
        })
    }

    pub fn check(&self, name: &OsStr) -> io::Result<()> {
        let output = self.folder.join(name);
        if output == self.input || (output.try_exists()? && output.canonicalize()? == self.input) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("원본을 덮어쓸 수 없습니다: {}", output.display()),
            ));
        }
        Ok(())
    }
}
