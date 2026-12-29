use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};

use hwp_core::detect::{detect, Format};
use hwp_core::hwp5::record::{self, Record};
use hwp_core::{parse, ParseOptions, Parsed};
use serde::de::DeserializeOwned;
use serde::Deserialize;

#[derive(Clone, Copy, PartialEq)]
pub enum Depth {
    TopLevel,
    Recursive,
}

#[derive(Deserialize)]
struct Manifest {
    docs: Vec<Input>,
}

#[derive(Deserialize)]
struct Input {
    id: String,
    input: PathBuf,
}

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repository root")
        .to_path_buf()
}

fn configured(name: &str) -> Option<OsString> {
    let value = std::env::var_os(name);
    if value.is_none() {
        println!("skipped: {name} is unset");
    }
    value
}

pub fn corpus_dir() -> Option<PathBuf> {
    configured("HWP_GOLDEN_DIR").map(|dir| {
        PathBuf::from(dir)
            .canonicalize()
            .expect("resolve corpus directory")
    })
}

pub fn hancom_manifest() -> Option<PathBuf> {
    configured("HWP_GOLDEN_HANCOM").map(|path| {
        PathBuf::from(path)
            .canonicalize()
            .expect("resolve Hancom manifest")
    })
}

pub fn outside_repository(requested: &Path) -> Result<PathBuf, &'static str> {
    let absolute = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|_| "read working directory")?
            .join(requested)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    let mut existing = normalized.as_path();
    let mut missing = Vec::new();
    while existing.symlink_metadata().is_err() {
        missing.push(existing.file_name().ok_or("invalid output path")?);
        existing = existing.parent().ok_or("invalid output path")?;
    }
    let mut resolved = existing.canonicalize().map_err(|_| "resolve output path")?;
    for name in missing.into_iter().rev() {
        resolved.push(name);
    }
    let repo = repository()
        .canonicalize()
        .map_err(|_| "resolve repository")?;
    if resolved.starts_with(repo) {
        return Err("HWP_GOLDEN_OUT must be outside the repository");
    }
    Ok(resolved)
}

fn output_path(name: &str) -> PathBuf {
    let directory = std::env::var_os("HWP_GOLDEN_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("hwp_golden_out"));
    outside_repository(&directory.join(name)).expect("private golden output path")
}

pub fn write_report(name: &str, contents: impl AsRef<[u8]>) {
    let path = output_path(name);
    fs::create_dir_all(path.parent().expect("output parent"))
        .expect("create private output directory");
    fs::write(path, contents).expect("write golden report");
}

pub fn corpus_files(dir: &Path, extensions: &[&str], depth: Depth) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(current).expect("read configured corpus directory") {
            let entry = entry.expect("read corpus entry");
            let kind = entry.file_type().expect("read corpus entry type");
            let path = entry.path();
            if kind.is_dir() && depth == Depth::Recursive {
                pending.push(path);
            } else if kind.is_file()
                && path.extension().is_some_and(|found| {
                    extensions
                        .iter()
                        .any(|wanted| found.eq_ignore_ascii_case(wanted))
                })
            {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> T {
    let bytes = fs::read(path).expect("read configured golden input");
    serde_json::from_slice(&bytes).expect("decode configured golden input")
}

fn fatal_allowlist() -> BTreeMap<String, String> {
    fs::read_to_string(repository().join("tools/hwp_golden/fatal_allow.txt"))
        .expect("read fatal allowlist")
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some((parts.next()?.to_string(), parts.next()?.to_string()))
        })
        .collect()
}

pub fn parse_unless_allowed(path: &Path) -> Option<Parsed> {
    let bytes = fs::read(path).expect("read configured corpus document");
    if detect(&bytes) == Format::Hwp3 {
        return None;
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match parse(&bytes, &ParseOptions::default()) {
        Ok(parsed) => Some(parsed),
        Err(fatal) if fatal_allowlist().get(&name).map(String::as_str) == Some(fatal.kind()) => {
            None
        }
        Err(fatal) => panic!("HWP5 parse failed: {}", fatal.kind()),
    }
}

pub type Hwp5File<'a> = cfb::CompoundFile<Cursor<&'a [u8]>>;

pub struct Hwp5Header {
    pub version: u32,
    pub flags: u32,
}

pub fn open_hwp5(bytes: &[u8]) -> Option<(Hwp5File<'_>, Hwp5Header)> {
    let mut file = cfb::OpenOptions::new().open_with(Cursor::new(bytes)).ok()?;
    if !file.is_stream("/FileHeader") {
        return None;
    }
    let header = read_stream(&mut file, "/FileHeader");
    if header.len() < 40 || !header.starts_with(b"HWP Document File") {
        return None;
    }
    let word = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().expect("HWP5 header"));
    let header = Hwp5Header {
        version: word(32),
        flags: word(36),
    };
    Some((file, header))
}

pub fn read_stream(file: &mut Hwp5File<'_>, path: impl AsRef<Path>) -> Vec<u8> {
    let mut bytes = Vec::new();
    file.open_stream(path)
        .expect("open configured HWP5 stream")
        .read_to_end(&mut bytes)
        .expect("read configured HWP5 stream");
    bytes
}

pub fn read_records_stream(
    file: &mut Hwp5File<'_>,
    header: &Hwp5Header,
    path: impl AsRef<Path>,
) -> Vec<u8> {
    let data = read_stream(file, path);
    if header.flags & 1 == 0 {
        return data;
    }
    let mut decoded = Vec::new();
    flate2::read::DeflateDecoder::new(data.as_slice())
        .read_to_end(&mut decoded)
        .expect("inflate HWP5 stream");
    decoded
}

pub fn section_records(file: &mut Hwp5File<'_>, header: &Hwp5Header) -> Vec<Vec<Record>> {
    let paths: Vec<PathBuf> = file
        .walk()
        .filter(|entry| entry.is_stream())
        .map(|entry| entry.path().to_path_buf())
        .filter(|path| {
            path.parent()
                .and_then(Path::file_name)
                .is_some_and(|parent| parent == "BodyText")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_prefix("Section"))
                    .is_some_and(|index| {
                        !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
                    })
        })
        .collect();
    paths
        .into_iter()
        .map(|path| {
            let data = read_records_stream(file, header, path);
            let (records, warnings) = record::parse_checked(&data, None);
            assert!(warnings.is_empty(), "truncated HWP5 corpus records");
            records
        })
        .collect()
}

pub fn hancom_inputs(manifest: &Path, corpus: &Path) -> BTreeMap<String, PathBuf> {
    let base = manifest.parent().expect("manifest parent");
    let mut inputs = BTreeMap::new();
    for Input { id, input } in read_json::<Manifest>(manifest).docs {
        let path = base
            .join(input)
            .canonicalize()
            .expect("resolve configured corpus document");
        assert!(
            path.is_file() && path.starts_with(corpus),
            "document is outside HWP_GOLDEN_DIR"
        );
        assert!(
            !id.is_empty() && inputs.insert(id, path).is_none(),
            "invalid or duplicate manifest id"
        );
    }
    inputs
}
