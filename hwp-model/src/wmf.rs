use crate::report::{Warning, WarningKind};

pub fn picture_data(data: Vec<u8>, name: &str, id: &str, warnings: &mut Vec<Warning>) -> Vec<u8> {
    let picture = ttoryeot_metafile::normalize_picture(data, name);
    if let Some(reason) = picture.unsupported {
        warnings.push(Warning::new(
            WarningKind::UnsupportedObject,
            None,
            format!("{id}: {reason}"),
        ));
    }
    picture.data
}

#[cfg(test)]
mod tests {
    use super::picture_data;
    use crate::report::WarningKind;

    #[test]
    fn unreadable_metafiles_keep_their_bytes_and_name_the_picture() {
        let mut warnings = Vec::new();
        let output = picture_data(vec![0; 4], "image.wmf", "bin1", &mut warnings);
        assert_eq!(output, [0; 4]);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, WarningKind::UnsupportedObject);
        assert!(warnings[0].detail.starts_with("bin1: WMF "));
    }
}
