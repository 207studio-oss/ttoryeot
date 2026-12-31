#!/usr/bin/env python3
"""설치된 글꼴의 글자 폭을 재서 또렷 폭 표(ttoryeot-fonts/data/font-profiles.tsv)를 만든다.

쓰기: python3 -I tools/font-profile.py [--base old.tsv] [--merge extra.tsv ...] <글꼴 폴더>... > font-profiles.tsv

글꼴 파일의 표나 윤곽을 옮기지 않는다. 글자마다 폭을 1/10000em으로 재고 숫자만 남긴다.
순수 파이썬 표준 라이브러리만 써서 macOS·Linux·Windows 어디서나 돌아간다.

열: 이름들(|)  계열  굵기  한글  한자  기호  라틴(U+0020~U+007E)  위,아래,x높이  가변한글(42칸,선택)
"""
import argparse
import os
import statistics
import struct
import sys

STEP = 10000
HANGUL = (
    "가각간갈감갑강개객거건걸검것게겨격견결경계고곡곤골공과관광괴교구국군굴궁권귀규균그극근글금급기긴길김까꼭"
    "나낙난날남납낭내냉너널네녀년념노녹논놀농뇌누눈뉴느는늘능니다단달담답당대댁더덕던데도독돈돌동두둑둔뒤드득들등디따땅때또뚜뜻"
    "라락란람랑래랭량러럭런레려력련렬령례로록론롱뢰료루류륙률르륵른름릉리린림립마막만말망매맥맨머먹멀메며면멸명모목몰몸못몽묘무묵문물미민밀"
    "바박반발방배백버번벌범법벽변별병보복본봉부북분불붕비빈빙빛사삭산살삼상새색생서석선설섬성세소속손솔송쇄수숙순술숭쉬스슬습승시식신실심십싸쌍쓰씨"
    "아악안알암압앙애액야약양어억언얼엄업에여역연열염엽영예오옥온올옹와완왕외요욕용우욱운울웅원월위유육윤율은을음읍응의이익인일임입"
    "자작잔잠장재쟁저적전절점접정제조족존졸종좌죄주죽준중즉증지직진질집징차착찬찰참창채책처척천철첨청체초촉촌총최추축춘출충취측층치칙친칠침칭쾌"
    "타탁탄탈탐탑탕태택터토통퇴투특파판팔패편평폐포폭표품풍피필하학한할함합항해핵행향허헌험혁현혈협형혜호혹혼홍화확환활황회획효후훈훼휘휴흉흑흔흡흥희히"
)
HANJA = "一二三四五六七八九十百千萬人大小中上下山川水火木金土日月年時分學校生先國家民主自由正心手足口目耳見言語文字書讀寫"
SYMBOL_RAW = (
    "·「」『』〈〉《》【】※○●□■△▲◇◆☆★→←↑↓…‘’“”、。，．：；！？（）～−–—•◦▶▷◀◁▪▫ㆍ①②③④⑤⑥⑦⑧⑨⑩"
    "\u00A0\u2002\u2003\u2009\u3000"
    "⓪⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳㉑㉒㉓㉔㉕㉖㉗㉘㉙㉚"
    "⑴⑵⑶⑷⑸⑹⑺⑻⑼⑽⑾⑿⒀⒁⒂"
    "㈠㈡㈢㈣㈤㈥㈦㈧㈨㈩"
    "㉠㉡㉢㉣㉤㉥㉦㉧㉨㉩㉪㉫㉬㉭"
    "ⓐⓑⓒⓓⓔⓕⓖⓗⓘⓙⓚⓛⓜⓝⓞⓟⓠⓡⓢⓣⓤⓥⓦⓧⓨⓩ"
    "±×÷≠≤≥≈≡∞∑∏√∫∬∮∂∇∆∠⊥∥∝∴∵∈∉⊂⊃⊆⊇∪∩∅∀∃°′″℃℉‰Åµ∓∙∧∨¬⇒⇐⇔↔↕↗↘↙↖✓✔✕✖✗✘§¶†‡©®™№₩￥€£¢½⅓⅔¼¾"
    "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩαβγδεζηθικλμνξοπρστυφχψω"
    "ⅠⅡⅢⅣⅤⅥⅦⅧⅨⅩⅪⅫⅰⅱⅲⅳⅴⅵⅶⅷⅸⅹ"
    "＋－＝＜＞／＼｜＠＃＄％＾＆＊＿｀｛｝［］＇＂"
    "〔〕〖〗〘〙〚〛〝〞〃仝々〆〇〒〓◎◈▣▤▥▦▧▨▩☏☎☜☞♠♡♢♣♤♥♦♧♩♪♫♬♭♯"
    "・‧❚∼☀☑☐☒"
    "\uF02D\uF046\uF06C\uF06D\uF06E\uF06F\uF070\uF071\uF072\uF073\uF074\uF075\uF076\uF077"
    "\uF09E\uF09F\uF0A1\uF0A4\uF0A7\uF0A8\uF0AB\uF0B7\uF0D7\uF0D8\uF0FC\uF0FE"
    "\U000F02B1\U000F02B2\U000F02B3\U000F02B4\U000F02B5\U000F02B6\U000F02B7\U000F02B8\U000F02B9\U000F02BA"
)
SYMBOL = "".join(dict.fromkeys(SYMBOL_RAW))
LATIN = [chr(c) for c in range(0x20, 0x7F)]

SERIF_WORDS = ("명조", "바탕", "batang", "myeongjo", "myungjo", "serif", "신명", "견명", "times", "cambria", "georgia", "palatino", "garamond", "baskerville", "bodoni")
HEAD_WORDS = ("헤드라인", "headline", "견고딕", "gtr", "강b", "black", "heavy")
HAND_WORDS = ("새음", "손글씨", "울릉도", "wul", "pen", "펜", "현옥샘", "brush", "script")


def round_em(v):
    return round(v * STEP) / STEP


def fmt(value):
    if value is None:
        return ""
    s = f"{value:.4f}".rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


def family_class(all_names):
    joined = " ".join(all_names).lower()
    if any(word in joined for word in HAND_WORDS):
        return "hand"
    if any(word in joined for word in HEAD_WORDS):
        return "head"
    if any(word in joined for word in SERIF_WORDS):
        return "serif"
    return "sans"


def decode_name_bytes(raw, platform_id, encoding_id):
    if platform_id == 3 or (platform_id == 0):
        return raw.decode("utf-16-be", errors="ignore").strip()
    if platform_id == 1:
        if encoding_id == 0:
            return raw.decode("mac_roman", errors="ignore").strip()
        if encoding_id == 3:
            return raw.decode("cp949", errors="ignore").strip()
        return raw.decode("latin1", errors="ignore").strip()
    return ""


class SfntFace:
    def __init__(self, data, offset):
        self.data = data
        self.offset = offset
        sfnt_ver, num_tables = struct.unpack_from(">IH", data, offset)
        if sfnt_ver not in (0x00010000, 0x4F54544F, 0x74727565):
            raise ValueError("not sfnt")
        self.tables = {}
        pos = offset + 12
        for _ in range(num_tables):
            tag, _, tbl_off, tbl_len = struct.unpack_from(">4sIII", data, pos)
            self.tables[tag] = (tbl_off, tbl_len)
            pos += 16
        head_off, _ = self.tables[b"head"]
        self.upem = struct.unpack_from(">H", data, head_off + 18)[0]
        if self.upem == 0:
            raise ValueError("zero upem")
        hhea_off, _ = self.tables[b"hhea"]
        self.hhea_ascent, self.hhea_descent = struct.unpack_from(">hh", data, hhea_off + 4)
        self.num_hmetrics = struct.unpack_from(">H", data, hhea_off + 34)[0]
        self.weight = 400
        self.italic = False
        self.ascent = self.hhea_ascent
        self.descent = -self.hhea_descent
        self.x_height = self.upem / 2.0
        if b"OS/2" in self.tables:
            os2_off, os2_len = self.tables[b"OS/2"]
            if os2_len >= 78:
                os2_ver = struct.unpack_from(">H", data, os2_off)[0]
                self.weight = struct.unpack_from(">H", data, os2_off + 4)[0]
                fs_sel = struct.unpack_from(">H", data, os2_off + 62)[0]
                self.italic = bool(fs_sel & 0x0001)
                typo_asc, typo_desc = struct.unpack_from(">hh", data, os2_off + 68)
                if fs_sel & (1 << 7):
                    self.ascent, self.descent = typo_asc, -typo_desc
                if os2_ver >= 2 and os2_len >= 88:
                    xh = struct.unpack_from(">h", data, os2_off + 86)[0]
                    if xh > 0:
                        self.x_height = float(xh)
        else:
            mac_style = struct.unpack_from(">H", data, head_off + 44)[0]
            self.italic = bool(mac_style & 0x0002)
        hmtx_off, hmtx_len = self.tables[b"hmtx"]
        self.advances = []
        limit = min(self.num_hmetrics, hmtx_len // 4)
        for i in range(limit):
            adv = struct.unpack_from(">H", data, hmtx_off + i * 4)[0]
            self.advances.append(adv)
        self.cmap = self._parse_cmap()
        self.all_names = self._parse_names()

    def _parse_names(self):
        if b"name" not in self.tables:
            return []
        off, length = self.tables[b"name"]
        _, count, str_off = struct.unpack_from(">HHH", self.data, off)
        storage = off + str_off
        table = {}
        for i in range(count):
            rec_off = off + 6 + i * 12
            if rec_off + 12 > off + length:
                break
            pid, eid, lid, nid, slen, soff = struct.unpack_from(">HHHHHH", self.data, rec_off)
            if nid not in (1, 2, 4, 16, 17) or pid not in (1, 3):
                continue
            if pid == 3 and lid not in (0x0409, 0x0412, 0x0000):
                continue
            if pid == 1 and lid not in (0, 23):
                continue
            raw = self.data[storage + soff : storage + soff + slen]
            text = decode_name_bytes(raw, pid, eid)
            if text:
                table.setdefault((nid, lid), text)
        out = []

        def add(text):
            for variant in (
                text,
                text.replace(" OTF", "").replace(" TTF", "").replace("OTF", "").replace("TTF", ""),
            ):
                variant = " ".join(variant.split())
                if variant and variant not in out:
                    out.append(variant)

        for (nid, _), text in sorted(
            table.items(),
            key=lambda kv: (kv[0][0], 0 if kv[0][1] == 0x0409 else (1 if kv[0][1] == 0x0412 else 2), kv[0][1]),
        ):
            if nid == 4:
                add(text)
        for fam_id, sty_id in ((1, 2), (16, 17)):
            for (nid, lang), family in sorted(
                table.items(),
                key=lambda kv: (kv[0][0], 0 if kv[0][1] == 0x0409 else (1 if kv[0][1] == 0x0412 else 2), kv[0][1]),
            ):
                if nid != fam_id:
                    continue
                style = table.get((sty_id, lang)) or table.get((sty_id, 0x409)) or table.get((sty_id, 0))
                if style:
                    add(f"{family} {style}")
                if not style or style.lower() in (
                    "regular",
                    "normal",
                    "medium",
                    "book",
                    "bold",
                    "b",
                    "italic",
                    "bold italic",
                    "oblique",
                    "bold oblique",
                ):
                    add(family)
        return out

    def _parse_cmap(self):
        if b"cmap" not in self.tables:
            return {}
        off, _ = self.tables[b"cmap"]
        _, num_sub = struct.unpack_from(">HH", self.data, off)
        best = None
        best_rank = -1
        for i in range(num_sub):
            pid, eid, sub_off = struct.unpack_from(">HHI", self.data, off + 4 + i * 8)
            sub_pos = off + sub_off
            fmt_id = struct.unpack_from(">H", self.data, sub_pos)[0]
            rank = -1
            if fmt_id == 12 and (pid, eid) in ((3, 10), (0, 4), (0, 3)):
                rank = 4
            elif fmt_id == 4 and (pid, eid) in ((3, 1), (0, 3), (0, 1)):
                rank = 3
            elif fmt_id == 12:
                rank = 2
            elif fmt_id == 4 and pid == 3 and eid == 0:
                rank = 1
            if rank > best_rank:
                best_rank = rank
                best = (fmt_id, sub_pos)
        if best is None:
            return {}
        fmt_id, sub_pos = best
        cmap = {}
        if fmt_id == 12:
            n_groups = struct.unpack_from(">I", self.data, sub_pos + 12)[0]
            p = sub_pos + 16
            for _ in range(n_groups):
                start, end, gid = struct.unpack_from(">III", self.data, p)
                p += 12
                if end - start > 65536:
                    end = start + 65536
                for cp in range(start, end + 1):
                    cmap[cp] = gid + (cp - start)
        elif fmt_id == 4:
            seg_x2 = struct.unpack_from(">H", self.data, sub_pos + 6)[0]
            seg_cnt = seg_x2 // 2
            ends_off = sub_pos + 14
            starts_off = ends_off + seg_x2 + 2
            deltas_off = starts_off + seg_x2
            ranges_off = deltas_off + seg_x2
            for i in range(seg_cnt):
                end = struct.unpack_from(">H", self.data, ends_off + i * 2)[0]
                start = struct.unpack_from(">H", self.data, starts_off + i * 2)[0]
                delta = struct.unpack_from(">h", self.data, deltas_off + i * 2)[0]
                ro = struct.unpack_from(">H", self.data, ranges_off + i * 2)[0]
                if start == 0xFFFF and end == 0xFFFF:
                    break
                for cp in range(start, end + 1):
                    if ro == 0:
                        gid = (cp + delta) & 0xFFFF
                    else:
                        addr = ranges_off + i * 2 + ro + (cp - start) * 2
                        if addr + 2 > len(self.data):
                            continue
                        g = struct.unpack_from(">H", self.data, addr)[0]
                        gid = (g + delta) & 0xFFFF if g != 0 else 0
                    if gid != 0:
                        cmap[cp] = gid
        return cmap

    def advance(self, ch):
        gid = self.cmap.get(ord(ch))
        if gid is None or not self.advances:
            return None
        adv = self.advances[gid] if gid < len(self.advances) else self.advances[-1]
        return adv / self.upem


def load_sfnt_faces(path):
    with open(path, "rb") as fh:
        data = fh.read()
    if len(data) < 12:
        return []
    if data[:4] == b"ttcf":
        count = struct.unpack_from(">I", data, 8)[0]
        faces = []
        for i in range(count):
            off = struct.unpack_from(">I", data, 12 + i * 4)[0]
            try:
                faces.append(SfntFace(data, off))
            except Exception:
                continue
        return faces
    try:
        return [SfntFace(data, 0)]
    except Exception:
        return []


def parse_hft_widths(path):
    with open(path, "rb") as fh:
        b = fh.read()
    if not b.startswith(b"Han Unified Font File") or len(b) < 0x200:
        return None
    em = struct.unpack_from("<H", b, 0x17A)[0]
    table = struct.unpack_from("<H", b, 0x1AA)[0] | (struct.unpack_from("<H", b, 0x1AC)[0] << 16)
    if em == 0 or table + 10 > len(b):
        return None
    first, end = struct.unpack_from("<HH", b, table + 4)
    if end <= first or end - first > 0x400 or table + 10 + 2 * (end - first) > len(b):
        return None
    widths = {}
    for idx in range(end - first):
        w = struct.unpack_from("<H", b, table + 10 + 2 * idx)[0]
        if w > 0:
            widths[first + idx] = w / em
    return widths


def extract_hft_rows(hftinfo_path):
    folder = os.path.dirname(hftinfo_path)
    files_ci = {fn.lower(): os.path.join(folder, fn) for fn in os.listdir(folder)}
    with open(hftinfo_path, "rb") as fh:
        raw = fh.read()
    if raw.startswith(b"\xff\xfe"):
        raw = raw[2:]
    text = raw.decode("utf-16-le", errors="ignore")
    in_latin = False
    rows = []
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("["):
            in_latin = line == "[Font Definition - Latin]"
            continue
        if not in_latin or "=" not in line:
            continue
        kname, val = line.split("=", 1)
        fields = [f.strip() for f in val.split(",")]
        if len(fields) < 4 or not fields[0]:
            continue
        names = [kname.strip()]
        if len(fields) > 6 and fields[6] and fields[6] not in names:
            names.append(fields[6])
        for slot_idx, weight, italic in ((0, 400, False), (1, 700, False), (2, 400, True), (3, 700, True)):
            fname = fields[slot_idx]
            if not fname:
                continue
            fpath = files_ci.get(fname.lower())
            if not fpath:
                continue
            widths = parse_hft_widths(fpath)
            if not widths:
                continue
            latin = [
                fmt(round_em(widths[ord(ch)])) if ord(ch) in widths else ""
                for ch in LATIN
            ]
            if not any(latin):
                continue
            suffix = (" Bold" if weight == 700 else "") + (" Italic" if italic else "")
            aliases = [f"{n}{suffix}" for n in names] + names if suffix else list(names)
            weight_str = f"{weight}i" if italic else str(weight)
            rows.append([
                "|".join(dict.fromkeys(aliases)),
                family_class(aliases),
                weight_str,
                "",
                "",
                "",
                ",".join(latin),
                "0.85,0.15,0.5",
                "",
            ])
    return rows


def mean_of(face, sample):
    vals = [w for w in (face.advance(ch) for ch in sample) if w is not None]
    return round_em(statistics.mean(vals)) if vals else None


def hangul_buckets(face):
    buckets = [[] for _ in range(42)]
    all_vals = []
    for cp in range(0xAC00, 0xD7A4):
        w = face.advance(chr(cp))
        if w is None:
            continue
        s = cp - 0xAC00
        jung = (s % 588) // 28
        has_jong = 1 if (s % 28) != 0 else 0
        buckets[jung * 2 + has_jong].append(w)
        all_vals.append(w)
    if not all_vals or (max(all_vals) - min(all_vals)) <= 0.005:
        return ""
    return ",".join(
        fmt(round_em(statistics.mean(b))) if b else ""
        for b in buckets
    )


def row_from_sfnt(face):
    if not face.all_names:
        return None
    hangul = mean_of(face, HANGUL)
    latin_vals = [face.advance(ch) for ch in LATIN]
    has_latin = any(v is not None for v in latin_vals)
    if hangul is None and not has_latin:
        return None
    hanja = mean_of(face, HANJA)
    symbols = [
        fmt(round_em(w)) if (w := face.advance(ch)) is not None else ""
        for ch in SYMBOL
    ]
    while symbols and symbols[-1] == "":
        symbols.pop()
    latin = [fmt(round_em(v)) if v is not None else "" for v in latin_vals]
    vertical = ",".join(
        fmt(round_em(v / face.upem)) for v in (face.ascent, face.descent, face.x_height)
    )
    buckets = hangul_buckets(face) if hangul is not None else ""
    weight_str = f"{face.weight}i" if face.italic else str(face.weight)
    return [
        "|".join(face.all_names),
        family_class(face.all_names),
        weight_str,
        fmt(hangul),
        fmt(hanja),
        ",".join(symbols),
        ",".join(latin),
        vertical,
        buckets,
    ]


def norm_name(s):
    return "".join(s.lower().split())


def row_key(row):
    first = norm_name(row[0].split("|")[0])
    return (first, row[2])


def insert_row(by_key, base_keys, row):
    k = row_key(row)
    aliases = {norm_name(a) for a in row[0].split("|") if a.strip()}
    for old_k in list(base_keys):
        if old_k[1] != row[2]:
            continue
        old_row = by_key.get(old_k)
        if old_row is None:
            continue
        old_first = norm_name(old_row[0].split("|")[0])
        old_aliases = {norm_name(a) for a in old_row[0].split("|") if a.strip()}
        if old_first in aliases or k[0] in old_aliases:
            del by_key[old_k]
            base_keys.discard(old_k)
    by_key[k] = row
    base_keys.discard(k)


def load_tsv(path):
    rows = []
    with open(path, "r", encoding="utf-8") as fh:
        for line in fh:
            line = line.rstrip("\r\n")
            if not line or line.startswith("# ") or line == "#":
                continue
            fields = line.split("\t")
            while len(fields) < 9:
                fields.append("")
            rows.append(fields[:9])
    return rows


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", action="append", default=[])
    ap.add_argument("--merge", action="append", default=[])
    ap.add_argument("dirs", nargs="*")
    args = ap.parse_args()

    by_key = {}
    base_keys = set()
    for base_path in args.base:
        for row in load_tsv(base_path):
            k = row_key(row)
            by_key[k] = row
            base_keys.add(k)

    for root in args.dirs:
        if os.path.isfile(root):
            paths = [root]
        else:
            paths = []
            for folder, _, files in os.walk(root):
                for file in sorted(files):
                    paths.append(os.path.join(folder, file))
        for path in paths:
            lower = os.path.basename(path).lower()
            if lower == "hftinfo.dat":
                for row in extract_hft_rows(path):
                    insert_row(by_key, base_keys, row)
                continue
            if not lower.endswith((".ttf", ".otf", ".ttc", ".otc")):
                continue
            try:
                faces = load_sfnt_faces(path)
            except Exception:
                continue
            for face in faces:
                if b"fvar" in face.tables and face.weight != 400:
                    continue
                row = row_from_sfnt(face)
                if row is not None:
                    insert_row(by_key, base_keys, row)

    for merge_path in args.merge:
        for row in load_tsv(merge_path):
            insert_row(by_key, base_keys, row)

    print("# 또렷 글꼴 폭 표. tools/font-profile.py로 잰 값(1/10000em, 한글·한자·기호·라틴·세로·가변한글).")
    print("# 이름들\t계열\t굵기\t한글\t한자\t기호\t라틴 U+0020~U+007E\t위,아래,x높이\t가변한글")
    for key in sorted(by_key):
        row = by_key[key]
        if not row[8]:
            print("\t".join(row[:8]))
        else:
            print("\t".join(row))


if __name__ == "__main__":
    main()
