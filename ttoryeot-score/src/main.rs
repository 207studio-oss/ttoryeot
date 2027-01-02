mod bench;
mod golden;
mod metric;
mod opens;
mod options;
mod scan;
mod score;
mod structure;

use golden::Kind;
use options::{Command, Source};
use score::Candidate;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
ttoryeot-score opens --documents <dir> --out <json> [--password-env <VAR>]
ttoryeot-score need-refs --documents <dir> --manifest <lists> --root <dir> --out <txt> [--scores <score json>]
ttoryeot-score score --documents <dir> --manifest <lists> --candidate <self|blank|ttoryeot> --out <json>
    [--fonts <font dirs or files, path-list separated>] [--source-fonts <manifest source text>=<paths>]
    [--password-env <VAR>] [--drop glyphs,fill,stroke,image]
    [--detail <document indexes, comma separated, or all>] [--dump-structure <dir outside repo>]
ttoryeot-score text-baseline --documents <dir> --manifest <lists> --out <json> [--password-env <VAR>]
ttoryeot-score bench --document <hwp/hwpx> --fonts <font dirs or files> [--runs <n>] [--warmup <n>]
    [--password-env <env>]
<lists>: path-list separated [<set name>=]<manifest .json or tab-separated list>; later lists replace earlier PDFs";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    match Command::parse(std::env::args().skip(1))? {
        Command::Opens(options) => opens_command(&options),
        Command::NeedRefs(options) => need_refs_command(&options),
        Command::Score(options) => score_command(&options),
        Command::TextBaseline(options) => text_baseline_command(&options),
        Command::Bench(options) => bench::run(
            &options.document,
            &options.fonts,
            options.runs,
            options.warmup,
            options.password.as_deref(),
        ),
    }
}

fn opens_command(options: &options::Opens) -> Result<(), String> {
    let documents = golden::documents(&options.documents).map_err(|e| e.to_string())?;
    let mut report = opens::Report::default();
    for (path, &kind) in &documents {
        report.add(&opens::open(path, kind, options.password.as_deref()));
    }
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    write_outside_repo(&options.out, json.as_bytes())?;
    println!("{json}");
    Ok(())
}

fn need_refs_command(options: &options::NeedRefs) -> Result<(), String> {
    let root = options
        .root
        .canonicalize()
        .map_err(|e| format!("--root: {e}"))?;
    let documents = golden::documents(&options.documents).map_err(|e| e.to_string())?;
    let references = references(&options.manifest, &options.documents)?;
    let scaled = options
        .scores
        .as_deref()
        .map(|scores| scaled_references(scores, &golden::digest(&references)?))
        .transpose()?;
    let referenced: BTreeSet<&PathBuf> = references
        .iter()
        .map(|reference| &reference.document)
        .collect();
    let relative_to_root = |path: &Path| -> Result<String, String> {
        let relative = path
            .strip_prefix(&root)
            .map_err(|_| "--documents must be inside --root".to_string())?;
        Ok(relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"))
    };
    let mut needed: Vec<(Kind, String, String)> = Vec::new();
    for (path, &kind) in documents
        .iter()
        .filter(|(path, _)| !referenced.contains(path))
    {
        let relative = relative_to_root(path)?;
        let opened = opens::open(path, kind, None);
        let note = match (&opened.protection, &opened.result) {
            (opens::Protection::Password, _) => {
                "\t# 암호 문서: 암호를 알아야 만들 수 있다".to_string()
            }
            (_, Err(fatal)) => format!("\t# hwp-core가 열지 못함: {}", fatal.kind()),
            _ => String::new(),
        };
        needed.push((kind, relative, note));
    }
    needed.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let hwpx = needed.iter().filter(|item| item.0 == Kind::Hwpx).count();
    let mut text = format!(
        "# 한/글 기준 PDF가 없는 문서 {}개(HWPX {hwpx}, HWP {}).\n\
         # 경로는 {} 기준 상대경로다. 한/글에서 'PDF로 저장하기'로 만들어 기준 PDF 폴더에 두고 manifest에 더한다.\n\
         # HWPX를 먼저 적었다. 줄 끝 '#' 뒤는 설명이다.\n",
        needed.len(),
        needed.len() - hwpx,
        options.root.display(),
    );
    for (_, relative, note) in &needed {
        text.push_str(relative);
        text.push_str(note);
        text.push('\n');
    }
    if let Some(scaled) = scaled {
        text.push_str(
            "\n# 기준 PDF가 줄여 찍힌 것으로 보이는 문서(채점기가 첫 쪽 배율로 찾았다). \
             인쇄 배율 100%, 모아 찍기·메모 함께 인쇄 없이 'PDF로 저장하기'로 다시 만들어 기존 기준 PDF를 바꾼다.\n",
        );
        for (index, percent) in &scaled {
            let reference = references
                .get(*index)
                .ok_or("--scores does not match --manifest")?;
            text.push_str(&format!(
                "{}\t# 채점기 문서 {index}: 기준 PDF가 약 {percent}%로 줄여 찍힘\n",
                relative_to_root(&reference.document)?
            ));
        }
    }
    write_outside_repo(&options.out, text.as_bytes())?;
    println!(
        "need-refs: {} documents (hwpx {hwpx}, hwp {})",
        needed.len(),
        needed.len() - hwpx
    );
    Ok(())
}

fn scaled_references(scores: &Path, digest: &str) -> Result<Vec<(usize, u32)>, String> {
    #[derive(serde::Deserialize)]
    struct Scores {
        references_digest: Option<String>,
        documents: Vec<Scored>,
    }
    #[derive(serde::Deserialize)]
    struct Scored {
        index: usize,
        print_scale_percent: u32,
        reference_scaled: bool,
    }
    let json = std::fs::read(scores).map_err(|e| format!("--scores: {e}"))?;
    let scores: Scores = serde_json::from_slice(&json).map_err(|e| format!("--scores: {e}"))?;
    if scores.references_digest.as_deref() != Some(digest) {
        return Err("--scores was not scored from this --manifest; run score again".to_string());
    }
    Ok(scores
        .documents
        .into_iter()
        .filter(|doc| doc.reference_scaled)
        .map(|doc| (doc.index, doc.print_scale_percent))
        .collect())
}

#[derive(serde::Serialize)]
struct Settings {
    dpi: f32,
    ink_below: u8,
    ink_radius_px: usize,
    text_normalization: &'static str,
    candidate: &'static str,
    drop: BTreeSet<&'static str>,
    source_fonts: Option<options::SourceFonts>,
}

#[derive(serde::Serialize)]
struct ScoreReport {
    settings: Settings,
    references_digest: String,
    failures: BTreeMap<String, usize>,
    groups: BTreeMap<String, score::Group>,
    documents: Vec<score::DocRow>,
}

fn references(manifest: &str, documents_dir: &Path) -> Result<Vec<golden::Reference>, String> {
    let (references, counts) = golden::references(manifest, documents_dir)?;
    for count in &counts {
        println!(
            "references {}: added {}, replaced earlier pdf {}",
            count.set, count.added, count.replaced
        );
    }
    Ok(references)
}

fn score_command(options: &options::Score) -> Result<(), String> {
    let references = references(&options.manifest, &options.documents)?;
    let references_digest = golden::digest(&references)?;
    let mut books: Vec<(Option<&str>, ttoryeot::fonts::FontBook)> = Vec::new();
    let mut drop = BTreeSet::new();
    let mut source_fonts = None;
    if let Source::Ttoryeot {
        fonts,
        source_fonts: overrides,
        drop: dropped,
    } = &options.candidate
    {
        books.push((None, font_book(fonts, "fonts")?));
        if let Some(extra) = overrides {
            books.push((
                Some(extra.source.as_str()),
                font_book(&extra.paths, "source-fonts")?,
            ));
        }
        drop.clone_from(dropped);
        source_fonts.clone_from(overrides);
    }
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|at| format!("{}:{}", at.file(), at.line()));
        eprintln!("panic at {}", location.unwrap_or_default());
    }));
    let mut failures: BTreeMap<String, usize> = BTreeMap::new();
    let mut scores = Vec::new();
    let mut sizes: BTreeMap<(&str, usize, usize), usize> = BTreeMap::new();
    let mut gaps = BTreeMap::new();
    let mut fonts_used = FontsUsed::default();
    for (index, reference) in references.iter().enumerate() {
        let detail = options.detail.includes(index);
        if detail {
            println!("doc {index}");
        }
        let expected = read_pdf(&reference.pdf)?;
        let actual = match &options.candidate {
            Source::Reference => Candidate::Rendered(read_pdf(&reference.pdf)?),
            Source::Blank => Candidate::Rendered(
                expected
                    .iter()
                    .map(|page| scan::Page::blank(page.width, page.height))
                    .collect(),
            ),
            Source::Ttoryeot { .. } => {
                let book = books
                    .iter()
                    .position(|(source, _)| {
                        source.is_some_and(|text| reference.source.contains(text))
                    })
                    .unwrap_or(0);
                match render(
                    &reference.document,
                    options.password.as_deref(),
                    &mut books[book].1,
                    &drop,
                    detail,
                    &mut fonts_used,
                ) {
                    Ok(pages) => Candidate::Rendered(pages),
                    Err(kind) => {
                        *failures.entry(kind.clone()).or_default() += 1;
                        Candidate::Failed(kind)
                    }
                }
            }
        };
        let rendered = match &actual {
            Candidate::Rendered(pages) => pages.as_slice(),
            Candidate::Failed(_) => &[],
        };
        for (side, pages) in [("reference", &expected[..]), ("candidate", rendered)] {
            for (number, page) in pages.iter().enumerate() {
                if detail {
                    println!("  {side} page {number}: {}", page_profile(page));
                }
                *sizes.entry((side, page.width, page.height)).or_default() += 1;
            }
        }
        let (score, comparison) = score::score(
            reference.kind,
            &reference.source,
            &reference.set,
            &expected,
            &actual,
        );
        if let Some(dir) = &options.dump_structure {
            write_outside_repo(
                &dir.join(format!("{index}.txt")),
                comparison.report().as_bytes(),
            )?;
        }
        add_gaps(&mut gaps, &score.text_gaps);
        scores.push(score);
    }
    let report = ScoreReport {
        settings: Settings {
            dpi: scan::DPI,
            ink_below: metric::INK_BELOW,
            ink_radius_px: metric::INK_RADIUS,
            text_normalization: "NFKC, drop whitespace/control/U+FFFD, character multiset",
            candidate: options.candidate.name(),
            drop,
            source_fonts,
        },
        references_digest,
        failures,
        groups: score::groups(&scores),
        documents: scores
            .iter()
            .enumerate()
            .map(|(index, score)| score::DocRow::new(index, score))
            .collect(),
    };
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    write_outside_repo(&options.out, json.as_bytes())?;
    println!("failures {:?}", report.failures);
    println!("page sizes (side, width, height): count {sizes:?}");
    println!("text gaps by class [missing, extra]: {gaps:?}");
    fonts_used.print();
    println!("group                  docs  diff% blank% beats   pixel  ink_f1 text_f1 pages");
    for (key, group) in &report.groups {
        if key.starts_with("source:") {
            continue;
        }
        println!(
            "{key:<22} {:>4} {:>6.3} {:>6.3} {:>5.2} {:>7.3} {:>6.3} {:>7.3} {:>5.2}",
            group.documents,
            group.pixel_difference_percent,
            group.blank_pixel_difference_percent,
            group.beats_blank,
            group.pixel_score,
            group.ink_f1,
            group.text_f1,
            group.page_count_match,
        );
    }
    println!(
        "doc  fmt  set      pages  diff% blank%  ink_f1 text_f1 ink_ratio shift     zero  best  scale"
    );
    for row in &report.documents {
        println!(
            "{:>3} {:<5} {:<8} {:>2}/{:<2} {:>6.3} {:>6.3} {:>6.3} {:>7.3} {:>9.3} {:>4},{:<4} {:>5.3} {:>5.3} {:>3}%{}",
            row.index,
            row.format,
            row.set,
            row.reference_pages,
            row.candidate_pages
                .map_or("-".to_string(), |pages| pages.to_string()),
            row.pixel_difference_percent,
            row.blank_pixel_difference_percent,
            row.ink_f1,
            row.text_f1,
            row.ink_ratio,
            row.best_shift.0,
            row.best_shift.1,
            row.zero_shift_share,
            row.best_shift_share,
            row.print_scale_percent,
            if row.reference_scaled { " scaled" } else { "" },
        );
    }
    println!(
        "structure (tolerance {} pt): doc lines ref/cand  break  page  y  x  rules  images  total  max dy dx rule",
        structure::PLACE_TOLERANCE
    );
    for row in &report.documents {
        let s = &row.structure;
        println!(
            "{:>3} {:>5}/{:<5} {:>5} {:>5} {:>4} {:>3} {:>5} {:>6} {:>6}  {:>5.2} {:>5.2} {:>5.2}",
            row.index,
            s.reference_lines,
            s.candidate_lines,
            s.line_break,
            s.page_break,
            s.line_y,
            s.line_x,
            s.rules,
            s.images,
            row.structure_mismatches,
            s.max_line_dy,
            s.max_line_dx,
            s.max_rule_shift,
        );
    }
    Ok(())
}

fn render(
    document: &Path,
    password: Option<&str>,
    fonts: &mut ttoryeot::fonts::FontBook,
    drop: &BTreeSet<&str>,
    detail: bool,
    fonts_used: &mut FontsUsed,
) -> Result<Vec<scan::Page>, String> {
    let bytes = std::fs::read(document).map_err(|e| format!("read:{:?}", e.kind()))?;
    let options = hwp_core::ParseOptions {
        password: password.map(str::to_string),
        ..hwp_core::ParseOptions::default()
    };
    let parsed =
        hwp_core::parse(&bytes, &options).map_err(|fatal| format!("parse:{}", fatal.kind()))?;
    if detail {
        for section in &parsed.document.sections {
            println!(
                "  section page {:?} columns {}",
                section.page, section.columns
            );
            for columns in section
                .paragraphs
                .iter()
                .filter_map(|para| para.columns.as_ref())
            {
                println!("    column definition {columns:?}");
            }
        }
    }
    let pdf = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut pages = ttoryeot::render(&parsed.document, fonts);
        for face in parsed
            .document
            .font_faces
            .get("hangul")
            .into_iter()
            .flatten()
        {
            let resolved = ttoryeot::subst::Rules::builtin()
                .resolve(fonts, face, "hangul", false)
                .and_then(|(id, _)| fonts.file_name(id))
                .unwrap_or_default();
            if detail {
                println!("  hangul face {} -> {resolved}", face.name);
            }
            *fonts_used
                .hangul_faces
                .entry(format!("{} -> {resolved}", face.name))
                .or_default() += 1;
        }
        if detail {
            scene_detail(&pages);
            let mut runs: BTreeMap<(String, String, bool, String), usize> = BTreeMap::new();
            for item in pages.iter().flat_map(|page| &page.items) {
                if let ttoryeot::scene::Item::Glyphs(run) = item {
                    let key = (
                        fonts.file_name(run.face).unwrap_or_default(),
                        format!("{:.1}", run.size),
                        run.bold_stroke.is_some(),
                        format!("{:.2}", run.scale_x),
                    );
                    *runs.entry(key).or_default() += run.glyphs.len();
                }
            }
            println!("  glyphs by (file, size, synthetic bold, width ratio): {runs:?}");
        }
        for item in pages.iter().flat_map(|page| &page.items) {
            if let ttoryeot::scene::Item::Glyphs(run) = item {
                let name = fonts.file_name(run.face).unwrap_or_default();
                *fonts_used.glyphs.entry(name).or_default() += run.glyphs.len();
            }
        }
        for page in &mut pages {
            page.items.retain(|item| !drop.contains(item_kind(item)));
        }
        ttoryeot::pdf::write(pages, fonts)
    }))
    .map_err(|_| "render:panic".to_string())?
    .map_err(|_| "pdf:error".to_string())?;
    scan::scan(pdf).map_err(|_| "scan:error".to_string())
}

fn item_kind(item: &ttoryeot::scene::Item) -> &'static str {
    use ttoryeot::scene::Item;
    match item {
        Item::Glyphs(_) => "glyphs",
        Item::FillRect { .. }
        | Item::Fill { .. }
        | Item::FillEvenOdd { .. }
        | Item::LinearFill(_) => "fill",
        Item::Stroke { .. } => "stroke",
        Item::Image { .. } => "image",
        Item::Clip(_) | Item::Transform(_) | Item::Pop => "state",
    }
}

#[derive(serde::Serialize, Default)]
struct TextGroup {
    documents: usize,
    text_f1: f64,
    text_recall: f64,
    text_precision: f64,
}

#[derive(serde::Serialize)]
struct TextReport {
    failures: BTreeMap<&'static str, usize>,
    groups: BTreeMap<String, TextGroup>,
}

fn text_baseline_command(options: &options::TextBaseline) -> Result<(), String> {
    let references = references(&options.manifest, &options.documents)?;
    let (report, gaps) = text_baseline(&references, options.password.as_deref())?;
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    write_outside_repo(&options.out, json.as_bytes())?;
    println!("{json}");
    println!("text gaps by class [missing, extra]: {gaps:?}");
    Ok(())
}

type Gaps = BTreeMap<&'static str, [usize; 2]>;

fn text_baseline(
    references: &[golden::Reference],
    password: Option<&str>,
) -> Result<(TextReport, Gaps), String> {
    let mut failures = BTreeMap::new();
    let mut groups: BTreeMap<String, Vec<metric::Overlap>> = BTreeMap::new();
    let mut gaps = Gaps::new();
    let options = hwp_core::ParseOptions {
        password: password.map(str::to_string),
        ..hwp_core::ParseOptions::default()
    };
    for reference in references {
        let bytes =
            std::fs::read(&reference.document).map_err(|e| format!("read: {}", e.kind()))?;
        let model_text = match hwp_core::parse(&bytes, &options) {
            Ok(parsed) => hwp_core::text::text_summary(&parsed.document)
                .paragraphs
                .concat(),
            Err(fatal) => {
                *failures.entry(fatal.kind()).or_default() += 1;
                continue;
            }
        };
        let pdf_text = joined_text(&read_pdf(&reference.pdf)?);
        let overlap = metric::text_overlap(&pdf_text, &model_text);
        add_gaps(&mut gaps, &metric::text_gaps(&pdf_text, &model_text));
        for key in [
            "all".to_string(),
            format!("format:{}", reference.kind.label()),
            format!("source:{}", reference.source),
            format!("set:{}", reference.set),
        ] {
            groups.entry(key).or_default().push(overlap);
        }
    }
    let groups = groups
        .into_iter()
        .map(|(key, overlaps)| {
            let n = overlaps.len() as f64;
            let average = |value: fn(metric::Overlap) -> f64| {
                (overlaps.iter().map(|overlap| value(*overlap)).sum::<f64>() / n * 10_000.0).round()
                    / 10_000.0
            };
            let group = TextGroup {
                documents: overlaps.len(),
                text_f1: average(metric::Overlap::f1),
                text_recall: average(metric::Overlap::recall),
                text_precision: average(metric::Overlap::precision),
            };
            (key, group)
        })
        .collect();
    Ok((TextReport { failures, groups }, gaps))
}

fn joined_text(pages: &[scan::Page]) -> String {
    pages.iter().map(|page| page.text.as_str()).collect()
}

fn add_gaps(
    total: &mut BTreeMap<&'static str, [usize; 2]>,
    gaps: &BTreeMap<&'static str, [usize; 2]>,
) {
    for (class, [missing, extra]) in gaps {
        let sum = total.entry(*class).or_default();
        sum[0] += missing;
        sum[1] += extra;
    }
}

fn read_pdf(path: &Path) -> Result<Vec<scan::Page>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read pdf: {}", e.kind()))?;
    scan::scan(bytes)
}

fn write_outside_repo(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|e| format!("out: {e}"))?;
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err("out needs a file name".to_string());
    };
    let existing = parent
        .ancestors()
        .find(|dir| dir.symlink_metadata().is_ok())
        .ok_or("out dir: nothing exists on this path")?;
    let missing = parent
        .strip_prefix(existing)
        .map_err(|e| format!("out dir: {e}"))?;
    if missing
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("out dir: cannot use .. after a folder that does not exist".to_string());
    }
    let existing = existing
        .canonicalize()
        .map_err(|e| format!("out dir: {e}"))?;
    if existing.ancestors().any(|dir| dir.join(".git").exists()) {
        return Err("refusing to write inside a git work tree".to_string());
    }
    let folder = existing.join(missing);
    std::fs::create_dir_all(&folder).map_err(|e| format!("out dir: {e}"))?;
    ttoryeot::files::replace_file(&folder.join(name), bytes).map_err(|e| format!("write: {e}"))
}

fn scene_detail(pages: &[ttoryeot::scene::Page]) {
    use ttoryeot::scene::{Item, PathOp};
    for (number, page) in pages.iter().enumerate() {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let (mut min_size, mut max_size) = (f32::MAX, 0.0f32);
        let mut largest_fill = (0.0f32, 0u32);
        let mut image_area = 0.0f32;
        let mut outside = 0usize;
        let mut stroke_widths: BTreeMap<String, usize> = BTreeMap::new();
        let mut stroke_paths: BTreeMap<String, usize> = BTreeMap::new();
        let mut long_dashed = Vec::new();
        for item in &page.items {
            *counts.entry(item_kind(item)).or_default() += 1;
            match item {
                Item::Stroke { path, stroke } => {
                    let dashed = if stroke.dash.is_empty() {
                        String::new()
                    } else {
                        format!(" dash {:.2?}", stroke.dash)
                    };
                    *stroke_widths
                        .entry(format!(
                            "{:.2}pt {:06x}{dashed}",
                            stroke.width, stroke.color
                        ))
                        .or_default() += 1;
                    *stroke_paths
                        .entry(format!("{path:.1?} {:.2}", stroke.width))
                        .or_default() += 1;
                    if let [PathOp::Move(x0, y0), PathOp::Line(x1, y1)] = path.as_slice()
                        && x0 == x1
                        && (y1 - y0).abs() > 20.0
                        && !stroke.dash.is_empty()
                    {
                        long_dashed.push(format!(
                            "x {x0:.2} {y0:.2}..{y1:.2} {:.2}pt{dashed}",
                            stroke.width
                        ));
                    }
                }
                Item::Glyphs(run) => {
                    min_size = min_size.min(run.size);
                    max_size = max_size.max(run.size);
                    let (x, y) = run.origin;
                    if x < 0.0 || y < 0.0 || x > page.width || y > page.height {
                        outside += 1;
                    }
                }
                Item::FillRect { rect, color, .. } => {
                    let area = rect.width.max(0.0) * rect.height.max(0.0);
                    if area > largest_fill.0 {
                        largest_fill = (area, *color);
                    }
                }
                Item::Fill { path, color, .. } | Item::FillEvenOdd { path, color, .. } => {
                    let points = path.iter().filter_map(|op| match op {
                        PathOp::Move(x, y) | PathOp::Line(x, y) => Some((*x, *y)),
                        _ => None,
                    });
                    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                    for (x, y) in points {
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                    }
                    let area = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
                    if area > largest_fill.0 {
                        largest_fill = (area, *color);
                    }
                }
                Item::Image { rect, .. } => image_area += rect.width * rect.height,
                _ => {}
            }
        }
        let page_area = page.width * page.height;
        println!(
            "  page {number}: {:.0}x{:.0} {counts:?} glyph size {:.1}..{:.1} outside {outside} \
             largest fill {:.3} of page color {:06x} images {:.3} of page",
            page.width,
            page.height,
            if max_size > 0.0 { min_size } else { 0.0 },
            max_size,
            largest_fill.0 / page_area,
            largest_fill.1,
            image_area / page_area,
        );
        if !long_dashed.is_empty() {
            println!("    long dashed vertical lines {long_dashed:?}");
        }
        if !stroke_widths.is_empty() {
            let repeated: usize = stroke_paths.values().map(|count| count - 1).sum();
            println!(
                "    strokes by (width, color): {:?}; drawn again on the same path {repeated}",
                &ranked(&stroke_widths)[..stroke_widths.len().min(8)]
            );
        }
    }
}

fn font_book(paths: &str, flag: &str) -> Result<ttoryeot::fonts::FontBook, String> {
    let book = ttoryeot::fonts::FontBook::scan(&std::env::split_paths(paths).collect::<Vec<_>>());
    if book.face_count() == 0 {
        return Err(format!("--{flag}: no font faces found"));
    }
    Ok(book)
}

#[derive(Default)]
struct FontsUsed {
    hangul_faces: BTreeMap<String, usize>,
    glyphs: BTreeMap<String, usize>,
}

impl FontsUsed {
    fn print(&self) {
        println!("glyphs by font file: {:?}", ranked(&self.glyphs));
        println!(
            "hangul faces (name -> file): documents {:?}",
            ranked(&self.hangul_faces)
        );
    }
}

fn ranked(counts: &BTreeMap<String, usize>) -> Vec<(&String, &usize)> {
    let mut ranked: Vec<_> = counts.iter().collect();
    ranked.sort_by_key(|entry| std::cmp::Reverse(*entry.1));
    ranked
}

fn page_profile(page: &scan::Page) -> String {
    let inked = |x: usize, y: usize| page.gray[y * page.width + x] < metric::INK_BELOW;
    let (mut count, mut darkness) = (0usize, 0u64);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    let mut bands: Vec<usize> = Vec::new();
    let mut run = 0;
    for y in 0..page.height {
        let mut row = false;
        for x in 0..page.width {
            if inked(x, y) {
                row = true;
                count += 1;
                darkness += u64::from(page.gray[y * page.width + x]);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        if row {
            run += 1;
        } else if run > 0 {
            bands.push(run);
            run = 0;
        }
    }
    if run > 0 {
        bands.push(run);
    }
    bands.sort_unstable();
    format!(
        "{}x{} glyphs {} characters {} ink {:.3} mean gray {} box {:?} bands {} median band {}",
        page.width,
        page.height,
        page.glyphs,
        metric::normalized(&page.text).count(),
        count as f64 / page.gray.len().max(1) as f64,
        darkness / count.max(1) as u64,
        (count > 0).then_some((x0, y0, x1, y1)),
        bands.len(),
        bands.get(bands.len() / 2).copied().unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("ttoryeot-score-main-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_refused_output_path_creates_no_folder() {
        let scratch = Scratch::new("refused");
        let repo = scratch.0.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        for out in [
            repo.join("new/deeper/out.json"),
            scratch.0.join("missing/../repo/out.json"),
        ] {
            write_outside_repo(&out, b"{}").unwrap_err();
        }
        assert_eq!(fs::read_dir(&repo).unwrap().count(), 1);
        assert!(!scratch.0.join("missing").exists());
        write_outside_repo(&scratch.0.join("new/out.json"), b"{}").unwrap();
        assert_eq!(fs::read(scratch.0.join("new/out.json")).unwrap(), b"{}");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_into_the_repository_are_not_followed() {
        use std::os::unix::fs::symlink;
        let scratch = Scratch::new("symlink");
        let repo = scratch.0.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join("tracked"), b"kept").unwrap();
        symlink(&repo, scratch.0.join("folder")).unwrap();
        write_outside_repo(&scratch.0.join("folder/new/out.json"), b"{}").unwrap_err();
        assert!(!repo.join("new").exists());
        let out = scratch.0.join("out.json");
        symlink(repo.join("tracked"), &out).unwrap();
        write_outside_repo(&out, b"{}").unwrap();
        assert_eq!(fs::read(repo.join("tracked")).unwrap(), b"kept");
        assert!(!out.symlink_metadata().unwrap().is_symlink());
    }

    #[test]
    fn scores_join_only_to_the_manifest_they_were_scored_from() {
        let scratch = Scratch::new("digest");
        let reference = |name: &str| golden::Reference {
            document: scratch.0.join(format!("{name}.hwp")),
            pdf: scratch.0.join(format!("{name}.pdf")),
            kind: Kind::Hwp,
            source: golden::DEFAULT_SOURCE.to_string(),
            set: golden::DEFAULT_SET.to_string(),
        };
        let mut references = [reference("a"), reference("b")];
        for reference in &references {
            fs::write(&reference.pdf, b"first").unwrap();
        }
        let digest = golden::digest(&references).unwrap();
        let scores = scratch.0.join("scores.json");
        let write = |digest: &str| {
            fs::write(
                &scores,
                format!(
                    "{{{digest}\"documents\":[{{\"index\":1,\"print_scale_percent\":71,\"reference_scaled\":true}}]}}"
                ),
            )
            .unwrap();
        };
        write(&format!("\"references_digest\":\"{digest}\","));
        assert_eq!(scaled_references(&scores, &digest).unwrap(), [(1, 71)]);
        references.reverse();
        scaled_references(&scores, &golden::digest(&references).unwrap()).unwrap_err();
        write("");
        scaled_references(&scores, &digest).unwrap_err();
    }

    #[test]
    fn replacing_or_losing_a_reference_pdf_under_the_same_name_changes_the_digest() {
        let scratch = Scratch::new("pdf-content");
        let references = [golden::Reference {
            document: scratch.0.join("a.hwp"),
            pdf: scratch.0.join("a.pdf"),
            kind: Kind::Hwp,
            source: golden::DEFAULT_SOURCE.to_string(),
            set: golden::DEFAULT_SET.to_string(),
        }];
        let digest = |contents: &[u8]| {
            fs::write(&references[0].pdf, contents).unwrap();
            golden::digest(&references).unwrap()
        };
        let first = digest(b"first");
        assert_eq!(digest(b"first"), first);
        assert_ne!(digest(b"other"), first);
        assert_ne!(digest(b"first and more"), first);
        fs::remove_file(&references[0].pdf).unwrap();
        golden::digest(&references).unwrap_err();
    }

    #[test]
    fn an_unreadable_document_is_reported_and_not_averaged() {
        let scratch = Scratch::new("baseline");
        let document = scratch.0.join("broken.hwp");
        fs::write(&document, b"not a document").unwrap();
        let (report, _) = text_baseline(
            &[golden::Reference {
                document,
                pdf: scratch.0.join("broken.pdf"),
                kind: Kind::Hwp,
                source: golden::DEFAULT_SOURCE.to_string(),
                set: golden::DEFAULT_SET.to_string(),
            }],
            None,
        )
        .unwrap();
        assert_eq!(report.failures.get("NotHwp"), Some(&1));
        assert!(report.groups.is_empty());
    }

    fn hwpml(face: &str, embedded_font: Option<&[u8]>) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let base64: String = embedded_font
            .unwrap_or_default()
            .chunks(3)
            .flat_map(|chunk| {
                let word = (0..3).fold(0u32, |word, at| {
                    word << 8 | u32::from(chunk.get(at).copied().unwrap_or(0))
                });
                (0..4).map(move |at| {
                    if at > chunk.len() {
                        '='
                    } else {
                        char::from(ALPHABET[(word >> (18 - 6 * at) & 63) as usize])
                    }
                })
            })
            .collect();
        let (item, tail) = if embedded_font.is_some() {
            (
                r#"<BINDATALIST><BINITEM BinData="1" Format="ttf"/></BINDATALIST>"#,
                format!(
                    r#"<TAIL><BINDATASTORAGE><BINDATA Id="1" Encoding="Base64" Compress="false">{base64}</BINDATA></BINDATASTORAGE></TAIL>"#
                ),
            )
        } else {
            ("", String::new())
        };
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><HWPML Version="2.8"><HEAD><MAPPINGTABLE>{item}<FONTFACELIST><FONTFACE Lang="Hangul"><FONT Id="0" Name="{face}"/></FONTFACE></FONTFACELIST><CHARSHAPELIST><CHARSHAPE Id="0" Height="1000"><FONTID Hangul="0"/></CHARSHAPE></CHARSHAPELIST></MAPPINGTABLE></HEAD><BODY><SECTION Id="0"><P><TEXT CharShape="0"><CHAR>A</CHAR></TEXT></P></SECTION></BODY>{tail}</HWPML>"#
        )
    }

    #[test]
    fn hangul_face_names_come_from_the_document_being_rendered() {
        let fonts = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/fonts"));
        let font = fs::read(fonts.join("LiberationSans-Regular.ttf")).unwrap();
        let mut book = font_book(fonts.to_str().unwrap(), "fonts").unwrap();
        let scratch = Scratch::new("faces");
        let mut faces = |name: &str, embedded: Option<&[u8]>| {
            let document = scratch.0.join(name);
            fs::write(&document, hwpml("Liberation Sans", embedded)).unwrap();
            let mut used = FontsUsed::default();
            render(
                &document,
                None,
                &mut book,
                &BTreeSet::new(),
                false,
                &mut used,
            )
            .unwrap();
            used.hangul_faces.into_keys().collect::<Vec<_>>()
        };
        assert_eq!(
            faces("embedded.hwp", Some(&font)),
            ["Liberation Sans -> 0#0"]
        );
        assert_eq!(
            faces("installed.hwp", None),
            ["Liberation Sans -> LiberationSans-Regular.ttf#0"]
        );
    }
}
