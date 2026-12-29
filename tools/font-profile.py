#!/usr/bin/env python3
"""설치된 글꼴의 글자 폭을 재서 또렷 폭 표(ttoryeot-layout/data/font-profiles.tsv)를 만든다.

쓰기: python3 -I tools/font-profile.py <글꼴 폴더>... > font-profiles.tsv   (fontTools 필요)

글꼴 파일의 표를 옮기지 않는다. 글자마다 폭을 재서 1/200em으로 반올림하고, 한글·한자·기호는 표본의
평균 하나로 줄인 값만 남긴다. 글꼴 파일과 윤곽은 어디에도 남기지 않는다.

열: 이름들(|로 구분)  계열  굵기  한글  한자  기호  라틴(U+0020~U+007E 95개, 쉼표)  위·아래·x높이(em)
"""
import os
import statistics
import sys

from fontTools.ttLib import TTCollection, TTFont

STEP = 200
HANGUL = "가각간갈감갑강개객거건걸검것게겨격견결경계고곡곤골공과관광괴교구국군굴궁권귀규균그극근글금급기긴길김까꼭나낙난날남납낭내냉너널네녀년념노녹논놀농뇌누눈뉴느는늘능니다단달담답당대댁더덕던데도독돈돌동두둑둔뒤드득들등디따땅때또뚜뜻라락란람랑래랭량러럭런레려력련렬령례로록론롱뢰료루류륙률르륵른름릉리린림립마막만말망매맥맨머먹멀메며면멸명모목몰몸못몽묘무묵문물미민밀바박반발방배백버번벌범법벽변별병보복본봉부북분불붕비빈빙빛사삭산살삼상새색생서석선설섬성세소속손솔송쇄수숙순술숭쉬스슬습승시식신실심십싸쌍쓰씨아악안알암압앙애액야약양어억언얼엄업에여역연열염엽영예오옥온올옹와완왕외요욕용우욱운울웅원월위유육윤율은을음읍응의이익인일임입자작잔잠장재쟁저적전절점접정제조족존졸종좌죄주죽준중즉증지직진질집징차착찬찰참창채책처척천철첨청체초촉촌총최추축춘출충취측층치칙친칠침칭쾌타탁탄탈탐탑탕태택터토통퇴투특파판팔패편평폐포폭표품풍피필하학한할함합항해핵행향허헌험혁현혈협형혜호혹혼홍화확환활황회획효후훈훼휘휴흉흑흔흡흥희히"
HANJA = "一二三四五六七八九十百千萬人大小中上下山川水火木金土日月年時分學校生先國家民主自由正心手足口目耳見言語文字書讀寫"
SYMBOL = "·「」『』〈〉《》【】※○●□■△▲◇◆☆★→←↑↓…‘’“”、。，．：；！？（）～−–—•◦▶▷◀◁▪▫ㆍ①②③④⑤⑥⑦⑧⑨⑩"
LATIN = [chr(c) for c in range(0x20, 0x7F)]

SERIF_WORDS = ("명조", "바탕", "batang", "myeongjo", "myungjo", "serif", "신명", "견명")
HEAD_WORDS = ("헤드라인", "headline", "견고딕", "gtr", "강b", "black", "heavy")
HAND_WORDS = ("새음", "손글씨", "울릉도", "wul", "pen", "펜", "현옥샘", "brush")


def names(font):
    """문서가 적을 만한 이름들: 전체 이름, 계열+굵기 이름, 보통 굵기면 계열 이름. "OTF"·"TTF" 꼬리는 뺀 이름도 넣는다."""
    table = {}
    for record in font["name"].names:
        if record.nameID in (1, 2, 4, 16, 17) and record.platformID in (1, 3):
            try:
                text = record.toUnicode().strip()
            except UnicodeDecodeError:
                continue
            table.setdefault((record.nameID, record.langID), text)
    out = []

    def add(text):
        for variant in (text, text.replace(" OTF", "").replace(" TTF", "").replace("OTF", "").replace("TTF", "")):
            variant = " ".join(variant.split())
            if variant and variant not in out:
                out.append(variant)

    for (name_id, lang), text in table.items():
        if name_id == 4:
            add(text)
    for family_id, style_id in ((1, 2), (16, 17)):
        for (name_id, lang), family in table.items():
            if name_id != family_id:
                continue
            style = table.get((style_id, lang)) or table.get((style_id, 0x409)) or table.get((style_id, 0))
            if style:
                add(f"{family} {style}")
            if not style or style.lower() in ("regular", "normal", "medium", "book"):
                add(family)
    return out


def family_class(all_names):
    joined = " ".join(all_names).lower()
    if any(word in joined for word in HAND_WORDS):
        return "hand"
    if any(word in joined for word in HEAD_WORDS):
        return "head"
    if any(word in joined for word in SERIF_WORDS):
        return "serif"
    return "sans"


def width(font, cmap, ch):
    glyph = cmap.get(ord(ch))
    if glyph is None:
        return None
    return font["hmtx"][glyph][0] / font["head"].unitsPerEm


def mean(font, cmap, sample):
    values = [w for w in (width(font, cmap, ch) for ch in sample) if w is not None]
    return round(statistics.mean(values) * STEP) / STEP if values else None


def fmt(value):
    return "" if value is None else f"{value:.3f}".rstrip("0").rstrip(".")


def faces(path):
    lower = path.lower()
    if lower.endswith((".ttc", ".otc")):
        return TTCollection(path, lazy=True).fonts
    if lower.endswith((".ttf", ".otf")):
        return [TTFont(path, lazy=True)]
    return []


def main(dirs):
    seen = set()
    rows = []
    for root in dirs:
        for folder, _, files in os.walk(root):
            for file in sorted(files):
                try:
                    fonts = faces(os.path.join(folder, file))
                except Exception:
                    continue
                for font in fonts:
                    try:
                        cmap = font.getBestCmap() or {}
                        all_names = names(font)
                    except Exception:
                        continue
                    hangul = mean(font, cmap, HANGUL)
                    if hangul is None or not all_names:
                        continue
                    key = all_names[0]
                    if key in seen:
                        continue
                    seen.add(key)
                    weight = font["OS/2"].usWeightClass if "OS/2" in font else 400
                    latin = [width(font, cmap, ch) for ch in LATIN]
                    latin = [None if w is None else round(w * STEP) / STEP for w in latin]
                    upem = font["head"].unitsPerEm
                    os2 = font["OS/2"] if "OS/2" in font else None
                    if os2 is not None and os2.fsSelection & (1 << 7):
                        ascent, descent = os2.sTypoAscender, -os2.sTypoDescender
                    else:
                        ascent, descent = font["hhea"].ascent, -font["hhea"].descent
                    x_height = getattr(os2, "sxHeight", 0) or upem / 2
                    vertical = ",".join(fmt(round(v / upem * STEP) / STEP) for v in (ascent, descent, x_height))
                    rows.append([
                        "|".join(all_names), family_class(all_names), str(weight), fmt(hangul),
                        fmt(mean(font, cmap, HANJA)),
                        ",".join(fmt(None if w is None else round(w * STEP) / STEP) for w in (width(font, cmap, ch) for ch in SYMBOL)),
                        ",".join(fmt(w) for w in latin), vertical,
                    ])
    print("# 또렷 글꼴 폭 표. tools/font-profile.py로 잰 값(1/200em 반올림, 한글·한자·기호는 표본 평균).")
    print("# 이름들\t계열\t굵기\t한글\t한자\t기호\t라틴 U+0020~U+007E\t위,아래,x높이")
    for row in sorted(rows):
        print("\t".join(row))


if __name__ == "__main__":
    main(sys.argv[1:])
