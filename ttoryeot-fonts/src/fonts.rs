use crate::hash::FxHashMap;
use crate::key::KeyBuf;
use hwp_model::{BlobKind, Document};
use skrifa::attribute::Style;
use skrifa::charmap::MappingIndex;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

pub type FaceId = usize;

const EMBEDDED_ROOT: &str = "\u{1}embedded";

fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn key(name: &str) -> String {
    KeyBuf::new(name).into_string()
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

#[derive(Clone)]
struct FaceInfo {
    path: PathBuf,
    memory: Option<Bytes>,
    index: u32,
    weight: f32,
    italic: bool,
    embedding: Embedding,
    name: Option<String>,
    embedded: bool,
    korean_family: Option<String>,
    coverage: OnceLock<Coverage>,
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

pub use hwp_model::geometry::Ink;

type Bytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

const ASCII_FIRST: u32 = 0x20;

struct Loaded {
    data: Bytes,
    index: u32,
    mapping: MappingIndex,
    upem: f32,
    pdf: OnceLock<Option<krilla::text::Font>>,
    metrics: FaceMetrics,
    ascii: [Option<GlyphInfo>; 96],
    ascii_mean: OnceLock<Option<f32>>,
    glyphs: FxHashMap<char, Option<GlyphInfo>>,
    inks: HashMap<String, Ink>,
}

impl Loaded {
    fn new(data: Bytes, index: u32) -> Option<Self> {
        let font = FontRef::from_index((*data).as_ref(), index).ok()?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        let upem = f32::from(metrics.units_per_em.max(1));
        let metrics = FaceMetrics {
            ascent: metrics.ascent / upem,
            descent: -metrics.descent / upem,
            x_height: metrics.x_height.map_or(0.5, |height| height / upem),
        };
        let mapping = MappingIndex::new(&font);
        let charmap = mapping.charmap(&font);
        let advances = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let ascii = std::array::from_fn(|at| {
            let glyph = charmap.map(ASCII_FIRST + at as u32)?;
            Some(GlyphInfo {
                glyph: glyph.to_u32(),
                advance: advances.advance_width(glyph)? / upem,
            })
        });
        Some(Self {
            data,
            index,
            mapping,
            upem,
            pdf: OnceLock::new(),
            metrics,
            ascii,
            ascii_mean: OnceLock::new(),
            glyphs: FxHashMap::default(),
            inks: HashMap::new(),
        })
    }

    fn glyph(&mut self, character: char) -> Option<GlyphInfo> {
        let slot = u32::from(character).wrapping_sub(ASCII_FIRST) as usize;
        if let Some(hit) = self.ascii.get(slot) {
            return *hit;
        }
        if let Some(hit) = self.glyphs.get(&character) {
            return *hit;
        }
        let font = FontRef::from_index((*self.data).as_ref(), self.index).ok()?;
        let hit = self
            .mapping
            .charmap(&font)
            .map(character)
            .and_then(|glyph| {
                let advance = font
                    .glyph_metrics(Size::unscaled(), LocationRef::default())
                    .advance_width(glyph)?;
                Some(GlyphInfo {
                    glyph: glyph.to_u32(),
                    advance: advance / self.upem,
                })
            });
        self.glyphs.insert(character, hit);
        hit
    }

    fn ascii_mean(&self) -> Option<f32> {
        const SAMPLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        *self.ascii_mean.get_or_init(|| {
            let mut sum = 0.0f32;
            let mut count = 0u32;
            for &byte in SAMPLE {
                if let Some(info) = self.ascii[usize::from(byte) - ASCII_FIRST as usize]
                    && info.glyph != 0
                    && info.advance > 0.0
                {
                    sum += info.advance;
                    count += 1;
                }
            }
            (count > 0).then_some(sum / count as f32)
        })
    }
}

#[derive(Default, Clone)]
struct BaseIndex {
    faces: Vec<Option<FaceInfo>>,
    count: usize,
    names: FxHashMap<String, Vec<FaceId>>,
}

impl BaseIndex {
    fn insert(&mut self, id: FaceId, info: FaceInfo, keys: Vec<String>) {
        self.faces.resize_with(id, || None);
        self.faces.push(Some(info));
        self.count += 1;
        for name in keys {
            self.names.entry(name).or_default().push(id);
        }
    }
}

#[derive(Default)]
struct DocumentIndex {
    faces: BTreeMap<FaceId, FaceInfo>,
    names: HashMap<String, Vec<FaceId>>,
}

struct Parsed {
    info: FaceInfo,
    keys: Vec<String>,
}

#[derive(Default)]
pub struct FontBook {
    base: Arc<BaseIndex>,
    document: DocumentIndex,
    files: HashMap<PathBuf, Bytes>,
    loaded: Vec<Option<Box<Loaded>>>,
    next_face: FaceId,
    hft: crate::hft::HftIndex,
    generation: u64,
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
        let mut seen = HashSet::new();
        files.retain(|path| seen.insert(path.clone()));
        let mut base = BaseIndex::default();
        for parsed in scan_files(&files).into_iter().flatten() {
            base.insert(book.next_face, parsed.info, parsed.keys);
            book.next_face += 1;
        }
        book.base = Arc::new(base);
        book.generation = next_generation();
        book
    }

    pub fn clone_index(&self) -> Self {
        let generation = if self.document.faces.is_empty() {
            self.generation
        } else {
            next_generation()
        };
        Self {
            generation,
            base: Arc::clone(&self.base),
            document: DocumentIndex::default(),
            files: HashMap::new(),
            loaded: Vec::new(),
            next_face: self.next_face,
            hft: self.hft.clone(),
        }
    }

    pub fn trim_loaded(&mut self) {
        self.loaded.clear();
        self.files.clear();
    }

    pub fn add_bytes(&mut self, path: PathBuf, bytes: impl AsRef<[u8]> + Send + Sync + 'static) {
        self.detach_document();
        let bytes: Bytes = Arc::new(bytes);
        self.index_file(&path, (*bytes).as_ref(), Some(&bytes), false);
        self.generation = next_generation();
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
            let bytes: Bytes = blob.data.clone();
            let ids = self.index_file(&path, &blob.data, Some(&bytes), true);
            if ids.is_empty() {
                continue;
            }
            if let Some(names) = aliases.get(blob.id.as_str()) {
                for id in &ids {
                    for name in names {
                        let keys = self.document.names.entry(key(name)).or_default();
                        if !keys.contains(id) {
                            keys.push(*id);
                        }
                    }
                }
            }
            added += ids.len();
        }
        if added > 0 {
            self.generation = next_generation();
        }
        added
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn document_face_count(&self) -> usize {
        self.document.faces.len()
    }

    pub fn clear_document(&mut self) {
        self.detach_document();
    }

    fn detach_document(&mut self) {
        if self.document.faces.is_empty() {
            return;
        }
        self.generation = next_generation();
        for &id in self.document.faces.keys() {
            if let Some(slot) = self.loaded.get_mut(id) {
                *slot = None;
            }
        }
        self.document = DocumentIndex::default();
    }

    fn info(&self, id: FaceId) -> Option<&FaceInfo> {
        match self.base.faces.get(id) {
            Some(Some(info)) => Some(info),
            _ => self.document.faces.get(&id),
        }
    }

    fn all_faces(&self) -> impl Iterator<Item = (FaceId, &FaceInfo)> {
        let base = self
            .base
            .faces
            .iter()
            .enumerate()
            .filter_map(|(id, info)| Some((id, info.as_ref()?)));
        base.chain(self.document.faces.iter().map(|(&id, info)| (id, info)))
    }

    fn insert(&mut self, parsed: Parsed) -> FaceId {
        let id = self.next_face;
        self.next_face += 1;
        if parsed.info.embedded {
            for name in parsed.keys {
                self.document.names.entry(name).or_default().push(id);
            }
            self.document.faces.insert(id, parsed.info);
        } else {
            Arc::make_mut(&mut self.base).insert(id, parsed.info, parsed.keys);
        }
        id
    }

    fn index_file(
        &mut self,
        path: &Path,
        bytes: &[u8],
        memory: Option<&Bytes>,
        embedded: bool,
    ) -> Vec<FaceId> {
        parse_file(path, bytes, memory, embedded)
            .into_iter()
            .map(|parsed| self.insert(parsed))
            .collect()
    }

    pub fn hft_latin(&mut self, name: &str, bold: bool, italic: bool) -> Option<usize> {
        self.hft.find(name, bold, italic)
    }

    pub fn hft_advance(&self, id: usize, ch: char) -> Option<f32> {
        self.hft.advance(id, ch)
    }

    pub fn face_count(&self) -> usize {
        self.base.count + self.document.faces.len()
    }

    pub fn embeddable_faces(&self) -> impl Iterator<Item = FaceId> + '_ {
        self.all_faces()
            .filter(|(_, face)| face.embedding.can_embed())
            .map(|(id, _)| id)
    }

    pub fn any_face(&self) -> Option<FaceId> {
        self.all_faces()
            .filter(|(_, face)| {
                face.embedding.can_embed()
                    && !face
                        .name
                        .as_deref()
                        .is_some_and(|name| name.starts_with('.'))
            })
            .min_by(|(a_id, a), (b_id, b)| {
                (a.weight - 400.0)
                    .abs()
                    .total_cmp(&(b.weight - 400.0).abs())
                    .then(a.italic.cmp(&b.italic))
                    .then(a_id.cmp(b_id))
            })
            .map(|(id, _)| id)
            .or_else(|| self.embeddable_faces().next())
    }

    pub fn embedding(&self, id: FaceId) -> Option<Embedding> {
        self.info(id).map(|face| face.embedding)
    }

    pub(crate) fn face_name(&self, id: FaceId) -> Option<&str> {
        self.info(id)?.name.as_deref()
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
        let info = self.info(id)?;
        let name = info.path.file_name()?.to_string_lossy();
        Some(format!("{name}#{}", info.index))
    }

    pub fn installed_families(&self) -> Vec<String> {
        let mut families: Vec<_> = self
            .base
            .faces
            .iter()
            .flatten()
            .filter(|face| face.embedding.can_embed())
            .filter_map(|face| {
                let name = face.korean_family.as_ref().or(face.name.as_ref())?;
                let name_key = key(name);
                (!name_key.is_empty()).then_some((face.korean_family.is_none(), name_key, name))
            })
            .collect();
        families.sort_unstable();
        let mut seen = HashSet::new();
        families
            .into_iter()
            .filter_map(|(_, key, name)| seen.insert(key).then(|| name.clone()))
            .collect()
    }

    pub fn has(&self, name: &str) -> bool {
        self.find(name, false).is_some()
    }

    pub fn find(&self, name: &str, bold: bool) -> Option<(FaceId, bool)> {
        self.find_embedded(name, bold)
            .or_else(|| self.find_installed(name, bold))
    }

    pub fn find_styled(
        &self,
        name: &str,
        bold: bool,
        italic: bool,
    ) -> Option<(FaceId, bool, bool)> {
        self.find_embedded_styled(name, bold, italic)
            .or_else(|| self.find_installed_styled(name, bold, italic))
    }

    pub(crate) fn find_embedded(&self, name: &str, bold: bool) -> Option<(FaceId, bool)> {
        self.pick(name, bold, true)
    }

    pub fn find_installed(&self, name: &str, bold: bool) -> Option<(FaceId, bool)> {
        self.pick(name, bold, false)
    }

    pub(crate) fn find_embedded_styled(
        &self,
        name: &str,
        bold: bool,
        italic: bool,
    ) -> Option<(FaceId, bool, bool)> {
        self.pick_styled(name, bold, italic, true)
    }

    pub(crate) fn find_installed_styled(
        &self,
        name: &str,
        bold: bool,
        italic: bool,
    ) -> Option<(FaceId, bool, bool)> {
        self.pick_styled(name, bold, italic, false)
    }

    fn pick(&self, name: &str, bold: bool, embedded: bool) -> Option<(FaceId, bool)> {
        self.pick_styled(name, bold, false, embedded)
            .map(|(id, is_bold, _)| (id, is_bold))
    }

    fn pick_styled(
        &self,
        name: &str,
        bold: bool,
        italic: bool,
        embedded: bool,
    ) -> Option<(FaceId, bool, bool)> {
        if embedded && self.document.faces.is_empty() {
            return None;
        }
        self.pick_key(KeyBuf::new(name).as_str(), bold, italic, embedded)
    }

    pub(crate) fn pick_key(
        &self,
        key: &str,
        bold: bool,
        italic: bool,
        embedded: bool,
    ) -> Option<(FaceId, bool, bool)> {
        let ids = if embedded {
            self.document.names.get(key)?
        } else {
            self.base.names.get(key)?
        };
        let target = if bold { 700.0 } else { 400.0 };
        let (id, face) = ids
            .iter()
            .filter_map(|&id| Some((id, self.info(id)?)))
            .filter(|(_, face)| face.embedding.can_embed())
            .min_by(|(a_id, a), (b_id, b)| {
                let da = (a.weight - target).abs();
                let db = (b.weight - target).abs();
                if italic {
                    (!a.italic)
                        .cmp(&(!b.italic))
                        .then_with(|| da.total_cmp(&db))
                        .then(a_id.cmp(b_id))
                } else {
                    da.total_cmp(&db)
                        .then_with(|| a.italic.cmp(&b.italic))
                        .then(a_id.cmp(b_id))
                }
            })?;
        Some((id, face.weight >= 600.0, face.italic))
    }

    pub fn ascii_mean(&mut self, id: FaceId) -> Option<f32> {
        self.load(id)?.ascii_mean()
    }

    fn is_loaded(&self, id: FaceId) -> bool {
        self.loaded.get(id).is_some_and(Option::is_some)
    }

    fn load(&mut self, id: FaceId) -> Option<&mut Loaded> {
        if !self.is_loaded(id) {
            let info = self.info(id)?;
            let index = info.index;
            let data = match info.memory.as_ref().or_else(|| self.files.get(&info.path)) {
                Some(data) => data.clone(),
                None => {
                    let path = info.path.clone();
                    let data: Bytes = Arc::new(std::fs::read(&path).ok()?);
                    self.files.insert(path, data.clone());
                    data
                }
            };
            let loaded = Box::new(Loaded::new(data, index)?);
            if self.loaded.len() <= id {
                self.loaded.resize_with(id + 1, || None);
            }
            self.loaded[id] = Some(loaded);
        }
        self.loaded.get_mut(id)?.as_deref_mut()
    }

    pub fn covers(&mut self, id: FaceId, character: char) -> bool {
        if self.is_loaded(id) {
            return self.glyph(id, character).is_some();
        }
        let Some(info) = self.info(id) else {
            return false;
        };
        info.coverage
            .get_or_init(|| {
                match info.memory.as_ref().or_else(|| self.files.get(&info.path)) {
                    Some(data) => Coverage::of((**data).as_ref(), info.index),
                    None => Coverage::from_path(&info.path, info.index).or_else(|| {
                        std::fs::read(&info.path)
                            .ok()
                            .and_then(|data| Coverage::of(&data, info.index))
                    }),
                }
                .unwrap_or_default()
            })
            .contains(character)
    }

    pub fn glyph(&mut self, id: FaceId, character: char) -> Option<GlyphInfo> {
        self.load(id)?.glyph(character)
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
        let Some(loaded) = self.load(id) else {
            return Ink::default();
        };
        if let Some(hit) = loaded.inks.get(text) {
            return *hit;
        }
        let ink = ink_of((*loaded.data).as_ref(), loaded.index, text);
        loaded.inks.insert(text.to_string(), ink);
        ink
    }

    pub fn pdf_font(&mut self, id: FaceId) -> Option<krilla::text::Font> {
        if !self.info(id)?.embedding.can_embed() {
            return None;
        }
        let loaded = self.load(id)?;
        loaded
            .pdf
            .get_or_init(|| krilla::text::Font::new(loaded.data.clone().into(), loaded.index))
            .clone()
    }

    pub fn display_font(&mut self, id: FaceId) -> Option<(Bytes, u32)> {
        let loaded = self.load(id)?;
        Some((loaded.data.clone(), loaded.index))
    }
}

fn parse_face(
    font: &FontRef<'_>,
    path: &Path,
    index: u32,
    memory: Option<&Bytes>,
    embedded: bool,
) -> Option<Parsed> {
    font.charmap().mappings().next()?;
    font.head().ok()?;
    let embedding = font.os2().map_or(Embedding::Unknown, |os2| {
        Embedding::from_os2(os2.version(), os2.fs_type())
    });
    let name = font
        .localized_strings(StringId::FAMILY_NAME)
        .next()
        .map(|name| name.to_string());
    let korean_family = (!embedded && embedding.can_embed())
        .then(|| {
            font.localized_strings(StringId::FAMILY_NAME)
                .find(|name| {
                    name.language()
                        .is_some_and(|lang| lang == "ko" || lang.starts_with("ko-"))
                })
                .map(|name| name.to_string())
        })
        .flatten()
        .filter(|name| !name.trim().is_empty());
    let attributes = font.attributes();
    let mut keys: Vec<String> = NAME_IDS
        .iter()
        .flat_map(|name_id| font.localized_strings(*name_id))
        .map(|name| key(&name.to_string()))
        .filter(|name| !name.is_empty())
        .collect();
    keys.sort();
    keys.dedup();
    let info = FaceInfo {
        path: path.to_path_buf(),
        memory: memory.cloned(),
        index,
        weight: attributes.weight.value(),
        italic: attributes.style != Style::Normal,
        embedding,
        name,
        embedded,
        korean_family,
        coverage: OnceLock::new(),
    };
    Some(Parsed { info, keys })
}

fn parse_file(path: &Path, bytes: &[u8], memory: Option<&Bytes>, embedded: bool) -> Vec<Parsed> {
    let Ok(file) = FileRef::new(bytes) else {
        return Vec::new();
    };
    file.fonts()
        .enumerate()
        .filter_map(|(index, font)| parse_face(&font.ok()?, path, index as u32, memory, embedded))
        .collect()
}

fn parse_headers(path: &Path) -> Option<Vec<Parsed>> {
    const META_TAGS: [[u8; 4]; 5] = [*b"OS/2", *b"cmap", *b"head", *b"maxp", *b"name"];
    let Ok(mut file) = File::open(path) else {
        return Some(Vec::new());
    };
    let offsets = read_face_offsets(&mut file)?;
    let mut tables = TableCache::default();
    let mut built = Vec::with_capacity(offsets.len());
    for offset in offsets {
        built.push(read_minimal_sfnt(
            &mut file,
            offset,
            &META_TAGS,
            &mut tables,
        )?);
    }
    Some(
        built
            .iter()
            .enumerate()
            .filter_map(|(index, mini)| {
                let font = FontRef::new(mini).ok()?;
                parse_face(&font, path, index as u32, None, false)
            })
            .collect(),
    )
}

fn scan_file(path: &Path) -> Vec<Parsed> {
    parse_headers(path).unwrap_or_else(|| {
        std::fs::read(path).map_or_else(
            |_| Vec::new(),
            |bytes| parse_file(path, &bytes, None, false),
        )
    })
}

const PARALLEL_SCAN_FILES: usize = 8;

fn scan_files(files: &[PathBuf]) -> Vec<Vec<Parsed>> {
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(files.len());
    if files.len() < PARALLEL_SCAN_FILES || workers < 2 {
        return files.iter().map(|path| scan_file(path)).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Vec<OnceLock<Vec<Parsed>>> = files.iter().map(|_| OnceLock::new()).collect();
    let work = || {
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(path) = files.get(at) else {
                break;
            };
            let _ = slots[at].set(scan_file(path));
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            let _ = std::thread::Builder::new().spawn_scoped(scope, work);
        }
        work();
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().unwrap_or_default())
        .collect()
}

#[derive(Default, Clone)]
struct Coverage(Vec<(u32, u32)>);

impl Coverage {
    fn from_path(path: &Path, index: u32) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let offsets = read_face_offsets(&mut file)?;
        let &offset = offsets.get(index as usize)?;
        const CMAP_TAGS: [[u8; 4]; 3] = [*b"cmap", *b"head", *b"maxp"];
        let mini = read_minimal_sfnt(&mut file, offset, &CMAP_TAGS, &mut TableCache::default())?;
        Self::of(&mini, 0)
    }

    fn of(data: &[u8], index: u32) -> Option<Self> {
        let font = FontRef::from_index(data, index).ok()?;
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        let mut ordered = true;
        for (codepoint, _) in font.charmap().mappings() {
            match ranges.last_mut() {
                Some((start, end)) if codepoint >= *start && codepoint <= end.saturating_add(1) => {
                    *end = (*end).max(codepoint);
                }
                last => {
                    ordered &= last.is_none_or(|(_, end)| codepoint > *end);
                    ranges.push((codepoint, codepoint));
                }
            }
        }
        if !ordered {
            ranges.sort_unstable();
            ranges.dedup_by(|next, kept| {
                let joins = next.0 <= kept.1.saturating_add(1);
                if joins {
                    kept.1 = kept.1.max(next.1);
                }
                joins
            });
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
    let (mut top, mut bottom) = (f32::MIN, f32::MAX);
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

const MAX_TTC_FACES: usize = 256;
const MAX_SFNT_TABLES: usize = 256;
const MAX_META_BYTES: usize = 4 * 1024 * 1024;

type TableCache = FxHashMap<(u32, u32), Vec<u8>>;

fn read_face_offsets(file: &mut File) -> Option<Vec<u64>> {
    let mut head = [0u8; 12];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut head).ok()?;
    let tag = &head[0..4];
    if tag == b"ttcf" {
        let count = u32::from_be_bytes([head[8], head[9], head[10], head[11]]) as usize;
        if count == 0 || count > MAX_TTC_FACES {
            return None;
        }
        let mut buf = vec![0u8; count * 4];
        file.read_exact(&mut buf).ok()?;
        let (records, _) = buf.as_chunks::<4>();
        let offsets = records
            .iter()
            .map(|&offset| u64::from(u32::from_be_bytes(offset)))
            .collect();
        return Some(offsets);
    }
    if tag == [0x00, 0x01, 0x00, 0x00] || tag == b"OTTO" || tag == b"true" {
        return Some(vec![0]);
    }
    None
}

fn read_minimal_sfnt(
    file: &mut File,
    face_offset: u64,
    wanted_tags: &[[u8; 4]],
    tables: &mut TableCache,
) -> Option<Vec<u8>> {
    let mut sfnt_head = [0u8; 12];
    file.seek(SeekFrom::Start(face_offset)).ok()?;
    file.read_exact(&mut sfnt_head).ok()?;
    let num_tables = u16::from_be_bytes([sfnt_head[4], sfnt_head[5]]) as usize;
    if num_tables == 0 || num_tables > MAX_SFNT_TABLES {
        return None;
    }
    let mut records_buf = vec![0u8; num_tables * 16];
    file.read_exact(&mut records_buf).ok()?;

    struct Record {
        tag: [u8; 4],
        checksum: u32,
        offset: u32,
        length: u32,
    }
    let mut selected = Vec::new();
    let mut total_payload = 0usize;
    let (records, _) = records_buf.as_chunks::<16>();
    for chunk in records {
        let tag = [chunk[0], chunk[1], chunk[2], chunk[3]];
        if !wanted_tags.contains(&tag) {
            continue;
        }
        let checksum = u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        let offset = u32::from_be_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
        let length = u32::from_be_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
        let padded = (length as usize).checked_add(3)? & !3;
        total_payload = total_payload.checked_add(padded)?;
        if total_payload > MAX_META_BYTES {
            return None;
        }
        selected.push(Record {
            tag,
            checksum,
            offset,
            length,
        });
    }
    if selected.is_empty() {
        return None;
    }
    selected.sort_by_key(|entry| entry.offset);
    for entry in &selected {
        if let Entry::Vacant(slot) = tables.entry((entry.offset, entry.length)) {
            file.seek(SeekFrom::Start(u64::from(entry.offset))).ok()?;
            let mut data = vec![0u8; entry.length as usize];
            file.read_exact(&mut data).ok()?;
            slot.insert(data);
        }
    }
    let mut payloads: Vec<([u8; 4], u32, &[u8])> = Vec::with_capacity(selected.len());
    for entry in selected {
        let data = tables.get(&(entry.offset, entry.length))?;
        payloads.push((entry.tag, entry.checksum, data));
    }
    payloads.sort_by_key(|(tag, _, _)| *tag);

    let count = payloads.len() as u16;
    let header_len = 12 + payloads.len() * 16;
    let mut out = Vec::with_capacity(header_len + total_payload);
    out.extend_from_slice(&sfnt_head[0..4]);
    out.extend_from_slice(&count.to_be_bytes());
    let mut entry_selector = 0u16;
    let mut search_range = 16u16;
    while search_range * 2 <= count.saturating_mul(16) {
        search_range *= 2;
        entry_selector += 1;
    }
    let range_shift = count.saturating_mul(16).saturating_sub(search_range);
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let mut cur_offset = header_len as u32;
    for (tag, checksum, data) in &payloads {
        let len = data.len() as u32;
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum.to_be_bytes());
        out.extend_from_slice(&cur_offset.to_be_bytes());
        out.extend_from_slice(&len.to_be_bytes());
        let padded = (data.len() + 3) & !3;
        cur_offset = cur_offset.checked_add(padded as u32)?;
    }
    for (_, _, data) in payloads {
        let pad = (4 - (data.len() & 3)) & 3;
        out.extend_from_slice(data);
        out.resize(out.len() + pad, 0);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{EMBEDDED_ROOT, Embedding, FaceInfo, FontBook, Parsed, key};
    use crate::subst::Rules;
    use hwp_model::{Blob, BlobKind, Document, FontFace};
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    #[test]
    fn coverage_answers_without_loading_the_face() {
        let path = PathBuf::from("../assets/fonts/LiberationSans-Regular.ttf");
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
            memory: None,
            index: 0,
            weight,
            italic: false,
            embedding: Embedding::Installable,
            name: Some(path.to_string()),
            embedded,
            korean_family: None,
            coverage: OnceLock::new(),
        }
    }

    fn add(book: &mut FontBook, info: FaceInfo, name: &str) {
        let keys = vec![key(name)];
        book.insert(Parsed { info, keys });
    }

    fn sfnt_record(bytes: &[u8], tag: &[u8; 4]) -> usize {
        let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
        (0..tables)
            .map(|table| 12 + 16 * table)
            .find(|at| &bytes[*at..*at + 4] == tag)
            .expect("table")
    }

    #[test]
    fn virtual_faces_keep_their_own_bytes_after_clone_and_trim() {
        let original = std::fs::read("../assets/fonts/LiberationSans-Regular.ttf").unwrap();
        let mut other = original.clone();
        other.extend_from_slice(b"second registration");
        let mut book = FontBook::default();
        for bytes in [&original, &other] {
            book.add_bytes("virtual/font.ttf".into(), bytes.clone());
        }
        let ids: Vec<_> = book.embeddable_faces().collect();
        assert_eq!(ids.len(), 2);
        let mut cloned = book.clone_index();
        for book in [&mut book, &mut cloned] {
            assert!(book.covers(ids[0], 'A'));
            assert!(book.glyph(ids[1], 'B').is_some());
            book.trim_loaded();
            for (&id, expected) in ids.iter().zip([&original, &other]) {
                let (data, _) = book.display_font(id).unwrap();
                assert!((*data).as_ref() == expected);
            }
        }
    }

    #[test]
    fn upright_faces_win_weight_ties_over_italic_and_oblique() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = std::fs::read("../assets/fonts/LiberationSans-Regular.ttf").unwrap();
        std::fs::write(dir.path().join("Regular.ttf"), &bytes).unwrap();
        let offset = sfnt_record(&bytes, b"OS/2") + 8;
        let selection =
            u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize + 62;
        for flag in [1u16, 1 << 9] {
            bytes[selection..selection + 2].copy_from_slice(&flag.to_be_bytes());
            std::fs::write(dir.path().join("Italic.ttf"), &bytes).unwrap();
            let book = FontBook::scan(&[dir.path().to_owned()]);
            assert_eq!(book.face_count(), 2);
            let (id, _) = book.find("Liberation Sans", false).unwrap();
            assert_eq!(book.file_name(id).as_deref(), Some("Regular.ttf#0"));
            assert_eq!(book.any_face(), Some(id));
        }
    }

    #[test]
    fn a_restricted_or_headless_face_is_not_available() {
        let original =
            std::fs::read("../assets/fonts/LiberationSans-Regular.ttf").expect("Liberation Sans");
        let available = |bytes: Vec<u8>| {
            let mut book = FontBook::default();
            book.add_bytes("face.ttf".into(), bytes);
            (book.has("Liberation Sans"), book.face_count())
        };
        assert_eq!(available(original.clone()), (true, 1));
        let mut restricted = original.clone();
        let record = sfnt_record(&restricted, b"OS/2");
        let offset: [u8; 4] = restricted[record + 8..record + 12]
            .try_into()
            .expect("offset");
        let fs_type = u32::from_be_bytes(offset) as usize + 8;
        restricted[fs_type..fs_type + 2].copy_from_slice(&2u16.to_be_bytes());
        assert_eq!(available(restricted), (false, 1));
        let mut headless = original;
        let record = sfnt_record(&headless, b"head");
        headless[record + 3] = b'D';
        assert_eq!(available(headless), (false, 0));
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
        add(
            &mut book,
            face("installed.ttf", 400.0, false),
            "Installed Face",
        );
        add(
            &mut book,
            face("embedded.ttf", 400.0, true),
            "Embedded Face",
        );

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
        add(&mut book, face("installed.ttf", 400.0, false), "함초롬바탕");
        add(&mut book, face("embedded.ttf", 400.0, true), "바탕");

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
        let bytes = std::fs::read("../assets/fonts/LiberationSans-Regular.ttf").expect("test font");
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
            book.all_faces()
                .all(|(_, face)| face.path.starts_with(Path::new(EMBEDDED_ROOT)))
        );
        let id = book.any_face().unwrap();
        book.trim_loaded();
        assert!(book.glyph(id, 'A').is_some());
        assert_eq!(book.clone_index().face_count(), 0);
        book.detach_document();
        assert!(book.display_font(id).is_none());
    }

    #[test]
    fn header_only_scan_matches_full_file_and_trims_loaded_bytes() {
        let path = PathBuf::from("../assets/fonts/LiberationSans-Regular.ttf");
        let mut scanned = FontBook::scan(std::slice::from_ref(&path));
        let mut full = FontBook::default();
        full.add_bytes(path.clone(), std::fs::read(&path).expect("test font"));

        assert_eq!(scanned.face_count(), full.face_count());
        assert_eq!(
            scanned.find("Liberation Sans", false),
            full.find("Liberation Sans", false)
        );
        assert!(scanned.files.is_empty());

        let (id, _) = scanned.find("Liberation Sans", false).expect("face");
        assert!(scanned.glyph(id, 'A').is_some());
        assert!(!scanned.loaded.is_empty());
        assert!(!scanned.files.is_empty());

        let cloned = scanned.clone_index();
        assert_eq!(cloned.face_count(), scanned.face_count());
        assert!(cloned.loaded.is_empty());
        assert!(cloned.files.is_empty());

        scanned.trim_loaded();
        assert!(scanned.loaded.is_empty());
        assert!(scanned.files.is_empty());
        assert!(scanned.glyph(id, 'A').is_some());
    }

    #[test]
    fn ink_bounds_are_finite_and_ordered_for_glyphs() {
        let path = PathBuf::from("../assets/fonts/LiberationSans-Regular.ttf");
        let mut book = FontBook::scan(std::slice::from_ref(&path));
        let (id, _) = book.find("Liberation Sans", false).expect("face");
        for sample in ["A", "[", "g"] {
            let ink = book.ink(id, sample);
            assert!(
                ink.min_x.is_finite() && ink.max_x.is_finite(),
                "{sample}: {ink:?}"
            );
            assert!(
                ink.min_y.is_finite() && ink.max_y.is_finite(),
                "{sample}: {ink:?}"
            );
            assert!(ink.min_y < ink.max_y, "{sample}: {ink:?}");
            assert!(ink.min_y > -2.0 && ink.max_y < 2.0, "{sample}: {ink:?}");
        }
    }
}
