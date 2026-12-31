use crate::fonts::{FaceId, FontBook, key};
use crate::key::KeyBuf;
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
    glyph_profiles: OnceLock<Vec<usize>>,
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
        let name = KeyBuf::new(name);
        self.target_key(name.as_str(), kind, lang)
    }

    fn target_key(&self, name: &str, kind: i32, lang: &str) -> Option<&str> {
        if lang == "latin"
            && let Some(target) = self.legacy_latin.get(name)
        {
            return Some(target);
        }
        if kind == 2
            && let Some((target, latin_only)) = self.hft.get(name)
            && (!latin_only || lang == "latin")
        {
            return Some(target);
        }
        self.ttf.get(name).map(String::as_str)
    }

    pub fn candidates(&self, face: &FontFace, lang: &str) -> Vec<String> {
        self.candidate_names(face, lang)
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect()
    }

    fn candidate_names<'a>(&'a self, face: &'a FontFace, lang: &str) -> Vec<(&'a str, KeyBuf)> {
        let mut out = Vec::new();
        let face_key = KeyBuf::new(&face.name);
        let face_key = face_key.as_str();
        add_name(&mut out, Some(&face.name));
        add_name(&mut out, face.default_name.as_deref());
        add_name(&mut out, self.alias.get(face_key).map(String::as_str));
        add_name(&mut out, self.missing.get(face_key).map(String::as_str));
        add_name(&mut out, self.target_key(face_key, face.face_type, lang));
        add_name(&mut out, face.alt_name.as_deref());
        if let Some(alt) = &face.alt_name {
            add_name(&mut out, self.target(alt, face.alt_type, lang));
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
        self.profile_for_style(face, lang, false, false)
    }

    pub fn profile_for_style(
        &self,
        face: &FontFace,
        lang: &str,
        bold: bool,
        italic: bool,
    ) -> Option<usize> {
        profile_of(&self.candidate_names(face, lang), lang, bold, italic)
    }

    pub fn fallback_profile_for_style(
        &self,
        face: &FontFace,
        lang: &str,
        bold: bool,
        italic: bool,
    ) -> Option<usize> {
        let profiles = Profiles::builtin();
        let family = self.family(&face.name);
        self.fallbacks(family)
            .iter()
            .find_map(|name| profiles.index_styled(name, lang, bold, italic))
    }

    pub fn fallback_glyph_advance(&self, ch: char) -> Option<f32> {
        let profiles = Profiles::builtin();
        self.glyph_profiles
            .get_or_init(|| {
                self.fallback_glyph
                    .iter()
                    .map(String::as_str)
                    .chain(["한컴바탕", "한컴돋움"])
                    .filter_map(|name| profiles.index(name))
                    .collect()
            })
            .iter()
            .find_map(|&index| profiles.get(index).advance(ch))
    }

    pub fn primary_fallback_installed(
        &self,
        fonts: &FontBook,
        face: &FontFace,
        bold: bool,
        italic: bool,
    ) -> bool {
        let primary: &[&str] = match self.family(&face.name) {
            Family::Serif => &["함초롬바탕", "HCR Batang"],
            Family::Gothic | Family::Hand => &["함초롬돋움", "HCR Dotum"],
            Family::Gungseo => &["궁서"],
        };
        primary
            .iter()
            .any(|name| fonts.find_styled(name, bold, italic).is_some())
    }

    pub fn direct_match(
        &self,
        fonts: &FontBook,
        face: &FontFace,
        lang: &str,
        bold: bool,
        italic: bool,
    ) -> Option<(FaceId, bool, bool)> {
        let profiles = Profiles::builtin();
        let mut names = Vec::new();
        let face_key = KeyBuf::new(&face.name);
        add_name(&mut names, Some(&face.name));
        add_name(&mut names, face.default_name.as_deref());
        add_name(
            &mut names,
            self.alias.get(face_key.as_str()).map(String::as_str),
        );
        let face_prof = profiles.index_key(&face_key, lang, bold, italic);
        if let Some(ttf_target) = self.ttf.get(face_key.as_str()) {
            let target_prof = profiles.index_styled(ttf_target, lang, bold, italic);
            if face_prof.is_none() || face_prof == target_prof {
                add_name(&mut names, Some(ttf_target));
            }
        }
        if face_prof.is_none() {
            add_name(
                &mut names,
                self.missing.get(face_key.as_str()).map(String::as_str),
            );
        }
        find_named(fonts, &names, bold, italic)
    }

    pub fn resolve(
        &self,
        fonts: &FontBook,
        face: &FontFace,
        lang: &str,
        bold: bool,
    ) -> Option<(FaceId, bool)> {
        self.resolve_styled(fonts, face, lang, bold, false)
            .map(|(id, is_bold, _)| (id, is_bold))
    }

    pub fn resolve_styled(
        &self,
        fonts: &FontBook,
        face: &FontFace,
        lang: &str,
        bold: bool,
        italic: bool,
    ) -> Option<(FaceId, bool, bool)> {
        let candidates = self.candidate_names(face, lang);
        if let Some(hit) = find_named(fonts, &candidates, bold, italic) {
            return Some(hit);
        }
        let family = match profile_of(&candidates, lang, bold, italic)
            .map(|index| Profiles::builtin().get(index).class)
        {
            Some(Class::Hand) => Family::Hand,
            _ => self.family(&face.name),
        };
        let gothic: &[String] = if family == Family::Hand {
            &self.fallback_gothic
        } else {
            &[]
        };
        let fallbacks = self
            .fallbacks(family)
            .iter()
            .chain(gothic)
            .chain(&self.fallback_glyph);
        [true, false].into_iter().find_map(|embedded| {
            fallbacks.clone().find_map(|name| {
                if embedded {
                    fonts.find_embedded_styled(name, bold, italic)
                } else {
                    fonts.find_installed_styled(name, bold, italic)
                }
            })
        })
    }
}

fn add_name<'a>(out: &mut Vec<(&'a str, KeyBuf)>, name: Option<&'a str>) {
    if let Some(name) = name
        && !name.is_empty()
    {
        let key = KeyBuf::new(name);
        if !out.iter().any(|(_, seen)| seen.as_str() == key.as_str()) {
            out.push((name, key));
        }
    }
}

fn profile_of(names: &[(&str, KeyBuf)], lang: &str, bold: bool, italic: bool) -> Option<usize> {
    let profiles = Profiles::builtin();
    names
        .iter()
        .find_map(|(_, key)| profiles.index_key(key, lang, bold, italic))
}

fn find_named(
    fonts: &FontBook,
    names: &[(&str, KeyBuf)],
    bold: bool,
    italic: bool,
) -> Option<(FaceId, bool, bool)> {
    [true, false].into_iter().find_map(|embedded| {
        names
            .iter()
            .find_map(|(_, key)| fonts.pick_key(key.as_str(), bold, italic, embedded))
    })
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
