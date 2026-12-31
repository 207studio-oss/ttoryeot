use hwp_core::{Document, Fatal, ParseOptions, Parsed, SCHEMA_VERSION, Warning, parse};
use serde::Serialize;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[path = "../stdout.rs"]
mod stdout;

#[global_allocator]
static ALLOCATOR: ttoryeot_alloc::Allocator = ttoryeot_alloc::Allocator;

#[derive(Serialize)]
struct Success<'a> {
    schema: u32,
    ok: bool,
    document: &'a Document,
    warnings: &'a [Warning],
}

#[derive(Serialize)]
struct Failure<'a> {
    schema: u32,
    ok: bool,
    fatal: &'a Fatal,
}

#[derive(Serialize)]
struct TextSuccess {
    file: String,
    ok: bool,
    tables: usize,
    pictures: usize,
    paras: Vec<String>,
}

#[derive(Serialize)]
struct LineSuccess<'a> {
    file: &'a str,
    ok: bool,
    #[serde(flatten)]
    line: &'a hwp_core::probe::ProbeLine,
}

#[derive(Serialize)]
struct LineFailure<'a> {
    file: &'a str,
    ok: bool,
    fatal: &'a Fatal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Model,
    Frame,
    Text,
    Lines,
    NumberingRaw,
    ShapeFills,
}

#[derive(Debug)]
struct Args {
    format: OutputFormat,
    paths: Vec<PathBuf>,
}

fn usage() -> &'static str {
    "usage: hwp-dump [--format model|frame|text|lines|numbering-raw|shape-fills] <file>..."
}

fn parse_format(value: &str) -> Option<OutputFormat> {
    match value {
        "model" => Some(OutputFormat::Model),
        "frame" => Some(OutputFormat::Frame),
        "text" => Some(OutputFormat::Text),
        "lines" => Some(OutputFormat::Lines),
        "numbering-raw" => Some(OutputFormat::NumberingRaw),
        "shape-fills" => Some(OutputFormat::ShapeFills),
        _ => None,
    }
}

fn next_value<I>(args: &mut I, name: &str) -> Result<OsString, String>
where
    I: Iterator<Item = OsString>,
{
    args.next()
        .ok_or_else(|| format!("{name} requires a value"))
}

fn parse_args<I>(mut args: I) -> Result<Option<Args>, String>
where
    I: Iterator<Item = OsString>,
{
    let mut format = OutputFormat::Model;
    let mut paths = Vec::new();
    while let Some(argument) = args.next() {
        let text = argument.to_string_lossy();
        match text.as_ref() {
            "-h" | "--help" => return Ok(None),
            "--format" => {
                let value = next_value(&mut args, "--format")?;
                format = parse_format(&value.to_string_lossy())
                    .ok_or_else(|| format!("unknown format: {}", value.to_string_lossy()))?;
            }
            _ if text.starts_with("--format=") => {
                format = parse_format(&text["--format=".len()..])
                    .ok_or_else(|| format!("unknown format: {}", &text["--format=".len()..]))?;
            }
            _ => paths.push(PathBuf::from(argument)),
        }
    }
    if paths.is_empty() {
        return Err("no input files".to_string());
    }
    Ok(Some(Args { format, paths }))
}

fn read_input(path: &Path) -> Result<Vec<u8>, Fatal> {
    if path == Path::new("-") {
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|_| Fatal::Internal("stdin read failed".to_string()))?;
        return Ok(bytes);
    }
    std::fs::read(path).map_err(|_| Fatal::Internal("file read failed".to_string()))
}

enum Response {
    Json(String),
    Frame(Vec<u8>),
    Model(Box<Parsed>),
}

fn response(bytes: Vec<u8>, format: OutputFormat, file: &str) -> Response {
    if format == OutputFormat::NumberingRaw {
        return match hwp_core::hwp5::numbering::numbering_raw(&bytes) {
            Ok(heads) => {
                json_response(serde_json::json!({"file": file, "ok": true, "heads": heads}))
            }
            Err(fatal) => failure(format, &fatal, file),
        };
    }
    if format == OutputFormat::Frame {
        return Response::Frame(hwp_core::frame::parse_frame(&bytes));
    }
    let parsed = parse(&bytes, &ParseOptions::default());
    drop(bytes);
    match parsed {
        Ok(mut parsed) => {
            parsed.document.sanitize_non_finite();
            if format == OutputFormat::ShapeFills {
                return json_response(serde_json::json!({
                    "file": file, "ok": true,
                    "fills": hwp_core::probe::shape_fill_distribution(&parsed.document)
                }));
            }
            if format == OutputFormat::Text {
                let summary = hwp_core::text::text_summary(&parsed.document);
                return json_response(TextSuccess {
                    file: file.to_string(),
                    ok: true,
                    tables: summary.tables,
                    pictures: summary.pictures,
                    paras: summary.paragraphs,
                });
            }
            if format == OutputFormat::Lines {
                let lines = hwp_core::probe::probe(&parsed.document);
                let mut output = String::new();
                for line in &lines {
                    if !output.is_empty() {
                        output.push('\n');
                    }
                    output.push_str(
                        &serde_json::to_string(&LineSuccess {
                            file,
                            ok: true,
                            line,
                        })
                        .unwrap_or_else(|_| fallback_line()),
                    );
                }
                return Response::Json(output);
            }
            Response::Model(Box::new(parsed))
        }
        Err(fatal) => failure(format, &fatal, file),
    }
}

fn failure(format: OutputFormat, fatal: &Fatal, file: &str) -> Response {
    match format {
        OutputFormat::Frame => Response::Frame(hwp_core::frame::failure_frame(fatal)),
        OutputFormat::Model => json_response(Failure {
            schema: SCHEMA_VERSION,
            ok: false,
            fatal,
        }),
        OutputFormat::Text
        | OutputFormat::Lines
        | OutputFormat::NumberingRaw
        | OutputFormat::ShapeFills => json_response(LineFailure {
            file,
            ok: false,
            fatal,
        }),
    }
}

fn json_response<T: Serialize>(value: T) -> Response {
    Response::Json(serde_json::to_string(&value).unwrap_or_else(|_| fallback_line()))
}

fn fallback_line() -> String {
    format!(
        "{{\"schema\":{SCHEMA_VERSION},\"ok\":false,\"fatal\":{{\"kind\":\"Internal\",\"detail\":\"serialization failed\"}}}}"
    )
}

fn input_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => {
            if let Err(error) = stdout::write_with(|out| writeln!(out, "{}", usage())) {
                return stdout::failed(&error, ExitCode::SUCCESS);
            }
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("{message}");
            eprintln!("{}", usage());
            return ExitCode::from(2);
        }
    };
    for path in &args.paths {
        let name = input_name(path);
        let response = match read_input(path) {
            Ok(bytes) => response(bytes, args.format, &name),
            Err(fatal) => failure(args.format, &fatal, &name),
        };
        let written = match response {
            Response::Json(line) if line.is_empty() => Ok(()),
            Response::Json(line) => stdout::write_with(|out| writeln!(out, "{line}")),
            Response::Frame(frame) => stdout::write_with(|out| out.write_all(&frame)),
            Response::Model(parsed) => stdout::write_with(|out| {
                serde_json::to_writer(
                    &mut *out,
                    &Success {
                        schema: SCHEMA_VERSION,
                        ok: true,
                        document: &parsed.document,
                        warnings: &parsed.warnings,
                    },
                )?;
                out.write_all(b"\n")
            }),
        };
        if let Err(error) = written {
            return stdout::failed(&error, ExitCode::SUCCESS);
        }
    }
    ExitCode::SUCCESS
}
