"""Calibrates the coach's levels: does "1400" really play like a 1400?

Stage 1: each level from 1400 up plays Stockfish limited to the same nominal
Elo (Stockfish 16's UCI_Elo, minimum 1320). Stage 2: each level below that plays
the measured level just above it, chaining the scale downward.

Usage:
    python tools/calibrate.py --games 40
Writes results/calibration.json. Note: Stockfish's UCI_Elo scale was fitted at
longer time controls; these fast games give an approximate anchor.
"""

from __future__ import annotations

import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from match import ROOT, Player, run_match  # noqa: E402

LEVELS = [600, 800, 1000, 1200, 1400, 1600, 1800, 2000, 2200]
ANCHOR = 1400


def coach(elo: int, seed: int = 1) -> Player:
    return Player(f"coach{elo}", "e4c5", {"UCI_LimitStrength": True, "UCI_Elo": elo, "Coach_Seed": seed})


def stockfish(elo: int) -> Player:
    return Player(f"sf{elo}", "stockfish", {"UCI_LimitStrength": True, "UCI_Elo": max(1320, elo), "Threads": 1, "Hash": 16})


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--games", type=int, default=40)
    ap.add_argument("--tc", default="2+0.05")
    ap.add_argument("--workers", type=int, default=os.cpu_count() or 2)
    ap.add_argument("--out", default=os.path.join(ROOT, "results", "calibration.json"))
    args = ap.parse_args()
    base, inc = (float(x) for x in args.tc.split("+"))
    log = lambda s: print(s, flush=True)  # noqa: E731

    rows = {}
    if os.path.exists(args.out):
        rows = {r["level"]: r for r in json.load(open(args.out))["levels"]}

    def save():
        json.dump({"tc": args.tc, "games": args.games,
                   "levels": [rows[k] for k in sorted(rows)]}, open(args.out, "w"), indent=2)

    for lvl in [l for l in LEVELS if l >= ANCHOR]:
        if lvl in rows:
            continue
        opp = max(1320, lvl)
        log(f"coach {lvl} vs Stockfish {opp}")
        s = run_match(coach(lvl), stockfish(opp), args.games, base, inc, args.workers, log)
        rows[lvl] = dict(level=lvl, opponent=f"stockfish {opp}", measured=opp + s["elo"],
                         lo=opp + s["elo_lo"], hi=opp + s["elo_hi"], **s)
        save()

    # Below Stockfish's range, chain downward: each level plays the level just
    # above it, whose strength is already measured. Neighbouring levels are
    # close enough for the score to say something (a 0/40 result does not).
    below = sorted([l for l in LEVELS if l < ANCHOR], reverse=True)
    for lvl in below:
        if lvl in rows:
            continue
        up = min(l for l in LEVELS if l > lvl)
        anchor = rows[up]["measured"]
        log(f"coach {lvl} vs coach {up}")
        s = run_match(coach(lvl, 2), coach(up, 3), args.games, base, inc, args.workers, log)
        rows[lvl] = dict(level=lvl, opponent=f"coach {up}", measured=anchor + s["elo"],
                         lo=anchor + s["elo_lo"], hi=anchor + s["elo_hi"], **s)
        save()
    for r in sorted(rows.values(), key=lambda r: r["level"]):
        log(f"level {r['level']}: measured {r['measured']:.0f} [{r['lo']:.0f}, {r['hi']:.0f}]")


if __name__ == "__main__":
    main()
