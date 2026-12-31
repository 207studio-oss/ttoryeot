use clap::Parser;
use hwp_core::{BlobKind, Document, Fatal, ParseOptions, SCHEMA_VERSION, Warning, parse};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[path = "../output.rs"]
mod output;
#[path = "../password.rs"]
mod password;
#[path = "../stdout.rs"]
mod stdout;

use output::InputGuard;

#[global_allocator]
static ALLOCATOR: ttoryeot_alloc::Allocator = ttoryeot_alloc::Allocator;

#[derive(Serialize)]
struct Success<'a> {
    schema: u32,
    ok: bool,
    document: &'a Document,
    assets: BTreeMap<String, String>,
    warnings: &'a [Warning],
}

#[derive(Serialize)]
struct Failure<'a> {
    schema: u32,
    ok: bool,
    fatal: &'a Fatal,
}

fn sniff_ext(data: &[u8]) -> &'static str {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "gif"
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "webp"
    } else if data.starts_with(b"BM") {
        "bmp"
    } else if data.starts_with(b"II*\x00") || data.starts_with(b"MM\x00*") {
        "tif"
    } else if data.len() >= 44 && data.starts_with(&[1, 0, 0, 0]) && &data[40..44] == b" EMF" {
        "emf"
    } else if data.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) {
        "wmf"
    } else {
        "bin"
    }
}

fn safe_stem(id: &str, index: usize) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        format!("bin_{index:04}")
    } else {
        format!("{index:04}_{}", &trimmed[..trimmed.len().min(64)])
    }
}

#[derive(Parser)]
#[command(name = "ttoryeot-checky")]
struct Cli {
    #[arg(long, value_name = "DIR")]
    assets_dir: Option<PathBuf>,
    #[arg(long, value_name = "VAR")]
    password_env: Option<String>,
    #[arg(value_name = "INPUT")]
    input: PathBuf,
}

fn emit_json<T: Serialize>(value: &T) -> std::io::Result<()> {
    stdout::write_with(|out| {
        serde_json::to_writer(&mut *out, value)?;
        out.write_all(b"\n")
    })
}

fn report<T: Serialize>(value: &T, code: ExitCode) -> ExitCode {
    match emit_json(value) {
        Ok(()) => code,
        Err(error) => stdout::failed(&error, ExitCode::FAILURE),
    }
}

fn refuse(fatal: &Fatal) -> ExitCode {
    report(
        &Failure {
            schema: SCHEMA_VERSION,
            ok: false,
            fatal,
        },
        ExitCode::FAILURE,
    )
}

fn export_assets(
    document: &Document,
    input: &Path,
    dir: &Path,
) -> std::io::Result<BTreeMap<String, String>> {
    std::fs::create_dir_all(dir)?;
    let guard = InputGuard::new(input, dir)?;
    let mut assets = BTreeMap::new();
    for (idx, blob) in document.bins.iter().enumerate() {
        if blob.kind != BlobKind::Picture || blob.data.is_empty() {
            continue;
        }
        let (ext, bytes): (&str, std::borrow::Cow<'_, [u8]>) =
            if matches!(sniff_ext(&blob.data), "wmf" | "emf")
                || hwp_core::metafile::is_metafile(&blob.data)
            {
                if let Ok(meta) = hwp_core::metafile::parse(&blob.data) {
                    (
                        "svg",
                        std::borrow::Cow::Owned(hwp_core::metafile::to_svg(&meta).into_bytes()),
                    )
                } else {
                    (
                        sniff_ext(&blob.data),
                        std::borrow::Cow::Borrowed(&blob.data),
                    )
                }
            } else {
                (
                    sniff_ext(&blob.data),
                    std::borrow::Cow::Borrowed(&blob.data),
                )
            };
        let fname = format!("{}.{ext}", safe_stem(&blob.id, idx));
        let path = dir.join(&fname);
        guard.check(fname.as_ref())?;
        ttoryeot::files::replace_file_unsynced(&path, &bytes)?;
        assets.insert(blob.id.clone(), fname);
    }
    Ok(assets)
}

fn main() -> ExitCode {
    let Cli {
        assets_dir,
        password_env,
        input,
    } = Cli::parse();
    let password = match password::resolve(password_env.as_deref()) {
        Ok(password) => password,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    let bytes = match std::fs::read(&input) {
        Ok(b) => b,
        Err(e) => return refuse(&Fatal::Internal(format!("read failed: {e}"))),
    };
    let options = ParseOptions {
        password,
        ..ParseOptions::default()
    };
    let mut parsed = match parse(&bytes, &options) {
        Ok(parsed) => parsed,
        Err(fatal) => return refuse(&fatal),
    };
    drop(bytes);
    parsed.document.sanitize_non_finite();
    let assets = match assets_dir
        .as_deref()
        .map(|dir| export_assets(&parsed.document, &input, dir))
        .transpose()
    {
        Ok(assets) => assets.unwrap_or_default(),
        Err(e) => return refuse(&Fatal::Internal(format!("asset export failed: {e}"))),
    };
    parsed.document.bins.clear();
    report(
        &Success {
            schema: SCHEMA_VERSION,
            ok: true,
            document: &parsed.document,
            assets,
            warnings: &parsed.warnings,
        },
        ExitCode::SUCCESS,
    )
}
