const BOM: &[u8] = &[0xef, 0xbb, 0xbf];

#[derive(Debug, Clone)]
pub(crate) struct XmlPart {
    bytes: Vec<u8>,
    body: usize,
}

impl XmlPart {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        let mut body = 0;
        while bytes[body..].starts_with(BOM) {
            body += BOM.len();
        }
        Self { bytes, body }
    }

    pub(crate) fn body(&self) -> &[u8] {
        &self.bytes[self.body..]
    }

    pub(crate) fn with_body(&self, body: &[u8]) -> Self {
        Self {
            bytes: [&self.bytes[..self.body], body].concat(),
            body: self.body,
        }
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}
