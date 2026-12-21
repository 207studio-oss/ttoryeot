use crate::scene::PathOp;
pub use hwp_model::geometry::Ink;
use hwp_model::{BlobKind, Document};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;

pub type FaceId = usize;

const EMBEDDED_ROOT: &str = "\u{1}embedded";

pub fn key(name: &str) -> String {
    name.nfc()
        .flat_map(char::to_lowercase)
        .filter(|character| !character.is_whitespace())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Embedding {
    Installable,
    Restricted,
    PreviewPrint,
    Editable,
    NoSubsetting,
    BitmapOnly,
    Unknown,
}

impl Embedding {
    pub fn from_fs_type(fs_type: u16) -> Self {
        Self::from_os2(2, fs_type)
    }

    pub fn from_os2(version: u16, fs_type: u16) -> Self {
        let fs_type = if version <= 1 {
            fs_type & 0x000F
        } else {
            fs_type
        };
        if fs_type & 0x0200 != 0 {
            Self::BitmapOnly
        } else if fs_type & 0x0100 != 0 {
            Self::NoSubsetting
        } else if fs_type & !0x000F != 0 {
            Self::Unknown
        } else {
            let kind = fs_type & 0x000F;
            if kind & 0x0001 != 0 {
                Self::Unknown
            } else if kind == 0 {
                Self::Installable
            } else if kind & 0x0008 != 0 {
                Self::Editable
            } else if kind & 0x0004 != 0 {
                Self::PreviewPrint
            } else if kind & 0x0002 != 0 {
                Self::Restricted
            } else {
                Self::Unknown
            }
        }
    }

    pub fn can_embed(self) -> bool {
        matches!(
            self,
            Self::Installable | Self::PreviewPrint | Self::Editable
        )
    }
}

struct FaceInfo {
    path: PathBuf,
    index: u32,
    weight: f32,
    embedding: Embedding,
    name: Option<String>,
    embedded: bool,
}

#[derive(Clone, Copy)]
pub struct GlyphInfo {
    pub glyph: u32,
    pub advance: f32,
}

#[derive(Clone, Copy)]
pub struct FaceMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub x_height: f32,
}

type Bytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

struct Loaded {
    data: Bytes,
    pdf: Option<krilla::text::Font>,
    metrics: FaceMetrics,
    glyphs: HashMap<char, Option<GlyphInfo>>,
    inks: HashMap<String, Ink>,
}

#[derive(Default)]
pub struct FontBook {
    faces: BTreeMap<FaceId, FaceInfo>,
    names: HashMap<String, Vec<FaceId>>,
    files: HashMap<PathBuf, Bytes>,
    loaded: HashMap<FaceId, Loaded>,
    coverage: HashMap<FaceId, Coverage>,
    next_face: FaceId,
    hft: crate::hft::HftIndex,
}

const NAME_IDS: [StringId; 4] = [
    StringId::FAMILY_NAME,
    StringId::FULL_NAME,
    StringId::POSTSCRIPT_NAME,
    StringId::TYPOGRAPHIC_FAMILY_NAME,
];

impl FontBook {
    pub fn scan(paths: &[PathBuf]) -> Self {
        let mut book = Self::default();
        let mut files = Vec::new();
        let mut directories = HashSet::new();
        for path in paths {
            collect_font_files(path, &mut files, &mut directories);
        }
        for info in files.iter().filter(|path| is_hft_info(path)) {
            if let Ok(bytes) = std::fs::read(info) {
                book.hft.add_info(info, &bytes);
            }
        }
        files.retain(|path| !is_hft_info(path));
        let mut seen = std::collections::HashSet::new();
        files.retain(|path| seen.insert(path.clone()));
        for path in files {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            book.index_file(&path, &bytes, false);
        }
        book
    }

    pub fn add_bytes(&mut self, path: PathBuf, bytes: impl AsRef<[u8]> + Send + Sync + 'static) {
        self.detach_document();
        let bytes: Bytes = Arc::new(bytes);
        self.index_file(&path, (*bytes).as_ref(), false);
        self.files.insert(path, bytes);
    }

    pub fn attach_document(&mut self, document: &Document) -> usize {
        self.detach_document();
        let mut aliases: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut embedded_refs = HashSet::new();
        let mut declared_refs = HashSet::new();
        for face in document.font_faces.values().flatten() {
            let Some(reference) = face.binary_ref.as_deref().filter(|value| !value.is_empty())
            else {
                continue;
            };
            declared_refs.insert(reference);
            if !face.embedded {
                continue;
            }
            embedded_refs.insert(reference);
            if !face.name.is_empty() {
                aliases.entry(reference).or_default().push(&face.name);
            }
        }
        let mut added = 0;
        for (order, blob) in document
            .bins
            .iter()
            .enumerate()
            .filter(|(_, blob)| blob.kind == BlobKind::Font)
        {
            if !declared_refs.is_empty() && !embedded_refs.contains(blob.id.as_str()) {
                continue;
            }
            let path = PathBuf::from(EMBEDDED_ROOT).join(order.to_string());
            let ids = self.index_file(&path, &blob.data, true);
            if ids.is_empty() {
                continue;
            }
            if let Some(names) = aliases.get(blob.id.as_str()) {
                for id in &ids {
                    for name in names {
                        let keys = self.names.entry(key(name)).or_default();
                        if !keys.contains(id) {
                            keys.push(*id);
                        }
                    }
                }
            }
            self.files.insert(path, blob.data.clone());
            added += ids.len();
        }
        added
    }

    pub fn document_face_count(&self) -> usize {
        self.faces.values().filter(|face| face.embedded).count()
    }

    pub fn clear_document(&mut self) {
        self.detach_document();
    }

    fn detach_document(&mut self) {
        let embedded: HashSet<FaceId> = self
            .faces
            .iter()
            .filter(|(_, face)| face.embedded)
            .map(|(id, _)| *id)
            .collect();
        if embedded.is_empty() {
            return;
        }
        self.faces.retain(|id, _| !embedded.contains(id));
        for ids in self.names.values_mut() {
            ids.retain(|id| !embedded.contains(id));
        }
        self.names.retain(|_, ids| !ids.is_empty());
        self.loaded.retain(|id, _| !embedded.contains(id));
        self.coverage.retain(|id, _| !embedded.contains(id));
        self.files
            .retain(|path, _| !path.starts_with(Path::new(EMBEDDED_ROOT)));
    }

    fn index_file(&mut self, path: &Path, bytes: &[u8], embedded: bool) -> Vec<FaceId> {
        let mut added = Vec::new();
        let Ok(file) = FileRef::new(bytes) else {
            return added;
        };
        for (index, font) in file.fonts().enumerate() {
            let Ok(font) = font else {
                continue;
            };
            if font.charmap().mappings().next().is_none() {
                continue;
            }
            let embedding = font.os2().map_or(Embedding::Unknown, |os2| {
                Embedding::from_os2(os2.version(), os2.fs_type())
            });
            let name = font
                .localized_strings(StringId::FAMILY_NAME)
                .next()
                .map(|name| name.to_string());
            let id = self.next_face;
            self.next_face += 1;
            self.faces.insert(
                id,
                FaceInfo {
                    path: path.to_path_buf(),
                    index: index as u32,
                    weight: font.attributes().weight.value(),
                    embedding,
                    name,
                    embedded,
                },
            );
            let mut keys: Vec<String> = NAME_IDS
                .iter()
                .flat_map(|name_id| font.localized_strings(*name_id))
                .map(|name| key(&name.to_string()))
                .filter(|name| !name.is_empty())
                .collect();
            keys.sort();
            keys.dedup();
            for name in keys {
                self.names.entry(name).or_default().push(id);
            }
            added.push(id);
        }
        added
    }

    pub(crate) fn hft_latin(&mut self, name: &str, bold: bool, italic: bool) -> Option<usize> {
        self.hft.find(name, bold, italic)
    }

    pub(crate) fn hft_advance(&self, id: usize, ch: char) -> Option<f32> {
        self.hft.advance(id, ch)
    }

    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    pub fn embeddable_faces(&self) -> impl Iterator<Item = FaceId> + '_ {
        self.faces
            .iter()
            .filter(|(_, face)| face.embedding.can_embed())
            .map(|(id, _)| *id)
    }

    pub fn any_face(&self) -> Option<FaceId> {
        self.embeddable_faces().next()
    }

    pub fn embedding(&self, id: FaceId) -> Option<Embedding> {
        self.faces.get(&id).map(|face| face.embedding)
    }

    pub(crate) fn face_name(&self, id: FaceId) -> Option<&str> {
        self.faces.get(&id)?.name.as_deref()
    }

    pub fn fallback(&self, id: FaceId, bold: bool) -> Option<(FaceId, bool)> {
        let name = self.face_name(id)?.to_string();
        crate::subst::Rules::builtin().resolve(
            self,
            &hwp_model::FontFace::new(name),
            "hangul",
            bold,
        )
    }

    pub fn file_name(&self, id: FaceId) -> Option<String> {
        let info = self.faces.get(&id)?;
        let name = info.path.file_name()?.to_string_lossy();
        Some(format!("{name}#{}", info.index))
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains_key(&key(name))
    }

    pub fn find(&self, name: &str, bold: bool) -> Option<(FaceId, bool)> {
        self.find_embedded(name, bold)
            .or_else(|| self.find_installed(name, bold))
    }

    pub(crate) fn find_embedded(&self, name: &str, bold: bool) -> Option<(FaceId, bool)> {
        self.pick(name, bold, true)
    }

    pub(crate) fn find_installed(&self, name: &str, bold: bool) -> Option<(FaceId, bool)> {
        self.pick(name, bold, false)
    }

    fn pick(&self, name: &str, bold: bool, embedded: bool) -> Option<(FaceId, bool)> {
        let ids = self.names.get(&key(name))?;
        let target = if bold { 700.0 } else { 400.0 };
        let id = *ids
            .iter()
            .filter(|id| {
                self.faces
                    .get(*id)
                    .is_some_and(|face| face.embedded == embedded && face.embedding.can_embed())
            })
            .min_by(|a, b| {
                let da = (self.faces[*a].weight - target).abs();
                let db = (self.faces[*b].weight - target).abs();
                da.total_cmp(&db).then(a.cmp(b))
            })?;
        Some((id, self.faces[&id].weight >= 600.0))
    }

    fn load(&mut self, id: FaceId) -> Option<&mut Loaded> {
        if !self.loaded.contains_key(&id) {
            let info = self.faces.get(&id)?;
            let data = match self.files.get(&info.path) {
                Some(data) => data.clone(),
                None => {
                    let data: Bytes = Arc::new(std::fs::read(&info.path).ok()?);
                    self.files.insert(info.path.clone(), data.clone());
                    data
                }
            };
            let font = FontRef::from_index((*data).as_ref(), info.index).ok()?;
            let metrics = font.metrics(Size::unscaled(), LocationRef::default());
            let upem = f32::from(metrics.units_per_em.max(1));
            let metrics = FaceMetrics {
                ascent: metrics.ascent / upem,
                descent: -metrics.descent / upem,
                x_height: metrics.x_height.map_or(0.5, |height| height / upem),
            };
            let pdf = krilla::text::Font::new(data.clone().into(), info.index);
            self.loaded.insert(
                id,
                Loaded {
                    data,
                    pdf,
                    metrics,
                    glyphs: HashMap::new(),
                    inks: HashMap::new(),
                },
            );
        }
        self.loaded.get_mut(&id)
    }

    pub fn covers(&mut self, id: FaceId, character: char) -> bool {
        if self.loaded.contains_key(&id) {
            return self.glyph(id, character).is_some();
        }
        if let Some(coverage) = self.coverage.get(&id) {
            return coverage.contains(character);
        }
        let Some(info) = self.faces.get(&id) else {
            return false;
        };
        let coverage = match self.files.get(&info.path) {
            Some(data) => Coverage::of((**data).as_ref(), info.index),
            None => std::fs::read(&info.path)
                .ok()
                .and_then(|data| Coverage::of(&data, info.index)),
        }
        .unwrap_or_default();
        let hit = coverage.contains(character);
        self.coverage.insert(id, coverage);
        hit
    }

    pub fn glyph(&mut self, id: FaceId, character: char) -> Option<GlyphInfo> {
        let index = self.faces.get(&id)?.index;
        let loaded = self.load(id)?;
        if let Some(hit) = loaded.glyphs.get(&character) {
            return *hit;
        }
        let font = FontRef::from_index((*loaded.data).as_ref(), index).ok()?;
        let hit = font.charmap().map(character).and_then(|glyph| {
            let metrics = font.metrics(Size::unscaled(), LocationRef::default());
            let upem = f32::from(metrics.units_per_em.max(1));
            let advance = font
                .glyph_metrics(Size::unscaled(), LocationRef::default())
                .advance_width(glyph)?;
            Some(GlyphInfo {
                glyph: glyph.to_u32(),
                advance: advance / upem,
            })
        });
        loaded.glyphs.insert(character, hit);
        hit
    }

    pub fn metrics(&mut self, id: FaceId) -> FaceMetrics {
        self.load(id).map_or(
            FaceMetrics {
                ascent: 0.85,
                descent: 0.15,
                x_height: 0.5,
            },
            |loaded| loaded.metrics,
        )
    }

    pub fn ink(&mut self, id: FaceId, text: &str) -> Ink {
        let Some(index) = self.faces.get(&id).map(|face| face.index) else {
            return Ink::default();
        };
        let Some(loaded) = self.load(id) else {
            return Ink::default();
        };
        if let Some(hit) = loaded.inks.get(text) {
            return *hit;
        }
        let ink = ink_of((*loaded.data).as_ref(), index, text);
        loaded.inks.insert(text.to_string(), ink);
        ink
    }

    pub fn pdf_font(&mut self, id: FaceId) -> Option<krilla::text::Font> {
        if !self.faces.get(&id)?.embedding.can_embed() {
            return None;
        }
        self.load(id)?.pdf.clone()
    }

    pub fn glyph_outline(&mut self, id: FaceId, glyph: u32) -> Option<Vec<PathOp>> {
        if !self.faces.get(&id)?.embedding.can_embed() {
            return None;
        }
        let index = self.faces.get(&id)?.index;
        let loaded = self.load(id)?;
        let font = FontRef::from_index((*loaded.data).as_ref(), index).ok()?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        let upem = f32::from(metrics.units_per_em.max(1));
        let outline = font.outline_glyphs().get(GlyphId::new(glyph))?;
        let mut pen = PathPen::default();
        outline
            .draw(
                DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                &mut pen,
            )
            .ok()?;
        if pen.ops.is_empty() {
            return None;
        }
        Some(
            pen.ops
                .into_iter()
                .map(|op| match op {
                    PathOp::Move(x, y) => PathOp::Move(x / upem, -y / upem),
                    PathOp::Line(x, y) => PathOp::Line(x / upem, -y / upem),
                    PathOp::Cubic(x1, y1, x2, y2, x, y) => PathOp::Cubic(
                        x1 / upem,
                        -y1 / upem,
                        x2 / upem,
                        -y2 / upem,
                        x / upem,
                        -y / upem,
                    ),
                    PathOp::Close => PathOp::Close,
                })
                .collect(),
        )
    }
}

#[derive(Default)]
struct PathPen {
    ops: Vec<PathOp>,
    current: (f32, f32),
    start: (f32, f32),
}

impl OutlinePen for PathPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.ops.push(PathOp::Move(x, y));
        self.current = (x, y);
        self.start = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.ops.push(PathOp::Line(x, y));
        self.current = (x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (x0, y0) = self.current;
        let c1 = (x0 + 2.0 / 3.0 * (cx - x0), y0 + 2.0 / 3.0 * (cy - y0));
        let c2 = (x + 2.0 / 3.0 * (cx - x), y + 2.0 / 3.0 * (cy - y));
        self.ops.push(PathOp::Cubic(c1.0, c1.1, c2.0, c2.1, x, y));
        self.current = (x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.ops.push(PathOp::Cubic(cx0, cy0, cx1, cy1, x, y));
        self.current = (x, y);
    }

    fn close(&mut self) {
        self.ops.push(PathOp::Close);
        self.current = self.start;
    }
}

#[derive(Default)]
struct Coverage(Vec<(u32, u32)>);

impl Coverage {
    fn of(data: &[u8], index: u32) -> Option<Self> {
        let font = FontRef::from_index(data, index).ok()?;
        let mut codepoints: Vec<u32> = font.charmap().mappings().map(|(cp, _)| cp).collect();
        codepoints.sort_unstable();
        codepoints.dedup();
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for codepoint in codepoints {
            match ranges.last_mut() {
                Some((_, end)) if codepoint == *end + 1 => *end = codepoint,
                _ => ranges.push((codepoint, codepoint)),
            }
        }
        ranges.shrink_to_fit();
        Some(Self(ranges))
    }

    fn contains(&self, character: char) -> bool {
        let codepoint = u32::from(character);
        let after = self.0.partition_point(|(start, _)| *start <= codepoint);
        after > 0 && codepoint <= self.0[after - 1].1
    }
}

fn ink_of(data: &[u8], index: u32, text: &str) -> Ink {
    let Ok(font) = FontRef::from_index(data, index) else {
        return Ink::default();
    };
    let metrics = font.metrics(Size::unscaled(), LocationRef::default());
    let upem = f32::from(metrics.units_per_em.max(1));
    let charmap = font.charmap();
    let advances = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let outlines = font.outline_glyphs();
    let mut pen = InkPen::default();
    let (mut left, mut right) = (f32::MAX, f32::MIN);
    let (mut top, mut bottom) = (f32::MAX, f32::MIN);
    let mut drawn = false;
    let mut x = 0.0f32;
    for character in text.chars() {
        let Some(glyph) = charmap.map(character) else {
            continue;
        };
        if let Some(outline) = outlines.get(glyph) {
            pen.reset();
            let _ = outline.draw(
                DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                &mut pen,
            );
            if let Some(bounds) = pen.bounds() {
                left = left.min(bounds.min_x + x);
                right = right.max(bounds.max_x + x);
                top = top.max(bounds.max_y);
                bottom = bottom.min(bounds.min_y);
                drawn = true;
            }
        }
        x += advances.advance_width(glyph).unwrap_or(0.0);
    }
    if !drawn {
        return Ink::default();
    }
    Ink {
        min_x: left / upem,
        max_x: right / upem,
        min_y: bottom / upem,
        max_y: top / upem,
    }
}

#[derive(Default)]
struct InkPen {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    touched: bool,
    current: (f32, f32),
}

impl InkPen {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn point(&mut self, x: f32, y: f32) {
        self.current = (x, y);
        if !self.touched {
            (self.left, self.right) = (x, x);
            (self.bottom, self.top) = (y, y);
            self.touched = true;
            return;
        }
        self.left = self.left.min(x);
        self.right = self.right.max(x);
        self.bottom = self.bottom.min(y);
        self.top = self.top.max(y);
    }

    fn bounds(&self) -> Option<Ink> {
        self.touched.then_some(Ink {
            min_x: self.left,
            max_x: self.right,
            min_y: self.bottom,
            max_y: self.top,
        })
    }
}

impl OutlinePen for InkPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.point(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.point(x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (x0, y0) = self.current;
        self.point(x, y);
        let mut ts = [1.0f32; 2];
        let mut count = 0;
        quad_extrema(x0, cx, x, &mut ts, &mut count);
        quad_extrema(y0, cy, y, &mut ts, &mut count);
        for t in ts.into_iter().take(count) {
            self.point(quad_at(x0, cx, x, t), quad_at(y0, cy, y, t));
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (x0, y0) = self.current;
        self.point(x, y);
        let mut ts = [1.0f32; 4];
        let mut count = 0;
        cubic_extrema(x0, cx0, cx1, x, &mut ts, &mut count);
        cubic_extrema(y0, cy0, cy1, y, &mut ts, &mut count);
        for t in ts.into_iter().take(count) {
            self.point(cubic_at(x0, cx0, cx1, x, t), cubic_at(y0, cy0, cy1, y, t));
        }
    }

    fn close(&mut self) {}
}

fn quad_at(p0: f32, c: f32, p1: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    u * u * p0 + 2.0 * u * t * c + t * t * p1
}

fn cubic_at(p0: f32, c0: f32, c1: f32, p1: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * c0 + 3.0 * u * t * t * c1 + t * t * t * p1
}

fn quad_extrema(p0: f32, c: f32, p1: f32, out: &mut [f32], count: &mut usize) {
    let denominator = p0 - 2.0 * c + p1;
    if denominator.abs() <= f32::EPSILON {
        return;
    }
    let t = (p0 - c) / denominator;
    if t > 0.0 && t < 1.0 && *count < out.len() {
        out[*count] = t;
        *count += 1;
    }
}

fn cubic_extrema(p0: f32, c0: f32, c1: f32, p1: f32, out: &mut [f32], count: &mut usize) {
    let a = -p0 + 3.0 * c0 - 3.0 * c1 + p1;
    let b = 2.0 * (p0 - 2.0 * c0 + c1);
    let c = c0 - p0;
    let mut push = |t: f32, count: &mut usize| {
        if t > 0.0 && t < 1.0 && *count < out.len() {
            out[*count] = t;
            *count += 1;
        }
    };
    if a.abs() <= f32::EPSILON {
        if b.abs() > f32::EPSILON {
            push(-c / b, count);
        }
        return;
    }
    let discriminant = b * b - 4.0 * a * c;
    if discriminant < 0.0 {
        return;
    }
    let root = discriminant.sqrt();
    push((-b + root) / (2.0 * a), count);
    push((-b - root) / (2.0 * a), count);
}

fn collect_font_files(path: &Path, out: &mut Vec<PathBuf>, directories: &mut HashSet<PathBuf>) {
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            let Ok(canonical) = std::fs::canonicalize(&path) else {
                continue;
            };
            if !directories.insert(canonical) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&path) else {
                continue;
            };
            let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            children.sort();
            pending.extend(children.into_iter().rev());
            continue;
        }
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
        if matches!(extension.as_deref(), Some("ttf" | "otf" | "ttc" | "otc")) || is_hft_info(&path)
        {
            out.push(path);
        }
    }
}

fn is_hft_info(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("hftinfo.dat"))
}

#[cfg(test)]
mod tests {
    use super::{EMBEDDED_ROOT, Embedding, FaceInfo, FontBook, key};
    use crate::subst::Rules;
    use hwp_model::{Blob, BlobKind, Document, FontFace};
    use std::path::{Path, PathBuf};

    #[test]
    fn coverage_answers_without_loading_the_face() {
        let path = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../assets/fonts/LiberationSans-Regular.ttf"
        ));
        let mut book = FontBook::scan(std::slice::from_ref(&path));
        let id = book.any_face().expect("Liberation Sans");
        assert!(book.covers(id, 'A'));
        assert!(book.covers(id, 'é'));
        assert!(!book.covers(id, '가'));
        assert!(!book.covers(id, '\u{F8FF0}'));
        let mut loaded = FontBook::scan(&[path]);
        for character in ['A', 'z', ' ', 'é', '€', 'ſ', '가', '\u{F8FF0}'] {
            assert_eq!(
                book.covers(id, character),
                loaded.glyph(id, character).is_some(),
                "{character:?}"
            );
        }
        assert!(book.loaded.is_empty() && book.files.is_empty());
    }

    fn face(path: &str, weight: f32, embedded: bool) -> FaceInfo {
        FaceInfo {
            path: PathBuf::from(path),
            index: 0,
            weight,
            embedding: Embedding::Installable,
            name: Some(path.to_string()),
            embedded,
        }
    }

    #[test]
    fn key_ignores_case_space_and_composition() {
        assert_eq!(key("HCR Batang"), "hcrbatang");
        assert_eq!(key("맑은 고딕"), key("맑은고딕"));
        assert_eq!(key("\u{1100}\u{1161}"), key("가"));
    }

    #[test]
    fn embedded_faces_win_across_all_candidate_names() {
        let mut book = FontBook::default();
        book.faces.insert(0, face("installed.ttf", 400.0, false));
        book.names.insert(key("Installed Face"), vec![0]);
        book.faces.insert(1, face("embedded.ttf", 400.0, true));
        book.names.insert(key("Embedded Face"), vec![1]);
        book.next_face = 2;

        let mut face = FontFace::new("Installed Face");
        face.default_name = Some("Embedded Face".to_string());
        let resolved = Rules::builtin()
            .resolve(&book, &face, "hangul", false)
            .expect("resolve");
        assert_eq!(resolved.0, 1);
    }

    #[test]
    fn installed_candidate_beats_an_embedded_fallback_name() {
        let mut book = FontBook::default();
        book.faces.insert(0, face("installed.ttf", 400.0, false));
        book.names.insert(key("함초롬바탕"), vec![0]);
        book.faces.insert(1, face("embedded.ttf", 400.0, true));
        book.names.insert(key("바탕"), vec![1]);
        book.next_face = 2;

        let resolved = Rules::builtin()
            .resolve(&book, &FontFace::new("함초롬바탕"), "hangul", false)
            .expect("resolve");
        assert_eq!(
            resolved.0, 0,
            "the exact installed candidate must beat an embedded fallback"
        );
    }

    #[test]
    fn embedded_path_keys_ignore_document_controlled_ids() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../assets/fonts/LiberationSans-Regular.ttf"
        ))
        .expect("test font");
        let id = r"C:\Windows\evil.ttf";
        let mut document = Document::default();
        let mut face = FontFace::new("Liberation Sans");
        face.embedded = true;
        face.binary_ref = Some(id.to_string());
        document.font_faces.insert("hangul".to_string(), vec![face]);
        document.bins.push(Blob {
            id: id.to_string(),
            kind: BlobKind::Font,
            data: bytes.into(),
        });

        let mut book = FontBook::default();
        assert_eq!(book.attach_document(&document), 1);
        assert!(
            book.files
                .keys()
                .all(|path| path.starts_with(Path::new(EMBEDDED_ROOT)))
        );
        book.detach_document();
        assert!(book.files.is_empty());
    }
}
