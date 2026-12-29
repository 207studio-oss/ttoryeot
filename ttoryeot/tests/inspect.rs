#[path = "../../hwp-core/tests/support/zipw.rs"]
mod zipw;

use ttoryeot::fonts::FontBook;
use ttoryeot::view::inspect;
use zipw::Entry;

#[test]
fn unsupported_encryption_is_an_error_with_its_detail() {
    let manifest = br#"<?xml version="1.0" encoding="UTF-8"?><odf:manifest xmlns:odf="urn:odf"><odf:file-entry odf:full-path="Contents/section0.xml"><odf:encryption-data odf:checksum-type="SHA1/1K" odf:checksum="AAAA"><odf:algorithm odf:algorithm-name="Blowfish CFB" odf:initialisation-vector="AAAAAAAAAAA="/><odf:key-derivation odf:key-derivation-name="PBKDF2" odf:iteration-count="1024" odf:salt="AAAAAAAAAAAAAAAAAAAAAA=="/></odf:encryption-data></odf:file-entry></odf:manifest>"#;
    let bytes = zipw::build(&[
        Entry {
            name: "mimetype",
            data: b"application/hwp+zip",
            deflate: false,
        },
        Entry {
            name: "Contents/section0.xml",
            data: b"sealed",
            deflate: false,
        },
        Entry {
            name: "META-INF/manifest.xml",
            data: manifest,
            deflate: true,
        },
    ]);
    for password in [None, Some("암호")] {
        let error = inspect(&bytes, password, &mut FontBook::scan(&[])).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("HWPX manifest uses an unsupported encryption scheme"),
            "{error}"
        );
    }
}
