import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import ttl_keeper as k  # noqa: E402
import ttl_monitor as m  # noqa: E402

CID = "CDDQK74SMH4RB4HYLHM6BYZPTAMDMRISHW5Q274KADVZVFD57K43O6KV"
WASM = "83fa464a26a7827a4b2a2b8d23f5a28d8c62a0536c0f373f42c76631ade2396b"

# Known-good fixtures generated with the official stellar-sdk (py) XDR encoder.
FIXTURES = {
    "instance": "AAAABgAAAAHHBX+SYfkQ8PhZ2eDjL5gYNkUSPbsNf4oA65qUffq5twAAABQAAAAB",
    "code": "AAAAB4P6Rkomp4J6SyorjSP1oo2MYqBTbA83P0LHZjGt4jlr",
    "TemplateList": "AAAABgAAAAHHBX+SYfkQ8PhZ2eDjL5gYNkUSPbsNf4oA65qUffq5twAAABAAAAABAAAAAQAAAA8AAAAMVGVtcGxhdGVMaXN0AAAAAQ==",
    "Template(3)": "AAAABgAAAAHHBX+SYfkQ8PhZ2eDjL5gYNkUSPbsNf4oA65qUffq5twAAABAAAAABAAAAAgAAAA8AAAAIVGVtcGxhdGUAAAADAAAAAwAAAAE=",
}
DEPLOYMENT = {
    "contract_id": CID,
    "wasm_hash": WASM,
    "rpc_url": "http://rpc.invalid",
    "network_passphrase": "Test SDF Network ; September 2015",
    "templates": [{"template_id": 3}],
}


class KeyEncoding(unittest.TestCase):
    def test_contract_id(self):
        self.assertEqual(m.decode_contract_id(CID).hex(), "c7057f9261f910f0f859d9e0e32f98183645123dbb0d7f8a00eb9a947dfab9b7")

    def test_ledger_keys_match_fixtures(self):
        keys = {label: key for label, key, _ in m.build_targets(DEPLOYMENT)}
        self.assertEqual(keys, FIXTURES)

    def test_template_list_scval(self):
        self.assertEqual(m.b64(m.datakey_template_list()), "AAAAEAAAAAEAAAABAAAADwAAAAxUZW1wbGF0ZUxpc3Q=")


class ThresholdLogic(unittest.TestCase):
    def run_main(self, threshold, live_days, missing=()):
        latest = 1000
        rpc = lambda url, keys: {  # noqa: E731
            "latestLedger": latest,
            "entries": [
                {"key": k, "liveUntilLedgerSeq": latest + int(live_days * m.LEDGERS_PER_DAY)}
                for label, k in zip(FIXTURES, keys)
                if label not in missing
            ],
        }
        calls = []
        os.environ.pop("GITHUB_STEP_SUMMARY", None)
        rc = m.main(
            ["--deployment", self.path, "--threshold-days", str(threshold), "--extend-days", "90", "--source", "ops"],
            rpc=rpc,
            run=lambda cmd, check: calls.append(cmd),
        )
        return rc, calls

    def setUp(self):
        import json
        import tempfile

        fd, self.path = tempfile.mkstemp(suffix=".json")
        with os.fdopen(fd, "w") as f:
            json.dump(DEPLOYMENT, f)

    def tearDown(self):
        os.unlink(self.path)

    def test_no_extension_above_threshold(self):
        rc, calls = self.run_main(threshold=10, live_days=20)
        self.assertEqual((rc, calls), (0, []))

    def test_extends_all_when_threshold_high(self):
        rc, calls = self.run_main(threshold=10000, live_days=20)
        self.assertEqual(rc, 0)
        self.assertEqual(len(calls), 4)
        self.assertIn("--wasm-hash", calls[1])
        self.assertIn(str(90 * m.LEDGERS_PER_DAY), calls[0])
        self.assertEqual(calls[2][calls[2].index("--key-xdr") + 1], "AAAAEAAAAAEAAAABAAAADwAAAAxUZW1wbGF0ZUxpc3Q=")

    def test_missing_entry_fails_without_extending_it(self):
        rc, calls = self.run_main(threshold=10, live_days=20, missing=("TemplateList",))
        self.assertEqual((rc, calls), (1, []))


OWNER_A = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF"
OWNER_B = "GBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBXQ"
OWNER_C = "GCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC4J"


class KeeperDiscovery(unittest.TestCase):
    """Owner discovery, batching, dry-run and cost reporting with mocked RPC."""

    def setUp(self):
        fd, self.path = tempfile.mkstemp(suffix=".json")
        with os.fdopen(fd, "w") as f:
            json.dump(DEPLOYMENT, f)
        self.latest = 5000
        self.owners = [
            {"owner": OWNER_A, "live_until": self.latest + 5 * k.LEDGERS_PER_DAY},
            {"owner": OWNER_B, "live_until": self.latest + 40 * k.LEDGERS_PER_DAY},
            {"owner": OWNER_C, "live_until": self.latest + 3 * k.LEDGERS_PER_DAY},
        ]
        self.rpc_calls = []
        self.invocations = []

    def tearDown(self):
        os.unlink(self.path)

    def rpc(self, url, keys):
        self.rpc_calls.append(keys)
        return {"latestLedger": self.latest, "entries": []}

    def run_keeper(self, *extra):
        os.environ.pop("GITHUB_STEP_SUMMARY", None)
        return k.main(
            [
                "--deployment",
                self.path,
                "--threshold-days",
                "10",
                "--extend-days",
                "90",
                "--source",
                "ops",
                "--owners-json",
                self.path + ".owners",
                *extra,
            ],
            rpc=self.rpc,
            run=lambda cmd, check: self.invocations.append(cmd),
            fetch_owners=lambda: self.owners,
        )

    def test_discovers_only_owners_below_threshold(self):
        found = k.select_due_owners(self.owners, self.latest, threshold_days=10)
        self.assertEqual([o["owner"] for o in found], [OWNER_A, OWNER_C])

    def test_batches_owners_and_reports_count(self):
        rc = self.run_keeper("--batch-size", "1")
        self.assertEqual(rc, 0)
        # One invocation per due owner, each extending a single address.
        self.assertEqual(len(self.invocations), 2)
        for cmd in self.invocations:
            self.assertIn("extend_owners_ttl", cmd)
            self.assertIn(str(90 * k.LEDGERS_PER_DAY), cmd)

    def test_dry_run_does_not_invoke_contract(self):
        rc = self.run_keeper("--dry-run")
        self.assertEqual(rc, 0)
        self.assertEqual(self.invocations, [])

    def test_cost_report_lists_owners_and_total(self):
        report = k.build_report(
            [o for o in self.owners if o["owner"] in (OWNER_A, OWNER_C)],
            extend_days=90,
            fee_per_extension=100,
        )
        self.assertEqual(report["count"], 2)
        self.assertEqual(report["total_fee"], 200)
        self.assertEqual({r["owner"] for r in report["owners"]}, {OWNER_A, OWNER_C})

    def test_budget_cap_blocks_extension(self):
        rc = self.run_keeper("--max-fee", "50")
        self.assertEqual(rc, 2)
        self.assertEqual(self.invocations, [])


if __name__ == "__main__":
    unittest.main()
