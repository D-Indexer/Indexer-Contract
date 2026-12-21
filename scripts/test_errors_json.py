#!/usr/bin/env python3
"""Tests for scripts/errors_json.py. Run: python3 scripts/test_errors_json.py"""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import errors_json  # noqa: E402

SAMPLE = """
pub enum ContractError {
    /// First thing.
    /// User message: Friendly first.
    First = 1,
    /// Second thing.
    /// User message: Friendly second.
    Second = 2,
}
"""


class ErrorsJsonTest(unittest.TestCase):
    def test_parses_variants(self):
        self.assertEqual(
            errors_json.parse(SAMPLE),
            [
                {"code": 1, "name": "First", "description": "First thing.", "user_message": "Friendly first."},
                {"code": 2, "name": "Second", "description": "Second thing.", "user_message": "Friendly second."},
            ],
        )

    def test_missing_doc_comment_fails(self):
        with self.assertRaises(ValueError):
            errors_json.parse(SAMPLE.replace("    /// Second thing.\n    /// User message: Friendly second.\n", ""))

    def test_missing_user_message_fails(self):
        with self.assertRaises(ValueError):
            errors_json.parse(SAMPLE.replace("    /// User message: Friendly first.\n", ""))

    def test_matches_real_enum(self):
        errors = errors_json.parse(errors_json.SRC.read_text())
        codes = [e["code"] for e in errors]
        self.assertEqual(codes, list(range(1, len(codes) + 1)))

    def test_all_referenced_variants_are_defined(self):
        defined = {e["name"] for e in errors_json.parse(errors_json.SRC.read_text())}
        src_dir = errors_json.SRC.parent
        referenced = set()
        for path in sorted(src_dir.rglob("*.rs")):
            if path == errors_json.SRC:
                continue
            referenced.update(errors_json.referenced_variants(path.read_text()))
        undefined = sorted(referenced - defined)
        self.assertEqual(undefined, [], f"Undefined ContractError variants referenced: {undefined}")

    def test_referenced_variants_scan(self):
        source = "let e = ContractError::Foo;\nlet f = ContractError::Bar { x: 1 };\n"
        self.assertEqual(errors_json.referenced_variants(source), {"Foo", "Bar"})


if __name__ == "__main__":
    unittest.main()
