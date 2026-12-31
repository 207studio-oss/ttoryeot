use flate2::read::DeflateDecoder;
use std::io::Read;
use std::sync::OnceLock;

const LOW_DEFLATE: &[u8] = include_bytes!("hnc_low.deflate");

static LOW_TABLE: OnceLock<Vec<u32>> = OnceLock::new();

fn low_table() -> &'static [u32] {
    LOW_TABLE.get_or_init(|| {
        let mut raw = Vec::with_capacity(0x8000 * 4);
        let mut decoder = DeflateDecoder::new(LOW_DEFLATE);
        let _ = decoder.read_to_end(&mut raw);
        let mut table = Vec::with_capacity(0x8000);
        for chunk in raw.as_chunks::<4>().0 {
            table.push(u32::from_le_bytes(*chunk));
        }
        table
    })
}

const CHO_MODERN: [i8; 32] = [
    -1, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, -1, -1, -1, -1, -1,
    -1, -1, -1, -1, -1, -1,
];

const JUNG_MODERN: [i8; 32] = [
    -1, -1, -1, 0, 1, 2, 3, 4, -1, -1, 5, 6, 7, 8, 9, 10, -1, -1, 11, 12, 13, 14, 15, 16, -1, -1,
    17, 18, 19, 20, -1, -1,
];

const JONG_MODERN: [i8; 32] = [
    -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, -1, 17, 18, 19, 20, 21, 22, 23,
    24, 25, 26, 27, -1, -1,
];

const CHO_JAMO: [u16; 32] = [
    0x111E, 0, 0x1100, 0x1101, 0x1102, 0x1103, 0x1104, 0x1105, 0x1106, 0x1107, 0x1108, 0x1109,
    0x110A, 0x110B, 0x110C, 0x110D, 0x110E, 0x110F, 0x1110, 0x1111, 0x1112, 0x1120, 0x1121, 0x1127,
    0x112B, 0x112D, 0x112F, 0x1132, 0x1136, 0x1140, 0x114C, 0x1158,
];

const JUNG_JAMO: [u16; 32] = [
    0x116D, 0x1175, 0, 0x1161, 0x1162, 0x1163, 0x1164, 0x1165, 0x1176, 0x117E, 0x1166, 0x1167,
    0x1168, 0x1169, 0x116A, 0x116B, 0x1184, 0x1185, 0x116C, 0x116D, 0x116E, 0x116F, 0x1170, 0x1171,
    0x1188, 0x1191, 0x1172, 0x1173, 0x1174, 0x1175, 0x119E, 0x11A1,
];

const JONG_JAMO: [u16; 32] = [
    0x11D9, 0, 0x11A8, 0x11A9, 0x11AA, 0x11AB, 0x11AC, 0x11AD, 0x11AE, 0x11AF, 0x11B0, 0x11B1,
    0x11B2, 0x11B3, 0x11B4, 0x11B5, 0x11B6, 0x11B7, 0x11C7, 0x11B8, 0x11B9, 0x11BA, 0x11BB, 0x11BC,
    0x11BD, 0x11BE, 0x11BF, 0x11C0, 0x11C1, 0x11C2, 0x11EB, 0x11F0,
];

const COMPAT_CHO: [u16; 19] = [
    0x3131, 0x3132, 0x3134, 0x3137, 0x3138, 0x3139, 0x3141, 0x3142, 0x3143, 0x3145, 0x3146, 0x3147,
    0x3148, 0x3149, 0x314A, 0x314B, 0x314C, 0x314D, 0x314E,
];

const COMPAT_JUNG: [u16; 21] = [
    0x314F, 0x3150, 0x3151, 0x3152, 0x3153, 0x3154, 0x3155, 0x3156, 0x3157, 0x3158, 0x3159, 0x315A,
    0x315B, 0x315C, 0x315D, 0x315E, 0x315F, 0x3160, 0x3161, 0x3162, 0x3163,
];

pub fn decode_code(code: u16, out: &mut String) {
    if (0x0020..=0x007E).contains(&code) {
        out.push(char::from(code as u8));
        return;
    }
    if code < 0x8000 {
        if let Some(&cp) = low_table().get(usize::from(code))
            && cp != 0
            && let Some(ch) = char::from_u32(cp)
        {
            out.push(ch);
        }
        return;
    }
    let c = usize::from((code >> 10) & 0x1F);
    let v = usize::from((code >> 5) & 0x1F);
    let t = usize::from(code & 0x1F);
    let cm = CHO_MODERN[c];
    let vm = JUNG_MODERN[v];
    let tm = JONG_MODERN[t];
    if cm >= 0 && vm >= 0 && tm >= 0 {
        let syllable =
            0xAC00 + (u32::from(cm as u16) * 21 + u32::from(vm as u16)) * 28 + u32::from(tm as u16);
        if let Some(ch) = char::from_u32(syllable) {
            out.push(ch);
        }
        return;
    }
    if cm >= 0 && v == 2 && t == 1 {
        if let Some(ch) = char::from_u32(u32::from(COMPAT_CHO[cm as usize])) {
            out.push(ch);
        }
        return;
    }
    if c == 1 && vm >= 0 && t == 1 {
        if let Some(ch) = char::from_u32(u32::from(COMPAT_JUNG[vm as usize])) {
            out.push(ch);
        }
        return;
    }
    for jamo in [CHO_JAMO[c], JUNG_JAMO[v], JONG_JAMO[t]] {
        if jamo != 0
            && let Some(ch) = char::from_u32(u32::from(jamo))
        {
            out.push(ch);
        }
    }
}

pub fn decode_be_bytes(raw: &[u8]) -> String {
    let slice = match raw.iter().position(|&b| b == 0) {
        Some(end) => &raw[..end],
        None => raw,
    };
    let mut out = String::with_capacity(slice.len());
    let mut i = 0;
    while i < slice.len() {
        let b = slice[i];
        if b < 0x80 {
            if b >= 0x20 {
                out.push(char::from(b));
            }
            i += 1;
        } else if i + 1 < slice.len() {
            let code = u16::from_be_bytes([b, slice[i + 1]]);
            decode_code(code, &mut out);
            i += 2;
        } else {
            break;
        }
    }
    out
}

pub fn decode_le_words(raw: &[u8]) -> String {
    let mut out = String::new();
    for chunk in raw.as_chunks::<2>().0 {
        let code = u16::from_le_bytes(*chunk);
        if code == 0 {
            break;
        }
        decode_code(code, &mut out);
    }
    out
}
