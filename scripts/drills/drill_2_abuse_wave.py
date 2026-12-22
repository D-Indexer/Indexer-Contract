#!/usr/bin/env python3
"""Drill 2: a bot farm claims 200 impersonation names.

  setup    an admin key for the responders and one funded account per claim
           (an address can hold only one Folder)
  inject   the accounts claim `<brand>-support-<n>.folder` in parallel
  success  every injected name is revoked (`revoke_folder`)

Nothing expires on-chain here, so there is no protocol deadline: the measure
is how long the names stay live.
"""
import common

BRANDS = ["stellar", "freighter", "lobstr", "circle", "moneygram"]
# Older builds emit `name_rev`; EVENTS.md also lists `folder_rev`.
REVOKED = {"folder_rv", "folder_rev", "name_rev"}


def options(parser):
    parser.add_argument("--count", type=int, default=200, help="number of claims (default 200)")


def setup(drill, args):
    if not 1 <= args.count <= 200:
        common.fail("--count must be between 1 and 200")
    drill.state["admins"] = [drill.key("responder", "admin")]
    drill.deploy("responder", "admin", args.wasm)
    drill.require("claim_folder", "revoke_folder")
    bots = [f"bot-{i}" for i in range(args.count)]
    addresses = common.parallel(lambda bot: drill.key("attacker", bot), bots)
    drill.state["bots"] = [
        {"key": bot, "address": address, "name": f"{BRANDS[i % len(BRANDS)]}-support-{i}.folder"}
        for i, (bot, address) in enumerate(zip(bots, addresses))]


def inject(drill):
    def claim(bot):
        try:
            drill.invoke("attacker", bot["key"], "claim_folder",
                         owner=bot["address"], folder_name=bot["name"])
            return None
        except RuntimeError as err:
            return f"Claim `{bot['name']}`: {str(err).splitlines()[0]}"

    errors = [e for e in common.parallel(claim, drill.state["bots"]) if e]
    drill.state["injected"]["skipped"] = errors
    print(f"{len(drill.state['bots']) - len(errors)} of {len(drill.state['bots'])} claims landed")


def assess(state, events):
    names = {bot["name"] for bot in state["bots"]}

    def matching(kinds):
        return {value: e for e in events if e["name"] in kinds
                for value in e["data"] if isinstance(value, str) and value in names}

    claimed, revoked = matching({"folder_cl"}), matching(REVOKED)
    detail = f"{len(claimed)} names claimed, {len(revoked)} revoked."
    if len(revoked) > 1:
        times = [e["time"] for e in revoked.values()]
        pace = (max(times) - min(times)) / (len(times) - 1)
        detail += (f" Revocations landed every {pace:.1f}s on average; at that pace 200 names take "
                   f"{common.duration(pace * 200)}.")
    return {
        "contained_at": max(e["time"] for e in revoked.values())
        if claimed and set(claimed) == set(revoked) else None,
        "breached": False,
        "deadline": "none on-chain",
        "detail": detail,
    }


if __name__ == "__main__":
    common.main("abuse-wave", __doc__, setup, inject, assess, options)
