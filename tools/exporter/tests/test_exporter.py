import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

from exporter import collect_metrics, render_metrics


class ExporterTest(unittest.TestCase):
    def test_collects_events_failures_and_ttl(self):
        snapshot = {
            "current_ledger": 10,
            "events": [{"topics": ["claim"]}, {"topics": ["mint"], "fee": 7}, {"topics": ["adm_q"]}],
            "transactions": [{"status": "failed", "error_code": "tx_bad_auth"}],
            "entries": [{"liveUntilLedgerSeq": 20}],
        }
        metrics = collect_metrics(snapshot)
        self.assertEqual(metrics["indexer_claims_total"], 1)
        self.assertEqual(metrics["indexer_ttl_headroom_ledgers"], 10)
        self.assertEqual(metrics["indexer_transaction_failures_total"]["tx_bad_auth"], 1)

    def test_prometheus_labels_are_escaped(self):
        output = render_metrics({"indexer_transaction_failures_total": {'bad"code': 2}})
        self.assertIn('error_code="bad\\"code"', output)


if __name__ == "__main__":
    unittest.main()
