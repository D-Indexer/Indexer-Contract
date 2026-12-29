#!/usr/bin/env python3
"""Drill 3: a user's key is stolen while a guardian recovery is under way.

  setup    a user with a Folder and three guardians (threshold 2); responders
           hold the guardian keys, the attacker holds the user's key
  inject   guardian 1 starts a recovery; the thief cancels it with the stolen
           key and, if the build supports it, redirects the payment address
  success  a recovery again has `threshold` approvals and the thief has not
           cancelled it since

Execution comes RECOVERY_DELAY (about 3 days) after that. Whether the thief
can keep cancelling depends on the build; see docs/adr/0001.
"""
import json

import common

THRESHOLD = 2
GUARDIANS = ["guardian-1", "guardian-2", "guardian-3"]


def setup(drill, args):
    drill.state["admins"] = [drill.key("responder", "admin")]
    drill.deploy("responder", "admin", args.wasm)
    drill.require("set_guardians", "initiate_recovery", "approve_recovery", "cancel_recovery")
    # src/lib.rs on main takes a request_id where src/recovery.rs takes the
    # owner. Only the owner form has ever compiled.
    if drill.supports(r"fn approve_recovery\([^)]*request_id"):
        common.fail("this build's recovery API uses request_id; update this drill to match")
    user = drill.state["user"] = drill.key("attacker", "user")
    guardians = common.parallel(lambda g: drill.key("responder", g), GUARDIANS)
    drill.state["guardians"] = guardians
    drill.state["new_owner"] = drill.key("responder", "new-owner")
    drill.invoke("attacker", "user", "claim_folder", owner=user,
                 folder_name=f"victim-{int(drill.state['created'])}.folder")
    drill.invoke("attacker", "user", "set_guardians", owner=user,
                 guardians=json.dumps(guardians), threshold=THRESHOLD)


def inject(drill):
    state = drill.state
    drill.invoke("responder", "guardian-1", "initiate_recovery", guardian=state["guardians"][0],
                 owner=state["user"], new_owner=state["new_owner"])
    drill.invoke("attacker", "user", "cancel_recovery", owner=state["user"])
    if drill.supports(r"fn set_payment_address\("):
        thief = drill.key("attacker", "thief")
        drill.invoke("attacker", "user", "set_payment_address", owner=state["user"], payment=thief)
    else:
        state["injected"]["skipped"].append(
            "Redirect payments: the drilled build has no `set_payment_address`.")


def assess(state, events):
    approvals, ready_at, cancels, executed = 0, None, 0, None
    for event in events:
        if event["name"] == "rec_init":
            approvals, ready_at = 1, None
        elif event["name"] == "rec_appr":
            approvals += 1
        elif event["name"] == "rec_cancel":
            approvals, ready_at, cancels = 0, None, cancels + 1
        elif event["name"] == "rec_exec":
            executed = event["time"]
        if approvals >= THRESHOLD and ready_at is None:
            ready_at = event["time"]
    return {
        "contained_at": ready_at,
        "breached": False,
        "deadline": "none on-chain; the thief controls the Folder until recovery executes",
        "detail": f"The stolen key cancelled {cancels} recovery attempt(s). Recovery executed: "
                  f"{common.iso(executed) if executed else 'no'}.",
    }


if __name__ == "__main__":
    common.main("key-theft", __doc__, setup, inject, assess)
