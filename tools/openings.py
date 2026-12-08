"""Balanced opening lines used to start test games.

Each line is played twice in a match, once with each engine as White, so the
opening itself can't favour either side.
"""

LINES = [
    "e4 e5 Nf3 Nc6 Bb5 a6",
    "e4 e5 Nf3 Nc6 Bc4 Bc5",
    "e4 e5 Nf3 Nc6 d4 exd4",
    "e4 e5 Nf3 Nf6 Nxe5 d6",
    "e4 e5 Nc3 Nf6 f4 d5",
    "e4 e5 f4 exf4 Nf3 g5",
    "e4 c5 Nf3 d6 d4 cxd4",
    "e4 c5 Nf3 Nc6 d4 cxd4",
    "e4 c5 Nf3 e6 d4 cxd4",
    "e4 c5 Nc3 Nc6 g3 g6",
    "e4 c5 c3 Nf6 e5 Nd5",
    "e4 e6 d4 d5 Nc3 Bb4",
    "e4 e6 d4 d5 e5 c5",
    "e4 e6 d4 d5 Nd2 Nf6",
    "e4 c6 d4 d5 e5 Bf5",
    "e4 c6 d4 d5 Nc3 dxe4",
    "e4 d5 exd5 Qxd5 Nc3 Qa5",
    "e4 d6 d4 Nf6 Nc3 g6",
    "e4 Nf6 e5 Nd5 d4 d6",
    "e4 g6 d4 Bg7 Nc3 d6",
    "d4 d5 c4 e6 Nc3 Nf6",
    "d4 d5 c4 c6 Nf3 Nf6",
    "d4 d5 c4 dxc4 Nf3 Nf6",
    "d4 d5 Nf3 Nf6 Bf4 e6",
    "d4 Nf6 c4 g6 Nc3 Bg7",
    "d4 Nf6 c4 e6 Nc3 Bb4",
    "d4 Nf6 c4 e6 Nf3 b6",
    "d4 Nf6 c4 c5 d5 b5",
    "d4 Nf6 c4 c5 d5 e6",
    "d4 f5 g3 Nf6 Bg2 g6",
    "d4 Nf6 Bg5 e6 e4 h6",
    "c4 e5 Nc3 Nf6 Nf3 Nc6",
    "c4 c5 Nf3 Nf6 Nc3 Nc6",
    "c4 Nf6 Nc3 e6 e4 d5",
    "Nf3 d5 g3 Nf6 Bg2 c6",
    "Nf3 Nf6 c4 b6 g3 Bb7",
    "g3 d5 Bg2 Nf6 Nf3 c5",
    "b3 e5 Bb2 Nc6 e3 d5",
    "e4 e5 Nf3 d6 d4 Nf6",
    "e4 c5 Nf3 g6 d4 cxd4",
]


def opening_fens():
    """Returns (name, fen) for every line."""
    import chess

    out = []
    for line in LINES:
        board = chess.Board()
        for san in line.split():
            board.push_san(san)
        out.append((line, board.fen()))
    return out
