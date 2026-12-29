pub fn resolve(variable: Option<&str>) -> Result<Option<String>, String> {
    let Some(name) = variable else {
        return Ok(None);
    };
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        _ => Err(format!(
            "환경 변수 {name}가 없거나 비어 있거나 유니코드가 아닙니다"
        )),
    }
}
