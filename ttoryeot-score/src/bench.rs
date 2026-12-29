use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;

#[derive(Serialize)]
struct Report {
    document: String,
    runs: usize,
    warmup: usize,
    pages_per_run: f64,
    total_pages: usize,
    seconds: f64,
    pages_per_second: f64,
    median_pages_per_second: f64,
    peak_memory_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
struct Measurement {
    pages: usize,
    seconds: f64,
}

#[derive(Debug, PartialEq)]
struct Summary {
    pages_per_run: f64,
    total_pages: usize,
    total_seconds: f64,
    pages_per_second: f64,
    median_pages_per_second: f64,
}

pub fn run(
    document: &Path,
    font_paths: &str,
    runs: usize,
    warmup: usize,
    password: Option<&str>,
) -> Result<(), String> {
    if runs == 0 {
        return Err("--runs must be at least 1".to_string());
    }
    let current = std::env::current_dir().map_err(|e| format!("cwd: {}", e.kind()))?;
    let root = work_tree_root(&current).ok_or("bench must run inside a git work tree")?;
    let root = std::fs::canonicalize(root).map_err(|e| format!("work tree: {}", e.kind()))?;
    let (document_path, document) = resolve_document(&current, &root, document)?;

    let bytes = std::fs::read(&document_path).map_err(|e| format!("read: {}", e.kind()))?;
    let paths = std::env::split_paths(font_paths).collect::<Vec<_>>();
    let mut fonts = ttoryeot::fonts::FontBook::scan(&paths);
    if fonts.face_count() == 0 {
        return Err("fonts: no font faces found".to_string());
    }
    let parse_options = hwp_core::ParseOptions {
        password: password.map(str::to_string),
        ..hwp_core::ParseOptions::default()
    };

    for _ in 0..warmup {
        measure_once(&bytes, &parse_options, &mut fonts)?;
    }

    let mut measurements = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        let pages = measure_once(&bytes, &parse_options, &mut fonts)?;
        measurements.push(Measurement {
            pages,
            seconds: started.elapsed().as_secs_f64(),
        });
    }
    let summary = summarize(&measurements);

    let report = Report {
        document,
        runs,
        warmup,
        pages_per_run: summary.pages_per_run,
        total_pages: summary.total_pages,
        seconds: round_to(summary.total_seconds, 1_000_000.0),
        pages_per_second: round(summary.pages_per_second),
        median_pages_per_second: round(summary.median_pages_per_second),
        peak_memory_bytes: peak_memory_bytes(),
    };
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    println!("{json}");
    Ok(())
}

fn summarize(measurements: &[Measurement]) -> Summary {
    let total_pages: usize = measurements.iter().map(|run| run.pages).sum();
    let total_seconds: f64 = measurements.iter().map(|run| run.seconds).sum();
    let mut per_run = measurements
        .iter()
        .map(|run| run.pages as f64 / run.seconds)
        .collect::<Vec<_>>();
    per_run.sort_by(f64::total_cmp);
    let median = if per_run.len() % 2 == 1 {
        per_run[per_run.len() / 2]
    } else {
        (per_run[per_run.len() / 2 - 1] + per_run[per_run.len() / 2]) / 2.0
    };
    Summary {
        pages_per_run: total_pages as f64 / measurements.len() as f64,
        total_pages,
        total_seconds,
        pages_per_second: total_pages as f64 / total_seconds,
        median_pages_per_second: median,
    }
}

fn work_tree_root(start: &Path) -> Option<&Path> {
    start
        .ancestors()
        .find(|directory| directory.join(".git").exists())
}

fn resolve_document(
    current: &Path,
    root: &Path,
    document: &Path,
) -> Result<(PathBuf, String), String> {
    let path = if document.is_absolute() {
        document.to_path_buf()
    } else {
        current.join(document)
    };
    let path = std::fs::canonicalize(path).map_err(|e| format!("document: {}", e.kind()))?;
    let label = document_label(root, &path)?;
    Ok((path, label))
}

fn document_label(root: &Path, document: &Path) -> Result<String, String> {
    let relative = document.strip_prefix(root).map_err(|_| {
        "--document must be inside the current git work tree; pass a repository document"
            .to_string()
    })?;
    let label = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if label.is_empty() {
        return Err("--document must name a file, not the work tree root".to_string());
    }
    Ok(label)
}

fn measure_once(
    bytes: &[u8],
    options: &hwp_core::ParseOptions,
    fonts: &mut ttoryeot::fonts::FontBook,
) -> Result<usize, String> {
    let parsed =
        hwp_core::parse(bytes, options).map_err(|fatal| format!("parse:{}", fatal.kind()))?;
    let pages = ttoryeot::render(&parsed.document, fonts);
    let pdf = ttoryeot::pdf::write(pages, fonts).map_err(|_| "pdf:error".to_string())?;
    let scanned = crate::scan::scan(pdf)?;
    Ok(scanned.len())
}

fn round(value: f64) -> f64 {
    round_to(value, 100.0)
}

fn round_to(value: f64, scale: f64) -> f64 {
    (value * scale).round() / scale
}

#[cfg(windows)]
fn peak_memory_bytes() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: the struct is zeroed, its `cb` is set to its own size, and the call only writes it.
    let mut counters = unsafe { std::mem::zeroed::<PROCESS_MEMORY_COUNTERS>() };
    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    (ok != 0).then_some(counters.PeakWorkingSetSize as u64)
}

#[cfg(unix)]
fn peak_memory_bytes() -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` initializes the struct on success; we only read it when it returns 0.
    let ok = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if ok != 0 {
        return None;
    }
    // SAFETY: the successful call above initialized `usage`.
    let max_rss = u64::try_from(unsafe { usage.assume_init() }.ru_maxrss).ok()?;
    Some(if cfg!(any(target_os = "macos", target_os = "ios")) {
        max_rss
    } else {
        max_rss.saturating_mul(1024)
    })
}

#[cfg(not(any(windows, unix)))]
fn peak_memory_bytes() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "ttoryeot-bench-{name}-{}-{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn measurement(pages: usize, seconds: f64) -> Measurement {
        Measurement { pages, seconds }
    }

    #[test]
    fn zero_runs_is_rejected_before_touching_the_document() {
        let error = run(Path::new("does-not-exist.hwpx"), "", 0, 0, None).unwrap_err();
        assert!(error.contains("--runs must be at least 1"), "{error}");
    }

    #[test]
    fn document_label_is_relative_to_the_work_tree() {
        let root = TempDir::new("label");
        fs::create_dir(root.path().join(".git")).unwrap();
        let document = root.path().join("hwp-core/tests/fixtures/synthetic.hwpx");
        fs::create_dir_all(document.parent().unwrap()).unwrap();
        fs::write(&document, b"fixture").unwrap();
        let canonical_root = fs::canonicalize(root.path()).unwrap();
        let document = fs::canonicalize(document).unwrap();
        assert_eq!(
            document_label(&canonical_root, &document).unwrap(),
            "hwp-core/tests/fixtures/synthetic.hwpx"
        );
    }

    #[test]
    fn document_outside_the_work_tree_is_rejected_without_its_path() {
        let root = TempDir::new("inside");
        let outside = TempDir::new("outside");
        let document = outside.path().join("private.hwpx");
        fs::write(&document, b"fixture").unwrap();
        let canonical_root = fs::canonicalize(root.path()).unwrap();
        let document = fs::canonicalize(document).unwrap();
        let error = document_label(&canonical_root, &document).unwrap_err();
        assert!(error.contains("--document must be inside"), "{error}");
        assert!(!error.contains("private.hwpx"), "{error}");
    }

    #[test]
    fn relative_document_resolves_from_the_invocation_directory() {
        let root = TempDir::new("resolve");
        fs::create_dir(root.path().join(".git")).unwrap();
        let subdir = root.path().join("ttoryeot-score");
        fs::create_dir_all(&subdir).unwrap();
        let document = root.path().join("hwp-core/tests/fixtures/synthetic.hwpx");
        fs::create_dir_all(document.parent().unwrap()).unwrap();
        fs::write(&document, b"fixture").unwrap();
        let canonical_root = fs::canonicalize(root.path()).unwrap();
        let (path, label) = resolve_document(
            &subdir,
            &canonical_root,
            Path::new("../hwp-core/tests/fixtures/synthetic.hwpx"),
        )
        .unwrap();
        assert!(path.is_absolute(), "{}", path.display());
        assert_eq!(fs::read(&path).unwrap(), b"fixture");
        assert_eq!(label, "hwp-core/tests/fixtures/synthetic.hwpx");
    }

    #[test]
    fn median_of_an_odd_number_of_runs() {
        let summary = summarize(&[
            measurement(10, 1.0),
            measurement(20, 1.0),
            measurement(30, 1.0),
        ]);
        assert_eq!(summary.median_pages_per_second, 20.0);
    }

    #[test]
    fn median_of_an_even_number_of_runs() {
        let summary = summarize(&[measurement(10, 1.0), measurement(20, 1.0)]);
        assert_eq!(summary.median_pages_per_second, 15.0);
    }

    #[test]
    fn each_run_uses_its_own_page_count() {
        let summary = summarize(&[measurement(2, 1.0), measurement(4, 2.0)]);
        assert_eq!(summary.pages_per_run, 3.0);
        assert_eq!(summary.total_pages, 6);
        assert_eq!(summary.total_seconds, 3.0);
        assert_eq!(summary.pages_per_second, 2.0);
        assert_eq!(summary.median_pages_per_second, 2.0);
    }

    #[test]
    fn pages_per_run_keeps_the_fractional_average() {
        let summary = summarize(&[measurement(2, 1.0), measurement(3, 1.0)]);
        assert_eq!(summary.pages_per_run, 2.5);
        assert_eq!(summary.total_pages, 5);
    }

    #[test]
    fn rounding_keeps_two_decimals_for_rates_and_six_for_seconds() {
        assert_eq!(round(920.216), 920.22);
        assert_eq!(round(0.005), 0.01);
        assert_eq!(round_to(1.195_371_4, 1_000_000.0), 1.195_371);
    }

    #[test]
    fn displayed_seconds_reproduce_the_reported_rate() {
        let summary = summarize(&[measurement(1_100, 1.195_371_4)]);
        let seconds = round_to(summary.total_seconds, 1_000_000.0);
        assert_eq!(round(summary.pages_per_second), round(1_100.0 / seconds));
    }
}
