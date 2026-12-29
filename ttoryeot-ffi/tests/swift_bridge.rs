use hwp_core::Fatal;

const BRIDGE: &str = include_str!("../swift/HWPCoreBridge.swift");

fn following(fatal: &Fatal) -> Option<Fatal> {
    match fatal {
        Fatal::NotHwp => Some(Fatal::Hwp3Unsupported),
        Fatal::Hwp3Unsupported => Some(Fatal::HwpmlUnsupported),
        Fatal::HwpmlUnsupported => Some(Fatal::PasswordProtected),
        Fatal::PasswordProtected => Some(Fatal::WrongPassword),
        Fatal::WrongPassword => Some(Fatal::UnsupportedEncryption(String::new())),
        Fatal::UnsupportedEncryption(_) => Some(Fatal::CorruptDocument(String::new())),
        Fatal::CorruptDocument(_) => Some(Fatal::NoReadableSection),
        Fatal::NoReadableSection => Some(Fatal::Internal(String::new())),
        Fatal::Internal(_) => None,
    }
}

#[test]
fn every_fatal_kind_has_a_swift_failure_case() {
    let unmapped: Vec<&str> = std::iter::successors(Some(Fatal::NotHwp), following)
        .map(|fatal| fatal.kind())
        .filter(|kind| !BRIDGE.contains(&format!("case \"{kind}\": return .")))
        .collect();
    assert_eq!(unmapped, Vec::<&str>::new());
}
