use crate::fonts::{FaceId, FontBook, key};
use crate::profile::{Class, Profiles};
use hwp_model::FontFace;
use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../data/font-subst.tsv");

#[derive(Default)]
pub struct Rules {
    legacy_latin: HashMap<String, String>,
    hft: HashMap<String, (String, bool)>,
    ttf: HashMap<String, String>,
    alias: HashMap<String, String>,
    missing: HashMap<String, String>,
    serif_words: Vec<String>,
    gungseo_words: Vec<String>,
    pub fallback_serif: Vec<String>,
    pub fallback_gungseo: Vec<String>,
    pub fallback_gothic: Vec<String>,
    pub fallback_hand: Vec<String>,
    pub fallback_glyph: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    Serif,
    Gungseo,
    Gothic,
    Hand,
}

impl Rules {
    pub fn builtin() -> &'static Rules {
        static RULES: OnceLock<Rules> = OnceLock::new();
        RULES.get_or_init(|| Rules::parse(TABLE))
    }

    fn parse(table: &str) -> Rules {
        let mut rules = Rules::default();
        for line in table.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let mut fields = line.split('\t');
            let (Some(kind), Some(name), Some(value)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let value = value.to_string();
            match kind {
                "legacy-latin" => {
                    rules.legacy_latin.entry(key(name)).or_insert(value);
                }
                "hft" => {
                    rules.hft.entry(key(name)).or_insert((value, false));
                }
                "hft-latin" => {
                    rules.hft.entry(key(name)).or_insert((value, true));
                }
                "ttf" => {
                    rules.ttf.entry(key(name)).or_insert(value);
                }
                "missing" => {
                    rules.missing.entry(key(name)).or_insert(value);
                }
                "alias" => {
                    rules.alias.entry(key(name)).or_insert(value);
                }
                "serif-word" => rules.serif_words.push(name.to_lowercase()),
                "gungseo-word" => rules.gungseo_words.push(name.to_lowercase()),
                "fallback-serif" => rules.fallback_serif.push(name.to_string()),
                "fallback-gungseo" => rules.fallback_gungseo.push(name.to_string()),
                "fallback-gothic" => rules.fallback_gothic.push(name.to_string()),
                "fallback-hand" => rules.fallback_hand.push(name.to_string()),
                "fallback-glyph" => rules.fallback_glyph.push(name.to_string()),
                _ => {}
            }
        }
        rules
    }

    pub fn target(&self, name: &str, kind: i32, lang: &str) -> Option<&str> {
        let name = key(name);
        if lang == "latin"
            && let Some(target) = self.legacy_latin.get(&name)
        {
            return Some(target);
        }
        if kind == 2
            && let Some((target, latin_only)) = self.hft.get(&name)
            && (!latin_only || lang == "latin")
        {
            return Some(target);
        }
        self.ttf.get(&name).map(String::as_str)
    }

    pub fn candidates(&self, face: &FontFace, lang: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |name: Option<&str>| {
            if let Some(name) = name
                && !name.is_empty()
                && !out.iter().any(|seen| key(seen) == key(name))
            {
                out.push(name.to_string());
            }
        };
        add(Some(&face.name));
        add(face.default_name.as_deref());
        add(self.alias.get(&key(&face.name)).map(String::as_str));
        add(self.missing.get(&key(&face.name)).map(String::as_str));
        add(self.target(&face.name, face.face_type, lang));
        add(face.alt_name.as_deref());
        if let Some(alt) = &face.alt_name {
            add(self.target(alt, face.alt_type, lang));
        }
        out
    }

    pub fn family(&self, name: &str) -> Family {
        let name = name.to_lowercase();
        if self.gungseo_words.iter().any(|word| name.contains(word)) {
            Family::Gungseo
        } else if self.serif_words.iter().any(|word| name.contains(word)) {
            Family::Serif
        } else {
            Family::Gothic
        }
    }

    pub fn fallbacks(&self, family: Family) -> &[String] {
        match family {
            Family::Serif => &self.fallback_serif,
            Family::Gungseo => &self.fallback_gungseo,
            Family::Gothic => &self.fallback_gothic,
            Family::Hand => &self.fallback_hand,
        }
    }

    pub fn profile_for(&self, face: &FontFace, lang: &str) -> Option<usize> {
        let profiles = Profiles::builtin();
        self.candidates(face, lang)
            .iter()
            .find_map(|name| profiles.index(name))
    }

    pub fn resolve(
        &self,
        fonts: &FontBook,
        face: &FontFace,
        lang: &str,
        bold: bool,
    ) -> Option<(FaceId, bool)> {
        let candidates = self.candidates(face, lang);
        if let Some(hit) = candidates
            .iter()
            .find_map(|name| fonts.find_embedded(name, bold))
        {
            return Some(hit);
        }
        if let Some(hit) = candidates
            .iter()
            .find_map(|name| fonts.find_installed(name, bold))
        {
            return Some(hit);
        }
        let family = match self
            .profile_for(face, lang)
            .map(|index| Profiles::builtin().get(index).class)
        {
            Some(Class::Hand) => Family::Hand,
            _ => self.family(&face.name),
        };
        let mut fallbacks: Vec<&String> = self.fallbacks(family).iter().collect();
        if family == Family::Hand {
            fallbacks.extend(&self.fallback_gothic);
        }
        fallbacks.extend(&self.fallback_glyph);
        fallbacks
            .iter()
            .find_map(|name| fonts.find_embedded(name, bold))
            .or_else(|| {
                fallbacks
                    .iter()
                    .find_map(|name| fonts.find_installed(name, bold))
            })
            .or_else(|| fonts.any_face().map(|id| (id, false)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_loads_every_rule() {
        let rules = Rules::builtin();
        assert_eq!(rules.legacy_latin.len(), 35);
        assert_eq!(rules.hft.len(), 117);
        assert_eq!(rules.ttf.len(), 19);
    }

    #[test]
    fn missing_glyphs_fall_back_to_hamchorom_dotum_first() {
        assert_eq!(
            Rules::builtin().fallback_glyph.first().map(String::as_str),
            Some("함초롬돋움")
        );
    }

    #[test]
    fn target_follows_lookup_order() {
        let rules = Rules::builtin();
        assert_eq!(
            rules.target("HCI Poppy", 0, "latin"),
            Some("Palatino Linotype")
        );
        assert_eq!(
            rules.target("HCI Poppy", 2, "hangul"),
            Some("Palatino Linotype")
        );
        assert_eq!(rules.target("HCI Tulip", 2, "hangul"), None);
        assert_eq!(rules.target("한양그래픽", 1, "hangul"), None);
        assert_eq!(rules.target("한양그래픽", 2, "hangul"), Some("굴림"));
        assert_eq!(rules.target("Gulim", 0, "hangul"), Some("굴림"));
    }

    #[test]
    fn missing_font_falls_back_to_what_hancom_drew() {
        let rules = Rules::builtin();
        let names = rules.candidates(&FontFace::new("바탕".to_string()), "hangul");
        assert_eq!(names[..2], ["바탕".to_string(), "한컴바탕".to_string()]);
        let names = rules.candidates(&FontFace::new("돋움".to_string()), "hangul");
        assert_eq!(names[..2], ["돋움".to_string(), "한컴돋움".to_string()]);
        let names = rules.candidates(&FontFace::new("한양신명조".to_string()), "symbol");
        assert_eq!(
            names[..2],
            ["한양신명조".to_string(), "한컴바탕".to_string()]
        );
    }

    #[test]
    fn family_reads_name_words() {
        let rules = Rules::builtin();
        assert_eq!(rules.family("휴먼명조"), Family::Serif);
        assert_eq!(rules.family("한양궁서"), Family::Gungseo);
        assert_eq!(rules.family("맑은 고딕"), Family::Gothic);
    }
}
