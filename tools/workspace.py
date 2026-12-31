ENGINE = {
    "hwp-model", "hwp-hwp3", "hwp-hwp5", "hwp-hwpx", "hwp-hwpml",
    "ttoryeot-doc", "ttoryeot-docx", "ttoryeot-rtf", "ttoryeot-hwp-core",
    "ttoryeot-metafile", "ttoryeot-fonts", "ttoryeot-equation", "ttoryeot-layout",
    "ttoryeot", "ttoryeot-raster",
}
SHARED = {"ttoryeot-alloc"}
COMMERCIAL_EDGES = {
    "ttoryeot-extract": set(),
    "ttoryeot-license": set(),
    "ttoryeot-capi": {"ttoryeot-extract"},
    "ttoryeot-server": {"ttoryeot-extract", "ttoryeot-license"},
    "ttoryeot-license-issuer": {"ttoryeot-license"},
}
COMMERCIAL = set(COMMERCIAL_EDGES)
COMMERCIAL_LIBS = {"ttoryeot-extract", "ttoryeot-license"}
PRIVATE_APPS = {"ttoryeot-desktop", "ttoryeot-desktop-core", "ttoryeot-toss"}
PRIVATE_PATHS = [
    *sorted(COMMERCIAL), "ttoryeot-desktop", "ttoryeot-toss", "sdk", "demo",
    "tools/sdk-e2e.sh", "tools/public-bench.py", "tools/docker-airgap-pack.sh",
    "docs/commercial-quickstart.md", "docs/accuracy-linux.md", "docs/performance-linux.md",
]


if __name__ == "__main__":
    print("\n".join(PRIVATE_PATHS))
