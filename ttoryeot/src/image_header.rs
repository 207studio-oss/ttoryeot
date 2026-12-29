pub(crate) struct Expanded {
    pub bytes: u64,
    pub retained: bool,
}

pub(crate) fn png(data: &[u8]) -> Option<Expanded> {
    let ihdr = data
        .strip_prefix(b"\x89PNG\r\n\x1a\n")?
        .first_chunk::<18>()?;
    let [
        _,
        _,
        _,
        _,
        b'I',
        b'H',
        b'D',
        b'R',
        w0,
        w1,
        w2,
        w3,
        h0,
        h1,
        h2,
        h3,
        depth,
        color,
    ] = *ihdr
    else {
        return None;
    };
    let channels = match color {
        0 | 4 => 2,
        2 | 3 | 6 => 4,
        _ => return None,
    };
    let wide = depth == 16;
    Some(expanded(
        u32::from_be_bytes([w0, w1, w2, w3]),
        u32::from_be_bytes([h0, h1, h2, h3]),
        channels * if wide { 2 } else { 1 },
        wide,
    ))
}

pub(crate) fn gif(data: &[u8]) -> Option<Expanded> {
    let screen = data.first_chunk::<13>()?;
    if !matches!(&screen[..6], b"GIF87a" | b"GIF89a") {
        return None;
    }
    let palette = match screen[10] {
        packed if packed & 0x80 != 0 => 3 * (2 << (packed & 7)),
        _ => 0,
    };
    let mut rest = data.get(screen.len() + palette..)?;
    loop {
        let (&block, tail) = rest.split_first()?;
        match block {
            0x21 => {
                rest = tail.get(1..)?;
                loop {
                    let (&length, tail) = rest.split_first()?;
                    rest = tail.get(usize::from(length)..)?;
                    if length == 0 {
                        break;
                    }
                }
            }
            0x2C => {
                let &[_, _, _, _, w0, w1, h0, h1] = tail.first_chunk::<8>()?;
                let area = |width: [u8; 2], height: [u8; 2]| {
                    u32::from(u16::from_le_bytes(width)) * u32::from(u16::from_le_bytes(height))
                };
                let pixels = area([screen[6], screen[7]], [screen[8], screen[9]])
                    .max(area([w0, w1], [h0, h1]));
                return Some(expanded(pixels, 1, 4, true));
            }
            _ => return None,
        }
    }
}

pub(crate) fn webp(data: &[u8]) -> Option<Expanded> {
    if data.get(..4)? != b"RIFF" || data.get(8..12)? != b"WEBP" {
        return None;
    }
    let body = data.get(20..)?;
    let (width, height) = match data.get(12..16)? {
        b"VP8 " => {
            let &[_, _, _, _, _, _, w0, w1, h0, h1] = body.first_chunk::<10>()?;
            let side = |bytes| u32::from(u16::from_le_bytes(bytes) & 0x3FFF);
            (side([w0, w1]), side([h0, h1]))
        }
        b"VP8L" => {
            let &[_, b0, b1, b2, b3] = body.first_chunk::<5>()?;
            let bits = u32::from_le_bytes([b0, b1, b2, b3]);
            ((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
        }
        b"VP8X" => {
            let &[_, _, _, _, w0, w1, w2, h0, h1, h2] = body.first_chunk::<10>()?;
            (
                u32::from_le_bytes([w0, w1, w2, 0]) + 1,
                u32::from_le_bytes([h0, h1, h2, 0]) + 1,
            )
        }
        _ => return None,
    };
    Some(expanded(width, height, 4, true))
}

fn expanded(width: u32, height: u32, bytes_per_pixel: u64, retained: bool) -> Expanded {
    Expanded {
        bytes: (u64::from(width) * u64::from(height)).saturating_mul(bytes_per_pixel),
        retained,
    }
}
