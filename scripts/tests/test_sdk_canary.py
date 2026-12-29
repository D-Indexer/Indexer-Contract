import copy
import json
import os
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import interface_snapshot as snap  # noqa: E402
import sdk_canary as m  # noqa: E402

# Shape of `stellar contract info interface --output json` (CLI 28.1.0).
SPEC = [
    {"function_v0": {"doc": "", "name": "get", "inputs": [{"doc": "", "name": "id", "type": "u32"}], "outputs": ["i128"]}},
    {"udt_union_v0": {"doc": "", "lib": "", "name": "Key", "cases": [
        {"void_v0": {"doc": "", "name": "Admin"}},
        {"tuple_v0": {"doc": "", "name": "Owner", "type": ["address"]}},
    ]}},
    {"event_v0": {"doc": "", "lib": "", "name": "Paid", "prefix_topics": ["paid"], "data_format": "vec",
                  "params": [{"doc": "", "name": "to", "type": "address", "location": "data"}]}},
]


def snapshot(spec=SPEC):
    return snap.normalise(snap.from_spec_entries(spec))


def release(version, digest="sha256:abc", **extra):
    asset = {"name": m.CLI_ASSET.format(version=version), "digest": digest}
    return {"tag_name": f"v{version}", "assets": [asset], **extra}


class SpecEntries(unittest.TestCase):
    def changed(self, mutate):
        spec = copy.deepcopy(SPEC)
        mutate(spec)
        return snap.diff(snapshot(), snapshot(spec))

    def test_identical(self):
        self.assertEqual(self.changed(lambda s: None), [])

    def test_changes_are_seen(self):
        mutations = {
            "return type": lambda s: s[0]["function_v0"].update(outputs=["u128"]),
            "union payload": lambda s: s[1]["udt_union_v0"]["cases"][1]["tuple_v0"].update(type=["u32"]),
            "event topic": lambda s: s[2]["event_v0"].update(prefix_topics=["payment"]),
            "event data format": lambda s: s[2]["event_v0"].update(data_format="map"),
            "event field location": lambda s: s[2]["event_v0"]["params"][0].update(location="topic_list"),
        }
        for name, mutate in mutations.items():
            with self.subTest(name):
                self.assertEqual([kind for kind, _ in self.changed(mutate)], ["breaking"])

    def test_unknown_entry_kind_is_an_error(self):
        with self.assertRaises(ValueError):
            snap.from_spec_entries([{"function_v1": {"name": "x"}}])


class Versions(unittest.TestCase):
    def test_order(self):
        ordered = ["29.0.1", "30.0.0-rc.2", "30.0.0-rc.10", "30.0.0", "30.1.0-rc.1"]
        self.assertEqual(sorted(reversed(ordered), key=m.version_key), ordered)

    def test_latest_sdk_includes_candidates_and_skips_yanked(self):
        index = "\n".join(
            json.dumps({"vers": v, "yanked": y})
            for v, y in [("30.0.0-rc.1", False), ("29.0.1", False), ("30.0.0", True)]
        )
        self.assertEqual(m.latest_sdk(index), "30.0.0-rc.1")

    def test_pick_cli(self):
        releases = [
            release("29.0.0"),
            release("30.0.0-rc.1", digest="sha256:def", prerelease=True),
            release("31.0.0", draft=True),
            release("32.0.0", digest=None),
        ]
        self.assertEqual(m.pick_cli(releases), ("30.0.0-rc.1", "def"))
        self.assertEqual(m.pick_cli(releases, "29.0.0"), ("29.0.0", "abc"))
        for wanted in ("32.0.0", "1.2.3"):
            with self.assertRaises(ValueError):
                m.pick_cli(releases, wanted)

    def test_pin_rewrites_the_real_manifest(self):
        manifest = (pathlib.Path(__file__).parents[2] / "Cargo.toml").read_text()
        text = m.pin_sdk(manifest, "99.0.0-rc.1")
        self.assertIn('soroban-sdk = { version = "=99.0.0-rc.1", features = ["alloc"] }', text)
        self.assertEqual(len(text.splitlines()), len(manifest.splitlines()))
        self.assertIn("soroban-sdk = { workspace = true }", text)

    def test_pin_rejects_bad_input(self):
        with self.assertRaises(ValueError):
            m.pin_sdk('soroban-sdk = { version = "=1.0.0" }', '1.0.0", path = "/x')
        with self.assertRaises(ValueError):
            m.pin_sdk('soroban-sdk = "1.0.0"', "2.0.0")


class Report(unittest.TestCase):
    def side(self, snapshot_=None, **override):
        steps = {**dict.fromkeys(m.STEPS, "pass"), **override}
        return {
            "sdk": "30.0.0", "cli": "stellar 30.0.0", "size": "1000", "steps": steps,
            "logs": {name: f"{name} log" for name in m.STEPS},
            "interface": (snapshot_ or snapshot()) if steps["interface"] == "pass" else None,
        }

    def changed_interface(self):
        spec = copy.deepcopy(SPEC)
        spec[0]["function_v0"]["outputs"] = ["u128"]
        return snapshot(spec)

    def verdict(self, base, head):
        return m.compare(base, head)["verdict"]

    def test_verdicts(self):
        good = self.side()
        no_build = self.side_failed_build()
        self.assertEqual(self.verdict(good, self.side()), m.OK)
        self.assertEqual(self.verdict(good, no_build), m.BROKEN)
        self.assertEqual(self.verdict(good, self.side(self.changed_interface())), m.CHANGED)
        self.assertEqual(self.verdict(no_build, no_build), m.BASELINE)
        self.assertEqual(self.verdict(no_build, good), m.BASELINE)

    def side_failed_build(self):
        side = self.side(build="FAIL")
        side["steps"]["interface"], side["interface"], side["size"] = "not run", None, ""
        return side

    def test_missing_results_mean_setup_failed(self):
        with tempfile.TemporaryDirectory() as tmp:
            missing = m.load(os.path.join(tmp, "absent"))
        self.assertEqual(self.verdict(self.side(), missing), m.BROKEN)
        self.assertIn("produced no results", m.render(self.side(), missing, m.compare(self.side(), missing)))
        self.assertEqual(self.verdict(missing, missing), m.BASELINE)

    def test_killed_run_is_not_green(self):
        with tempfile.TemporaryDirectory() as tmp:
            for name in ("lock", "build"):
                pathlib.Path(tmp, f"{name}.rc").write_text("0\n")
            pathlib.Path(tmp, "test.log").write_text("Compiling...")
            killed = m.load(tmp)
        self.assertEqual(killed["steps"]["test"], "unfinished")
        result = m.compare(self.side(), killed)
        self.assertEqual((result["verdict"], result["regressions"]), (m.BROKEN, ["test", "interface"]))
        self.assertIn("Compiling...", m.render(self.side(), killed, result))

    def test_report_has_size_interface_and_failure(self):
        head = self.side(self.changed_interface(), test="FAIL")
        head["size"] = "1100"
        head["logs"]["test"] = "boom\n```\n@everyone"
        base = self.side()
        text = m.render(base, head, m.compare(base, head))
        self.assertIn("| 1000 | 1100 | +100 (+10.0%) |", text)
        self.assertIn("breaking: function `get`: return type changed", text)
        self.assertIn('+          "type": "u128"', text)
        self.assertIn("````text\nboom\n```\n@everyone\n````", text)

    def test_report_fits_in_an_issue(self):
        head = self.side(**dict.fromkeys(("lock", "build", "test"), "FAIL"))
        head["logs"] = {name: "x" * 100_000 for name in m.STEPS}
        spec = [
            {"function_v0": {"name": f"f{i}", "doc": "", "inputs": [], "outputs": []}} for i in range(5000)
        ]
        head["interface"] = snapshot(spec)
        base = self.side()
        self.assertLess(len(m.render(base, head, m.compare(base, head))), 60_000)


class Issue(unittest.TestCase):
    """Drives sync_issue against an in-memory issue tracker."""

    def setUp(self):
        self.issues, self.calls = [], []

    def gh(self, *args):
        self.calls.append(args[:2])
        value = lambda flag: args[args.index(flag) + 1]  # noqa: E731
        if args[:2] == ("issue", "list"):
            return json.dumps(self.issues)
        if args[:2] == ("issue", "create"):
            self.issues.append({"number": 7, "body": value("--body")})
            return "https://example.invalid/issues/7\n"
        if args[:2] == ("issue", "edit"):
            self.issues[0]["body"] = value("--body")
        if args[:2] == ("issue", "close"):
            self.issues.clear()
        return ""

    def sync(self, verdict, report="report", **kw):
        self.calls.clear()
        side = {"sdk": "30.0.0", "cli": "30.0.0"}
        result = {"verdict": verdict, "regressions": [], "changes": []}
        m.sync_issue(side, side, result, report, run=self.gh, **kw)
        return [call for call in self.calls if call[0] == "issue" and call[1] != "list"]

    def test_lifecycle(self):
        self.assertEqual(self.sync(m.OK), [])
        self.assertEqual(self.sync(m.BROKEN), [("issue", "create")])
        # Same result: refresh the body, do not notify again.
        self.assertEqual(self.sync(m.BROKEN, "newer"), [("issue", "edit")])
        self.assertTrue(self.issues[0]["body"].endswith("newer"))
        self.assertEqual(self.sync(m.CHANGED), [("issue", "edit"), ("issue", "comment")])
        self.assertEqual(self.sync(m.OK, close=False), [])
        self.assertEqual(self.sync(m.OK), [("issue", "comment"), ("issue", "close")])
        self.assertEqual(self.issues, [])


if __name__ == "__main__":
    unittest.main()
