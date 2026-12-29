use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Hwp,
    Hwpx,
}

impl Kind {
    pub fn of(path: &Path) -> Option<Kind> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "hwp" => Some(Kind::Hwp),
            "hwpx" => Some(Kind::Hwpx),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Hwp => "hwp",
            Kind::Hwpx => "hwpx",
        }
    }
}

pub fn documents(dir: &Path) -> io::Result<BTreeMap<PathBuf, Kind>> {
    let mut found = BTreeMap::new();
    visit_files(dir, |path| {
        if let Some(kind) = Kind::of(&path) {
            found.insert(path.canonicalize()?, kind);
        }
        Ok(())
    })?;
    Ok(found)
}

fn visit_files(dir: &Path, mut visit: impl FnMut(PathBuf) -> io::Result<()>) -> io::Result<()> {
    let mut visited = HashSet::from([dir.canonicalize()?]);
    let mut pending = vec![dir.to_owned()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next)? {
            let path = entry?.path();
            if path.is_dir() {
                if visited.insert(path.canonicalize()?) {
                    pending.push(path);
                }
            } else {
                visit(path)?;
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Manifest {
    docs: Vec<ManifestDoc>,
}

#[derive(Deserialize)]
struct ManifestDoc {
    input: String,
    reference: String,
    reference_source: Option<String>,
}

pub struct Reference {
    pub document: PathBuf,
    pub pdf: PathBuf,
    pub kind: Kind,
    pub source: String,
    pub set: String,
}

pub const DEFAULT_SOURCE: &str = "manifest-default";
pub const DEFAULT_SET: &str = "manifest";

pub struct SetCount {
    pub set: String,
    pub added: usize,
    pub replaced: usize,
}

pub fn references(
    spec: &str,
    documents_dir: &Path,
) -> Result<(Vec<Reference>, Vec<SetCount>), String> {
    let mut out: Vec<Reference> = Vec::new();
    let mut at: HashMap<PathBuf, usize> = HashMap::new();
    let mut counts = Vec::new();
    for part in std::env::split_paths(spec) {
        let part = part.to_string_lossy().into_owned();
        let (set, path) = match part.split_once('=') {
            Some((set, path)) if !set.is_empty() && !set.contains(['/', '\\', ':']) => {
                (set.to_string(), PathBuf::from(path))
            }
            _ => (DEFAULT_SET.to_string(), PathBuf::from(part)),
        };
        let listed = if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            json_entries(&path, documents_dir)
        } else {
            tab_entries(&path, documents_dir)
        }
        .map_err(|error| format!("{set}: {error}"))?;
        let mut count = SetCount {
            set: set.clone(),
            added: 0,
            replaced: 0,
        };
        for entry in listed {
            if let Some(&index) = at.get(&entry.document) {
                out[index].pdf = entry.pdf;
                out[index].source = entry.source;
                count.replaced += 1;
            } else {
                at.insert(entry.document.clone(), out.len());
                out.push(Reference {
                    set: set.clone(),
                    ..entry
                });
                count.added += 1;
            }
        }
        counts.push(count);
    }
    Ok((out, counts))
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv1a(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

pub fn digest(references: &[Reference]) -> Result<String, String> {
    let mut hash = FNV_OFFSET;
    for reference in references {
        let pdf =
            fs::read(&reference.pdf).map_err(|error| format!("read pdf: {}", error.kind()))?;
        for path in [&reference.document, &reference.pdf] {
            let name = path.file_name().unwrap_or_default().as_encoded_bytes();
            hash = fnv1a(fnv1a(hash, name), &[0]);
        }
        hash = fnv1a(hash, &(pdf.len() as u64).to_le_bytes());
        hash = fnv1a(hash, &fnv1a(FNV_OFFSET, &pdf).to_le_bytes());
    }
    Ok(format!("{hash:016x}"))
}

fn json_entries(manifest: &Path, documents_dir: &Path) -> Result<Vec<Reference>, String> {
    let text = fs::read_to_string(manifest).map_err(|error| format!("manifest: {error}"))?;
    let parsed: Manifest =
        serde_json::from_str(&text).map_err(|error| format!("manifest: {error}"))?;
    let mut documents = Paths::new(documents_dir);
    let mut pdfs = Paths::new(manifest.parent().unwrap_or(Path::new(".")));
    parsed
        .docs
        .into_iter()
        .enumerate()
        .map(|(index, doc)| {
            entry(&mut documents, &mut pdfs, doc)
                .map_err(|error| format!("manifest doc #{index}: {error}"))
        })
        .collect()
}

fn tab_entries(list: &Path, documents_dir: &Path) -> Result<Vec<Reference>, String> {
    let text = fs::read_to_string(list).map_err(|error| format!("list: {error}"))?;
    let mut documents = Paths::new(documents_dir);
    let mut pdfs = Paths::new(list.parent().unwrap_or(Path::new(".")));
    text.trim_start_matches('\u{feff}')
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|(number, line)| {
            let columns: Vec<&str> = line.split('\t').map(str::trim).collect();
            let [pdf, document, rest @ ..] = columns.as_slice() else {
                return Err(format!("list line {}: needs pdf and document", number + 1));
            };
            let source = rest.get(1).filter(|text| !text.is_empty());
            entry(
                &mut documents,
                &mut pdfs,
                ManifestDoc {
                    input: document.to_string(),
                    reference: pdf.to_string(),
                    reference_source: source.map(|text| text.to_string()),
                },
            )
            .map_err(|error| format!("list line {}: {error}", number + 1))
        })
        .collect()
}

fn entry(documents: &mut Paths, pdfs: &mut Paths, doc: ManifestDoc) -> Result<Reference, String> {
    let document = documents.resolve(&doc.input)?;
    let pdf = pdfs.resolve(&doc.reference)?;
    let kind = Kind::of(&document).ok_or("not hwp/hwpx")?;
    let document = document
        .canonicalize()
        .map_err(|error| format!("document: {}", error.kind()))?;
    Ok(Reference {
        document,
        pdf,
        kind,
        source: doc
            .reference_source
            .unwrap_or_else(|| DEFAULT_SOURCE.to_string()),
        set: DEFAULT_SET.to_string(),
    })
}

struct Paths<'a> {
    root: &'a Path,
    by_name: HashMap<OsString, Option<PathBuf>>,
    requested: HashMap<PathBuf, PathBuf>,
}

impl<'a> Paths<'a> {
    fn new(root: &'a Path) -> Self {
        let root = if root.as_os_str().is_empty() {
            Path::new(".")
        } else {
            root
        };
        Self {
            root,
            by_name: HashMap::new(),
            requested: HashMap::new(),
        }
    }

    fn resolve(&mut self, raw: &str) -> Result<PathBuf, String> {
        let relative = PathBuf::from(raw.replace('\\', "/"));
        let path = self.find(&relative)?;
        if let Some(previous) = self.requested.insert(path.clone(), relative.clone())
            && previous != relative
        {
            return Err("ambiguous basename".to_string());
        }
        Ok(path)
    }

    fn find(&mut self, relative: &Path) -> Result<PathBuf, String> {
        if relative
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            let path = self.root.join(relative);
            if path.is_file() {
                return Ok(path);
            }
            if let Some(prefix) = self.root.file_name()
                && let Ok(rest) = relative.strip_prefix(prefix)
                && self.root.join(rest).is_file()
            {
                return Ok(self.root.join(rest));
            }
        }
        let name = relative.file_name().ok_or("document or pdf missing")?;
        if self.by_name.is_empty() {
            visit_files(self.root, |file| {
                if let Some(name) = file.file_name()
                    && file.is_file()
                {
                    self.by_name
                        .entry(name.to_owned())
                        .and_modify(|p| *p = None)
                        .or_insert(Some(file));
                }
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        }
        self.by_name
            .get(name)
            .ok_or("document or pdf missing")?
            .clone()
            .ok_or_else(|| "ambiguous basename".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ttoryeot-score-golden-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir_all(dir.join("files")).unwrap();
        fs::create_dir_all(dir.join("json")).unwrap();
        fs::create_dir_all(dir.join("tab/pdfs")).unwrap();
        for name in ["a.hwp", "b.hwpx", "c.hwp"] {
            fs::write(dir.join("files").join(name), b"").unwrap();
        }
        for name in [
            "json/a.pdf",
            "json/b.pdf",
            "tab/pdfs/a.pdf",
            "tab/pdfs/c.pdf",
        ] {
            fs::write(dir.join(name), b"").unwrap();
        }
        fs::write(
            dir.join("json/manifest.json"),
            r#"{"docs": [
                {"input": "x/a.hwp", "reference": "a.pdf"},
                {"input": "b.hwpx", "reference": "b.pdf", "reference_source": "win"}
            ]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("tab/list.txt"),
            "\u{feff}# pdf_rel\tsource_rel\tref_pages\thangul_version\n\
             pdfs/c.pdf\tfiles/c.hwp\t3\t12.30 mac\n\
             pdfs/a.pdf\tfiles/a.hwp\t1\t12.30 mac\n",
        )
        .unwrap();
        dir
    }

    fn spec(parts: &[PathBuf]) -> String {
        std::env::join_paths(parts)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn later_list_adds_new_documents_and_replaces_earlier_pdfs_keeping_the_set() {
        let dir = scratch("merge");
        let spec = spec(&[
            PathBuf::from(format!(
                "tuned={}",
                dir.join("json/manifest.json").display()
            )),
            PathBuf::from(format!("heldout={}", dir.join("tab/list.txt").display())),
        ]);
        let (references, counts) = references(&spec, &dir.join("files")).unwrap();
        let summary: Vec<(String, String, String)> = references
            .iter()
            .map(|reference| {
                (
                    reference
                        .document
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into(),
                    reference.set.clone(),
                    reference.source.clone(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("a.hwp".into(), "tuned".into(), "12.30 mac".into()),
                ("b.hwpx".into(), "tuned".into(), "win".into()),
                ("c.hwp".into(), "heldout".into(), "12.30 mac".into()),
            ]
        );
        assert_eq!(references[0].pdf, dir.join("tab").join("pdfs/a.pdf"));
        let counts: Vec<(&str, usize, usize)> = counts
            .iter()
            .map(|count| (count.set.as_str(), count.added, count.replaced))
            .collect();
        assert_eq!(counts, [("tuned", 2, 0), ("heldout", 1, 1)]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn same_named_documents_keep_separate_pdfs_across_lists() {
        let dir = scratch("nested");
        let files = dir.join("files").canonicalize().unwrap();
        fs::create_dir(files.join("sub")).unwrap();
        fs::write(files.join("sub/a.hwp"), b"").unwrap();
        fs::create_dir(dir.join("json/sub")).unwrap();
        let manifest = dir.join("json/manifest.json");
        fs::write(
            &manifest,
            r#"{"docs": [
                {"input": "a.hwp", "reference": "a.pdf"},
                {"input": "sub\\a.hwp", "reference": "sub/a.pdf"}
            ]}"#,
        )
        .unwrap();
        assert!(references(&manifest.to_string_lossy(), &files).is_err());
        fs::write(dir.join("json/sub/a.pdf"), b"nested").unwrap();
        let (refs, _) = references(&manifest.to_string_lossy(), &files).unwrap();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].document, files.join("a.hwp"));
        assert_eq!(refs[1].document, files.join("sub/a.hwp"));
        fs::write(&refs[0].pdf, b"root").unwrap();
        assert_eq!(fs::read(&refs[1].pdf).unwrap(), b"nested");
        let list = dir.join("tab/list.txt");
        fs::write(&list, "pdfs/a.pdf\tfiles/sub/a.hwp\n").unwrap();
        let (refs, _) = references(&spec(&[manifest, list]), &files).unwrap();
        assert_eq!(fs::read(&refs[0].pdf).unwrap(), b"root");
        assert_eq!(refs[1].pdf, dir.join("tab/pdfs/a.pdf"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ambiguous_basename_cannot_replace_a_missing_relative_path() {
        let dir = scratch("ambiguous");
        let files = dir.join("files");
        fs::create_dir(files.join("sub")).unwrap();
        fs::write(files.join("sub/a.hwp"), b"").unwrap();
        let manifest = dir.join("json/manifest.json");
        let error = references(&manifest.to_string_lossy(), &files)
            .err()
            .unwrap();
        assert_eq!(error, "manifest: manifest doc #0: ambiguous basename");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unlabeled_json_manifest_keeps_the_default_set_and_source() {
        let dir = scratch("plain");
        let manifest = dir.join("json/manifest.json");
        let (references, _) = references(&manifest.to_string_lossy(), &dir.join("files")).unwrap();
        assert_eq!(references.len(), 2);
        assert_eq!(references[0].set, DEFAULT_SET);
        assert_eq!(references[0].source, DEFAULT_SOURCE);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_symlink_loop_lists_each_file_once() {
        use std::os::unix::fs::symlink;
        let dir = scratch("loop");
        let files = dir.join("files");
        fs::create_dir(files.join("sub")).unwrap();
        fs::write(files.join("sub/d.hwp"), b"").unwrap();
        symlink(&files, files.join("sub/back")).unwrap();
        symlink(files.join("sub"), files.join("again")).unwrap();
        symlink(files.join("a.hwp"), files.join("sub/alias.hwp")).unwrap();
        let listed: Vec<PathBuf> = documents(&files).unwrap().into_keys().collect();
        let canonical = files.canonicalize().unwrap();
        assert_eq!(
            listed,
            ["a.hwp", "b.hwpx", "c.hwp", "sub/d.hwp"].map(|name| canonical.join(name))
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn list_row_without_its_document_is_an_error_with_the_line_number() {
        let dir = scratch("missing");
        fs::remove_file(dir.join("files/c.hwp")).unwrap();
        let list = dir.join("tab/list.txt");
        let error = references(&format!("heldout={}", list.display()), &dir.join("files"))
            .err()
            .unwrap();
        assert_eq!(error, "heldout: list line 2: document or pdf missing");
        fs::remove_dir_all(dir).unwrap();
    }
}
