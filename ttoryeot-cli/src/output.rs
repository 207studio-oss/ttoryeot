use std::io;
use std::path::Path;

pub fn refuse_overwriting_input(input: &Path, output: &Path) -> io::Result<()> {
    let input = input.canonicalize()?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = output
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "출력 파일 이름이 없습니다"))?;
    if parent.canonicalize()?.join(name) == input
        || (output.try_exists()? && output.canonicalize()? == input)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("원본을 덮어쓸 수 없습니다: {}", output.display()),
        ));
    }
    Ok(())
}
