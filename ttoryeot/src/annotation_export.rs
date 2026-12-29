use std::collections::HashSet;

use crate::notes::{Note, NoteBook, fingerprint};
use crate::scene::{Item, Page, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fingerprint {
    Current,
    Changed,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    OnPage { bounds: Rect, clipped: bool },
    MissingPage,
    InvalidBounds,
    OutsidePage,
}

#[derive(Debug)]
pub struct Annotation<'a> {
    pub note: &'a Note,
    pub fingerprint: Fingerprint,
    pub placement: Placement,
}

pub fn overlay(page: &mut Page, items: impl IntoIterator<Item = Item>) -> Result<(), &'static str> {
    let scale = page.content_scale();
    let inverse = 1.0 / scale;
    if !inverse.is_finite() {
        return Err("invalid page scale");
    }
    if scale != 1.0 {
        page.items
            .push(Item::Transform([inverse, 0.0, 0.0, inverse, 0.0, 0.0]));
    }
    page.items.extend(items);
    if scale != 1.0 {
        page.items.push(Item::Pop);
    }
    Ok(())
}

pub fn prepare<'a>(
    book: &'a NoteBook,
    document: &[u8],
    page_sizes: &[(f32, f32)],
    include_resolved: bool,
) -> Result<Vec<Annotation<'a>>, u32> {
    let current = fingerprint(document);
    let mut ids = HashSet::new();
    let mut notes: Vec<_> = book
        .notes
        .iter()
        .filter(|note| include_resolved || !note.resolved)
        .map(|note| {
            if !ids.insert(note.id) {
                return Err(note.id);
            }
            let fingerprint = if note.document_fingerprint.is_empty() {
                Fingerprint::Unknown
            } else if note.document_fingerprint == current {
                Fingerprint::Current
            } else {
                Fingerprint::Changed
            };
            Ok(Annotation {
                note,
                fingerprint,
                placement: placement(note, page_sizes),
            })
        })
        .collect::<Result<_, _>>()?;
    notes.sort_by_key(|annotation| annotation.note.id);
    Ok(notes)
}

fn placement(note: &Note, page_sizes: &[(f32, f32)]) -> Placement {
    let Some(&(page_width, page_height)) = note.page.checked_sub(1).and_then(|i| page_sizes.get(i))
    else {
        return Placement::MissingPage;
    };
    let [x, y, width, height] = note.bounds;
    if ![page_width, page_height, x, y, width, height]
        .iter()
        .all(|value| value.is_finite())
        || page_width <= 0.0
        || page_height <= 0.0
        || width <= 0.0
        || height <= 0.0
        || !(x + width).is_finite()
        || !(y + height).is_finite()
    {
        return Placement::InvalidBounds;
    }
    let left = x.max(0.0);
    let top = y.max(0.0);
    let right = (x + width).min(page_width);
    let bottom = (y + height).min(page_height);
    if left >= right || top >= bottom {
        return Placement::OutsidePage;
    }
    Placement::OnPage {
        bounds: Rect::new(left, top, right - left, bottom - top),
        clipped: left != x || top != y || right != x + width || bottom != y + height,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    pub id: u32,
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub bounds: Option<Rect>,
}

pub(crate) fn pin_width(id: u32, label_width: f32) -> f32 {
    if id >= 100 {
        (label_width + 7.0).max(14.0)
    } else {
        14.0
    }
}

pub fn place_pins(
    notes: &[Annotation<'_>],
    pages: &[(f32, f32)],
    mut number_width: impl FnMut(u32) -> f32,
) -> Result<Vec<Pin>, &'static str> {
    let mut pins: Vec<Pin> = Vec::new();
    for entry in notes {
        let note = entry.note;
        let Some(&(width, height)) = note.page.checked_sub(1).and_then(|n| pages.get(n)) else {
            continue;
        };
        let [x, y, w, h] = note.bounds;
        if ![width, height, x, y, w, h].iter().all(|v| v.is_finite())
            || width < 18.0
            || height < 18.0
            || w <= 0.0
            || h <= 0.0
        {
            return Err("주석 위치를 표시할 수 없어요");
        }
        let text_width = number_width(note.id);
        if !text_width.is_finite() || text_width < 0.0 {
            return Err("주석 번호를 표시할 수 없어요");
        }
        let pin_width = pin_width(note.id, text_width);
        let half = (pin_width / 2.0).max(9.0);
        if width < half * 2.0 {
            return Err("주석 번호를 놓을 공간이 없어요");
        }
        let paragraph = !note.area && note.targets.first().is_some_and(|t| t.kind == "paragraph");
        let anchor_x = if paragraph {
            (x - 7.0).max(9.0)
        } else {
            x - 1.5
        };
        let anchor_y = if paragraph { y + 9.0 } else { y - 1.5 };
        let anchor_x = anchor_x.clamp(half, width - half);
        let anchor_y = anchor_y.clamp(9.0, height - 9.0);
        let bounds = match entry.placement {
            Placement::OnPage { bounds, .. } => Some(bounds),
            Placement::OutsidePage => None,
            Placement::MissingPage => continue,
            Placement::InvalidBounds => return Err("주석 위치를 표시할 수 없어요"),
        };
        let collides = |cx: f32, cy: f32| {
            pins.iter().any(|other| {
                if other.page != note.page {
                    return false;
                }
                if pin_width == 14.0 && other.width == 14.0 {
                    (cx - other.x).hypot(cy - other.y) < 15.0
                } else {
                    (cx - other.x).abs() < (pin_width + other.width) / 2.0 + 1.0
                        && (cy - other.y).abs() < 15.0
                }
            })
        };
        let mut found = None;
        for (start_x, start_y) in [(anchor_x, anchor_y), (half, 9.0)] {
            let columns = (((width - half - start_x) / 16.0).floor() as usize)
                .saturating_add(1)
                .min(10_000);
            let rows = (((height - 9.0 - start_y) / 16.0).floor() as usize)
                .saturating_add(1)
                .min(10_000);
            if columns.saturating_mul(rows) > 1_000_000 {
                return Err("주석 번호를 놓을 공간을 계산할 수 없어요");
            }
            for col in 0..columns {
                let cx = start_x + 16.0 * col as f32;
                for row in 0..rows {
                    let cy = start_y + 16.0 * row as f32;
                    if !collides(cx, cy) {
                        found = Some((cx, cy));
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        let (x, y) = found.ok_or("주석 번호를 놓을 공간이 없어요")?;
        pins.push(Pin {
            id: note.id,
            page: note.page,
            x,
            y,
            width: pin_width,
            bounds,
        });
    }
    Ok(pins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{Draft, Target};
    use std::path::Path;

    fn add(book: &mut NoteBook, page: usize, bounds: Rect, comment: &str, fp: &str) -> u32 {
        book.add(
            Draft {
                page,
                area: false,
                bounds,
                targets: vec![Target {
                    kind: "paragraph".into(),
                    name: "문단".into(),
                    path: "본문 > 문단".into(),
                    text: "원문".into(),
                    bounds: [bounds.x, bounds.y, bounds.width, bounds.height],
                }],
                comment: comment.into(),
                replacement: Some("새 글\n둘째 줄".into()),
            },
            fp.into(),
            0,
        )
        .unwrap()
    }

    #[test]
    fn keeps_complete_text_and_orders_requested_notes_by_original_number() {
        let mut book = NoteBook::new(Path::new("document.hwpx"));
        let text = "긴 한글 의견\n".repeat(200);
        let fp = fingerprint(b"document");
        add(&mut book, 1, Rect::new(10.0, 20.0, 30.0, 40.0), &text, &fp);
        add(&mut book, 2, Rect::new(5.0, 6.0, 7.0, 8.0), "해결", "old");
        book.notes[1].resolved = true;
        book.notes.reverse();
        let pages = [(100.0, 200.0), (200.0, 100.0)];
        let open = prepare(&book, b"document", &pages, false).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].note.id, 1);
        assert_eq!(open[0].note.comment, text);
        assert_eq!(open[0].note.replacement.as_deref(), Some("새 글\n둘째 줄"));
        assert_eq!(open[0].fingerprint, Fingerprint::Current);
        assert_eq!(
            open[0].placement,
            Placement::OnPage {
                bounds: Rect::new(10.0, 20.0, 30.0, 40.0),
                clipped: false,
            }
        );
        let all = prepare(&book, b"document", &pages, true).unwrap();
        assert_eq!(all.iter().map(|a| a.note.id).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(all[1].fingerprint, Fingerprint::Changed);
    }

    #[test]
    fn reports_missing_invalid_outside_and_partly_clipped_positions() {
        let mut book = NoteBook::new(Path::new("document.hwpx"));
        for (page, rect) in [
            (0, Rect::new(0.0, 0.0, 1.0, 1.0)),
            (2, Rect::new(0.0, 0.0, 1.0, 1.0)),
            (1, Rect::new(f32::NAN, 0.0, 1.0, 1.0)),
            (1, Rect::new(1.0, 1.0, 0.0, 1.0)),
            (1, Rect::new(101.0, 0.0, 1.0, 1.0)),
            (1, Rect::new(-5.0, 90.0, 10.0, 20.0)),
        ] {
            add(&mut book, page, rect, "의견", "");
        }
        let notes = prepare(&book, b"document", &[(100.0, 100.0)], false).unwrap();
        assert_eq!(
            notes.iter().map(|a| a.placement).collect::<Vec<_>>(),
            [
                Placement::MissingPage,
                Placement::MissingPage,
                Placement::InvalidBounds,
                Placement::InvalidBounds,
                Placement::OutsidePage,
                Placement::OnPage {
                    bounds: Rect::new(0.0, 90.0, 5.0, 10.0),
                    clipped: true
                },
            ]
        );
        assert!(notes.iter().all(|a| a.fingerprint == Fingerprint::Unknown));
    }

    #[test]
    fn rejects_duplicate_numbers_in_the_selected_notes() {
        let mut book = NoteBook::new(Path::new("document.hwpx"));
        add(&mut book, 1, Rect::new(1.0, 1.0, 1.0, 1.0), "첫째", "");
        add(&mut book, 1, Rect::new(2.0, 2.0, 1.0, 1.0), "둘째", "");
        book.notes[1].id = book.notes[0].id;
        assert_eq!(prepare(&book, b"", &[(10.0, 10.0)], false).unwrap_err(), 1);
        book.notes[1].resolved = true;
        assert_eq!(
            prepare(&book, b"", &[(10.0, 10.0)], false).unwrap().len(),
            1
        );
    }

    #[test]
    fn overlays_use_physical_page_coordinates_even_on_scaled_pages() {
        let mut page = Page {
            width: 200.0,
            height: 300.0,
            scale: 0.5,
            items: vec![],
        };
        let pin = Item::Fill {
            path: crate::scene::rect_path(Rect::new(10.0, 20.0, 5.0, 5.0)),
            color: 0,
            alpha: 1.0,
        };
        overlay(&mut page, [pin]).unwrap();
        assert!(matches!(
            page.items[0],
            Item::Transform([2.0, 0.0, 0.0, 2.0, 0.0, 0.0])
        ));
        assert!(matches!(page.items[1], Item::Fill { .. }));
        assert!(matches!(page.items[2], Item::Pop));

        page.scale = f32::from_bits(1);
        let before = page.items.len();
        assert!(overlay(&mut page, []).is_err());
        assert_eq!(page.items.len(), before);
    }
    #[test]
    fn places_crowded_notes_without_overlap_and_keeps_outside_pins() {
        let mut book = NoteBook::new(Path::new("document.hwpx"));
        for _ in 0..60 {
            add(&mut book, 1, Rect::new(40.0, 50.0, 10.0, 10.0), "의견", "");
        }
        add(&mut book, 1, Rect::new(-30.0, -30.0, 4.0, 4.0), "쪽 밖", "");
        add(&mut book, 2, Rect::new(1.0, 1.0, 2.0, 2.0), "없는 쪽", "");
        book.notes[0].id = 128;
        let prepared = prepare(&book, b"", &[(595.0, 842.0)], false).unwrap();
        let pins = place_pins(&prepared, &[(595.0, 842.0)], |_| 16.0).unwrap();
        assert_eq!(pins.len(), 61);
        assert_eq!(pins.last().unwrap().id, 128);
        assert_eq!(pins.last().unwrap().width, 23.0);
        assert!(pins.iter().find(|p| p.id == 61).unwrap().bounds.is_none());
        for (i, pin) in pins.iter().enumerate() {
            assert!(pin.x - pin.width / 2.0 >= 0.0 && pin.x + pin.width / 2.0 <= 595.0);
            assert!(pin.y >= 9.0 && pin.y <= 833.0);
            for other in &pins[..i] {
                if pin.width == 14.0 && other.width == 14.0 {
                    assert!((pin.x - other.x).hypot(pin.y - other.y) >= 15.0);
                } else {
                    assert!(
                        (pin.x - other.x).abs() >= (pin.width + other.width) / 2.0 + 1.0
                            || (pin.y - other.y).abs() >= 15.0
                    );
                }
            }
        }
    }

    #[test]
    fn pin_capacity_is_bounded_on_small_pages() {
        let mut book = NoteBook::new(Path::new("document.hwpx"));
        for _ in 0..2 {
            add(&mut book, 1, Rect::new(1.0, 1.0, 1.0, 1.0), "의견", "");
        }
        let notes = prepare(&book, b"", &[(18.0, 18.0)], false).unwrap();
        assert!(place_pins(&notes, &[(18.0, 18.0)], |_| 4.0).is_err());
    }
}
