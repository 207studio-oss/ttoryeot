import unittest
from unittest.mock import call, patch

import ci


class Selection(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.crates = ci.workspace()

    def test_uncertain_or_shared_changes_run_every_suite(self):
        for paths in ([], ["Cargo.lock"], ["tools/check-private.sh"], ["unknown/src/lib.rs"],
                      ["ttoryeot-alloc/src/lib.rs"], ["ttoryeot-mcp/Cargo.toml"],
                      ["ttoryeot-desktop/packaging/windows/setup.nsi"],
                      ["ttoryeot-cli/src/main.rs", "hwp-core/tests/fixtures/synthetic.hwpx"]):
            with self.subTest(paths=paths):
                self.assertEqual(ci.affected(self.crates, paths), ci.suites(self.crates))

    def test_reverse_dependencies_include_renamed_and_transitive_edges(self):
        selected = ci.affected(self.crates, ["hwp-hwp5/src/lib.rs"])
        self.assertEqual(selected, {
            "hwp-hwp5", "ttoryeot-hwp-core", "ttoryeot", "ttoryeot-extract",
            "ttoryeot-cli", "ttoryeot-mcp", "ttoryeot-score", "ttoryeot-ffi",
            "ttoryeot-server", "ttoryeot-toss", "ttoryeot-capi",
        } & set(self.crates))

    def test_raster_and_commercial_dependencies(self):
        cases = {
            "ttoryeot-raster": {ci.CLI, ci.MCP, ci.CAPI, ci.SERVER, ci.TOSS},
            "ttoryeot-extract": {ci.CAPI, ci.SERVER},
            "ttoryeot-license": {"ttoryeot-license-issuer", ci.SERVER},
        }
        for crate, consumers in cases.items():
            if crate in self.crates:
                with self.subTest(crate=crate):
                    selected = ci.affected(self.crates, [f"{crate}/src/lib.rs"])
                    self.assertEqual(selected, (consumers | {crate}) & set(self.crates))

    def test_independent_changes_accumulate(self):
        plan = ci.scope(self.crates, ["ttoryeot-mcp/src/main.rs", "ttoryeot-ffi/include/ttoryeot.h"], "macOS")
        self.assertEqual(plan, {
            "CI_PACKAGES": "ttoryeot-ffi ttoryeot-mcp", "CI_IOS": True, "CI_WEB": False, "CI_SDK": False,
        })

    def test_native_pdf_and_web_share_cli(self):
        if ci.TOSS not in self.crates:
            self.skipTest("Toss is absent")
        for path in ("ttoryeot-cli/src/main.rs", "ttoryeot-toss/web/src/main.ts"):
            plan = ci.scope(self.crates, [path], "macOS")
            self.assertTrue(plan["CI_WEB"])
            with patch.object(ci, "cargo") as cargo:
                ci.run("release", set(plan["CI_PACKAGES"].split()), "macOS")
                cargo.assert_called_once_with("build", "--release", "--locked", "-p", "ttoryeot-cli")

    def test_full_platform_coverage(self):
        for platform in ("macOS", "Windows", "Linux"):
            plan = ci.scope(self.crates, [], platform)
            expected = ci.suites(self.crates) - {"ttoryeot-toss"} if platform == "Windows" else ci.suites(self.crates)
            self.assertEqual(set(plan["CI_PACKAGES"].split()), expected)
            self.assertEqual(plan["CI_WEB"], ci.TOSS in self.crates and platform != "Windows")
            self.assertEqual(plan["CI_SDK"], bool(expected & {ci.CAPI, ci.SERVER}) and platform != "Windows")
            self.assertEqual(plan["CI_IOS"], platform == "macOS")

    def test_nextest_preserves_doctests_and_cargo_fallback(self):
        args = ("-p", "ttoryeot-alloc", "--locked")
        for binary, commands in [
            (None, [call("test", *args)]),
            ("cargo-nextest", [call("nextest", "run", *args), call("test", "--doc", *args)]),
        ]:
            with patch.object(ci.shutil, "which", return_value=binary), patch.object(ci, "cargo") as cargo:
                ci.run("test", {"ttoryeot-alloc"}, "macOS")
                self.assertEqual(cargo.call_args_list, commands)


if __name__ == "__main__":
    unittest.main()
