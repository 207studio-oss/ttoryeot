type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy)]
enum Format {
    Wmf,
    Emf,
}

impl Format {
    fn label(self) -> &'static str {
        match self {
            Self::Wmf => "WMF",
            Self::Emf => "EMF",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub data: Vec<u8>,
    pub unsupported: Option<String>,
}

impl Picture {
    fn supported(data: Vec<u8>) -> Self {
        Self {
            data,
            unsupported: None,
        }
    }
}

pub fn normalize_picture(data: Vec<u8>, name: &str) -> Picture {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    let format = if read32(&data, 0) == Ok(1) && read32(&data, 40) == Ok(0x464d_4520) {
        Format::Emf
    } else if read32(&data, 0) == Ok(0x9ac6_cdd7)
        || (matches!(read16(&data, 0), Ok(1 | 2))
            && read16(&data, 2) == Ok(9)
            && matches!(read16(&data, 4), Ok(0x100 | 0x300)))
        || extension.is_some_and(|ext| ext.eq_ignore_ascii_case("wmf"))
    {
        Format::Wmf
    } else if extension.is_some_and(|ext| ext.eq_ignore_ascii_case("emf")) {
        Format::Emf
    } else {
        return Picture::supported(data);
    };
    let extract = |stop_at_vectors| match format {
        Format::Wmf => extract_wmf(&data, stop_at_vectors),
        Format::Emf => extract_emf(&data, stop_at_vectors),
    };
    if let Ok(Extracted {
        image: Some(dib),
        has_vectors: false,
    }) = extract(true)
    {
        if let Ok(bmp) = dib.into_bmp(None) {
            return Picture::supported(bmp);
        }
    }
    if crate::metafile::validate(&data).is_ok() {
        return Picture::supported(data);
    }
    let reason = match extract(false) {
        Ok(Extracted {
            image: Some(dib), ..
        }) => dib.bmp_len().err().unwrap_or("vectors omitted"),
        Ok(Extracted { image: None, .. }) => "vector-only",
        Err(reason) => reason,
    };
    Picture {
        data,
        unsupported: Some(format!("{} {reason}", format.label())),
    }
}

struct Extracted<'a> {
    image: Option<Dib<'a>>,
    has_vectors: bool,
}

fn is_wmf_drawing(function: u16) -> bool {
    matches!(
        function,
        0x012a
            | 0x012b
            | 0x0213
            | 0x0228
            | 0x0324
            | 0x0325
            | 0x0418
            | 0x0419
            | 0x041b
            | 0x041f
            | 0x0429
            | 0x0521
            | 0x0538
            | 0x0548
            | 0x061c
            | 0x061d
            | 0x0817
            | 0x081a
            | 0x0830
            | 0x0a32
            | 0x0b41
    )
}

fn is_emf_drawing(kind: u32) -> bool {
    matches!(
        kind,
        2..=8 | 15 | 41..=47 | 53..=56 | 62..=64 | 71..=74 | 83..=92 | 96 | 97 | 102 | 103 | 105
            | 108 | 118
    )
}

fn extract_wmf(data: &[u8], stop_at_vectors: bool) -> Result<Extracted<'_>> {
    let start = if read32(data, 0)? == 0x9ac6_cdd7 {
        22
    } else {
        0
    };
    let data = data.get(start..).ok_or("truncated header")?;
    if !matches!(read16(data, 0)?, 1 | 2)
        || read16(data, 2)? != 9
        || !matches!(read16(data, 4)?, 0x100 | 0x300)
    {
        return Err("invalid header");
    }
    let size = (read32(data, 6)? as usize)
        .checked_mul(2)
        .ok_or("invalid size")?;
    let data = data.get(..size).ok_or("truncated metafile")?;
    let mut position = 18;
    let mut image = None;
    let mut has_vectors = false;
    while position < data.len() {
        let words = read32(data, position)? as usize;
        let size = words.checked_mul(2).ok_or("invalid record size")?;
        if size < 6 {
            return Err("invalid record size");
        }
        let record = take(data, position, size)?;
        let function = read16(record, 4)?;
        position += size;
        if function == 0 {
            return if size == 6 && position == data.len() {
                Ok(Extracted { image, has_vectors })
            } else {
                Err("invalid end record")
            };
        }
        let dib = match function & 0xff {
            0x43 => {
                if read16(record, 10)? != 0 {
                    return Err("palette-indexed DIB is unsupported");
                }
                record.get(28..).ok_or("truncated DIB record")?
            }
            0x41 if words != usize::from(function >> 8) + 3 => {
                record.get(26..).ok_or("truncated DIB record")?
            }
            0x22 | 0x23 | 0x33 | 0x40 | 0x42 | 0xf9 => {
                return Err("unsupported bitmap record");
            }
            _ => {
                has_vectors |= is_wmf_drawing(function);
                if has_vectors && stop_at_vectors {
                    return Ok(Extracted { image, has_vectors });
                }
                continue;
            }
        };
        if image.is_some() {
            return Err("multiple DIB images are unsupported");
        }
        image = Some(Dib::parse(dib, None, None)?);
    }
    Err("missing end record")
}

fn extract_emf(data: &[u8], stop_at_vectors: bool) -> Result<Extracted<'_>> {
    if read32(data, 0)? != 1 || read32(data, 40)? != 0x464d_4520 {
        return Err("invalid header");
    }
    let header_size = read32(data, 4)? as usize;
    if header_size < 88 || !header_size.is_multiple_of(4) {
        return Err("invalid header size");
    }
    let data = take(data, 0, read32(data, 48)? as usize)?;
    take(data, 0, header_size)?;
    let record_count = read32(data, 52)?;
    let mut count = 1u64;
    let mut position = header_size;
    let mut image = None;
    let mut has_vectors = false;
    while position < data.len() {
        let size = read32(data, position + 4)? as usize;
        if size < 8 || !size.is_multiple_of(4) {
            return Err("invalid record size");
        }
        let record = take(data, position, size)?;
        position += size;
        count += 1;
        match read32(record, 0)? {
            14 => {
                return if size >= 20 && position == data.len() && count == u64::from(record_count) {
                    Ok(Extracted { image, has_vectors })
                } else {
                    Err("invalid end record")
                };
            }
            81 => {
                take(record, 0, 80)?;
                let info_offset = read32(record, 48)? as usize;
                let info_size = read32(record, 52)? as usize;
                let bits_offset = read32(record, 56)? as usize;
                let bits_size = read32(record, 60)? as usize;
                if info_size == 0 && bits_size == 0 {
                    continue;
                }
                if read32(record, 64)? != 0 {
                    return Err("palette-indexed DIB is unsupported");
                }
                if info_offset < 80 || bits_offset < 80 {
                    return Err("invalid DIB offsets");
                }
                let info = take(record, info_offset, info_size)?;
                let bits = take(record, bits_offset, bits_size)?;
                if info_offset < bits_offset + bits_size && bits_offset < info_offset + info_size {
                    return Err("overlapping DIB buffers");
                }
                if image.is_some() {
                    return Err("multiple DIB images are unsupported");
                }
                image = Some(Dib::parse(info, Some(bits), None)?);
            }
            76..=80 | 93 | 94 | 114 | 116 => return Err("unsupported bitmap record"),
            kind => {
                has_vectors |= is_emf_drawing(kind);
                if has_vectors && stop_at_vectors {
                    return Ok(Extracted { image, has_vectors });
                }
            }
        }
    }
    Err("missing end record")
}

pub(crate) struct Dib<'a> {
    info: &'a [u8],
    bits: &'a [u8],
    palette_offset: usize,
    palette_indices: Option<&'a [u8]>,
}

impl<'a> Dib<'a> {
    pub(crate) fn parse(
        data: &'a [u8],
        separate_bits: Option<&'a [u8]>,
        palette: Option<&[[u8; 3]]>,
    ) -> Result<Self> {
        let header_size = read32(data, 0)? as usize;
        let (width, height, bit_count, compression, image_size, colors, color_size, masks) =
            match header_size {
                12 => {
                    take(data, 0, 12)?;
                    if read16(data, 8)? != 1 {
                        return Err("invalid DIB planes");
                    }
                    let bit_count = read16(data, 10)?;
                    (
                        i32::from(read16(data, 4)?),
                        i32::from(read16(data, 6)?),
                        bit_count,
                        0,
                        0,
                        if bit_count <= 8 { 1u32 << bit_count } else { 0 },
                        3,
                        0,
                    )
                }
                40 | 52 | 56 | 108 | 124 => {
                    take(data, 0, header_size)?;
                    if read16(data, 12)? != 1 {
                        return Err("invalid DIB planes");
                    }
                    if header_size == 124 && read32(data, 116)? != 0 {
                        return Err("DIB color profile is unsupported");
                    }
                    let bit_count = read16(data, 14)?;
                    let compression = read32(data, 16)?;
                    let used = read32(data, 32)?;
                    let maximum = if bit_count <= 8 && bit_count != 0 {
                        1u32 << bit_count
                    } else {
                        0
                    };
                    if maximum != 0 && used > maximum {
                        return Err("invalid DIB palette size");
                    }
                    let masks = match (compression, header_size) {
                        (3, 40) => 12,
                        (6, 40) => 16,
                        (6, 52) => return Err("missing DIB alpha mask"),
                        _ => 0,
                    };
                    (
                        read32(data, 4)? as i32,
                        read32(data, 8)? as i32,
                        bit_count,
                        compression,
                        read32(data, 20)?,
                        if used == 0 { maximum } else { used },
                        4,
                        masks,
                    )
                }
                _ => return Err("unsupported DIB header"),
            };
        if width <= 0 || height == 0 {
            return Err("invalid DIB dimensions");
        }
        let uncompressed = match (compression, bit_count) {
            (0, 1 | 4 | 8 | 16 | 24 | 32) | (3 | 6, 16 | 32) => true,
            (1, 8) | (2, 4) | (4 | 5, 0) if height > 0 && image_size != 0 => false,
            _ => return Err("unsupported DIB encoding"),
        };
        let is_pal_colors = palette.is_some() && colors > 0;
        let stored_entry_size = if is_pal_colors { 2 } else { color_size };
        let color_bytes = (colors as usize)
            .checked_mul(stored_entry_size)
            .ok_or("invalid DIB palette size")?;
        let palette_offset = header_size
            .checked_add(masks)
            .ok_or("invalid DIB header size")?;
        let info_size = palette_offset
            .checked_add(color_bytes)
            .ok_or("invalid DIB header size")?;
        take(data, 0, info_size)?;
        let (info, bits) = match separate_bits {
            Some(bits) => (data, bits),
            None => (
                take(data, 0, info_size)?,
                data.get(info_size..).ok_or("truncated DIB")?,
            ),
        };
        let minimum = if uncompressed {
            let stride = (u64::from(width as u32) * u64::from(bit_count)).div_ceil(32) * 4;
            stride
                .checked_mul(u64::from(height.unsigned_abs()))
                .ok_or("invalid DIB pixel size")?
        } else {
            u64::from(image_size)
        };
        let size = if image_size == 0 {
            minimum
        } else {
            u64::from(image_size)
        };
        if size < minimum {
            return Err("invalid DIB pixel size");
        }
        let size = usize::try_from(size).map_err(|_| "invalid DIB pixel size")?;
        let bits = take(bits, 0, size)?;
        let palette_indices = is_pal_colors.then(|| &info[palette_offset..info_size]);
        Ok(Self {
            info: if is_pal_colors {
                &info[..palette_offset]
            } else {
                info
            },
            bits,
            palette_offset,
            palette_indices,
        })
    }

    fn layout(&self) -> Result<(usize, u32, u32)> {
        let extra = match self.palette_indices {
            Some(indices) => indices.len() / 2 * self.palette_entry_size(),
            None => 0,
        };
        let offset = 14usize
            .checked_add(self.info.len())
            .and_then(|size| size.checked_add(extra))
            .ok_or("BMP too large")?;
        let size = offset.checked_add(self.bits.len()).ok_or("BMP too large")?;
        let file_size = u32::try_from(size).map_err(|_| "BMP too large")?;
        let bits_offset = u32::try_from(offset).map_err(|_| "BMP too large")?;
        Ok((size, file_size, bits_offset))
    }

    fn palette_entry_size(&self) -> usize {
        if self.palette_offset >= 40 {
            4
        } else {
            3
        }
    }

    pub(crate) fn bmp_len(&self) -> Result<usize> {
        self.layout().map(|(size, ..)| size)
    }

    pub(crate) fn into_bmp(self, palette: Option<&[[u8; 3]]>) -> Result<Vec<u8>> {
        let (size, file_size, bits_offset) = self.layout()?;
        let mut bmp = Vec::with_capacity(size);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&file_size.to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&bits_offset.to_le_bytes());
        bmp.extend_from_slice(self.info);
        if let Some(indices) = self.palette_indices {
            let pal = palette.unwrap_or(&[]);
            let entry_size = self.palette_entry_size();
            for pair in indices.as_chunks::<2>().0 {
                let idx = usize::from(u16::from_le_bytes(*pair));
                let [r, g, b] = pal
                    .get(idx)
                    .copied()
                    .unwrap_or_else(|| default_palette_rgb(idx));
                bmp.extend_from_slice(&[b, g, r, 0][..entry_size]);
            }
        }
        bmp.extend_from_slice(self.bits);
        Ok(bmp)
    }
}

fn default_palette_rgb(idx: usize) -> [u8; 3] {
    const VGA: [[u8; 3]; 16] = [
        [0, 0, 0],
        [128, 0, 0],
        [0, 128, 0],
        [128, 128, 0],
        [0, 0, 128],
        [128, 0, 128],
        [0, 128, 128],
        [192, 192, 192],
        [128, 128, 128],
        [255, 0, 0],
        [0, 255, 0],
        [255, 255, 0],
        [0, 0, 255],
        [255, 0, 255],
        [0, 255, 255],
        [255, 255, 255],
    ];
    if idx < VGA.len() {
        VGA[idx]
    } else {
        let g = (idx & 0xFF) as u8;
        [g, g, g]
    }
}

fn take(data: &[u8], offset: usize, size: usize) -> Result<&[u8]> {
    let end = offset.checked_add(size).ok_or("invalid data size")?;
    data.get(offset..end).ok_or("truncated data")
}

fn read16(data: &[u8], offset: usize) -> Result<u16> {
    let bytes = take(data, offset, 2)?
        .try_into()
        .map_err(|_| "truncated word")?;
    Ok(u16::from_le_bytes(bytes))
}

fn read32(data: &[u8], offset: usize) -> Result<u32> {
    let bytes = take(data, offset, 4)?
        .try_into()
        .map_err(|_| "truncated dword")?;
    Ok(u32::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::normalize_picture;

    fn words(values: &[u16]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn dwords(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn dib() -> Vec<u8> {
        let mut dib = dwords(&[40, 1, 1]);
        dib.extend(words(&[1, 24]));
        dib.resize(40, 0);
        dib.extend([0, 0, 255, 0]);
        dib
    }

    fn wmf_record(function: u16, data: &[u8]) -> Vec<u8> {
        let mut record = dwords(&[(6 + data.len() as u32) / 2]);
        record.extend(words(&[function]));
        record.extend(data);
        record
    }

    fn wmf(extra: u16) -> Vec<u8> {
        let mut bitmap = vec![0; 22];
        bitmap.extend(dib());
        let mut records = wmf_record(extra, &words(&[0]));
        records.extend(wmf_record(0x0f43, &bitmap));
        records.extend(wmf_record(0, &[]));
        let mut file = words(&[1, 9, 0x300]);
        file.extend(dwords(&[(18 + records.len() as u32) / 2]));
        file.resize(18, 0);
        file.extend(records);
        file
    }

    fn emf_record(kind: u32, data: &[u8]) -> Vec<u8> {
        let mut record = dwords(&[kind, 8 + data.len() as u32]);
        record.extend(data);
        record
    }

    fn emf_with_extra(extra: u32, payload: &[u32]) -> Vec<u8> {
        let mut bitmap = dwords(&[0; 10]);
        bitmap.extend(dwords(&[80, 40, 120, 4, 0, 0, 1, 1]));
        bitmap.extend(dib());
        let mut records = emf_record(extra, &dwords(payload));
        records.extend(emf_record(81, &bitmap));
        records.extend(emf_record(14, &dwords(&[0, 0, 20])));
        let mut file = dwords(&[1, 88]);
        file.resize(40, 0);
        file.extend(dwords(&[0x464d_4520, 0, 88 + records.len() as u32, 4]));
        file.resize(88, 0);
        file.extend(records);
        file
    }

    fn emf(extra: u32) -> Vec<u8> {
        emf_with_extra(extra, &[0])
    }

    #[test]
    fn unparseable_mixed_metafiles_still_report_why() {
        let mut broken = wmf(0x0324);
        broken.truncate(broken.len() - 6);
        let size = (broken.len() / 2) as u32;
        broken[6..10].copy_from_slice(&size.to_le_bytes());
        let picture = normalize_picture(broken.clone(), "image");
        assert_eq!(picture.data, broken);
        assert_eq!(
            picture.unsupported.as_deref(),
            Some("WMF missing end record")
        );
    }

    fn converted(data: Vec<u8>) -> Option<String> {
        let picture = normalize_picture(data, "image");
        assert_eq!(
            picture.data.get(..2),
            Some(b"BM".as_slice()),
            "{:?}",
            picture.unsupported
        );
        picture.unsupported
    }

    #[test]
    fn drawing_records_beside_the_bitmap_are_preserved_for_vector_rendering() {
        let emf_poly = emf_with_extra(
            86,
            &[0, 0, 10, 10, 3, 0x0000_0000, 0x0000_000A, 0x000A_0005],
        );
        for raw in [wmf(0x0324), emf_poly] {
            let picture = normalize_picture(raw.clone(), "image");
            assert_eq!(picture.unsupported, None);
            assert_eq!(picture.data, raw);
            assert!(crate::metafile::parse(&picture.data).is_ok());
        }
    }

    #[test]
    fn state_records_beside_the_bitmap_do_not_warn() {
        assert_eq!(converted(wmf(0x0102)), None);
        assert_eq!(converted(emf(18)), None);
    }
}
