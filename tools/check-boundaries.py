#!/usr/bin/env python3
"""엔진과 플랫폼 모듈의 경계를 검사한다. 규칙은 ARCHITECTURE.md의 모듈 경계 절에 있다."""

import json
import re
import shutil
import subprocess
import sys
from graphlib import CycleError, TopologicalSorter
from pathlib import Path

from workspace import COMMERCIAL, COMMERCIAL_EDGES, COMMERCIAL_LIBS, ENGINE, PRIVATE_APPS, SHARED

OSS_LICENSES = {"AGPL-3.0-only", "MIT OR Apache-2.0"}
REFERENCE_SUFFIXES = {".rs", ".toml", ".sh", ".h", ".modulemap", ".swift"}
REFERENCE = re.compile(
    "|".join([*(n.replace("-", "[-_]") for n in sorted(COMMERCIAL)), r"ttoryeot_v1\.h"])
)

FORBIDDEN_ENGINE_DEPS = {
    "libc", "windows", "windows-sys", "winapi", "objc", "objc2", "cocoa",
    "core-foundation", "core-text", "jni", "ndk", "nix", "rustix",
}
CFG = re.compile(r"\b(cfg_attr|cfg!?)\s*[\[(]")
SOURCE_BANS = [
    (re.compile(p), why)
    for p, why in [
        (r'extern\s+"', "C ABI"),
        (r"no_mangle", "내보내는 심볼"),
        (r"export_name", "내보내는 심볼"),
        (r"#\[\s*link\b", "네이티브 링크"),
        (r"global_allocator", "전역 할당자"),
        (r"std::os::", "운영체제 전용 API"),
        (r"std::process::(exit|Command)", "프로세스 제어"),
        (r"(std::)?env::var", "환경 변수"),
        (r"/System/Library|/usr/share|/Library/Fonts|WINDIR|C:\\\\Windows", "운영체제 경로"),
    ]
]


def cfg_arguments(text, start):
    """`cfg(`의 여는 괄호 위치에서 짝이 맞는 닫는 괄호까지의 내용을 돌려준다."""
    depth = 0
    for i in range(start, len(text)):
        if text[i] in "([":
            depth += 1
        elif text[i] in ")]":
            depth -= 1
            if depth == 0:
                return text[start + 1 : i]
    return text[start + 1 :]


def strip_comments(line):
    return "" if line.lstrip().startswith("//") else line


def scan_engine_sources(package, root, errors):
    manifest_dir = Path(package["manifest_path"]).parent
    for sub in ("src", "tests", "examples", "benches"):
        for path in sorted((manifest_dir / sub).rglob("*.rs")):
            text = "\n".join(strip_comments(l) for l in path.read_text().splitlines())
            where = path.relative_to(root)
            for match in CFG.finditer(text):
                argument = cfg_arguments(text, match.end() - 1).strip()
                allowed = argument == "test" or (
                    match.group(1) == "cfg_attr" and argument.split(",")[0].strip() == "test"
                )
                if not allowed:
                    line = text.count("\n", 0, match.start()) + 1
                    errors.append(f"{where}:{line}: 엔진은 cfg(test)만 쓴다. 찾은 것은 {match.group(0)}{argument})")
            if sub != "src":
                continue
            for number, line in enumerate(text.splitlines(), 1):
                for pattern, why in SOURCE_BANS:
                    if pattern.search(line):
                        errors.append(f"{where}:{number}: 엔진에 {why}를 두지 않는다. {line.strip()}")
    lib = manifest_dir / "src/lib.rs"
    if not lib.is_file() or "#![forbid(unsafe_code)]" not in lib.read_text():
        errors.append(f"{lib.relative_to(root)}: 엔진은 #![forbid(unsafe_code)]를 선언한다")


def check_engine(package, root, errors):
    name = package["name"]
    for dep in package["dependencies"]:
        dep_name = dep["name"]
        path = dep.get("path")
        if not path:
            continue
        if dep_name in ENGINE | COMMERCIAL:
            continue
        if Path(path).resolve().is_relative_to(root / "vendor"):
            continue
        errors.append(f"{name}: 엔진은 플랫폼 모듈에 의존하지 않는다. {dep_name}")
    check_pure(package, root, errors)


def check_pure(package, root, errors):
    name = package["name"]
    for dep in package["dependencies"]:
        dep_name = dep["name"]
        if dep["target"]:
            errors.append(f"{name}: 대상별 의존을 두지 않는다. {dep_name} ({dep['target']})")
        if dep_name in FORBIDDEN_ENGINE_DEPS:
            errors.append(f"{name}: 플랫폼 크레이트에 직접 의존하지 않는다. {dep_name}")
    for target in package["targets"]:
        kinds = set(target["kind"])
        if kinds & {"bin", "custom-build"}:
            errors.append(f"{name}: 엔진에 실행 파일과 빌드 스크립트를 두지 않는다. {target['name']}")
        if kinds & {"staticlib", "cdylib"}:
            errors.append(f"{name}: 엔진은 네이티브 라이브러리를 만들지 않는다. {sorted(kinds)}")
    scan_engine_sources(package, root, errors)


def check_module(package, packages, errors):
    name = package["name"]
    for dep in package["dependencies"]:
        dep_name = dep["name"]
        if dep_name not in packages or dep_name in ENGINE | SHARED | COMMERCIAL:
            continue
        if (
            name == "ttoryeot-desktop"
            and dep_name == "ttoryeot-desktop-core"
            and package["publish"] == packages[dep_name]["publish"] == []
            and dep.get("path") == str(Path(package["manifest_path"]).parent / "core")
        ):
            continue
        errors.append(f"{name}: 플랫폼 모듈끼리 의존하지 않는다. {dep_name}")


def check_shared(package, workspace, errors):
    name = package["name"]
    for dep in package["dependencies"]:
        if dep["name"] in workspace:
            errors.append(f"{name}: 공용 크레이트는 작업공간에 의존하지 않는다. {dep['name']}")


def check_identity(package, errors):
    name = package["name"]
    commercial = Path(package["license_file"] or "").name == "COMMERCIAL-LICENSE.md"
    if name in COMMERCIAL:
        if not commercial or package["license"]:
            errors.append(f"{name}: 상용 크레이트는 license-file만 쓴다")
        if package["publish"] != []:
            errors.append(f"{name}: 상용 크레이트는 publish = false다")
    elif commercial:
        errors.append(f"{name}: 등록되지 않은 상용 크레이트다. COMMERCIAL_EDGES에 올린다")
    elif name in PRIVATE_APPS:
        if package["publish"] != []:
            errors.append(f"{name}: 비공개 앱은 publish = false다")
    elif package["license"] not in OSS_LICENSES:
        errors.append(f"{name}: OSS 라이선스가 아니다. {package['license']}")


def check_community(package, root, errors):
    name = package["name"]
    for dep in package["dependencies"]:
        if dep["name"] in COMMERCIAL:
            errors.append(f"{name}: OSS 크레이트는 상용 크레이트에 의존하지 않는다. {dep['name']}")
    if name in PRIVATE_APPS:
        return
    for path in sorted(Path(package["manifest_path"]).parent.rglob("*")):
        if path.suffix in REFERENCE_SUFFIXES and path.is_file():
            if found := REFERENCE.search(path.read_text(encoding="utf-8")):
                errors.append(f"{path.relative_to(root)}: OSS 파일에 상용 참조를 두지 않는다. {found[0]}")


def check_commercial(package, packages, root, errors):
    name = package["name"]
    library = name in COMMERCIAL_LIBS
    allowed = ENGINE | COMMERCIAL_EDGES[name] | (set() if library else SHARED)
    for dep in package["dependencies"]:
        dep_name = dep["name"]
        if dep_name in allowed:
            continue
        if dep_name in COMMERCIAL:
            errors.append(f"{name}: 상용 모듈 간 무단 의존이다. {dep_name}")
        elif dep_name in packages:
            errors.append(f"{name}: 상용 크레이트는 플랫폼 모듈에 의존하지 않는다. {dep_name}")
    if library:
        check_pure(package, root, errors)


def check_cycles(packages, errors):
    graph = {
        name: {d["name"] for d in packages[name]["dependencies"]} & COMMERCIAL
        for name in COMMERCIAL & set(packages)
    }
    for edges in (graph, COMMERCIAL_EDGES):
        try:
            TopologicalSorter(edges).prepare()
        except CycleError as error:
            errors.append("상용 모듈 순환 의존이다. " + " -> ".join(error.args[1]))


def main():
    root = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parent.parent).resolve()
    cargo = ["hstn", "cargo"] if shutil.which("hstn") else ["cargo"]
    metadata = json.loads(
        subprocess.run(
            [*cargo, "metadata", "--locked", "--no-deps", "--format-version", "1"],
            cwd=root, check=True, capture_output=True, text=True,
        ).stdout
    )
    packages = {p["name"]: p for p in metadata["packages"]}
    workspace = set(packages)
    errors = []
    for name, package in sorted(packages.items()):
        check_identity(package, errors)
        if name in COMMERCIAL:
            check_commercial(package, packages, root, errors)
            continue
        check_community(package, root, errors)
        if name in ENGINE:
            check_engine(package, root, errors)
        elif name in SHARED:
            check_shared(package, workspace, errors)
        else:
            check_module(package, packages, errors)
    check_cycles(packages, errors)
    if REFERENCE.search((root / "Cargo.toml").read_text(encoding="utf-8")):
        errors.append("루트 Cargo.toml에 상용 크레이트를 선언하지 않는다")
    for missing in sorted(ENGINE - workspace):
        errors.append(f"작업공간에 엔진 크레이트가 없다. {missing}")
    for error in errors:
        print(f"경계 위반 {error}", file=sys.stderr)
    if errors:
        return 1
    modules = sorted(workspace - ENGINE - SHARED - COMMERCIAL)
    print(f"경계 정상. 엔진 {sorted(ENGINE)}, 플랫폼 {modules}, 상용 {sorted(workspace & COMMERCIAL)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
