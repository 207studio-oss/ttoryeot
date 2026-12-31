use crate::hash::FxHashMap;
use crate::key::KeyBuf;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

const TABLE: &str = include_str!("../data/font-profiles.tsv");

const SYMBOLS: &str = "·「」『』〈〉《》【】※○●□■△▲◇◆☆★→←↑↓…‘’“”、。\u{FF0C}\u{FF0E}\u{FF1A}\u{FF1B}\u{FF01}\u{FF1F}\u{FF08}\u{FF09}\u{FF5E}−–—•◦▶▷◀◁▪▫ㆍ①②③④⑤⑥⑦⑧⑨⑩\u{00A0}\u{2002}\u{2003}\u{2009}\u{3000}⓪⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳㉑㉒㉓㉔㉕㉖㉗㉘㉙㉚⑴⑵⑶⑷⑸⑹⑺⑻⑼⑽⑾⑿⒀⒁⒂㈠㈡㈢㈣㈤㈥㈦㈧㈨㈩㉠㉡㉢㉣㉤㉥㉦㉧㉨㉩㉪㉫㉬㉭ⓐⓑⓒⓓⓔⓕⓖⓗⓘⓙⓚⓛⓜⓝⓞⓟⓠⓡⓢⓣⓤⓥⓦⓧⓨⓩ±×÷≠≤≥≈≡∞∑∏√∫∬∮∂∇∆∠⊥∥∝∴∵∈∉⊂⊃⊆⊇∪∩∅∀∃°′″℃℉‰Åµ∓∙∧∨¬⇒⇐⇔↔↕↗↘↙↖✓✔✕✖✗✘§¶†‡©®™№₩\u{FFE5}€£¢½⅓⅔¼¾ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩαβγδεζηθικλμνξοπρστυφχψωⅠⅡⅢⅣⅤⅥⅦⅧⅨⅩⅪⅫⅰⅱⅲⅳⅴⅵⅶⅷⅸⅹ\u{FF0B}\u{FF0D}\u{FF1D}\u{FF1C}\u{FF1E}\u{FF0F}\u{FF3C}\u{FF5C}\u{FF20}\u{FF03}\u{FF04}\u{FF05}\u{FF3E}\u{FF06}\u{FF0A}\u{FF3F}\u{FF40}\u{FF5B}\u{FF5D}\u{FF3B}\u{FF3D}\u{FF07}\u{FF02}〔〕〖〗〘〙〚〛〝〞〃仝々〆〇〒〓◎◈▣▤▥▦▧▨▩☏☎☜☞♠♡♢♣♤♥♦♧♩♪♫♬♭♯・‧❚∼☀☑☐☒\u{F02D}\u{F046}\u{F06C}\u{F06D}\u{F06E}\u{F06F}\u{F070}\u{F071}\u{F072}\u{F073}\u{F074}\u{F075}\u{F076}\u{F077}\u{F09E}\u{F09F}\u{F0A1}\u{F0A4}\u{F0A7}\u{F0A8}\u{F0AB}\u{F0B7}\u{F0D7}\u{F0D8}\u{F0FC}\u{F0FE}\u{F02B1}\u{F02B2}\u{F02B3}\u{F02B4}\u{F02B5}\u{F02B6}\u{F02B7}\u{F02B8}\u{F02B9}\u{F02BA}";

fn symbol_index(ch: char) -> Option<usize> {
    static INDEX: OnceLock<FxHashMap<char, usize>> = OnceLock::new();
    INDEX
        .get_or_init(|| SYMBOLS.chars().enumerate().map(|(i, c)| (c, i)).collect())
        .get(&ch)
        .copied()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Serif,
    Sans,
    Head,
    Hand,
}

const HAS_LATIN: u8 = 1;
const HAS_SYMBOLS: u8 = 2;
const LATIN: usize = 95;
const BUCKETS: usize = 42;
const ASCII_SAMPLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

fn known(width: f32) -> Option<f32> {
    (!width.is_nan()).then_some(width)
}

fn parse_decimal(text: &str) -> Option<f32> {
    const SCALE: [f32; 8] = [1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7];
    let (negative, digits) = match text.as_bytes() {
        [b'-', rest @ ..] => (true, rest),
        bytes => (false, bytes),
    };
    let mut mantissa = 0u32;
    let mut point = None;
    for (at, &byte) in digits.iter().enumerate() {
        match byte {
            b'0'..=b'9' if digits.len() <= 8 => mantissa = mantissa * 10 + u32::from(byte - b'0'),
            b'.' if digits.len() <= 8 && point.is_none() && at > 0 && at + 1 < digits.len() => {
                point = Some(at);
            }
            _ => return text.parse().ok(),
        }
    }
    if digits.is_empty() || mantissa >= 1 << 24 {
        return text.parse().ok();
    }
    let fraction = point.map_or(0, |at| digits.len() - at - 1);
    let value = mantissa as f32 / SCALE[fraction];
    Some(if negative { -value } else { value })
}

fn width(text: &str) -> f32 {
    parse_decimal(text).unwrap_or(f32::NAN)
}

#[derive(Debug)]
pub struct Profile {
    pub class: Class,
    pub weight: u16,
    pub italic: bool,
    flags: u8,
    hangul: f32,
    hanja: f32,
    latin: [f32; LATIN],
    pool: Arc<[f32]>,
    symbols: Range<u32>,
    hangul_buckets: Range<u32>,
    ascii_mean: f32,
    pub vertical: Option<(f32, f32, f32)>,
}

impl Profile {
    pub fn advance(&self, ch: char) -> Option<f32> {
        let code = ch as u32;
        match code {
            0x20..=0x7E => known(self.latin[(code - 0x20) as usize]),
            0xAC00..=0xD7A3 => {
                if !self.hangul_buckets.is_empty() {
                    let s = (code - 0xAC00) as usize;
                    let idx = ((s % 588) / 28) * 2 + usize::from(s % 28 != 0);
                    if let Some(w) = known(self.slice(&self.hangul_buckets)[idx]) {
                        return Some(w);
                    }
                }
                known(self.hangul)
            }
            0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xD7B0..=0xD7FF => {
                known(self.hangul)
            }
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => {
                known(self.hanja).or(known(self.hangul))
            }
            _ => {
                if let Some(index) = symbol_index(ch) {
                    return known(*self.slice(&self.symbols).get(index)?);
                }
                match code {
                    0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF01..=0xFF60 => {
                        known(self.hanja).or(known(self.hangul))
                    }
                    _ => None,
                }
            }
        }
    }

    fn slice(&self, range: &Range<u32>) -> &[f32] {
        &self.pool[range.start as usize..range.end as usize]
    }

    pub fn bold(&self) -> bool {
        self.class == Class::Head || self.weight >= 600
    }

    pub fn covers_lang(&self, lang: &str) -> bool {
        let hangul = !self.hangul.is_nan();
        match lang {
            "latin" => self.flags & HAS_LATIN != 0,
            "hangul" | "hanja" => hangul,
            "symbol" => self.has_symbols() || hangul,
            _ => hangul || self.flags & HAS_LATIN != 0 || self.has_symbols(),
        }
    }

    pub fn ascii_mean(&self) -> Option<f32> {
        known(self.ascii_mean)
    }

    fn has_symbols(&self) -> bool {
        self.flags & HAS_SYMBOLS != 0
    }
}

fn compute_ascii_mean(latin: &[f32; LATIN]) -> f32 {
    let mut sum = 0.0f32;
    let mut count = 0u32;
    for &b in ASCII_SAMPLE {
        let w = latin[usize::from(b - 0x20)];
        if w > 0.0 {
            sum += w;
            count += 1;
        }
    }
    if count > 0 {
        sum / count as f32
    } else {
        f32::NAN
    }
}

pub struct Profiles {
    profiles: Vec<Profile>,
    names: FxHashMap<String, Vec<usize>>,
}

impl Profiles {
    pub fn builtin() -> &'static Profiles {
        static PROFILES: OnceLock<Profiles> = OnceLock::new();
        PROFILES.get_or_init(|| Profiles::parse(TABLE))
    }

    fn parse(table: &str) -> Profiles {
        let mut profiles = Vec::new();
        let mut names: FxHashMap<String, Vec<usize>> = FxHashMap::default();
        let mut pool: Vec<f32> = Vec::new();
        let unshared: Arc<[f32]> = Arc::from([]);
        for line in table.lines() {
            if line.trim().is_empty() || line.starts_with("# ") || line == "#" {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let (aliases, class, weight_str, hangul, hanja, symbol, latin, vertical, buckets) =
                match fields[..] {
                    [a, b, c, d, e, f, g] => (a, b, c, d, e, f, g, "", ""),
                    [a, b, c, d, e, f, g, h] => (a, b, c, d, e, f, g, h, ""),
                    [a, b, c, d, e, f, g, h, i] => (a, b, c, d, e, f, g, h, i),
                    _ => continue,
                };
            let (weight_num, italic) = match weight_str.strip_suffix('i') {
                Some(w) => (w, true),
                None => (weight_str, false),
            };
            let hangul = width(hangul);
            let mut widths = [f32::NAN; LATIN];
            for (slot, value) in widths.iter_mut().zip(latin.split(',')) {
                *slot = width(value);
            }
            let start = pool.len() as u32;
            if !symbol.is_empty() {
                pool.extend(symbol.split(',').map(width));
            }
            let symbols = start..pool.len() as u32;
            let mut flags = 0;
            if widths.iter().any(|w| !w.is_nan()) {
                flags |= HAS_LATIN;
            }
            if pool[start as usize..].iter().any(|w| !w.is_nan()) {
                flags |= HAS_SYMBOLS;
            }
            if hangul.is_nan() && flags == 0 {
                pool.truncate(start as usize);
                continue;
            }
            let start = pool.len();
            if !buckets.is_empty() {
                pool.extend(buckets.split(',').take(BUCKETS).map(width));
                if pool[start..].iter().all(|w| w.is_nan()) {
                    pool.truncate(start);
                } else {
                    pool.resize(start + BUCKETS, f32::NAN);
                }
            }
            let hangul_buckets = start as u32..pool.len() as u32;
            let vertical: Vec<f32> = vertical.split(',').filter_map(parse_decimal).collect();
            let class = match class {
                "serif" => Class::Serif,
                "head" => Class::Head,
                "hand" => Class::Hand,
                _ => Class::Sans,
            };
            let ascii_mean = compute_ascii_mean(&widths);
            let index = profiles.len();
            profiles.push(Profile {
                class,
                weight: weight_num.parse().unwrap_or(400),
                italic,
                flags,
                hangul,
                hanja: width(hanja),
                latin: widths,
                pool: Arc::clone(&unshared),
                symbols,
                hangul_buckets,
                ascii_mean,
                vertical: match vertical[..] {
                    [ascent, descent, x_height] => Some((ascent, descent, x_height)),
                    _ => None,
                },
            });
            for alias in aliases.split('|') {
                let k = KeyBuf::new(alias).into_string();
                if k.is_empty() {
                    continue;
                }
                let list = names.entry(k).or_default();
                if !list.contains(&index) {
                    list.push(index);
                }
            }
        }
        let pool: Arc<[f32]> = pool.into();
        for profile in &mut profiles {
            profile.pool = Arc::clone(&pool);
        }
        Profiles { profiles, names }
    }

    pub fn find(&self, name: &str) -> Option<&Profile> {
        self.index(name).map(|index| &self.profiles[index])
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.index_styled(name, "other", false, false)
    }

    pub fn index_styled(&self, name: &str, lang: &str, bold: bool, italic: bool) -> Option<usize> {
        self.index_key(&KeyBuf::new(name), lang, bold, italic)
    }

    pub(crate) fn index_key(
        &self,
        base: &KeyBuf,
        lang: &str,
        bold: bool,
        italic: bool,
    ) -> Option<usize> {
        let list = |wanted: bool, suffix: &str| -> &[usize] {
            if !wanted {
                return &[];
            }
            let found = if suffix.is_empty() {
                self.names.get(base.as_str())
            } else {
                self.names.get(base.with_suffix(suffix).as_str())
            };
            found.map_or(&[], Vec::as_slice)
        };
        let target_weight = if bold { 700i32 } else { 400i32 };
        [
            list(true, ""),
            list(bold && italic, "bolditalic"),
            list(bold, "bold"),
            list(italic, "italic"),
        ]
        .into_iter()
        .flatten()
        .copied()
        .filter(|&idx| self.profiles[idx].covers_lang(lang))
        .min_by_key(|&idx| {
            let p = &self.profiles[idx];
            (
                p.italic != italic,
                (i32::from(p.weight) - target_weight).abs(),
                p.italic,
                p.hangul.is_nan(),
                !p.has_symbols(),
                idx,
            )
        })
    }

    pub fn get(&self, index: usize) -> &Profile {
        &self.profiles[index]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_parser_matches_std() {
        let mut texts: Vec<String> = (0..=30_000)
            .flat_map(|n| {
                let value = f64::from(n) / 10_000.0;
                [
                    format!("{value}"),
                    format!("{value:.4}"),
                    format!("-{value}"),
                ]
            })
            .collect();
        texts.extend(
            [
                "",
                "-",
                ".",
                ".5",
                "5.",
                "1e-3",
                "+1",
                "1.2.3",
                "x",
                "16777217",
                "0.123456789",
                "99999999",
            ]
            .map(String::from),
        );
        for text in texts {
            assert_eq!(
                parse_decimal(&text).map(f32::to_bits),
                text.parse::<f32>().ok().map(f32::to_bits),
                "{text:?}"
            );
        }
    }

    #[test]
    fn row_parses_classes_and_widths() {
        let table = "# 머리\nNarrow Hand|좁은손\thand\t400\t0.6\t\t0.7\t0.3,0.4\n";
        let profiles = Profiles::parse(table);
        let profile = profiles.find("좁은 손").expect("name match ignores spaces");
        assert_eq!(profile.class, Class::Hand);
        assert_eq!(profile.advance('가'), Some(0.6));
        assert_eq!(profile.advance('漢'), Some(0.6));
        assert_eq!(profile.advance('·'), Some(0.7));
        assert_eq!(profile.advance('「'), None);
        assert_eq!(profile.advance(' '), Some(0.3));
        assert_eq!(profile.advance('!'), Some(0.4));
        assert_eq!(profile.advance('A'), None);
    }

    #[test]
    fn builtin_table_has_the_reported_fonts() {
        let profiles = Profiles::builtin();
        let saeeum = profiles.find("강원교육새음 Medium").expect("강원교육새음");
        assert_eq!(saeeum.class, Class::Hand);
        assert!(saeeum.hangul < 0.7);
        assert_eq!(
            profiles.find("KoPubWorld바탕체 Medium").map(|p| p.class),
            Some(Class::Serif)
        );
        assert_eq!(
            profiles.find("HY헤드라인M").map(|p| p.class),
            Some(Class::Head)
        );
    }

    #[test]
    fn builtin_table_distinguishes_weights_italics_symbols_hft_and_proportional_hangul() {
        let profiles = Profiles::builtin();
        let mg_reg = profiles
            .index_styled("맑은 고딕", "latin", false, false)
            .expect("Malgun Regular");
        let mg_bold = profiles
            .index_styled("맑은 고딕", "latin", true, false)
            .expect("Malgun Bold");
        assert_ne!(mg_reg, mg_bold);
        assert_eq!(profiles.get(mg_reg).weight, 400);
        assert_eq!(profiles.get(mg_bold).weight, 700);
        assert_ne!(
            profiles.get(mg_reg).advance('A'),
            profiles.get(mg_bold).advance('A')
        );

        let tnr_reg = profiles
            .index_styled("Times New Roman", "latin", false, false)
            .expect("TNR Regular");
        let tnr_it = profiles
            .index_styled("Times New Roman", "latin", false, true)
            .expect("TNR Italic");
        assert_ne!(tnr_reg, tnr_it);
        assert!(profiles.get(tnr_it).italic);
        assert_ne!(
            profiles.get(tnr_reg).advance('a'),
            profiles.get(tnr_it).advance('a')
        );

        let poppy = profiles
            .index_styled("HCI Poppy", "latin", false, false)
            .expect("HCI Poppy HFT");
        assert!(profiles.get(poppy).advance('A').is_some());
        assert!(
            profiles
                .index_styled("HCI Poppy", "hangul", false, false)
                .is_none()
        );

        let hash_font = profiles
            .index_styled("#견고딕", "latin", false, false)
            .expect("#견고딕 HFT");
        assert!(profiles.get(hash_font).advance('A').is_some());

        let hcr = profiles
            .index_styled("함초롬바탕", "symbol", false, false)
            .expect("HCR Batang");
        for ch in ['⑪', '±', 'α', 'Ⅰ', '\u{3000}', '\u{00A0}'] {
            assert!(
                profiles.get(hcr).advance(ch).is_some(),
                "missing symbol {ch:?}"
            );
        }

        let sam = profiles
            .index_styled("휴먼굵은샘체", "hangul", false, false)
            .expect("휴먼굵은샘체");
        let ga = profiles.get(sam).advance('가').unwrap();
        let gae = profiles.get(sam).advance('개').unwrap();
        assert!(
            (gae - ga).abs() > 0.05,
            "expected proportional hangul: 가={ga} 개={gae}"
        );
    }
}
