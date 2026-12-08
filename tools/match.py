"""Plays matches between UCI engines and reports the Elo difference.

Usage:
    python tools/match.py --a e4c5 --b e4c5 --b-opt Feature_LMR=false --games 100

Each opening from openings.py is played twice with colours reversed. Games run
in parallel, one process per game. The Elo estimate uses the standard logistic
model with a 95% confidence interval from the trinomial (win/draw/loss)
variance.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import sys
import time
from concurrent.futures import ProcessPoolExecutor, as_completed
from dataclasses import dataclass, field

import chess
import chess.engine

sys.path.insert(0, os.path.dirname(__file__))
from openings import opening_fens  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ENGINE = os.environ.get("E4C5", os.path.join(ROOT, "target", "release", "e4c5"))
STOCKFISH = os.environ.get("STOCKFISH", "/usr/games/stockfish")


@dataclass
class Player:
    name: str
    path: str
    options: dict = field(default_factory=dict)


def resolve(path: str) -> str:
    if path == "e4c5":
        return ENGINE
    if path == "stockfish":
        return STOCKFISH
    return path


def play_game(white: Player, black: Player, fen: str, base_s: float, inc_s: float, max_plies: int = 300):
    """Plays one game. Returns (result string, number of plies, pgn moves)."""
    engines = {}
    try:
        for color, p in ((chess.WHITE, white), (chess.BLACK, black)):
            e = chess.engine.SimpleEngine.popen_uci(resolve(p.path))
            e.configure({k: v for k, v in p.options.items()})
            engines[color] = e
        board = chess.Board(fen)
        clock = {chess.WHITE: base_s, chess.BLACK: base_s}
        big_scores = 0
        result = None
        while not board.is_game_over(claim_draw=True):
            if board.ply() >= max_plies:
                result = "1/2-1/2"
                break
            limit = chess.engine.Limit(
                white_clock=clock[chess.WHITE], black_clock=clock[chess.BLACK],
                white_inc=inc_s, black_inc=inc_s,
            )
            t0 = time.monotonic()
            r = engines[board.turn].play(board, limit, info=chess.engine.INFO_SCORE)
            used = time.monotonic() - t0
            clock[board.turn] = clock[board.turn] - used + inc_s
            if clock[board.turn] < 0:
                result = "0-1" if board.turn == chess.WHITE else "1-0"
                break
            # Resign adjudication: the mover's score is decisive for several moves.
            score = r.info.get("score")
            if score is not None:
                cp = score.pov(chess.WHITE).score(mate_score=100000)
                big_scores = big_scores + 1 if abs(cp) >= 1000 else 0
                if big_scores >= 6:
                    result = "1-0" if cp > 0 else "0-1"
                    board.push(r.move)
                    break
            board.push(r.move)
        if result is None:
            result = board.result(claim_draw=True)
        return result, board.ply(), [m.uci() for m in board.move_stack]
    finally:
        for e in engines.values():
            try:
                e.quit()
            except Exception:
                pass


def elo_from_score(score: float) -> float:
    score = min(max(score, 1e-3), 1 - 1e-3)
    return -400 * math.log10(1 / score - 1)


def elo_with_ci(w: int, d: int, l: int):
    """Elo difference and 95% confidence interval from W/D/L counts."""
    n = w + d + l
    if n == 0:
        return 0.0, 0.0, 0.0
    s = (w + 0.5 * d) / n
    var = (w * (1 - s) ** 2 + d * (0.5 - s) ** 2 + l * (0 - s) ** 2) / n
    se = math.sqrt(var / n) if n > 1 else 0.5
    lo, hi = s - 1.96 * se, s + 1.96 * se
    return elo_from_score(s), elo_from_score(lo), elo_from_score(hi)


def run_match(a: Player, b: Player, games: int, base_s: float, inc_s: float, workers: int, log=print):
    """Plays `games` games (pairs of colour-reversed openings). Returns stats for A."""
    fens = opening_fens()
    jobs = []
    for i in range(games):
        name, fen = fens[(i // 2) % len(fens)]
        a_white = i % 2 == 0
        jobs.append((a_white, fen))
    w = d = l = 0
    plies = []
    with ProcessPoolExecutor(max_workers=workers) as pool:
        futs = {
            pool.submit(play_game, a if aw else b, b if aw else a, fen, base_s, inc_s): aw
            for aw, fen in jobs
        }
        for k, fut in enumerate(as_completed(futs), 1):
            aw = futs[fut]
            res, n, _ = fut.result()
            plies.append(n)
            if res == "1/2-1/2":
                d += 1
            elif (res == "1-0") == aw:
                w += 1
            else:
                l += 1
            if k % 20 == 0 or k == len(jobs):
                elo, lo, hi = elo_with_ci(w, d, l)
                log(f"  {k}/{len(jobs)}  +{w} ={d} -{l}  Elo {elo:+.0f} [{lo:+.0f}, {hi:+.0f}]")
    elo, lo, hi = elo_with_ci(w, d, l)
    return {"wins": w, "draws": d, "losses": l, "elo": elo, "elo_lo": lo, "elo_hi": hi,
            "avg_plies": sum(plies) / max(len(plies), 1)}


def parse_opts(items):
    out = {}
    for it in items or []:
        k, v = it.split("=", 1)
        if v.lower() in ("true", "false"):
            v = v.lower() == "true"
        else:
            try:
                v = int(v)
            except ValueError:
                pass
        out[k] = v
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--a", default="e4c5")
    ap.add_argument("--b", default="e4c5")
    ap.add_argument("--a-opt", action="append")
    ap.add_argument("--b-opt", action="append")
    ap.add_argument("--games", type=int, default=100)
    ap.add_argument("--tc", default="2+0.05", help="base+increment in seconds")
    ap.add_argument("--workers", type=int, default=max(1, (os.cpu_count() or 2) - 1))
    args = ap.parse_args()
    base, inc = (float(x) for x in args.tc.split("+"))
    a = Player("A", args.a, parse_opts(args.a_opt))
    b = Player("B", args.b, parse_opts(args.b_opt))
    stats = run_match(a, b, args.games, base, inc, args.workers)
    print(json.dumps(stats, indent=2))


if __name__ == "__main__":
    main()
