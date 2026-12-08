"""The strength ladder: how much Elo each idea adds.

Starts from plain alpha-beta with a material-only evaluation and switches on
one idea at a time. Each step plays a match against the step before it, so
the Elo number is the value of that one idea on top of everything before it.

Usage:
    python tools/ladder.py --games 200 --tc 1+0.02
Results go to results/ladder.json (read by tools/plots.py).
"""

from __future__ import annotations

import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from match import ROOT, Player, run_match  # noqa: E402

ALL = [
    "Quiescence", "TT", "Ordering", "KillersHistory", "PVS", "NullMove", "LMR",
    "CheckExtension", "EvalPST", "EvalPawns", "EvalMobility", "EvalKingSafety", "EvalPieces",
]

# (label, feature switched on at this step)
STEPS = [
    ("Quiescence search", "Quiescence"),
    ("MVV-LVA move ordering", "Ordering"),
    ("Transposition table", "TT"),
    ("Piece-square tables", "EvalPST"),
    ("Killer + history heuristics", "KillersHistory"),
    ("Principal variation search", "PVS"),
    ("Null-move pruning", "NullMove"),
    ("Late move reductions", "LMR"),
    ("Check extensions", "CheckExtension"),
    ("Pawn structure", "EvalPawns"),
    ("Mobility", "EvalMobility"),
    ("King safety", "EvalKingSafety"),
    ("Bishop pair, rooks on open files", "EvalPieces"),
]


def options(enabled: set[str]) -> dict:
    return {f"Feature_{f}": (f in enabled) for f in ALL}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--games", type=int, default=200)
    ap.add_argument("--tc", default="1+0.02")
    ap.add_argument("--workers", type=int, default=max(1, (os.cpu_count() or 2)))
    ap.add_argument("--out", default=os.path.join(ROOT, "results", "ladder.json"))
    args = ap.parse_args()
    base, inc = (float(x) for x in args.tc.split("+"))

    results = []
    if os.path.exists(args.out):
        results = json.load(open(args.out))["steps"]
    done = {r["label"] for r in results}

    enabled: set[str] = set()
    for label, feature in STEPS:
        prev = set(enabled)
        enabled.add(feature)
        if label in done:
            continue
        print(f"{label}: playing {args.games} games", flush=True)
        stats = run_match(
            Player("new", "e4c5", options(enabled)),
            Player("old", "e4c5", options(prev)),
            args.games, base, inc, args.workers, log=lambda s: print(s, flush=True),
        )
        stats.update(label=label, feature=feature)
        results.append(stats)
        print(f"  => {stats['elo']:+.0f} Elo", flush=True)
        os.makedirs(os.path.dirname(args.out), exist_ok=True)
        json.dump({"tc": args.tc, "games_per_step": args.games, "steps": results}, open(args.out, "w"), indent=2)


if __name__ == "__main__":
    main()
