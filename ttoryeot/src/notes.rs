use crate::components::{Component, Kind, PageComponents};
use crate::files::{replace_file, replace_file_unsynced};
use crate::scene::Rect;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};

pub const FORMAT: u32 = 1;
const AREA_TARGETS: usize = 40;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub kind: String,
    pub name: String,
    pub path: String,
    pub text: String,
    pub bounds: [f32; 4],
}

impl Target {
    pub fn from_component(page: &PageComponents, component: &Component) -> Self {
        let text = if component.content.is_empty() {
            component.text.clone()
        } else {
            component.content.clone()
        };
        Self {
            kind: component.kind.key().to_string(),
            name: component.name.clone(),
            path: page.path(component.id),
            text,
            bounds: rect_array(component.bounds),
        }
    }
}

pub fn area_targets<'a>(
    page: &PageComponents,
    components: impl IntoIterator<Item = &'a Component>,
) -> Vec<Target> {
    components
        .into_iter()
        .filter(|c| !matches!(c.kind, Kind::Page | Kind::Body | Kind::Control))
        .filter(|c| c.kind != Kind::Paragraph || !c.content.trim().is_empty())
        .take(AREA_TARGETS)
        .map(|c| Target::from_component(page, c))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: u32,
    pub page: usize,
    pub area: bool,
    pub bounds: [f32; 4],
    pub targets: Vec<Target>,
    pub comment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
    pub created: u64,
    pub document_fingerprint: String,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteBook {
    pub format: u32,
    pub document: String,
    pub next_id: u32,
    pub notes: Vec<Note>,
}

pub struct Draft {
    pub page: usize,
    pub area: bool,
    pub bounds: Rect,
    pub targets: Vec<Target>,
    pub comment: String,
    pub replacement: Option<String>,
}

impl NoteBook {
    pub fn new(document: &Path) -> Self {
        Self {
            format: FORMAT,
            document: key(document),
            next_id: 1,
            notes: Vec::new(),
        }
    }

    pub fn add(&mut self, draft: Draft, fingerprint: String, created: u64) -> Result<u32, String> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .filter(|&next| next != u32::MAX)
            .ok_or("주석 번호를 더 만들 수 없어요")?;
        self.notes.push(Note {
            id,
            page: draft.page,
            area: draft.area,
            bounds: rect_array(draft.bounds),
            targets: draft.targets,
            comment: draft.comment,
            replacement: draft.replacement.filter(|text| !text.is_empty()),
            created,
            document_fingerprint: fingerprint,
            resolved: false,
            resolution: None,
        });
        Ok(id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Note> {
        self.notes.iter_mut().find(|note| note.id == id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.notes.len();
        self.notes.retain(|note| note.id != id);
        self.notes.len() != before
    }

    pub fn open_count(&self) -> usize {
        self.notes.iter().filter(|note| !note.resolved).count()
    }
}

pub fn fingerprint(bytes: &[u8]) -> String {
    format!("{:016x}", fnv(bytes))
}

pub fn key(document: &Path) -> String {
    std::fs::canonicalize(document)
        .unwrap_or_else(|_| document.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

pub fn file_name(document: &Path) -> String {
    key_file_name(&key(document))
}

fn key_file_name(key: &str) -> String {
    format!("{:016x}.json", fnv(key.as_bytes()))
}

pub fn file_path(dir: &Path, document: &Path) -> PathBuf {
    dir.join(file_name(document))
}

pub fn load(dir: &Path, document: &Path) -> Result<NoteBook, String> {
    let key = key(document);
    read(&dir.join(key_file_name(&key)), &key)
}

pub fn update<T>(
    dir: &Path,
    document: &Path,
    change: impl FnOnce(&mut NoteBook) -> T,
) -> Result<(NoteBook, T), String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("주석 폴더를 만들지 못했습니다: {error}"))?;
    let key = key(document);
    let path = dir.join(key_file_name(&key));
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .and_then(|file| file.lock().map(|()| file))
        .map_err(|error| format!("주석 파일을 잠그지 못했습니다: {error}"))?;
    let mut book = read(&path, &key)?;
    let result = change(&mut book);
    save(&path, &key, &book)?;
    drop(lock);
    Ok((book, result))
}

fn read(path: &Path, key: &str) -> Result<NoteBook, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(NoteBook::new(Path::new(key)));
        }
        Err(error) => return Err(format!("주석 파일을 읽지 못했습니다: {error}")),
    };
    let book: NoteBook = serde_json::from_str(&text)
        .map_err(|error| format!("주석 파일을 읽지 못했습니다({}): {error}", path.display()))?;
    check(&book, key)
        .map_err(|error| format!("주석 파일을 읽지 못했습니다({}): {error}", path.display()))?;
    Ok(book)
}

fn check(book: &NoteBook, key: &str) -> Result<(), String> {
    if book.format != FORMAT {
        return Err(format!(
            "주석 파일의 판({})을 이 또렷은 읽지 못합니다",
            book.format
        ));
    }
    if book.document != key {
        return Err("다른 문서의 주석입니다".into());
    }
    let mut ids = HashSet::new();
    for note in &book.notes {
        if !ids.insert(note.id) {
            return Err(format!("주석 번호 {}이(가) 겹칩니다", note.id));
        }
        if !note
            .bounds
            .into_iter()
            .chain(note.targets.iter().flat_map(|target| target.bounds))
            .all(f32::is_finite)
        {
            return Err(format!("주석 번호 {}의 좌표가 올바르지 않습니다", note.id));
        }
    }
    if book.next_id <= ids.into_iter().max().unwrap_or(0) || book.next_id == u32::MAX {
        return Err(format!(
            "다음 주석 번호({})가 올바르지 않습니다",
            book.next_id
        ));
    }
    Ok(())
}

fn save(path: &Path, key: &str, book: &NoteBook) -> Result<(), String> {
    check(book, key).map_err(|error| format!("주석 파일을 쓰지 않았습니다: {error}"))?;
    let text = serde_json::to_string_pretty(book).map_err(|error| error.to_string())?;
    replace_file(path, text.as_bytes())
        .map_err(|error| format!("주석 파일을 쓰지 못했습니다: {error}"))
}

const PRESENCE_FILE: &str = "viewer.json";
const OPEN_DIR: &str = "open";
pub const PRESENCE_TIMEOUT: u64 = 6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    pub seen: u64,
    pub process: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenRequest {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
}

pub fn announce(dir: &Path, presence: &Presence) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let text = serde_json::to_string(presence).map_err(|error| error.to_string())?;
    replace_file_unsynced(&dir.join(PRESENCE_FILE), text.as_bytes())
        .map_err(|error| error.to_string())
}

pub fn withdraw(dir: &Path, process: u32) {
    if present(dir).is_some_and(|presence| presence.process == process) {
        let _ = std::fs::remove_file(dir.join(PRESENCE_FILE));
    }
}

pub fn present(dir: &Path) -> Option<Presence> {
    let text = std::fs::read_to_string(dir.join(PRESENCE_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn viewer_running(dir: &Path, now: u64) -> bool {
    present(dir).is_some_and(|presence| now.saturating_sub(presence.seen) <= PRESENCE_TIMEOUT)
}

pub fn post_open(dir: &Path, request: &OpenRequest, token: &str) -> Result<PathBuf, String> {
    let inbox = dir.join(OPEN_DIR);
    std::fs::create_dir_all(&inbox)
        .map_err(|error| format!("열기 요청 폴더를 만들지 못했습니다: {error}"))?;
    let path = inbox.join(format!("{token}.json"));
    let text = serde_json::to_string(request).map_err(|error| error.to_string())?;
    replace_file(&path, text.as_bytes())
        .map_err(|error| format!("열기 요청을 쓰지 못했습니다: {error}"))?;
    Ok(path)
}

pub fn take_open_requests(dir: &Path) -> Vec<OpenRequest> {
    let Ok(entries) = std::fs::read_dir(dir.join(OPEN_DIR)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok();
            std::fs::remove_file(&path).ok()?;
            serde_json::from_str(&text?).ok()
        })
        .collect()
}

fn rect_array(rect: Rect) -> [f32; 4] {
    [rect.x, rect.y, rect.width, rect.height]
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ttoryeot-notes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn draft(comment: &str) -> Draft {
        Draft {
            page: 1,
            area: false,
            bounds: Rect::new(10.0, 20.0, 30.0, 40.0),
            targets: vec![Target {
                kind: "paragraph".into(),
                name: "문단".into(),
                path: "표 > 2행 3열 > 문단".into(),
                text: "09:30 시작".into(),
                bounds: [10.0, 20.0, 30.0, 40.0],
            }],
            comment: comment.into(),
            replacement: Some(String::new()),
        }
    }

    #[test]
    fn saves_and_loads_a_book_and_never_reuses_ids() {
        let dir = scratch("roundtrip");
        let document = dir.join("문서.hwpx");
        assert_eq!(load(&dir, &document).unwrap().notes.len(), 0);

        let (book, ids) = update(&dir, &document, |book| {
            let first = book.add(draft("10시로"), "f".into(), 1).unwrap();
            let second = book.add(draft("굵게"), "f".into(), 2).unwrap();
            assert!(book.remove(second));
            let third = book.add(draft("다시"), "f".into(), 3).unwrap();
            book.get_mut(first).unwrap().resolved = true;
            [first, second, third]
        })
        .unwrap();
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(book.notes[0].replacement, None);

        let loaded = load(&dir, &document).unwrap();
        assert_eq!(loaded, book);
        assert_eq!(loaded.open_count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn concurrent_updates_all_survive() {
        let dir = scratch("threads");
        let document = dir.join("문서.hwpx");
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    barrier.wait();
                    for _ in 0..5 {
                        update(&dir, &document, |book| {
                            std::thread::sleep(std::time::Duration::from_millis(1));
                            book.add(draft("동시"), String::new(), 0)
                        })
                        .unwrap()
                        .1
                        .unwrap();
                    }
                });
            }
        });
        assert_eq!(load(&dir, &document).unwrap().notes.len(), 40);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn update_fails_when_the_lock_cannot_be_taken() {
        let dir = scratch("lock");
        let document = dir.join("문서.hwpx");
        std::fs::create_dir_all(file_path(&dir, &document).with_extension("lock")).unwrap();
        let mut changed = false;
        let error = update(&dir, &document, |_| changed = true).unwrap_err();
        assert!(error.contains("잠그지"), "{error}");
        assert!(!changed);
        assert!(!file_path(&dir, &document).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_each_invalid_notebook_and_leaves_it_untouched() {
        let dir = scratch("invalid");
        let document = dir.join("문서.hwpx");
        let (valid, _) = update(&dir, &document, |book| {
            book.add(draft("하나"), String::new(), 0).unwrap();
        })
        .unwrap();
        let path = file_path(&dir, &document);
        let broken: [fn(&mut NoteBook); 6] = [
            |book| book.document.push('x'),
            |book| book.notes.push(book.notes[0].clone()),
            |book| book.next_id = 1,
            |book| book.next_id = u32::MAX,
            |book| {
                book.notes.clear();
                book.next_id = 0;
            },
            |book| book.format = FORMAT + 1,
        ];
        for (case, spoil) in broken.into_iter().enumerate() {
            let mut book = valid.clone();
            spoil(&mut book);
            let text = serde_json::to_string(&book).unwrap();
            std::fs::write(&path, &text).unwrap();
            assert!(load(&dir, &document).is_err(), "case {case}");
            assert!(update(&dir, &document, |_| ()).is_err(), "case {case}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "case {case}");
        }
        std::fs::write(&path, serde_json::to_string(&valid).unwrap()).unwrap();
        assert!(update(&dir, &document, |book| book.next_id = 1).is_err());
        assert_eq!(load(&dir, &document).unwrap(), valid);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn non_finite_bounds_cannot_corrupt_saved_notes() {
        let dir = scratch("bounds");
        let document = dir.join("문서.hwpx");
        let (saved, _) = update(&dir, &document, |book| {
            book.add(draft("valid"), String::new(), 0).unwrap();
        })
        .unwrap();
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(update(&dir, &document, |book| book.notes[0].bounds[0] = value).is_err());
            assert!(
                update(&dir, &document, |book| book.notes[0].targets[0].bounds[3] =
                    value)
                .is_err()
            );
            assert_eq!(load(&dir, &document).unwrap(), saved);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn running_out_of_ids_is_an_error_that_adds_nothing() {
        let mut book = NoteBook::new(Path::new("문서.hwpx"));
        book.next_id = u32::MAX - 1;
        assert!(book.add(draft("끝"), String::new(), 0).is_err());
        book.next_id = u32::MAX;
        assert!(book.add(draft("끝"), String::new(), 0).is_err());
        assert!(book.notes.is_empty());
    }

    #[test]
    fn reports_a_broken_file_instead_of_starting_over() {
        let dir = scratch("broken");
        let document = dir.join("문서.hwpx");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(file_path(&dir, &document), "{ not json").unwrap();
        assert!(
            load(&dir, &document)
                .unwrap_err()
                .contains("읽지 못했습니다")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hands_open_requests_to_one_running_viewer() {
        let dir = scratch("viewer");
        assert!(!viewer_running(&dir, 100));
        assert!(take_open_requests(&dir).is_empty());

        let presence = Presence {
            seen: 100,
            process: 7,
        };
        announce(&dir, &presence).unwrap();
        assert!(viewer_running(&dir, 100 + PRESENCE_TIMEOUT));
        assert!(!viewer_running(&dir, 101 + PRESENCE_TIMEOUT));

        let first = OpenRequest {
            path: "/문서/가.hwpx".into(),
            page: Some(2),
        };
        let second = OpenRequest {
            path: "/문서/나.hwp".into(),
            page: None,
        };
        let posted = post_open(&dir, &first, "1-7").unwrap();
        post_open(&dir, &second, "2-7").unwrap();
        assert!(posted.exists());
        assert_eq!(take_open_requests(&dir), vec![first, second]);
        assert!(!posted.exists());
        assert!(take_open_requests(&dir).is_empty());

        withdraw(&dir, 8);
        assert_eq!(present(&dir), Some(presence));
        withdraw(&dir, 7);
        assert_eq!(present(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fingerprints_and_file_names_are_stable() {
        assert_eq!(fingerprint(b""), "cbf29ce484222325");
        assert_eq!(fingerprint(b"a"), fingerprint(b"a"));
        assert_ne!(fingerprint(b"a"), fingerprint(b"b"));
        let a = Path::new("/nope/a.hwpx");
        assert_eq!(file_name(a), file_name(a));
        assert_ne!(file_name(a), file_name(Path::new("/nope/b.hwpx")));
        assert!(file_name(a).ends_with(".json"));
    }
}
