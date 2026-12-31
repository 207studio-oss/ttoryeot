use crate::xml::Node;
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub(crate) struct Theme {
    pub colors: BTreeMap<String, u32>,
    pub major_latin: Option<String>,
    pub minor_latin: Option<String>,
    pub major_ea: Option<String>,
    pub minor_ea: Option<String>,
}

impl Theme {
    pub fn parse(root: &Node) -> Self {
        let mut theme = Self::default();
        if let Some(scheme) = root.find("clrScheme") {
            for child in &scheme.children {
                if let Some(rgb) = extract_clr_node(child) {
                    theme.colors.insert(child.name.clone(), rgb);
                }
            }
            for (alias, base) in [
                ("text1", "dk1"),
                ("tx1", "dk1"),
                ("background1", "lt1"),
                ("bg1", "lt1"),
                ("text2", "dk2"),
                ("tx2", "dk2"),
                ("background2", "lt2"),
                ("bg2", "lt2"),
                ("hyperlink", "hlink"),
                ("followedHyperlink", "folHlink"),
            ] {
                if let Some(&rgb) = theme.colors.get(base) {
                    theme.colors.insert(alias.to_string(), rgb);
                }
            }
        }
        if let Some(fonts) = root.find("fontScheme") {
            if let Some(major) = fonts.first("majorFont") {
                theme.major_latin = major
                    .first("latin")
                    .and_then(|n| n.attr("typeface"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                theme.major_ea = pick_ea_font(major);
            }
            if let Some(minor) = fonts.first("minorFont") {
                theme.minor_latin = minor
                    .first("latin")
                    .and_then(|n| n.attr("typeface"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                theme.minor_ea = pick_ea_font(minor);
            }
        }
        theme
    }

    pub fn resolve_theme_font(&self, key: &str) -> Option<String> {
        match key {
            "majorHAnsi" | "majorAscii" | "majorBidi" => self.major_latin.clone(),
            "minorHAnsi" | "minorAscii" | "minorBidi" => self.minor_latin.clone(),
            "majorEastAsia" => self.major_ea.clone().or_else(|| self.major_latin.clone()),
            "minorEastAsia" => self.minor_ea.clone().or_else(|| self.minor_latin.clone()),
            _ => None,
        }
    }

    pub fn resolve_w_color(
        &self,
        node: &Node,
        val_attr: &str,
        theme_attr: &str,
        tint_attr: &str,
        shade_attr: &str,
    ) -> Option<u32> {
        if let Some(rgb) = node.attr(val_attr).and_then(parse_hex6) {
            return Some(rgb);
        }
        let name = node.attr(theme_attr)?;
        let base = *self.colors.get(name)?;
        let mut rgb = base;
        if let Some(tint) = node.attr(tint_attr).and_then(parse_hex_u8) {
            rgb = apply_tint(rgb, f64::from(tint) / 255.0);
        }
        if let Some(shade) = node.attr(shade_attr).and_then(parse_hex_u8) {
            rgb = apply_shade(rgb, f64::from(shade) / 255.0);
        }
        Some(rgb)
    }

    pub fn resolve_drawing_fill(&self, parent: &Node) -> Option<u32> {
        if parent.first("noFill").is_some() {
            return None;
        }
        let solid = parent.first("solidFill")?;
        self.resolve_a_color(solid)
    }

    pub fn resolve_a_color(&self, holder: &Node) -> Option<u32> {
        if let Some(srgb) = holder.first("srgbClr") {
            let base = srgb.attr("val").and_then(parse_hex6)?;
            return Some(apply_a_transforms(base, srgb));
        }
        if let Some(scheme) = holder.first("schemeClr") {
            let name = scheme.attr("val")?;
            let base = *self.colors.get(name)?;
            return Some(apply_a_transforms(base, scheme));
        }
        if let Some(sys) = holder.first("sysClr") {
            let base = sys.attr("lastClr").and_then(parse_hex6)?;
            return Some(apply_a_transforms(base, sys));
        }
        None
    }
}

fn extract_clr_node(node: &Node) -> Option<u32> {
    if let Some(srgb) = node.first("srgbClr") {
        return srgb.attr("val").and_then(parse_hex6);
    }
    if let Some(sys) = node.first("sysClr") {
        return sys.attr("lastClr").and_then(parse_hex6);
    }
    None
}

fn pick_ea_font(group: &Node) -> Option<String> {
    if let Some(ea) = group
        .first("ea")
        .and_then(|n| n.attr("typeface"))
        .filter(|s| !s.is_empty())
    {
        return Some(ea.to_string());
    }
    group
        .all("font")
        .find(|n| n.attr("script") == Some("Hang"))
        .and_then(|n| n.attr("typeface"))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn apply_a_transforms(mut rgb: u32, node: &Node) -> u32 {
    if let Some(tint) = node
        .first("tint")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<f64>().ok())
    {
        rgb = apply_tint(rgb, (tint / 100_000.0).clamp(0.0, 1.0));
    }
    if let Some(shade) = node
        .first("shade")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<f64>().ok())
    {
        rgb = apply_shade(rgb, (shade / 100_000.0).clamp(0.0, 1.0));
    }
    let lum_mod = node
        .first("lumMod")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<f64>().ok())
        .map(|v| v / 100_000.0);
    let lum_off = node
        .first("lumOff")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<f64>().ok())
        .map(|v| v / 100_000.0);
    if lum_mod.is_some() || lum_off.is_some() {
        let m = lum_mod.unwrap_or(1.0);
        let o = lum_off.unwrap_or(0.0);
        let adj = |c: u32| -> u32 {
            let v = (f64::from(c) / 255.0) * m + o;
            (v.clamp(0.0, 1.0) * 255.0).round() as u32
        };
        rgb = (adj((rgb >> 16) & 0xFF) << 16) | (adj((rgb >> 8) & 0xFF) << 8) | adj(rgb & 0xFF);
    }
    rgb
}

fn apply_tint(rgb: u32, factor: f64) -> u32 {
    let ch = |shift: u32| -> u32 {
        let c = f64::from((rgb >> shift) & 0xFF);
        (c * factor + 255.0 * (1.0 - factor))
            .round()
            .clamp(0.0, 255.0) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

fn apply_shade(rgb: u32, factor: f64) -> u32 {
    let ch = |shift: u32| -> u32 {
        let c = f64::from((rgb >> shift) & 0xFF);
        (c * factor).round().clamp(0.0, 255.0) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

pub(crate) fn parse_hex6(val: &str) -> Option<u32> {
    let trimmed = val.trim().trim_start_matches('#');
    if trimmed.eq_ignore_ascii_case("auto") || trimmed.len() != 6 {
        return None;
    }
    u32::from_str_radix(trimmed, 16).ok()
}

fn parse_hex_u8(val: &str) -> Option<u8> {
    u8::from_str_radix(val.trim(), 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse_xml;

    #[test]
    fn parses_clr_scheme_aliases_and_tint_shade() {
        let xml = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
            <a:themeElements>
                <a:clrScheme name="Office">
                    <a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1>
                    <a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>
                    <a:accent1><a:srgbClr val="4472C4"/></a:accent1>
                </a:clrScheme>
                <a:fontScheme name="Office">
                    <a:majorFont><a:latin typeface="Calibri Light"/><a:font script="Hang" typeface="맑은 고딕"/></a:majorFont>
                    <a:minorFont><a:latin typeface="Calibri"/><a:font script="Hang" typeface="맑은 고딕"/></a:minorFont>
                </a:fontScheme>
            </a:themeElements>
        </a:theme>"#.as_bytes();
        let root = parse_xml(xml).unwrap();
        let theme = Theme::parse(&root);
        assert_eq!(theme.colors.get("text1"), Some(&0x000000));
        assert_eq!(theme.colors.get("accent1"), Some(&0x4472C4));
        assert_eq!(
            theme.resolve_theme_font("minorHAnsi").as_deref(),
            Some("Calibri")
        );
        assert_eq!(
            theme.resolve_theme_font("minorEastAsia").as_deref(),
            Some("맑은 고딕")
        );
        let shd = parse_xml(br#"<w:shd xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" w:themeFill="accent1" w:themeFillTint="66"/>"#).unwrap();
        let tinted = theme
            .resolve_w_color(&shd, "fill", "themeFill", "themeFillTint", "themeFillShade")
            .unwrap();
        assert!(tinted > 0x4472C4);
    }
}
