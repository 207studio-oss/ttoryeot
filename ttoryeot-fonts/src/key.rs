use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

const INLINE: usize = 96;

#[derive(Clone)]
pub(crate) enum KeyBuf {
    Stack { bytes: [u8; INLINE], len: usize },
    Heap(String),
}

impl KeyBuf {
    pub(crate) fn new(name: &str) -> Self {
        let mut out = Self::Stack {
            bytes: [0; INLINE],
            len: 0,
        };
        if name.is_ascii() {
            for byte in name.bytes() {
                if byte.is_ascii_alphanumeric() {
                    out.push(char::from(byte.to_ascii_lowercase()));
                } else if !char::from(byte).is_whitespace() {
                    out.push(char::from(byte));
                }
            }
        } else if is_nfc_quick(name.chars()) == IsNormalized::Yes {
            out.fold(name.chars());
        } else {
            out.fold(name.nfc());
        }
        out
    }

    fn fold(&mut self, characters: impl Iterator<Item = char>) {
        for character in characters.flat_map(char::to_lowercase) {
            if !character.is_whitespace() {
                self.push(character);
            }
        }
    }

    fn push(&mut self, character: char) {
        match self {
            Self::Stack { bytes, len } => {
                let end = *len + character.len_utf8();
                if end <= INLINE {
                    character.encode_utf8(&mut bytes[*len..end]);
                    *len = end;
                } else {
                    let mut heap = self.as_str().to_owned();
                    heap.push(character);
                    *self = Self::Heap(heap);
                }
            }
            Self::Heap(heap) => heap.push(character),
        }
    }

    pub(crate) fn with_suffix(&self, suffix: &str) -> Self {
        let mut out = self.clone();
        suffix.chars().for_each(|character| out.push(character));
        out
    }

    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Stack { bytes, len } => std::str::from_utf8(&bytes[..*len]).unwrap_or_default(),
            Self::Heap(heap) => heap,
        }
    }

    pub(crate) fn into_string(self) -> String {
        match self {
            Self::Heap(heap) => heap,
            stack => stack.as_str().to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::KeyBuf;
    use unicode_normalization::UnicodeNormalization;

    #[test]
    fn matches_full_normalization_on_every_path() {
        let long = "Very Long Family Name ".repeat(12);
        let hangul = "맑은 고딕".repeat(20);
        for name in [
            "",
            "HCR Batang",
            "A\u{B}b\tC-_1",
            "\u{1100}\u{1161} \u{3000}É",
            "e\u{301}İ",
            &long,
            &hangul,
        ] {
            let expected: String = name
                .nfc()
                .flat_map(char::to_lowercase)
                .filter(|character| !character.is_whitespace())
                .collect();
            assert_eq!(KeyBuf::new(name).as_str(), expected, "{name:?}");
        }
    }
}
