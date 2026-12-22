import json
from scripts.snapshot_diff import load

def test_load_ignores_volatile_fields(tmp_path):
    path = tmp_path / "snapshot.json"
    path.write_text(json.dumps({"ledger_sequence": 9, "auth": {"signer": "A"}}))
    assert load(path) == {"auth": {"signer": "A"}}
