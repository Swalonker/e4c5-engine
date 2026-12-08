"""Plays a sample game for the README: a weak "learner" (coach level 900)
against the coach at 1500, saved as examples/sample_game.pgn.

    python tools/demo_game.py [seed]
"""

import os
import sys

import chess
import chess.engine
import chess.pgn

sys.path.insert(0, os.path.dirname(__file__))
from match import ROOT, resolve  # noqa: E402


def main():
    seed = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    learner = chess.engine.SimpleEngine.popen_uci(resolve("e4c5"))
    coach = chess.engine.SimpleEngine.popen_uci(resolve("e4c5"))
    learner.configure({"UCI_LimitStrength": True, "UCI_Elo": 900, "Coach_Seed": seed})
    coach.configure({"UCI_LimitStrength": True, "UCI_Elo": 1500, "Coach_Seed": seed + 1})
    board = chess.Board()
    while not board.is_game_over(claim_draw=True) and board.ply() < 160:
        eng = learner if board.turn == chess.WHITE else coach
        board.push(eng.play(board, chess.engine.Limit(depth=8)).move)
    learner.quit()
    coach.quit()
    game = chess.pgn.Game.from_board(board)
    game.headers.update({"Event": "Sample game", "White": "Learner", "Black": "e4c5 coach (1500)",
                         "Result": board.result(claim_draw=True)})
    path = os.path.join(ROOT, "examples", "sample_game.pgn")
    with open(path, "w") as f:
        print(game, file=f)
    print(open(path).read())


if __name__ == "__main__":
    main()
