use ttoryeot_ffi::hwp_core_abi::{
    HwpCoreBuf, hwp_core_abi_version, hwp_core_buf_free, hwp_core_parse,
};

const HWPX: &[u8] = include_bytes!("../../hwp-core/tests/fixtures/synthetic.hwpx");

fn parse(bytes: *const u8, len: usize) -> (i32, Vec<u8>) {
    let mut out = HwpCoreBuf {
        ptr: std::ptr::dangling_mut(),
        len: 1,
    };
    let status = unsafe { hwp_core_parse(bytes, len, &mut out) };
    if out.ptr.is_null() {
        assert_eq!(out.len, 0);
        return (status, Vec::new());
    }
    let frame = unsafe { std::slice::from_raw_parts(out.ptr, out.len) }.to_vec();
    unsafe { hwp_core_buf_free(out) };
    (status, frame)
}

#[test]
fn empty_ranges_parse_as_not_hwp_whether_or_not_the_pointer_is_null() {
    for bytes in [std::ptr::null(), std::ptr::dangling()] {
        let (status, frame) = parse(bytes, 0);
        assert_eq!(status, 0);
        assert_eq!(&frame[..4], b"HWPC");
        let frame = String::from_utf8_lossy(&frame);
        assert!(frame.contains(r#""kind":"NotHwp""#), "{frame}");
    }
}

#[test]
fn unreadable_ranges_and_a_null_output_are_rejected() {
    assert_eq!(parse(std::ptr::null(), 1), (-1, Vec::new()));
    assert_eq!(parse(HWPX.as_ptr(), usize::MAX), (-1, Vec::new()));
    for (bytes, len) in [(std::ptr::null(), 0), (HWPX.as_ptr(), HWPX.len())] {
        let status = unsafe { hwp_core_parse(bytes, len, std::ptr::null_mut()) };
        assert_eq!(status, -1);
    }
}

#[test]
fn the_header_declares_the_version_the_library_reports() {
    let declared = format!("#define HWP_CORE_ABI_VERSION {}u\n", hwp_core_abi_version());
    assert!(include_str!("../include/hwp_core.h").contains(&declared));
}
