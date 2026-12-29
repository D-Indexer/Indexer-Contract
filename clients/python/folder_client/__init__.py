"""Typed helpers for reading Indexer Contract state and events."""
from dataclasses import dataclass
from typing import Any

@dataclass(frozen=True)
class ContractEvent:
    topic: str
    data: list[Any]

class FolderClient:
    def __init__(self, rpc_url: str, contract_id: str):
        self.rpc_url = rpc_url
        self.contract_id = contract_id

    def decode_event(self, payload: dict[str, Any]) -> ContractEvent:
        topics = payload.get("topics", [])
        return ContractEvent(str(topics[0]) if topics else "", payload.get("data", []))

    def error(self, code: int) -> dict[str, Any]:
        import json
        from pathlib import Path
        errors = json.loads((Path(__file__).parents[3] / "errors.json").read_text())
        return next((entry for entry in errors if entry["code"] == code), {"code": code})
