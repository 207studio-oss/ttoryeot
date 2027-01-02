use encoding_rs::WINDOWS_1252;
use hwp_model::model::Page;
use std::collections::BTreeMap;

const TWIP_TO_HWPUNIT: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DocBorder {
    pub kind: &'static str,
    pub width_eighths: u8,
    pub color: u32,
}

impl Default for DocBorder {
    fn default() -> Self {
        Self {
            kind: "NONE",
            width_eighths: 0,
            color: 0,
        }
    }
}

impl DocBorder {
    pub fn solid() -> Self {
        Self {
            kind: "SOLID",
            width_eighths: 4,
            color: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TableBorders {
    pub top: DocBorder,
    pub left: DocBorder,
    pub bottom: DocBorder,
    pub right: DocBorder,
    pub inside_h: DocBorder,
    pub inside_v: DocBorder,
}

#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub cp0: usize,
    pub cp1: usize,
    pub fc_start: u32,
    pub compressed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CharFmt {
    pub bold: bool,
    pub bold_set: bool,
    pub italic: bool,
    pub italic_set: bool,
    pub underline: bool,
    pub underline_set: bool,
    pub strike: bool,
    pub small_caps: bool,
    pub hps: i32,
    pub hps_set: bool,
    pub ftc: i32,
    pub color: u32,
    pub color_set: bool,
    pub shade_color: Option<u32>,
    pub sup: bool,
    pub sub: bool,
    pub spacing_twips: i32,
    pub revised_del: bool,
    pub revised_ins: bool,
    pub f_spec: bool,
    pub pic_location: Option<usize>,
}

impl CharFmt {
    pub fn base() -> Self {
        Self {
            hps: 24,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ChpxRun {
    pub fc0: u32,
    pub fc1: u32,
    pub fmt: CharFmt,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ParaFmt {
    pub align: &'static str,
    pub left_twips: i32,
    pub right_twips: i32,
    pub first_twips: i32,
    pub before_twips: i32,
    pub after_twips: i32,
    pub line_twips: i32,
    pub line_mult: bool,
    pub page_break_before: bool,
    pub ilvl: u8,
    pub ilfo: u16,
    pub istd: u16,
    pub in_table: bool,
    pub is_row_end: bool,
    pub row_height_twips: i32,
    pub table_left_twips: i32,
    pub col_widths_twips: Vec<i32>,
    pub table_borders: Option<TableBorders>,
    pub cell_borders: Vec<[Option<DocBorder>; 4]>,
    pub cell_shadings: Vec<Option<u32>>,
}

impl ParaFmt {
    pub fn base() -> Self {
        Self {
            align: "LEFT",
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PapxRun {
    pub fc0: u32,
    pub fc1: u32,
    pub fmt: ParaFmt,
}

#[derive(Clone, Debug)]
pub(crate) struct AnchoredShape {
    pub cp: usize,
    pub width_twips: i32,
    pub height_twips: i32,
}

#[derive(Clone, Debug)]
pub(crate) struct ListLevel {
    pub start_at: i32,
    pub nfc: u8,
    pub text: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ListDef {
    pub lsid: u32,
    pub levels: Vec<ListLevel>,
}

#[derive(Clone, Debug)]
pub(crate) struct StyleBase {
    pub para: ParaFmt,
    pub ch: CharFmt,
}

pub(crate) struct DocFormatting {
    pub page: Page,
    pub columns: i32,
    pub column_gap: f64,
    pub fonts: Vec<String>,
    pub styles: Vec<Option<StyleBase>>,
    pub show_revisions: bool,
    pub chpx: Vec<ChpxRun>,
    pub papx: Vec<PapxRun>,
    pub lists: Vec<ListDef>,
    pub lfos: Vec<u32>,
    pub shapes: Vec<AnchoredShape>,
    pub store_blips: Vec<Vec<u8>>,
    pub header_range: Option<(usize, usize)>,
    pub footer_range: Option<(usize, usize)>,
    pub footnotes: BTreeMap<usize, (usize, usize)>,
}

pub(crate) fn default_word_page() -> Page {
    Page {
        width: 12240.0 * TWIP_TO_HWPUNIT,
        height: 15840.0 * TWIP_TO_HWPUNIT,
        margin_left: 1800.0 * TWIP_TO_HWPUNIT,
        margin_right: 1800.0 * TWIP_TO_HWPUNIT,
        margin_top: 1440.0 * TWIP_TO_HWPUNIT,
        margin_bottom: 1440.0 * TWIP_TO_HWPUNIT,
        header: 0.0,
        footer: 0.0,
        gutter: 0.0,
        landscape: false,
    }
}

pub(crate) fn parse_formatting(
    word_doc: &[u8],
    table_stream: Option<&[u8]>,
    data_stream: Option<&[u8]>,
    n_fib: u16,
) -> DocFormatting {
    let is_w97 = n_fib >= 193;
    let tbl = if is_w97 {
        table_stream.unwrap_or(&[])
    } else {
        word_doc
    };
    let (sed_off, chp_off, pap_off, ffn_off) = if is_w97 {
        (0x00CA, 0x00FA, 0x0102, 0x0112)
    } else {
        (0x0088, 0x00B8, 0x00C0, 0x00D0)
    };
    let (page, columns, column_gap) = parse_first_sepx(word_doc, tbl, sed_off, is_w97)
        .unwrap_or_else(|| (default_word_page(), 1, 720.0 * TWIP_TO_HWPUNIT));
    let fonts = parse_sttbf_ffn(tbl, word_doc, ffn_off, is_w97);
    let styles = if is_w97 {
        parse_stsh(word_doc, tbl)
    } else {
        Vec::new()
    };
    let show_revisions = is_w97 && parse_dop_show_revisions(word_doc, tbl);
    let chpx = parse_chpx_table(word_doc, tbl, chp_off, is_w97);
    let papx = parse_papx_table(word_doc, tbl, data_stream, pap_off, is_w97, &styles);
    let (lists, lfos) = if is_w97 {
        parse_list_tables(word_doc, tbl)
    } else {
        (Vec::new(), Vec::new())
    };
    let shapes = if is_w97 {
        parse_plc_spa(word_doc, tbl, 0x01DA)
    } else {
        Vec::new()
    };
    let mut store_blips = Vec::new();
    collect_officeart_blips(word_doc, &mut store_blips);
    if let Some(ds) = data_stream {
        if store_blips.is_empty() {
            collect_officeart_blips(ds, &mut store_blips);
        }
    }
    let (header_range, footer_range) = if is_w97 {
        parse_plcf_hdd(word_doc, tbl)
    } else {
        (None, None)
    };
    let footnotes = if is_w97 {
        parse_plcf_fnd(word_doc, tbl)
    } else {
        BTreeMap::new()
    };
    DocFormatting {
        page,
        columns,
        column_gap,
        fonts,
        styles,
        show_revisions,
        chpx,
        papx,
        lists,
        lfos,
        shapes,
        store_blips,
        header_range,
        footer_range,
        footnotes,
    }
}

pub(crate) fn fc_for_cp(pieces: &[Piece], cp: usize) -> Option<u32> {
    let idx = pieces.partition_point(|p| p.cp1 <= cp);
    let piece = pieces.get(idx)?;
    if cp < piece.cp0 || cp >= piece.cp1 {
        return None;
    }
    let delta = (cp - piece.cp0) as u32;
    if piece.compressed {
        Some(piece.fc_start.saturating_add(delta))
    } else {
        Some(piece.fc_start.saturating_add(delta.saturating_mul(2)))
    }
}

pub(crate) fn lookup_chpx(runs: &[ChpxRun], fc: u32) -> Option<&CharFmt> {
    let idx = runs.partition_point(|r| r.fc1 <= fc);
    let r = runs.get(idx)?;
    (fc >= r.fc0 && fc < r.fc1).then_some(&r.fmt)
}

pub(crate) fn lookup_papx(runs: &[PapxRun], fc: u32) -> Option<&ParaFmt> {
    let idx = runs.partition_point(|r| r.fc1 <= fc);
    let r = runs.get(idx)?;
    (fc >= r.fc0 && fc < r.fc1).then_some(&r.fmt)
}

pub(crate) fn extract_picf_image(data: &[u8], offset: usize) -> Option<(Vec<u8>, f64, f64)> {
    let slice = data.get(offset..)?;
    if slice.len() < 68 {
        return None;
    }
    let lcb = read_u32(slice, 0)? as usize;
    let cb_header = usize::from(read_u16(slice, 4)?).max(68);
    let dxa_goal = f64::from(read_u16(slice, 28).unwrap_or(0));
    let dya_goal = f64::from(read_u16(slice, 30).unwrap_or(0));
    let mx = f64::from(read_u16(slice, 32).unwrap_or(1000).max(1)) / 1000.0;
    let my = f64::from(read_u16(slice, 34).unwrap_or(1000).max(1)) / 1000.0;
    let end = lcb.min(slice.len());
    let payload = slice.get(cb_header..end)?;
    let img = extract_first_blip(payload)?;
    let w = if dxa_goal > 0.0 {
        (dxa_goal * mx * TWIP_TO_HWPUNIT).clamp(200.0, 52000.0)
    } else {
        15000.0
    };
    let h = if dya_goal > 0.0 {
        (dya_goal * my * TWIP_TO_HWPUNIT).clamp(200.0, 72000.0)
    } else {
        12000.0
    };
    Some((img, w, h))
}

fn parse_first_sepx(
    word_doc: &[u8],
    tbl: &[u8],
    fib_off: usize,
    is_w97: bool,
) -> Option<(Page, i32, f64)> {
    let fc = read_u32(word_doc, fib_off)? as usize;
    let lcb = read_u32(word_doc, fib_off + 4)? as usize;
    if lcb < 16 {
        return None;
    }
    let plc = tbl.get(fc..fc.checked_add(lcb)?)?;
    let n = (lcb - 4) / 16;
    if n == 0 {
        return None;
    }
    let sed_off = (n + 1) * 4;
    let fc_sepx = read_u32(plc, sed_off + 2)?;
    if fc_sepx == 0xFFFF_FFFF {
        return None;
    }
    let sepx_pos = fc_sepx as usize;
    let cb = usize::from(read_u16(word_doc, sepx_pos)?);
    let grpprl = word_doc.get(sepx_pos + 2..sepx_pos + 2 + cb)?;
    let mut page = default_word_page();
    let mut orient = false;
    let mut columns = 1i32;
    let mut column_gap = 720.0 * TWIP_TO_HWPUNIT;
    if is_w97 {
        for (sprm, arg) in iter_sprms_w97(grpprl) {
            match sprm {
                0x500B => {
                    if let Some(v) = read_i16(arg, 0) {
                        columns = (i32::from(v) + 1).clamp(1, 16);
                    }
                }
                0x900C => {
                    if let Some(v) = read_u16(arg, 0) {
                        column_gap = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                0xB01F => {
                    if let Some(v) = read_u16(arg, 0).filter(|&v| v >= 1000) {
                        page.width = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                0xB020 => {
                    if let Some(v) = read_u16(arg, 0).filter(|&v| v >= 1000) {
                        page.height = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                0x301D => orient = arg.first().copied().unwrap_or(0) != 0,
                0xB021 => {
                    if let Some(v) = read_u16(arg, 0) {
                        page.margin_left = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                0xB022 => {
                    if let Some(v) = read_u16(arg, 0) {
                        page.margin_right = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                0x9023 => {
                    if let Some(v) = read_i16(arg, 0) {
                        page.margin_top = f64::from(v.unsigned_abs()) * TWIP_TO_HWPUNIT;
                    }
                }
                0x9024 => {
                    if let Some(v) = read_i16(arg, 0) {
                        page.margin_bottom = f64::from(v.unsigned_abs()) * TWIP_TO_HWPUNIT;
                    }
                }
                _ => {}
            }
        }
    } else {
        for (sprm, arg) in iter_sprms_w6(grpprl) {
            match sprm {
                144 => {
                    if let Some(v) = read_i16(arg, 0) {
                        columns = (i32::from(v) + 1).clamp(1, 16);
                    }
                }
                145 => {
                    if let Some(v) = read_u16(arg, 0) {
                        column_gap = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                164 => {
                    if let Some(v) = read_u16(arg, 0).filter(|&v| v >= 1000) {
                        page.width = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                165 => {
                    if let Some(v) = read_u16(arg, 0).filter(|&v| v >= 1000) {
                        page.height = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                162 => orient = arg.first().copied().unwrap_or(0) != 0,
                166 => {
                    if let Some(v) = read_u16(arg, 0) {
                        page.margin_left = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                167 => {
                    if let Some(v) = read_u16(arg, 0) {
                        page.margin_right = f64::from(v) * TWIP_TO_HWPUNIT;
                    }
                }
                168 => {
                    if let Some(v) = read_i16(arg, 0) {
                        page.margin_top = f64::from(v.unsigned_abs()) * TWIP_TO_HWPUNIT;
                    }
                }
                169 => {
                    if let Some(v) = read_i16(arg, 0) {
                        page.margin_bottom = f64::from(v.unsigned_abs()) * TWIP_TO_HWPUNIT;
                    }
                }
                _ => {}
            }
        }
    }
    page.landscape = orient;
    if page.landscape && page.width < page.height {
        std::mem::swap(&mut page.width, &mut page.height);
    }
    Some((page, columns, column_gap))
}

fn parse_list_tables(word_doc: &[u8], tbl: &[u8]) -> (Vec<ListDef>, Vec<u32>) {
    let mut lists = Vec::new();
    let mut lfos = Vec::new();
    if let (Some(fc_lst), Some(lcb_lst)) = (read_u32(word_doc, 0x2E2), read_u32(word_doc, 0x2E6)) {
        let fc = fc_lst as usize;
        let lcb = lcb_lst as usize;
        if lcb >= 2 {
            if let Some(lst_bytes) = tbl.get(fc..fc.saturating_add(lcb)) {
                let c_lst = usize::from(read_u16(lst_bytes, 0).unwrap_or(0)).min(256);
                let mut entries: Vec<(u32, usize)> = Vec::with_capacity(c_lst);
                for i in 0..c_lst {
                    let off = 2 + i * 28;
                    let Some(lsid) = read_u32(lst_bytes, off) else {
                        break;
                    };
                    let flags = lst_bytes.get(off + 26).copied().unwrap_or(0);
                    let lvl_count = if flags & 1 != 0 { 1 } else { 9 };
                    entries.push((lsid, lvl_count));
                }
                let mut pos = fc.saturating_add(lcb);
                for (lsid, lvl_count) in entries {
                    let mut levels = Vec::with_capacity(lvl_count);
                    for _ in 0..lvl_count {
                        if pos + 28 > tbl.len() {
                            break;
                        }
                        let start_at = read_i32(tbl, pos).unwrap_or(1);
                        let nfc = tbl[pos + 4];
                        let cb_chpx = usize::from(tbl[pos + 24]);
                        let cb_papx = usize::from(tbl[pos + 25]);
                        let xst_off = pos + 28 + cb_papx + cb_chpx;
                        let Some(cch) = read_u16(tbl, xst_off).map(usize::from) else {
                            break;
                        };
                        let xst_bytes_end = xst_off + 2 + cch.saturating_mul(2);
                        let Some(raw) = tbl.get(xst_off + 2..xst_bytes_end) else {
                            break;
                        };
                        let text: String = char::decode_utf16(
                            raw.as_chunks::<2>()
                                .0
                                .iter()
                                .map(|&c| u16::from_le_bytes(c)),
                        )
                        .flatten()
                        .collect();
                        levels.push(ListLevel {
                            start_at,
                            nfc,
                            text,
                        });
                        pos = xst_bytes_end;
                    }
                    lists.push(ListDef { lsid, levels });
                }
            }
        }
    }
    if let (Some(fc_lfo), Some(lcb_lfo)) = (read_u32(word_doc, 0x2EA), read_u32(word_doc, 0x2EE)) {
        let fc = fc_lfo as usize;
        let lcb = lcb_lfo as usize;
        if lcb >= 4 {
            if let Some(lfo_bytes) = tbl.get(fc..fc.saturating_add(lcb)) {
                let c_lfo = (read_u32(lfo_bytes, 0).unwrap_or(0) as usize).min(256);
                for i in 0..c_lfo {
                    if let Some(lsid) = read_u32(lfo_bytes, 4 + i * 16) {
                        lfos.push(lsid);
                    }
                }
            }
        }
    }
    (lists, lfos)
}

fn parse_sttbf_ffn(tbl: &[u8], word_doc: &[u8], fib_off: usize, is_w97: bool) -> Vec<String> {
    let Some(fc) = read_u32(word_doc, fib_off).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(lcb) = read_u32(word_doc, fib_off + 4).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(data) = tbl.get(fc..fc.saturating_add(lcb)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if is_w97 {
        if data.len() < 6 {
            return out;
        }
        let mut pos = if read_u16(data, 0) == Some(0xFFFF) {
            6
        } else {
            4
        };
        while pos < data.len() && out.len() < 256 {
            let cb = usize::from(data[pos]);
            pos += 1;
            let Some(rec) = data.get(pos..pos.saturating_add(cb)) else {
                break;
            };
            pos += cb;
            let name = rec
                .get(39..)
                .map(|raw| {
                    let units = raw
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .take_while(|&u| u != 0);
                    char::decode_utf16(units).flatten().collect::<String>()
                })
                .unwrap_or_default();
            out.push(if name.trim().is_empty() {
                "Times New Roman".to_string()
            } else {
                name.trim().to_string()
            });
        }
    } else {
        if data.len() < 2 {
            return out;
        }
        let mut pos = 2usize;
        while pos < data.len() && out.len() < 256 {
            let cb = usize::from(data[pos]);
            pos += 1;
            let Some(rec) = data.get(pos..pos.saturating_add(cb)) else {
                break;
            };
            pos += cb;
            let name = rec
                .get(5..)
                .map(|raw| {
                    let bytes = raw.split(|&b| b == 0).next().unwrap_or(raw);
                    WINDOWS_1252.decode(bytes).0.into_owned()
                })
                .unwrap_or_default();
            out.push(if name.trim().is_empty() {
                "Times New Roman".to_string()
            } else {
                name.trim().to_string()
            });
        }
    }
    out
}

fn parse_chpx_table(word_doc: &[u8], tbl: &[u8], fib_off: usize, is_w97: bool) -> Vec<ChpxRun> {
    let Some(fc) = read_u32(word_doc, fib_off).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(lcb) = read_u32(word_doc, fib_off + 4).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(plc) = tbl.get(fc..fc.saturating_add(lcb)) else {
        return Vec::new();
    };
    let elem_size = if is_w97 { 4 } else { 2 };
    if lcb < 4 + 4 + elem_size {
        return Vec::new();
    }
    let n = (lcb - 4) / (4 + elem_size);
    let mut out = Vec::new();
    for i in 0..n {
        let pn = if is_w97 {
            (read_u32(plc, (n + 1) * 4 + i * 4).unwrap_or(0) & 0x003F_FFFF) as usize
        } else {
            usize::from(read_u16(plc, (n + 1) * 4 + i * 2).unwrap_or(0))
        };
        let Some(fkp) = word_doc.get(pn * 512..pn * 512 + 512) else {
            continue;
        };
        let crun = usize::from(fkp[511]);
        if (crun + 1) * 4 + crun > 511 {
            continue;
        }
        for r in 0..crun {
            let Some(fc0) = read_u32(fkp, r * 4) else {
                break;
            };
            let Some(fc1) = read_u32(fkp, (r + 1) * 4) else {
                break;
            };
            let b_off = usize::from(fkp[(crun + 1) * 4 + r]);
            let mut fmt = CharFmt::base();
            if b_off > 0 && b_off * 2 < 511 {
                let cb = usize::from(fkp[b_off * 2]);
                if let Some(grp) = fkp.get(b_off * 2 + 1..b_off * 2 + 1 + cb) {
                    apply_chpx(&mut fmt, grp, is_w97);
                }
            }
            out.push(ChpxRun { fc0, fc1, fmt });
        }
    }
    out.sort_by_key(|r| r.fc0);
    out
}

fn parse_dop_show_revisions(word_doc: &[u8], tbl: &[u8]) -> bool {
    let Some(fc) = read_u32(word_doc, 0x192).map(|v| v as usize) else {
        return false;
    };
    let Some(lcb) = read_u32(word_doc, 0x196).map(|v| v as usize) else {
        return false;
    };
    if lcb < 8 {
        return false;
    }
    let Some(flags) = tbl
        .get(fc..fc.saturating_add(8))
        .and_then(|d| read_u16(d, 6))
    else {
        return false;
    };
    (flags & 0x1800) != 0
}

fn parse_stsh(word_doc: &[u8], tbl: &[u8]) -> Vec<Option<StyleBase>> {
    let Some(fc) = read_u32(word_doc, 0xA2).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(lcb) = read_u32(word_doc, 0xA6).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(stsh) = tbl.get(fc..fc.saturating_add(lcb)) else {
        return Vec::new();
    };
    if stsh.len() < 10 {
        return Vec::new();
    }
    let cb_stshi = usize::from(read_u16(stsh, 0).unwrap_or(0));
    let cstd = usize::from(read_u16(stsh, 2).unwrap_or(0)).min(256);
    let cb_std_base = usize::from(read_u16(stsh, 4).unwrap_or(0));
    if cb_std_base < 8 || 2 + cb_stshi > stsh.len() {
        return Vec::new();
    }
    let mut pos = 2 + cb_stshi;
    let mut out = Vec::with_capacity(cstd);
    for _ in 0..cstd {
        let Some(cb_std) = read_u16(stsh, pos).map(usize::from) else {
            break;
        };
        pos += 2;
        let Some(std_bytes) = stsh.get(pos..pos.saturating_add(cb_std)) else {
            break;
        };
        pos += cb_std;
        if cb_std < cb_std_base + 4 {
            out.push(None);
            continue;
        }
        let sgc = read_u16(std_bytes, 2).unwrap_or(0) & 0xF;
        let cupx = usize::from(read_u16(std_bytes, 4).unwrap_or(0) & 0xF);
        let cch = usize::from(read_u16(std_bytes, cb_std_base).unwrap_or(0));
        let mut upx_pos = cb_std_base + 2 + (cch + 1).saturating_mul(2);
        if upx_pos % 2 == 1 {
            upx_pos += 1;
        }
        let mut para = ParaFmt::base();
        let mut ch = CharFmt::base();
        if sgc == 1 {
            if cupx >= 1 && upx_pos + 2 <= std_bytes.len() {
                let cb_u = usize::from(read_u16(std_bytes, upx_pos).unwrap_or(0));
                upx_pos += 2;
                if let Some(upx) = std_bytes.get(upx_pos..upx_pos.saturating_add(cb_u)) {
                    if upx.len() > 2 {
                        apply_papx(&mut para, &upx[2..], true, None);
                    }
                }
                upx_pos += cb_u;
                if upx_pos % 2 == 1 {
                    upx_pos += 1;
                }
            }
            if cupx >= 2 && upx_pos + 2 <= std_bytes.len() {
                let cb_u = usize::from(read_u16(std_bytes, upx_pos).unwrap_or(0));
                upx_pos += 2;
                if let Some(upx) = std_bytes.get(upx_pos..upx_pos.saturating_add(cb_u)) {
                    apply_chpx(&mut ch, upx, true);
                }
            }
            out.push(Some(StyleBase { para, ch }));
        } else {
            out.push(None);
        }
    }
    out
}

fn parse_papx_table(
    word_doc: &[u8],
    tbl: &[u8],
    data_stream: Option<&[u8]>,
    fib_off: usize,
    is_w97: bool,
    styles: &[Option<StyleBase>],
) -> Vec<PapxRun> {
    let Some(fc) = read_u32(word_doc, fib_off).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(lcb) = read_u32(word_doc, fib_off + 4).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(plc) = tbl.get(fc..fc.saturating_add(lcb)) else {
        return Vec::new();
    };
    let elem_size = if is_w97 { 4 } else { 2 };
    if lcb < 4 + 4 + elem_size {
        return Vec::new();
    }
    let n = (lcb - 4) / (4 + elem_size);
    let bx_stride = if is_w97 { 13 } else { 7 };
    let mut out = Vec::new();
    for i in 0..n {
        let pn = if is_w97 {
            (read_u32(plc, (n + 1) * 4 + i * 4).unwrap_or(0) & 0x003F_FFFF) as usize
        } else {
            usize::from(read_u16(plc, (n + 1) * 4 + i * 2).unwrap_or(0))
        };
        let Some(fkp) = word_doc.get(pn * 512..pn * 512 + 512) else {
            continue;
        };
        let crun = usize::from(fkp[511]);
        if (crun + 1) * 4 + crun * bx_stride > 511 {
            continue;
        }
        for r in 0..crun {
            let Some(fc0) = read_u32(fkp, r * 4) else {
                break;
            };
            let Some(fc1) = read_u32(fkp, (r + 1) * 4) else {
                break;
            };
            let b_off = usize::from(fkp[(crun + 1) * 4 + r * bx_stride]);
            let mut fmt = ParaFmt::base();
            if b_off > 0 && b_off * 2 < 511 {
                let start = b_off * 2;
                let cb_byte = usize::from(fkp[start]);
                let (istd_off, grp_start, grp_len) = if cb_byte == 0 {
                    let words = usize::from(*fkp.get(start + 1).unwrap_or(&0));
                    (start + 2, start + 4, (words * 2).saturating_sub(2))
                } else if is_w97 {
                    (start + 1, start + 3, (cb_byte * 2).saturating_sub(3))
                } else {
                    (start + 1, start + 3, (cb_byte * 2).saturating_sub(2))
                };
                if is_w97 {
                    if let Some(istd) = read_u16(fkp, istd_off) {
                        if let Some(Some(base)) = styles.get(usize::from(istd)) {
                            fmt = base.para.clone();
                        }
                        fmt.istd = istd;
                    }
                }
                if let Some(grp) = fkp.get(grp_start..grp_start.saturating_add(grp_len)) {
                    apply_papx(&mut fmt, grp, is_w97, data_stream);
                }
            }
            out.push(PapxRun { fc0, fc1, fmt });
        }
    }
    out.sort_by_key(|r| r.fc0);
    out
}

type StoryRange = (usize, usize);

fn parse_plcf_hdd(word_doc: &[u8], tbl: &[u8]) -> (Option<StoryRange>, Option<StoryRange>) {
    let Some(ccp_text) = read_u32(word_doc, 0x4C).map(|v| v as usize) else {
        return (None, None);
    };
    let ccp_ftn = read_u32(word_doc, 0x50).unwrap_or(0) as usize;
    let ccp_hdd = read_u32(word_doc, 0x54).unwrap_or(0) as usize;
    if ccp_hdd == 0 {
        return (None, None);
    }
    let Some(fc) = read_u32(word_doc, 0x00F2).map(|v| v as usize) else {
        return (None, None);
    };
    let Some(lcb) = read_u32(word_doc, 0x00F6).map(|v| v as usize) else {
        return (None, None);
    };
    let Some(plc) = tbl.get(fc..fc.saturating_add(lcb)) else {
        return (None, None);
    };
    let count = lcb / 4;
    if count < 8 {
        return (None, None);
    }
    let cp_at = |idx: usize| -> Option<usize> {
        (idx < count).then(|| read_u32(plc, idx * 4).unwrap_or(0) as usize)
    };
    let base = ccp_text.saturating_add(ccp_ftn);
    let pick_story = |indices: &[usize]| -> Option<(usize, usize)> {
        for &i in indices {
            if let (Some(a), Some(b)) = (cp_at(i), cp_at(i + 1)) {
                if b > a + 1 && b <= ccp_hdd + 4 {
                    return Some((base + a, base + b.saturating_sub(1)));
                }
            }
        }
        None
    };
    let header = pick_story(&[10, 7, 6]);
    let footer = pick_story(&[11, 9, 8]);
    (header, footer)
}

fn parse_plcf_fnd(word_doc: &[u8], tbl: &[u8]) -> BTreeMap<usize, (usize, usize)> {
    let mut out = BTreeMap::new();
    let Some(ccp_text) = read_u32(word_doc, 0x4C).map(|v| v as usize) else {
        return out;
    };
    let ccp_ftn = read_u32(word_doc, 0x50).unwrap_or(0) as usize;
    if ccp_ftn == 0 {
        return out;
    }
    let Some(fc_ref) = read_u32(word_doc, 0x00AA).map(|v| v as usize) else {
        return out;
    };
    let Some(lcb_ref) = read_u32(word_doc, 0x00AE).map(|v| v as usize) else {
        return out;
    };
    let Some(fc_txt) = read_u32(word_doc, 0x00B2).map(|v| v as usize) else {
        return out;
    };
    let Some(lcb_txt) = read_u32(word_doc, 0x00B6).map(|v| v as usize) else {
        return out;
    };
    if lcb_ref < 10 || (lcb_ref - 4) % 6 != 0 || lcb_txt < 8 {
        return out;
    }
    let Some(ref_plc) = tbl.get(fc_ref..fc_ref.saturating_add(lcb_ref)) else {
        return out;
    };
    let Some(txt_plc) = tbl.get(fc_txt..fc_txt.saturating_add(lcb_txt)) else {
        return out;
    };
    let n = (lcb_ref - 4) / 6;
    let txt_count = lcb_txt / 4;
    for i in 0..n {
        if i + 1 >= txt_count {
            break;
        }
        let ref_cp = read_u32(ref_plc, i * 4).unwrap_or(0) as usize;
        let t0 = read_u32(txt_plc, i * 4).unwrap_or(0) as usize;
        let t1 = read_u32(txt_plc, (i + 1) * 4).unwrap_or(0) as usize;
        if ref_cp < ccp_text && t1 > t0 && t1 <= ccp_ftn + 4 {
            let end = t1.saturating_sub(1).max(t0);
            if end > t0 {
                out.insert(ref_cp, (ccp_text + t0, ccp_text + end));
            }
        }
    }
    out
}

fn parse_plc_spa(word_doc: &[u8], tbl: &[u8], fib_off: usize) -> Vec<AnchoredShape> {
    let Some(fc) = read_u32(word_doc, fib_off).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(lcb) = read_u32(word_doc, fib_off + 4).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(plc) = tbl.get(fc..fc.saturating_add(lcb)) else {
        return Vec::new();
    };
    if lcb < 34 {
        return Vec::new();
    }
    let n = (lcb - 4) / 30;
    let spa_start = (n + 1) * 4;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let cp = read_u32(plc, i * 4).unwrap_or(0) as usize;
        let off = spa_start + i * 26;
        let left = read_i32(plc, off + 4).unwrap_or(0);
        let top = read_i32(plc, off + 8).unwrap_or(0);
        let right = read_i32(plc, off + 12).unwrap_or(0);
        let bottom = read_i32(plc, off + 16).unwrap_or(0);
        out.push(AnchoredShape {
            cp,
            width_twips: (right - left).max(400),
            height_twips: (bottom - top).max(400),
        });
    }
    out
}

fn apply_chpx(fmt: &mut CharFmt, grp: &[u8], is_w97: bool) {
    if is_w97 {
        for (sprm, arg) in iter_sprms_w97(grp) {
            match sprm {
                0x0800 => fmt.revised_del = arg.first().copied().unwrap_or(0) != 0,
                0x0801 => fmt.revised_ins = arg.first().copied().unwrap_or(0) != 0,
                0x0835 => {
                    fmt.bold = arg.first().copied().unwrap_or(0) != 0;
                    fmt.bold_set = true;
                }
                0x0836 => {
                    fmt.italic = arg.first().copied().unwrap_or(0) != 0;
                    fmt.italic_set = true;
                }
                0x0837 => fmt.strike = arg.first().copied().unwrap_or(0) != 0,
                0x083A | 0x083B => fmt.small_caps = arg.first().copied().unwrap_or(0) != 0,
                0x2A3E => {
                    fmt.underline = arg.first().copied().unwrap_or(0) != 0;
                    fmt.underline_set = true;
                }
                0x4A43 => {
                    if let Some(v) = read_u16(arg, 0).filter(|&v| v > 0) {
                        fmt.hps = i32::from(v);
                        fmt.hps_set = true;
                    }
                }
                0x4A4F..=0x4A51 => {
                    if let Some(v) = read_u16(arg, 0) {
                        fmt.ftc = i32::from(v);
                    }
                }
                0x2A42 => {
                    if let Some(&ico) = arg.first() {
                        fmt.color = ico_color(ico);
                        fmt.color_set = true;
                    }
                }
                0x6870 => {
                    if let Some(cv) = read_u32(arg, 0) {
                        let r = cv & 0xFF;
                        let g = (cv >> 8) & 0xFF;
                        let b = (cv >> 16) & 0xFF;
                        fmt.color = (r << 16) | (g << 8) | b;
                        fmt.color_set = true;
                    }
                }
                0x2A48 => match arg.first().copied().unwrap_or(0) {
                    1 => {
                        fmt.sup = true;
                        fmt.sub = false;
                    }
                    2 => {
                        fmt.sub = true;
                        fmt.sup = false;
                    }
                    _ => {
                        fmt.sup = false;
                        fmt.sub = false;
                    }
                },
                0x8840 => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.spacing_twips = i32::from(v);
                    }
                }
                0x2A0C => {
                    let ico = arg.first().copied().unwrap_or(0);
                    fmt.shade_color = (ico != 0).then(|| ico_color(ico));
                }
                0x0855 => fmt.f_spec = arg.first().copied().unwrap_or(0) != 0,
                0x6A03 => {
                    if let Some(loc) = read_i32(arg, 0) {
                        if loc >= 0 {
                            fmt.pic_location = Some(loc as usize);
                        }
                    }
                }
                _ => {}
            }
        }
    } else {
        for (sprm, arg) in iter_sprms_w6(grp) {
            match sprm {
                85 => {
                    fmt.bold = arg.first().copied().unwrap_or(0) != 0;
                    fmt.bold_set = true;
                }
                86 => {
                    fmt.italic = arg.first().copied().unwrap_or(0) != 0;
                    fmt.italic_set = true;
                }
                87 => fmt.strike = arg.first().copied().unwrap_or(0) != 0,
                90 | 91 => fmt.small_caps = arg.first().copied().unwrap_or(0) != 0,
                94 => {
                    fmt.underline = arg.first().copied().unwrap_or(0) != 0;
                    fmt.underline_set = true;
                }
                93 => {
                    if let Some(v) = read_u16(arg, 0) {
                        fmt.ftc = i32::from(v);
                    }
                }
                98 => {
                    if let Some(&ico) = arg.first() {
                        fmt.color = ico_color(ico);
                        fmt.color_set = true;
                    }
                }
                99 => {
                    if let Some(v) = read_u16(arg, 0).filter(|&v| v > 0) {
                        fmt.hps = i32::from(v);
                        fmt.hps_set = true;
                    }
                }
                104 => match arg.first().copied().unwrap_or(0) {
                    1 => {
                        fmt.sup = true;
                        fmt.sub = false;
                    }
                    2 => {
                        fmt.sub = true;
                        fmt.sup = false;
                    }
                    _ => {
                        fmt.sup = false;
                        fmt.sub = false;
                    }
                },
                117 => fmt.f_spec = arg.first().copied().unwrap_or(0) != 0,
                106 => {
                    if let Some(loc) = read_i32(arg, 0) {
                        if loc >= 0 {
                            fmt.pic_location = Some(loc as usize);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn apply_papx(fmt: &mut ParaFmt, grp: &[u8], is_w97: bool, data_stream: Option<&[u8]>) {
    if is_w97 {
        for (sprm, arg) in iter_sprms_w97(grp) {
            match sprm {
                0x6646 => {
                    if let (Some(ds), Some(off)) =
                        (data_stream, read_u32(arg, 0).map(|v| v as usize))
                    {
                        if let Some(cb) = read_u16(ds, off).map(usize::from) {
                            if let Some(huge) = ds.get(off + 2..off + 2 + cb) {
                                apply_papx(fmt, huge, true, None);
                            }
                        }
                    }
                }
                0x2416 => fmt.in_table = arg.first().copied().unwrap_or(0) != 0,
                0x2417 => fmt.is_row_end = arg.first().copied().unwrap_or(0) != 0,
                0x9407 => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.row_height_twips = i32::from(v.unsigned_abs());
                    }
                }
                0x2403 | 0x2461 => {
                    fmt.align = match arg.first().copied().unwrap_or(0) {
                        1 => "CENTER",
                        2 => "RIGHT",
                        3 | 4 => "JUSTIFY",
                        _ => "LEFT",
                    };
                }
                0x840F | 0x845E => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.left_twips = i32::from(v);
                    }
                }
                0x840E | 0x845D => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.right_twips = i32::from(v);
                    }
                }
                0x8411 | 0x8460 => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.first_twips = i32::from(v);
                    }
                }
                0xA413 => {
                    if let Some(v) = read_u16(arg, 0) {
                        fmt.before_twips = i32::from(v);
                    }
                }
                0xA414 => {
                    if let Some(v) = read_u16(arg, 0) {
                        fmt.after_twips = i32::from(v);
                    }
                }
                0x6412 => {
                    if let (Some(dya), Some(mult)) = (read_i16(arg, 0), read_i16(arg, 2)) {
                        fmt.line_twips = i32::from(dya);
                        fmt.line_mult = mult != 0;
                    }
                }
                0x2407 => fmt.page_break_before = arg.first().copied().unwrap_or(0) != 0,
                0x260A => fmt.ilvl = arg.first().copied().unwrap_or(0),
                0x460B => {
                    if let Some(v) = read_u16(arg, 0) {
                        fmt.ilfo = v;
                    }
                }
                0xD605 => {
                    if arg.len() >= 24 {
                        fmt.table_borders = Some(TableBorders {
                            top: parse_brc80(&arg[0..4]).unwrap_or_default(),
                            left: parse_brc80(&arg[4..8]).unwrap_or_default(),
                            bottom: parse_brc80(&arg[8..12]).unwrap_or_default(),
                            right: parse_brc80(&arg[12..16]).unwrap_or_default(),
                            inside_h: parse_brc80(&arg[16..20]).unwrap_or_default(),
                            inside_v: parse_brc80(&arg[20..24]).unwrap_or_default(),
                        });
                    }
                }
                0xD613 => {
                    if arg.len() >= 48 {
                        fmt.table_borders = Some(TableBorders {
                            top: parse_brc9(&arg[0..8]).unwrap_or_default(),
                            left: parse_brc9(&arg[8..16]).unwrap_or_default(),
                            bottom: parse_brc9(&arg[16..24]).unwrap_or_default(),
                            right: parse_brc9(&arg[24..32]).unwrap_or_default(),
                            inside_h: parse_brc9(&arg[32..40]).unwrap_or_default(),
                            inside_v: parse_brc9(&arg[40..48]).unwrap_or_default(),
                        });
                    }
                }
                0xD609 => {
                    let count = arg.len() / 2;
                    if fmt.cell_shadings.len() < count {
                        fmt.cell_shadings.resize(count, None);
                    }
                    for (i, slot) in fmt.cell_shadings.iter_mut().enumerate().take(count) {
                        if let Some(raw) = read_u16(arg, i * 2) {
                            if let Some(color) = parse_shd80(raw) {
                                *slot = Some(color);
                            }
                        }
                    }
                }
                0xD612 | 0xD616 | 0xD61C => {
                    let base = match sprm {
                        0xD616 => 22,
                        0xD61C => 44,
                        _ => 0,
                    };
                    let count = arg.len() / 10;
                    if fmt.cell_shadings.len() < base + count {
                        fmt.cell_shadings.resize(base + count, None);
                    }
                    for i in 0..count {
                        if let Some(color) = parse_shd10(&arg[i * 10..i * 10 + 10]) {
                            fmt.cell_shadings[base + i] = Some(color);
                        }
                    }
                }
                0xD608 => {
                    if let Some(&itc_mac) = arg.first() {
                        let cols = usize::from(itc_mac);
                        let centers_end = 1 + (cols + 1) * 2;
                        if cols > 0 && arg.len() >= centers_end {
                            fmt.table_left_twips = i32::from(read_i16(arg, 1).unwrap_or(0));
                            let mut widths = Vec::with_capacity(cols);
                            for c in 0..cols {
                                let x0_i16 = read_i16(arg, 1 + c * 2).unwrap_or(0);
                                let x0 = i32::from(x0_i16);
                                let x1 =
                                    i32::from(read_i16(arg, 1 + (c + 1) * 2).unwrap_or(x0_i16));
                                widths.push((x1 - x0).max(200));
                            }
                            fmt.col_widths_twips = widths;
                            let mut cell_b = Vec::with_capacity(cols);
                            for c in 0..cols {
                                let tc_off = centers_end + c * 20;
                                if tc_off + 20 <= arg.len() {
                                    cell_b.push([
                                        parse_brc80(&arg[tc_off + 4..tc_off + 8]),
                                        parse_brc80(&arg[tc_off + 8..tc_off + 12]),
                                        parse_brc80(&arg[tc_off + 12..tc_off + 16]),
                                        parse_brc80(&arg[tc_off + 16..tc_off + 20]),
                                    ]);
                                }
                            }
                            if !cell_b.is_empty() {
                                fmt.cell_borders = cell_b;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    } else {
        for (sprm, arg) in iter_sprms_w6(grp) {
            match sprm {
                5 => {
                    fmt.align = match arg.first().copied().unwrap_or(0) {
                        1 => "CENTER",
                        2 => "RIGHT",
                        3 | 4 => "JUSTIFY",
                        _ => "LEFT",
                    };
                }
                16 => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.right_twips = i32::from(v);
                    }
                }
                17 => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.left_twips = i32::from(v);
                    }
                }
                19 => {
                    if let Some(v) = read_i16(arg, 0) {
                        fmt.first_twips = i32::from(v);
                    }
                }
                21 => {
                    if let Some(v) = read_u16(arg, 0) {
                        fmt.before_twips = i32::from(v);
                    }
                }
                22 => {
                    if let Some(v) = read_u16(arg, 0) {
                        fmt.after_twips = i32::from(v);
                    }
                }
                20 => {
                    if let (Some(dya), Some(mult)) = (read_i16(arg, 0), read_i16(arg, 2)) {
                        fmt.line_twips = i32::from(dya);
                        fmt.line_mult = mult != 0;
                    }
                }
                9 => fmt.page_break_before = arg.first().copied().unwrap_or(0) != 0,
                24 => fmt.in_table = arg.first().copied().unwrap_or(0) != 0,
                25 => fmt.is_row_end = arg.first().copied().unwrap_or(0) != 0,
                _ => {}
            }
        }
    }
}

fn iter_sprms_w97(grp: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 2 <= grp.len() {
        let sprm = u16::from_le_bytes([grp[pos], grp[pos + 1]]);
        pos += 2;
        let spra = (sprm >> 13) & 7;
        let len = match spra {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            6 => {
                if sprm == 0xD608 {
                    let Some(sz) = read_u16(grp, pos) else {
                        break;
                    };
                    pos += 2;
                    usize::from(sz).saturating_sub(1)
                } else if sprm == 0xC615 {
                    let Some(&sz) = grp.get(pos) else {
                        break;
                    };
                    pos += 1;
                    if sz == 255 {
                        break;
                    }
                    usize::from(sz)
                } else {
                    let Some(&sz) = grp.get(pos) else {
                        break;
                    };
                    pos += 1;
                    usize::from(sz)
                }
            }
            _ => break,
        };
        let Some(arg) = grp.get(pos..pos.saturating_add(len)) else {
            break;
        };
        pos += len;
        out.push((sprm, arg));
    }
    out
}

fn iter_sprms_w6(grp: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < grp.len() {
        let op = grp[pos];
        pos += 1;
        let len = match op {
            2
            | 12
            | 16..=19
            | 21
            | 22
            | 37..=41
            | 93
            | 99
            | 101
            | 109
            | 110
            | 144
            | 145
            | 164..=170 => 2,
            20 | 106 | 107 => 4,
            23 | 103 | 190 => {
                let Some(&cb) = grp.get(pos) else {
                    break;
                };
                pos += 1;
                usize::from(cb)
            }
            15 => {
                let Some(&cb) = grp.get(pos) else {
                    break;
                };
                pos += 1;
                usize::from(cb)
            }
            5..=11
            | 13
            | 14
            | 24..=36
            | 42..=50
            | 64..=92
            | 94..=98
            | 100
            | 102
            | 104
            | 105
            | 108
            | 117..=143
            | 146..=163 => 1,
            _ => break,
        };
        let Some(arg) = grp.get(pos..pos.saturating_add(len)) else {
            break;
        };
        pos += len;
        out.push((op, arg));
    }
    out
}

fn extract_first_blip(data: &[u8]) -> Option<Vec<u8>> {
    if let Some(i) = find_subslice(data, b"\x89PNG\r\n\x1a\n") {
        let tail = &data[i..];
        let end = find_subslice(tail, b"IEND")
            .map(|p| (p + 8).min(tail.len()))
            .unwrap_or(tail.len());
        return Some(tail[..end].to_vec());
    }
    if let Some(i) = find_subslice(data, b"\xFF\xD8\xFF") {
        let tail = &data[i..];
        let end = rfind_subslice(tail, b"\xFF\xD9")
            .map(|p| (p + 2).min(tail.len()))
            .unwrap_or(tail.len());
        return Some(tail[..end].to_vec());
    }
    None
}

fn collect_officeart_blips(data: &[u8], out: &mut Vec<Vec<u8>>) {
    let mut pos = 0usize;
    while pos + 8 <= data.len() && out.len() < 64 {
        let Some(i) = find_subslice(&data[pos..], b"\x89PNG\r\n\x1a\n") else {
            break;
        };
        let start = pos + i;
        let tail = &data[start..];
        let end = find_subslice(tail, b"IEND")
            .map(|p| (p + 8).min(tail.len()))
            .unwrap_or(tail.len());
        if end > 16 {
            out.push(tail[..end].to_vec());
            pos = start + end;
        } else {
            pos = start + 8;
        }
    }
    let mut jpos = 0usize;
    while jpos + 8 <= data.len() && out.len() < 64 {
        let Some(i) = find_subslice(&data[jpos..], b"\xFF\xD8\xFF") else {
            break;
        };
        let start = jpos + i;
        let tail = &data[start..];
        if let Some(e) = find_subslice(&tail[3..], b"\xFF\xD9") {
            let end = (3 + e + 2).min(tail.len());
            if end > 64 {
                out.push(tail[..end].to_vec());
            }
            jpos = start + end;
        } else {
            break;
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn brc_kind(brc_type: u8) -> &'static str {
    match brc_type {
        0 | 255 => "NONE",
        3 => "DOUBLE_SLIM",
        6 => "DOT",
        7..=9 | 22 | 23 => "DASH",
        _ => "SOLID",
    }
}

fn parse_brc80(raw: &[u8]) -> Option<DocBorder> {
    if raw.len() < 4 {
        return None;
    }
    let width = raw[0];
    let btype = raw[1];
    let ico = raw[2];
    if width == 0xFF && btype == 0xFF {
        return None;
    }
    let kind = brc_kind(btype);
    if kind == "NONE" || width == 0 {
        return Some(DocBorder::default());
    }
    Some(DocBorder {
        kind,
        width_eighths: width,
        color: ico_color(ico),
    })
}

fn parse_brc9(raw: &[u8]) -> Option<DocBorder> {
    if raw.len() < 8 {
        return None;
    }
    let bits2 = read_u32(raw, 4)?;
    if bits2 == 0xFFFF_FFFF {
        return None;
    }
    let width = raw[4];
    let btype = raw[5];
    let kind = brc_kind(btype);
    if kind == "NONE" || width == 0 {
        return Some(DocBorder::default());
    }
    let cv = read_u32(raw, 0)?;
    let color = if cv == 0xFF00_0000 {
        0
    } else {
        ((cv & 0xFF) << 16) | (cv & 0xFF00) | ((cv >> 16) & 0xFF)
    };
    Some(DocBorder {
        kind,
        width_eighths: width,
        color,
    })
}

fn parse_shd80(raw: u16) -> Option<u32> {
    if raw == 0 || raw == 0xFFFF {
        return None;
    }
    let ico_fore = (raw & 0x1F) as u8;
    let ico_back = ((raw >> 5) & 0x1F) as u8;
    let ipat = (raw >> 10) & 0x3F;
    if ico_back != 0 && ipat == 0 {
        return Some(ico_color(ico_back));
    }
    if ipat == 1 && ico_fore != 0 {
        return Some(ico_color(ico_fore));
    }
    if ico_back != 0 {
        return Some(ico_color(ico_back));
    }
    let pct = shd_pattern_pct(ipat)?;
    let fg = if ico_fore != 0 {
        ico_color(ico_fore)
    } else {
        0x000000
    };
    Some(blend_white(fg, pct))
}

fn parse_shd10(raw: &[u8]) -> Option<u32> {
    if raw.len() < 10 {
        return None;
    }
    let cv_fore = read_u32(raw, 0)?;
    let cv_back = read_u32(raw, 4)?;
    let ipat = read_u16(raw, 8)?;
    if ipat == 0xFFFF {
        return None;
    }
    let to_rgb = |cv: u32| ((cv & 0xFF) << 16) | (cv & 0xFF00) | ((cv >> 16) & 0xFF);
    if cv_back != 0xFF00_0000 && ipat == 0 {
        return Some(to_rgb(cv_back));
    }
    if ipat == 1 && cv_fore != 0xFF00_0000 {
        return Some(to_rgb(cv_fore));
    }
    if cv_back != 0xFF00_0000 {
        return Some(to_rgb(cv_back));
    }
    let pct = shd_pattern_pct(ipat)?;
    let fg = if cv_fore != 0xFF00_0000 {
        to_rgb(cv_fore)
    } else {
        0x000000
    };
    Some(blend_white(fg, pct))
}

fn shd_pattern_pct(ipat: u16) -> Option<f64> {
    let pct = match ipat {
        2 => 0.05,
        3 => 0.10,
        4 => 0.20,
        5 => 0.25,
        6 => 0.30,
        7 => 0.40,
        8 => 0.50,
        9 => 0.60,
        10 => 0.70,
        11 => 0.75,
        12 => 0.80,
        13 => 0.90,
        _ => return None,
    };
    Some(pct)
}

fn blend_white(rgb: u32, frac: f64) -> u32 {
    let ch = |shift: u32| -> u32 {
        let c = f64::from((rgb >> shift) & 0xFF);
        (255.0 * (1.0 - frac) + c * frac).round().clamp(0.0, 255.0) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

fn ico_color(ico: u8) -> u32 {
    match ico {
        1 => 0x000000,
        2 => 0x0000FF,
        3 => 0x00FFFF,
        4 => 0x00FF00,
        5 => 0xFF00FF,
        6 => 0xFF0000,
        7 => 0xFFFF00,
        8 => 0xFFFFFF,
        9 => 0x000080,
        10 => 0x008080,
        11 => 0x008000,
        12 => 0x800080,
        13 => 0x800000,
        14 => 0x808000,
        15 => 0x808080,
        16 => 0xC0C0C0,
        _ => 0x000000,
    }
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let b = data.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_i16(data: &[u8], offset: usize) -> Option<i16> {
    let b = data.get(offset..offset.checked_add(2)?)?;
    Some(i16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let b = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_i32(data: &[u8], offset: usize) -> Option<i32> {
    let b = data.get(offset..offset.checked_add(4)?)?;
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chpx_parses_yellow_highlight_and_papx_parses_table_widths() {
        let mut cf = CharFmt::base();
        apply_chpx(&mut cf, &[0x0C, 0x2A, 0x07], true);
        assert_eq!(cf.shade_color, Some(0xFFFF00));

        let mut pf = ParaFmt::base();
        let grp = [
            0x08, 0xD6, 0x08, 0x00, 0x02, 0x00, 0x00, 0xE8, 0x03, 0xD0, 0x07,
        ];
        apply_papx(&mut pf, &grp, true, None);
        assert_eq!(pf.col_widths_twips, vec![1000, 1000]);
    }

    #[test]
    fn chpx_tracks_explicit_overrides_and_huge_papx_reads_data_stream() {
        let mut cf = CharFmt::base();
        apply_chpx(
            &mut cf,
            &[
                0x43, 0x4A, 24, 0, 0x00, 0x08, 1, 0x01, 0x08, 1, 0x40, 0x88, 60, 0,
            ],
            true,
        );
        assert!(cf.hps_set);
        assert_eq!(cf.hps, 24);
        assert!(cf.revised_del);
        assert!(cf.revised_ins);
        assert_eq!(cf.spacing_twips, 60);

        let mut wd = vec![0u8; 0x19A];
        wd[0x192..0x196].copy_from_slice(&0u32.to_le_bytes());
        wd[0x196..0x19A].copy_from_slice(&16u32.to_le_bytes());
        let mut dop_on = vec![0u8; 16];
        dop_on[6..8].copy_from_slice(&0x1888u16.to_le_bytes());
        let mut dop_off = vec![0u8; 16];
        dop_off[6..8].copy_from_slice(&0x0009u16.to_le_bytes());
        assert!(parse_dop_show_revisions(&wd, &dop_on));
        assert!(!parse_dop_show_revisions(&wd, &dop_off));

        let mut huge = Vec::new();
        huge.extend([0x16, 0x24, 1, 0x17, 0x24, 1, 0x07, 0x94, 0x90, 0x01]);
        huge.extend([0x08, 0xD6, 6, 0, 1]);
        huge.extend((-400i16).to_le_bytes());
        huge.extend(600i16.to_le_bytes());
        let mut data_stream = Vec::new();
        data_stream.extend((huge.len() as u16).to_le_bytes());
        data_stream.extend(&huge);
        let mut pf = ParaFmt::base();
        apply_papx(&mut pf, &[0x46, 0x66, 0, 0, 0, 0], true, Some(&data_stream));
        assert!(pf.in_table);
        assert!(pf.is_row_end);
        assert_eq!(pf.row_height_twips, 400);
        assert_eq!(pf.table_left_twips, -400);
        assert_eq!(pf.col_widths_twips, vec![1000]);
    }

    #[test]
    fn parses_footnotes_table_borders_and_cell_shading() {
        let mut wd = vec![0u8; 0xC0];
        wd[0x4C..0x50].copy_from_slice(&10u32.to_le_bytes());
        wd[0x50..0x54].copy_from_slice(&6u32.to_le_bytes());
        wd[0xAA..0xAE].copy_from_slice(&0u32.to_le_bytes());
        wd[0xAE..0xB2].copy_from_slice(&10u32.to_le_bytes());
        wd[0xB2..0xB6].copy_from_slice(&10u32.to_le_bytes());
        wd[0xB6..0xBA].copy_from_slice(&12u32.to_le_bytes());
        let mut tbl = Vec::new();
        tbl.extend(3u32.to_le_bytes());
        tbl.extend(10u32.to_le_bytes());
        tbl.extend(1u16.to_le_bytes());
        tbl.extend(0u32.to_le_bytes());
        tbl.extend(5u32.to_le_bytes());
        tbl.extend(6u32.to_le_bytes());
        let fnds = parse_plcf_fnd(&wd, &tbl);
        assert_eq!(fnds.get(&3), Some(&(10, 14)));

        let mut grp = Vec::new();
        grp.extend([0x05, 0xD6, 24]);
        grp.extend([8, 1, 6, 0]);
        grp.extend([4, 6, 2, 0]);
        grp.extend([12, 3, 1, 0]);
        grp.extend([4, 7, 1, 0]);
        grp.extend([0, 0, 0, 0]);
        grp.extend([4, 1, 1, 0]);
        grp.extend([0x12, 0xD6, 20]);
        grp.extend(0xFF00_0000u32.to_le_bytes());
        grp.extend(0x00F0_E6DCu32.to_le_bytes());
        grp.extend(0u16.to_le_bytes());
        grp.extend(0xFF00_0000u32.to_le_bytes());
        grp.extend(0xFF00_0000u32.to_le_bytes());
        grp.extend(0u16.to_le_bytes());
        let mut pf = ParaFmt::base();
        apply_papx(&mut pf, &grp, true, None);
        let tb = pf.table_borders.expect("table borders");
        assert_eq!(tb.top.kind, "SOLID");
        assert_eq!(tb.top.color, 0xFF0000);
        assert_eq!(tb.left.kind, "DOT");
        assert_eq!(tb.bottom.kind, "DOUBLE_SLIM");
        assert_eq!(tb.right.kind, "DASH");
        assert_eq!(tb.inside_h.kind, "NONE");
        assert_eq!(pf.cell_shadings[0], Some(0xDCE6F0));
        assert_eq!(pf.cell_shadings[1], None);
    }
}
