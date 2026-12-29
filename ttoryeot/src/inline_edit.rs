use crate::components::{Component, Kind, PageComponents};
use hwp_core::ParagraphOrigin;
use hwp_core::hwpx::edit::{Check, EditError, Editor, PreviewChange, TextIndex};

const NO_ORIGIN: &str = "이 문단은 아직 고칠 수 없어요";

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

pub fn diff(old: &str, new: &str) -> Option<Change> {
    if old == new {
        return None;
    }
    let start = old
        .char_indices()
        .zip(new.chars())
        .find(|((_, a), b)| a != b)
        .map_or_else(|| old.len().min(new.len()), |((index, _), _)| index);
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let suffix: usize = old_rest
        .chars()
        .rev()
        .zip(new_rest.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let suffix = suffix.min(old_rest.len()).min(new_rest.len());
    Some(Change {
        start,
        old_end: old.len() - suffix,
        new_end: new.len() - suffix,
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Attempt {
    start: usize,
    end: usize,
    replacement: String,
}

fn attempts(old: &str, new: &str, change: &Change) -> Vec<Attempt> {
    let inserted = &new[change.start..change.new_end];
    if change.old_end > change.start {
        return vec![Attempt {
            start: change.start,
            end: change.old_end,
            replacement: inserted.to_string(),
        }];
    }
    let mut out = Vec::new();
    if let Some(before) = old[..change.start].chars().next_back() {
        out.push(Attempt {
            start: change.start - before.len_utf8(),
            end: change.start,
            replacement: format!("{before}{inserted}"),
        });
    }
    if let Some(after) = old[change.start..].chars().next() {
        out.push(Attempt {
            start: change.start,
            end: change.start + after.len_utf8(),
            replacement: format!("{inserted}{after}"),
        });
    }
    out
}

pub fn apply_at(
    bytes: &[u8],
    origin: Option<ParagraphOrigin>,
    old: &str,
    new: &str,
    check: Check,
) -> Result<Vec<u8>, String> {
    let Some(change) = diff(old, new) else {
        return Ok(bytes.to_vec());
    };
    let origin = origin.ok_or(NO_ORIGIN)?;
    let editor = Editor::open_native(bytes).map_err(|error| edit_error_message(&error))?;
    if old.is_empty() {
        return editor
            .fill_empty_paragraph(origin.section, origin.ordinal, new, check)
            .map_err(|error| edit_error_message(&error));
    }
    let edited = first_fit(&attempts(old, new, &change), |range, replacement| {
        editor.replace_at(origin, old, range, replacement, check)
    })?;
    match edited {
        Some(edited) => Ok(edited),
        None => {
            let index =
                TextIndex::open_native(bytes).map_err(|error| edit_error_message(&error))?;
            Err(refusal(&index, origin, old))
        }
    }
}

pub fn preview_change<'a>(
    index: &'a TextIndex,
    origin: Option<ParagraphOrigin>,
    old: &str,
    new: &str,
) -> Result<PreviewChange<'a>, String> {
    let origin = origin.ok_or(NO_ORIGIN)?;
    if old.is_empty() {
        return index
            .preview_empty(origin, new)
            .map_err(|error| edit_error_message(&error));
    }
    let change = diff(old, new).ok_or("바뀐 것이 없어요")?;
    first_fit(&attempts(old, new, &change), |range, replacement| {
        index.preview_at(origin, old, range, replacement)
    })?
    .ok_or_else(|| refusal(index, origin, old))
}

fn first_fit<T>(
    attempts: &[Attempt],
    patch: impl Fn(std::ops::Range<usize>, &str) -> Result<Option<T>, EditError>,
) -> Result<Option<T>, String> {
    for attempt in attempts {
        if let Some(value) = patch(attempt.start..attempt.end, &attempt.replacement)
            .map_err(|error| edit_error_message(&error))?
        {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn refusal(index: &TextIndex, origin: ParagraphOrigin, old: &str) -> String {
    let current = old.chars().next().is_some_and(|first| {
        matches!(
            index.preview_at(origin, old, 0..first.len_utf8(), ""),
            Ok(Some(_))
        )
    });
    edit_error_message(&if current {
        EditError::SpansRuns
    } else {
        EditError::NotFound
    })
}

pub fn edit_error_message(error: &EditError) -> String {
    match error {
        EditError::SpansRuns => {
            "서식이 다른 글에 걸쳐 있어 한 번에 고칠 수 없어요. 서식이 같은 부분만 고쳐 주세요"
                .into()
        }
        EditError::InvalidReplacement => "탭은 넣을 수 없어요".into(),
        EditError::NotEmpty => "이 문단이 바뀌었어요. 문서를 다시 열어 보세요".into(),
        EditError::NotHwpx => "HWP 파일은 보기만 돼요. HWPX에서 글을 고칠 수 있어요".into(),
        EditError::NotFound => "이 문단을 문서에서 찾지 못했어요. 문서를 다시 열어 보세요".into(),
        other => other.to_string(),
    }
}

pub fn paragraph_at(page: &PageComponents, x: f32, y: f32, slop: f32) -> Option<&Component> {
    let innermost = |slop: f32| {
        page.components
            .iter()
            .filter(|c| c.kind == Kind::Paragraph && !c.hidden && c.contains(x, y, slop))
            .min_by(|a, b| {
                let area = |c: &Component| c.bounds.width * c.bounds.height;
                area(a)
                    .partial_cmp(&area(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    };
    innermost(0.0).or_else(|| innermost(slop))
}

#[cfg(test)]
#[path = "../../hwp-core/tests/support/zipw.rs"]
mod zipw;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inline_edit::zipw;
    use hwp_core::hwpx::edit;
    use std::path::PathBuf;

    fn fixture() -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../hwp-core/tests/fixtures/synthetic.hwpx");
        std::fs::read(path).unwrap()
    }

    fn change(old: &str, new: &str) -> (String, String) {
        let change = diff(old, new).unwrap();
        (
            old[change.start..change.old_end].to_string(),
            new[change.start..change.new_end].to_string(),
        )
    }

    #[test]
    fn diff_keeps_only_the_changed_middle() {
        assert_eq!(diff("같다", "같다"), None);
        assert_eq!(
            change("09:30 시작", "10:00 시작"),
            ("09:3".into(), "10:0".into())
        );
        assert_eq!(
            change("새 학년을", "새로운 학년을"),
            ("".into(), "로운".into())
        );
        assert_eq!(change("가나다", "가나"), ("다".into(), "".into()));
        assert_eq!(change("aaa", "aaaa"), ("".into(), "a".into()));
        assert_eq!(change("가😀나", "가🙂나"), ("😀".into(), "🙂".into()));
    }

    #[test]
    fn insertions_borrow_a_neighbouring_letter_to_have_something_to_find() {
        let old = "새 학년을";
        let new = "새로운 학년을";
        let tries = attempts(old, new, &diff(old, new).unwrap());
        assert_eq!(&old[tries[0].start..tries[0].end], "새");
        assert_eq!(tries[0].replacement, "새로운");
        assert_eq!(&old[tries[1].start..tries[1].end], " ");
        assert_eq!(tries[1].replacement, "로운 ");
        assert!(attempts("", "가", &diff("", "가").unwrap()).is_empty());
    }

    fn origin(bytes: &[u8], text: &str) -> ParagraphOrigin {
        let index = TextIndex::open_native(bytes).unwrap();
        let first = text.chars().next().unwrap().len_utf8();
        (0..11)
            .flat_map(|section| (0..8).map(move |ordinal| ParagraphOrigin { section, ordinal }))
            .find(|&origin| matches!(index.preview_at(origin, text, 0..first, ""), Ok(Some(_))))
            .unwrap()
    }

    fn apply(bytes: &[u8], old: &str, new: &str) -> Result<Vec<u8>, String> {
        apply_at(bytes, Some(origin(bytes, old)), old, new, Check::Full)
    }

    fn split_and_whole() -> Vec<u8> {
        let section = r#"<hp:sec xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p><hp:run charPrIDRef="0"><hp:t>AB</hp:t></hp:run><hp:run charPrIDRef="1"><hp:t>CD</hp:t></hp:run></hp:p><hp:p><hp:run charPrIDRef="0"><hp:t>ABCD</hp:t></hp:run></hp:p></hp:sec>"#;
        zipw::build(&[
            zipw::Entry {
                name: "mimetype",
                data: b"application/hwp+zip",
                deflate: false,
            },
            zipw::Entry {
                name: "Contents/section0.xml",
                data: section.as_bytes(),
                deflate: true,
            },
        ])
    }

    fn paragraph(ordinal: u32) -> Option<ParagraphOrigin> {
        Some(ParagraphOrigin {
            section: 0,
            ordinal,
        })
    }

    #[test]
    fn an_edit_across_runs_never_lands_on_the_same_text_elsewhere() {
        let bytes = split_and_whole();
        let index = TextIndex::open_native(&bytes).unwrap();
        for result in [
            apply_at(&bytes, paragraph(0), "ABCD", "AXYD", Check::Full),
            preview_change(&index, paragraph(0), "ABCD", "AXYD").map(|_| Vec::new()),
        ] {
            assert!(result.unwrap_err().contains("서식이 다른"));
        }
        let edited = apply_at(&bytes, paragraph(1), "ABCD", "AXYD", Check::Full).unwrap();
        assert_eq!(edit::find_text(&edited, "AXYD", 9).unwrap().total, 1);
        assert_eq!(edit::find_text(&edited, "AB", 9).unwrap().total, 1);
    }

    #[test]
    fn missing_and_stale_origins_are_errors_without_a_search() {
        let bytes = split_and_whole();
        let index = TextIndex::open_native(&bytes).unwrap();
        for old in ["ABCD", ""] {
            assert_eq!(
                apply_at(&bytes, None, old, "새 글", Check::Full).unwrap_err(),
                NO_ORIGIN
            );
            assert_eq!(
                preview_change(&index, None, old, "새 글").err().unwrap(),
                NO_ORIGIN
            );
        }
        for stale in [paragraph(1), paragraph(9)] {
            let error = apply_at(&bytes, stale, "XBCD", "XBCE", Check::Full).unwrap_err();
            assert!(error.contains("찾지 못했어요"), "{error}");
        }
    }

    #[test]
    fn changes_only_the_edited_paragraph_when_the_same_text_is_elsewhere() {
        let bytes = fixture();
        assert_eq!(edit::find_text(&bytes, "A", 9).unwrap().total, 3);
        let edited = apply(&bytes, "BETA", "BETX").unwrap();
        let left: Vec<_> = edit::find_text(&edited, "A", 9)
            .unwrap()
            .matches
            .into_iter()
            .map(|found| found.paragraph)
            .collect();
        assert_eq!(left.len(), 2);
        assert!(left.iter().all(|paragraph| paragraph.starts_with("ALP")));
        assert_eq!(edit::find_text(&edited, "BETX", 9).unwrap().total, 1);
    }

    #[test]
    fn picks_the_right_letter_inside_one_paragraph() {
        let bytes = fixture();
        let edited = apply(&bytes, "ALPHA", "ALPHO").unwrap();
        assert_eq!(edit::find_text(&edited, "ALPHO", 9).unwrap().total, 1);
        assert_eq!(edit::find_text(&edited, "BETA", 9).unwrap().total, 1);
    }

    #[test]
    fn unchanged_text_returns_the_same_bytes_and_errors_change_nothing() {
        let bytes = fixture();
        let beta = Some(origin(&bytes, "BETA"));
        let apply_beta = |bytes: &[u8], new: &str| apply_at(bytes, beta, "BETA", new, Check::Full);
        assert_eq!(apply_beta(&bytes, "BETA").unwrap(), bytes);
        assert!(apply_beta(&bytes, "BE\tTA").unwrap_err().contains("탭"));
        assert!(
            apply_beta(b"not a zip", "BETX")
                .unwrap_err()
                .contains("HWP")
        );
    }
}
