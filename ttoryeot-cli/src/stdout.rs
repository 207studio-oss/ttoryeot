use std::io::{self, Write};
use std::process::ExitCode;

pub fn write(bytes: &[u8]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(bytes)?;
    out.flush()
}

pub fn failed(error: &io::Error, on_closed_pipe: ExitCode) -> ExitCode {
    if error.kind() == io::ErrorKind::BrokenPipe {
        return on_closed_pipe;
    }
    eprintln!("오류: 표준 출력에 쓰지 못했습니다: {error}");
    ExitCode::FAILURE
}
