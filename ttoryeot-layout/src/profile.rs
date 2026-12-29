use crate::fonts::key;
use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../data/font-profiles.tsv");

const SYMBOLS: &str =
    "·「」『』〈〉《》【】※○●□■△▲◇◆☆★→←↑↓…‘’“”、。，．：；！？（）～−–—•◦▶▷◀◁▪▫ㆍ①②③④⑤⑥⑦⑧⑨⑩";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Serif,
    Sans,
    Head,
    Hand,
}

#[derive(Debug)]
pub struct Profile {
    pub class: Class,
    pub weight: u16,
    hangul: f32,
    hanja: Option<f32>,
    symbols: Vec<Option<f32>>,
    latin: [Option<f32>; 95],
    pub vertical: Option<(f32, f32, f32)>,
}

impl Profile {
    pub fn advance(&self, ch: char) -> Option<f32> {
        let code = ch as u32;
        match code {
            0x20..=0x7E => self.latin[(code - 0x20) as usize],
            0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7A3
            | 0xD7B0..=0xD7FF => Some(self.hangul),
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => self.hanja.or(Some(self.hangul)),
            _ => SYMBOLS
                .chars()
                .position(|symbol| symbol == ch)
                .and_then(|index| self.symbols.get(index).copied().flatten()),
        }
    }

    pub fn bold(&self) -> bool {
        self.class == Class::Head || self.weight >= 600
    }
}

pub struct Profiles {
    profiles: Vec<Profile>,
    names: HashMap<String, usize>,
}

impl Profiles {
    pub fn builtin() -> &'static Profiles {
        static PROFILES: OnceLock<Profiles> = OnceLock::new();
        PROFILES.get_or_init(|| Profiles::parse(TABLE))
    }

    fn parse(table: &str) -> Profiles {
        let mut profiles = Vec::new();
        let mut names = HashMap::new();
        for line in table.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let (aliases, class, weight, hangul, hanja, symbol, latin, vertical) = match fields[..]
            {
                [a, b, c, d, e, f, g] => (a, b, c, d, e, f, g, ""),
                [a, b, c, d, e, f, g, h] => (a, b, c, d, e, f, g, h),
                _ => continue,
            };
            let vertical: Vec<f32> = vertical.split(',').filter_map(|v| v.parse().ok()).collect();
            let Ok(hangul) = hangul.parse::<f32>() else {
                continue;
            };
            let class = match class {
                "serif" => Class::Serif,
                "head" => Class::Head,
                "hand" => Class::Hand,
                _ => Class::Sans,
            };
            let mut widths = [None; 95];
            for (slot, value) in widths.iter_mut().zip(latin.split(',')) {
                *slot = value.parse().ok();
            }
            let index = profiles.len();
            profiles.push(Profile {
                class,
                weight: weight.parse().unwrap_or(400),
                hangul,
                hanja: hanja.parse().ok(),
                symbols: symbol.split(',').map(|value| value.parse().ok()).collect(),
                latin: widths,
                vertical: match vertical[..] {
                    [ascent, descent, x_height] => Some((ascent, descent, x_height)),
                    _ => None,
                },
            });
            for alias in aliases.split('|') {
                names.entry(key(alias)).or_insert(index);
            }
        }
        Profiles { profiles, names }
    }

    pub fn find(&self, name: &str) -> Option<&Profile> {
        self.names
            .get(&key(name))
            .map(|&index| &self.profiles[index])
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.names.get(&key(name)).copied()
    }

    pub fn get(&self, index: usize) -> &Profile {
        &self.profiles[index]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
