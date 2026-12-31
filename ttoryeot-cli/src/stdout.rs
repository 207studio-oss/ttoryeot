use std::io::{self, BufWriter, StdoutLock, Write};
use std::process::ExitCode;

pub fn write_with(
    body: impl FnOnce(&mut BufWriter<StdoutLock<'static>>) -> io::Result<()>,
) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    body(&mut out)?;
    out.flush()
}

pub fn failed(error: &io::Error, on_closed_pipe: ExitCode) -> ExitCode {
    if error.kind() == io::ErrorKind::BrokenPipe {
        return on_closed_pipe;
    }
    eprintln!("오류: 표준 출력에 쓰지 못했습니다: {error}");
    ExitCode::FAILURE
}
