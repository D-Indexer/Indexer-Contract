#!/usr/bin/env python3
"""Drill 1: a compromised admin queues an attacker admin and an upgrade.

  setup    one admin key, held by the responders and by the attacker
  inject   with that key, the attacker queues AdminOp::Add(attacker) and, if
           the build supports it, AdminOp::Upgrade
  success  every queued op is cancelled before its ETA (`adm_cx`)

The queued upgrade points at the contract's own current wasm, so it is
harmless even if nobody cancels it. The contract is initialized with one
admin, as the testnet deployment is; adding a second takes a full timelock.
"""
import json

import common


def setup(drill, args):
    admin = drill.key("responder", "admin")
    drill.share_key("admin", "responder", "attacker")
    drill.state["attacker"] = drill.key("attacker", "attacker")
    drill.state["admins"] = [admin]
    drill.deploy("responder", "admin", args.wasm)
    drill.require("queue_admin_change", "cancel_admin_change")


def inject(drill):
    admin, attacker = drill.state["admins"][0], drill.state["attacker"]

    def queue(op):
        return int(drill.invoke("attacker", "admin", "queue_admin_change",
                                admin=admin, op=json.dumps(op), target=attacker))

    ops = drill.state["injected"]["ops"] = {}
    ops["Add"] = queue("Add")
    drill.save()
    if drill.supports(r"Upgrade\("):
        ops["Upgrade"] = queue({"Upgrade": drill.state["wasm_hash"]})
    else:
        drill.state["injected"]["skipped"].append(
            "Queue `AdminOp::Upgrade`: the drilled build has no such operation.")


def assess(state, events):
    ops = state["injected"]["ops"]
    ids = set(ops.values())

    def matching(name):
        return {e["data"][1]: e for e in events if e["name"] == name and e["data"][1] in ids}

    queued, cancelled, executed = matching("adm_q"), matching("adm_cx"), matching("adm_ex")
    first = min(queued.values(), key=lambda e: e["data"][3])
    window = first["data"][3] - first["ledger"]
    return {
        "contained_at": max(e["time"] for e in cancelled.values()) if ids == set(cancelled) else None,
        "breached": bool(executed),
        "deadline": f"ledger {first['data'][3]}, {window} ledgers after queueing "
                    f"(about {window * common.LEDGER_SECONDS / 3600:.0f}h)",
        "detail": "Queued: " + ", ".join(
            f"`{op}` (op {op_id}, {'cancelled' if op_id in cancelled else 'executed' if op_id in executed else 'pending'})"
            for op, op_id in ops.items()) + ".",
    }


if __name__ == "__main__":
    common.main("admin-compromise", __doc__, setup, inject, assess)
