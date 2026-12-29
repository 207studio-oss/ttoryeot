#!/usr/bin/env python3
"""앱(데스크톱·앱인토스)에 함께 싣는 대체 글꼴을 만든다. 저장소에는 글꼴 파일을 넣지 않는다.

쓰기: python3 -I tools/bundle-fonts.py <출력 폴더>      (fontTools 4.60.1 필요, 내려받기 필요)

- 고정한 판을 받아 sha256을 확인한다.
- 한글 11,172자 + KS X 1001 + 한글 자모 + 라틴(U+0020~U+00FF)만 남기는 부분 집합을 만든다.
- 부분 집합은 OFL의 수정본이다. 예약 글꼴 이름(RFN)이 있는 나눔손글씨 펜은 "Ttoryeot Hand"(또렷 손글씨)로
  이름을 바꾼다. Noto Sans KR의 RFN은 "Source"뿐이라 이름을 그대로 둔다(앱인토스 묶음의 정규 굵기와 같은 방식).
- 저작권 고지와 OFL 전문을 함께 둔다.
"""
import hashlib
import os
from pathlib import Path
import sys
import tempfile
import urllib.request

from fontTools import subset
from fontTools.ttLib import TTFont

NANUM_COMMIT = "f3b0b9a42e276e9c4d4eff27d77e7ccadc9fa973"
SOURCES = {
    "NotoSansKR-Regular.otf": (
        "https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/Sans/SubsetOTF/KR/NotoSansKR-Regular.otf",
        "69975a0ac8472717870aefeab0a4d52739308d90856b9955313b2ad5e0148d68",
    ),
    "NotoSansKR-Bold.otf": (
        "https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/Sans/SubsetOTF/KR/NotoSansKR-Bold.otf",
        "5a6ceb287ed2fc6cfc6213144ebea68cbd94b20fc9eb873d8486493bf02d9bda",
    ),
    "NanumPenScript-Regular.ttf": (
        f"https://raw.githubusercontent.com/google/fonts/{NANUM_COMMIT}/ofl/nanumpenscript/NanumPenScript-Regular.ttf",
        "6f0d1ab29c7894010dc88831fb7a0a51edb79136e450344183de5b1a8b52bd43",
    ),
    "OFL-NanumPen.txt": (
        f"https://raw.githubusercontent.com/google/fonts/{NANUM_COMMIT}/ofl/nanumpenscript/OFL.txt",
        "eeacf16032901d0ed0456876ec77b8f0fda6b3fecec7d972f8543eb602e6c30f",
    ),
    "OFL-Noto.txt": (
        "https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/LICENSE",
        "6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2",
    ),
}

HAND_FAMILY = "Ttoryeot Hand"
HAND_FAMILY_KO = "또렷 손글씨"
HAND_POSTSCRIPT = "TtoryeotHand-Regular"


def unicodes():
    codes = set(range(0x20, 0x100)) | set(range(0xAC00, 0xD7A4)) | set(range(0x1100, 0x1200)) | set(range(0x3130, 0x3190))
    for first in range(0xA1, 0xFF):
        for second in range(0xA1, 0xFF):
            try:
                codes.add(ord(bytes([first, second]).decode("euc-kr")))
            except UnicodeDecodeError:
                pass
    return sorted(codes)


def fetch(name, folder):
    url, expected = SOURCES[name]
    path = os.path.join(folder, name)
    with urllib.request.urlopen(url) as response:
        data = response.read()
    actual = hashlib.sha256(data).hexdigest()
    if actual != expected:
        sys.exit(f"{name}: sha256 {actual} != {expected}")
    with open(path, "wb") as file:
        file.write(data)
    return path


def make_subset(source, target, rename=None):
    # 같은 입력이면 같은 바이트가 나오도록 저장 시각을 다시 쓰지 않는다.
    font = TTFont(source, recalcTimestamp=False)
    options = subset.Options()
    options.layout_features = ["*"]
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.notdef_outline = True
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=unicodes())
    subsetter.subset(font)
    if rename:
        family, family_ko, postscript = rename
        names = font["name"]
        for record in list(names.names):
            if record.nameID in (1, 3, 4, 6, 16, 17, 18, 21, 22):
                names.removeNames(nameID=record.nameID)
        for lang, value in ((0x409, family), (0x412, family_ko)):
            names.setName(value, 1, 3, 1, lang)
            names.setName(value, 4, 3, 1, lang)
        names.setName("Regular", 2, 3, 1, 0x409)
        names.setName(f"{postscript};207studio subset", 3, 3, 1, 0x409)
        names.setName(postscript, 6, 3, 1, 0x409)
        copyright = names.getDebugName(0) or ""
        names.setName(f"{copyright} Modified by 207studio: subset and renamed for the Ttoryeot viewer.", 0, 3, 1, 0x409)
        if "CFF " in font:
            font["CFF "].cff.fontNames = [postscript]
    font.save(target)


def make_regular_subset(source, target):
    # Keep the exact subset used by the web app so both bundles share one artifact.
    charset = Path(__file__).resolve().parents[1] / "ttoryeot-toss/web/scripts/NotoSansKR-subset-unicodes.txt"
    subset.main([source, f"--unicodes-file={charset}", "--layout-features=*", f"--output-file={target}"])
    with open(target, "rb") as file:
        digest = hashlib.sha256(file.read()).hexdigest()
    if digest != "b692d235235aa0e8031aa5c1318211d5f42d08d30c8c3cb7385685f644567b2f":
        sys.exit("NotoSansKR-Regular-subset.otf: expected fontTools 4.60.1 output")


def main(out):
    os.makedirs(out, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        regular = fetch("NotoSansKR-Regular.otf", work)
        make_regular_subset(regular, os.path.join(out, "NotoSansKR-Regular-subset.otf"))
        bold = fetch("NotoSansKR-Bold.otf", work)
        hand = fetch("NanumPenScript-Regular.ttf", work)
        make_subset(bold, os.path.join(out, "NotoSansKR-Bold-subset.otf"))
        make_subset(hand, os.path.join(out, "TtoryeotHand-Regular.ttf"), (HAND_FAMILY, HAND_FAMILY_KO, HAND_POSTSCRIPT))
        for licence in ("OFL-NanumPen.txt", "OFL-Noto.txt"):
            with open(fetch(licence, work), "rb") as src, open(os.path.join(out, licence), "wb") as dst:
                dst.write(src.read())
    for name in sorted(os.listdir(out)):
        with open(os.path.join(out, name), "rb") as file:
            print(hashlib.sha256(file.read()).hexdigest(), name)


if __name__ == "__main__":
    main(sys.argv[1])
