# e4c5: a chess engine that plays to teach

Most chess engines are built to win. **e4c5** is built to help you get better:

- **It plays at your level, like a human of your level.** Its mistakes are the kind people make (walking into a fork, missing the reply), not random blunders. The level moves after every game, so games stay close.
- **It tests your weak spots.** When several moves are about equally good, it prefers the one that sets you the kind of problem you usually get wrong.
- **It brings back your puzzles.** When a position in the game holds the idea of a puzzle you practised, it announces a *puzzle moment*. Find the move and it counts as remembered.
- **It goes over your game.** After the game it finds your mistakes, names the idea behind each one ("Qh4 leaves your queen on h4 hanging", "you missed a fork"), shows the better line and picks your three key moments.

Under the hood it is a classic alpha-beta engine written from scratch in Rust: bitboards, a transposition table, null-move pruning, late move reductions and a hand-written evaluation. It speaks UCI (so it works in any chess GUI) and compiles to WebAssembly, which is how it runs on [e4c5.org](https://e4c5.org) as the opponent in *Play the coach*.

<p align="center"><img src="docs/ladder.png" width="720" alt="Elo gained by each search and evaluation idea"></p>

## Contents

- [Quick start](#quick-start)
- [How strong is it, and what each idea is worth](#the-strength-ladder)
- [Playing at a human level](#playing-at-a-human-level)
- [Coaching features](#coaching-features)
- [Architecture](#architecture)
- [Testing and benchmarks](#testing-and-benchmarks)
- [Reproducing the measurements](#reproducing-the-measurements)

## Quick start

```bash
cargo build --release
./target/release/e4c5            # UCI mode: plug it into Arena, Cute Chess, BanksiaGUI…
./target/release/e4c5 bench      # search speed on 12 positions
./target/release/e4c5 perft 6    # move generator check: 119,060,324

# Review a game for one player (JSON out), and learn their weak themes
./target/release/e4c5 review examples/sample_game.pgn --player Learner --profile me.json

# Is there a puzzle moment in this position for the profile's player?
./target/release/e4c5 moment --fen "4k3/8/r7/3N4/8/8/8/4K3 w - - 0 1" --profile me.json
```

In a GUI, set `UCI_LimitStrength = true` and `UCI_Elo` to play the coach at a level, and `Coach_Profile` to a profile JSON to switch on weakness steering and puzzle moments.

## The strength ladder

How much is each textbook idea actually worth? The engine has a switch for every search and evaluation feature. The ladder starts from plain alpha-beta with material-only evaluation and switches on one idea at a time. Each step plays a match against the step before it, so each number is the value of that one idea on top of everything before it.

| Step | Idea switched on | Elo gain (95% CI) | W / D / L |
|---:|---|---:|---:|
| 1 | Quiescence search | +168 (+123 to +219) | 127 / 36 / 37 |
| 2 | MVV-LVA move ordering | +315 (+269 to +373) | 150 / 44 / 6 |
| 3 | Transposition table | +80 (+47 to +113) | 69 / 107 / 24 |
| 4 | Piece-square tables | +443 (+372 to +553) | 181 / 9 / 10 |
| 5 | Killer + history heuristics | +53 (+12 to +94) | 85 / 60 / 55 |
| 6 | Principal variation search | +24 (-17 to +67) | 82 / 50 / 68 |
| 7 | Null-move pruning | +31 (-11 to +74) | 86 / 46 / 68 |
| 8 | Late move reductions | +96 (+55 to +141) | 102 / 50 / 48 |
| 9 | Check extensions | +24 (-17 to +66) | 80 / 54 / 66 |
| 10 | Pawn structure | +31 (-11 to +75) | 87 / 44 / 69 |
| 11 | Mobility | +67 (+27 to +109) | 90 / 58 / 52 |
| 12 | King safety | +67 (+27 to +108) | 87 / 64 / 49 |
| 13 | Bishop pair, rooks on open files | +53 (+13 to +93) | 83 / 64 / 53 |
| | **Total over plain alpha-beta** | **+1452** | |

200 games per step at 1+0.02 seconds per game, 4 games in parallel on one machine.

**Absolute strength.** At full strength e4c5 scored 18 wins, 12 draws and 30 losses against Stockfish 16 limited to UCI_Elo 2500 (2+0.05). That puts it at about **2430** on Stockfish's scale (95% CI 2345 to 2507).

Some things stand out:

- **Move ordering is worth more than any search trick.** Alpha-beta only prunes well when the best move is tried first. Plain MVV-LVA capture ordering is the single biggest search gain.
- **Knowledge beats depth at first.** Piece-square tables (knights in the centre, rooks on the 7th, castle your king) add more than every pruning technique together, because without them the engine has no idea what to do in quiet positions.
- **Later ideas give small gains that need many games to see.** With 200 games per step, the 95% interval is about ±40 Elo, so gains under about 30 Elo are not separable from noise. That matches how real engine development works: late improvements are tested with tens of thousands of games and a sequential test (SPRT). This project shows the method, not a tuned result.

## Playing at a human level

A weak engine usually plays perfectly and then hangs its queen at random, which feels nothing like a human opponent and teaches nothing. e4c5 scores every move twice:

1. **How good it really is:** a search at the level's depth.
2. **How good it looks at a glance:** the static evaluation after the move for the weakest levels, a one-ply search for the rest.

It then picks with a softmax over a blend of the two, plus a small **naturalness** term (recaptures, castling and development are natural, and aimless king walks are not):

```
value(move) = (1 - blindness) * real + blindness * glance + naturalness
P(move)     ∝ exp((value - best_value) / temperature)
```

Weaker levels have more blindness, a higher temperature and less depth, so their mistakes are the human kind: they play a move that looks fine and lose to a tactic they didn't see.

### Calibration

Does level 1400 really play like a 1400? Each level from 1400 up played Stockfish 16 limited to the same Elo. Levels below that played the measured 1400 level, which chains the scale downward.

<p align="center"><img src="docs/calibration.png" width="480" alt="Nominal coach level against measured Elo"></p>

| Level | Measured Elo | 95% CI | Measured against |
|---:|---:|---|---|
| 600 | 733 | 606 to 830 | coach 800 |
| 800 | 880 | 722 to 982 | coach 1000 |
| 1000 | 1108 | 998 to 1210 | coach 1200 |
| 1200 | 1142 | 960 to 1244 | coach 1400 |
| 1400 | 1461 | 1365 to 1569 | stockfish 1400 |
| 1600 | 1617 | 1514 to 1724 | stockfish 1600 |
| 1800 | 1817 | 1723 to 1914 | stockfish 1800 |
| 2000 | 2035 | 1935 to 2141 | stockfish 2000 |
| 2200 | 2289 | 2201 to 2390 | stockfish 2200 |

From 1400 to 2200 the levels land within about 60 Elo of their target. Below Stockfish's range the chain is less precise: 40 games per level give intervals of about ±120 Elo, and the errors add up down the chain. The first version was badly off there (level 800 measured about 550, level 1200 about 1450). That was fixed by changing what a weak level looks at at a glance (the static evaluation, which doesn't even see the reply capture) and re-tuning blindness, then measuring again. Stockfish's UCI_Elo scale was fitted at longer time controls than these fast games, so treat the absolute numbers as approximate.

### Adapting to you

The profile keeps a rating estimate that is updated after every game with an Elo update (K = 80 for the first five games so it settles fast, then 32). The next game is played at that rating, where you are expected to score about 50%.

## Coaching features

### Naming the idea (`coach/motifs.rs`)

The classifier looks at the position after a move and at the rest of the engine's line, and checks simple, explainable patterns: **mate** and **back-rank mate**, **fork** (the moved piece hits two real targets), **pin** and **skewer** (a slider with a more or less valuable piece behind its target), **discovered attack**, **hanging piece** and **promotion**. A "real target" is a piece worth more than the attacker, an undefended piece, or the king. The keys match Lichess puzzle themes, so practised puzzles and game mistakes use one vocabulary.

### What counts as a tactic (`coach/analysis.rs`)

A position has a tactic when the best move beats the second-best by at least 150 cp **and** wins material against the material before the opponent's last move. The second condition keeps ordinary recaptures out, which otherwise look exactly like tactics to an engine.

### Weakness steering (`coach/level.rs`)

On some moves (35% by default), the coach looks at moves within its "steer budget" of the best one and prefers:

- **Tests:** moves that create a threat of a motif you often miss. The threat is found with a null move: what would we win if you passed?
- **Offers:** moves that leave you a tactic of a motif you have practised. This makes puzzle moments come up more often.

The budget shrinks as the level rises, so a strong coach never gives away much.

### Puzzle moments (`coach/moments.rs`)

When you are to move, the coach checks for a tactic and compares its shape with your practised puzzles. A puzzle matches when the motif is the same. The similarity score then grows when the same piece does the work, it hits the same kinds of targets, and the material on the board looks alike. Above 0.5, it is a moment. Your answer counts if it is the puzzle move or any move that wins as much.

### Game review (`coach/review.rs`)

Every position is searched once. Moves are classified by lost winning chances, the same way Lichess does it (inaccuracy ≥ 10, mistake ≥ 20, blunder ≥ 30 percentage points). For each mistake the review asks two questions: did you miss a tactic, and did your move hand one to the opponent? Here is part of the review of [a sample game](examples/sample_game.pgn):

```json
{ "number": "12.", "san": "Qxf3?!", "class": "inaccuracy",
  "explanation": "Qxf3 leaves your queen on f3 hanging. Better was Ke2.",
  "best_line": ["Ke2", "Nxh2", "Ke1", "Nf3+"] }
```

### Profile (`coach/profile.rs`)

A small JSON file shared by the engine, the web app and the Python tools: rating, weakness per motif (an exponential moving average of misses), practised puzzles, past games, and puzzles remembered in real games.

## Architecture

```
src/
  types.rs  bitboard.rs  board.rs   pieces, squares, moves; attack tables; make/unmake + Zobrist
  movegen.rs                         pseudo-legal generation + legality filter, perft
  eval.rs                            tapered evaluation, every term switchable
  search.rs                          iterative deepening PVS, qsearch, TT, null move, LMR, multi-PV root scoring
  san.rs                             SAN in/out, PGN reader
  coach/                             analysis, motifs, level, moments, review, profile
  api.rs                             JSON API shared by WebAssembly and the CLI
  uci.rs  main.rs                    UCI protocol and command line
  wasm.rs  clock.rs                  WebAssembly bridge (time comes from the host page)
web/       e4c5.js, worker.js       browser wrapper; test.mjs runs it in Node
tools/     match.py ladder.py calibrate.py plots.py demo_game.py
```

Design choices:

- **Bitboards with ray-based sliding attacks** instead of magic bitboards. They are simpler, need no tables generated offline, and reach about 25 M nodes/s in perft.
- **Pseudo-legal moves with a legality check after make.** This is simple and obviously correct, and perft confirms it.
- **One JSON API (`api.rs`) for every client.** The browser and the native tests run exactly the same coaching code.
- **No dependencies beyond serde.** The engine is all here.

## Testing and benchmarks

```bash
cargo test --release      # 50 tests
node web/test.mjs         # WebAssembly build, end to end
```

- **Perft:** node counts match the published numbers for the start position (depth 4), Kiwipete (depth 3), and positions 3, 4 and 5 from the Chess Programming Wiki. Incremental hashing is checked against hashes recomputed from scratch.
- **Search:** finds mates, forks and won material, respects node limits, and avoids stalemating when winning.
- **Coaching:** motif detection, tactic vs recapture, level parameters, puzzle-moment matching and answer checking, review wording, and profile updates.
- **CI** (GitHub Actions): fmt, clippy with warnings as errors, tests, bench, the WebAssembly build and the Node smoke test.

| Benchmark | Result |
|---|---|
| `e4c5 perft 6` (start position) | 119,060,324 nodes, about 24 M nodes/s |
| `e4c5 bench 9` (12 positions, depth 9) | 2.35 M nodes at about 2.0 M nodes/s |
| WebAssembly build | 448 KB, the same coach API in the browser |

Single thread on a 4-core cloud VM.

## Reproducing the measurements

```bash
apt-get install stockfish && pip install chess matplotlib
cargo build --release
python tools/ladder.py --games 200 --tc 1+0.02      # results/ladder.json
python tools/calibrate.py --games 40 --tc 2+0.05    # results/calibration.json
python tools/plots.py                               # docs/*.png
```

`tools/match.py` plays any two UCI engines with options from 40 balanced openings, each played with both colours. It reports Elo with a 95% interval from the win/draw/loss variance.

## Next steps

- **Texel tuning:** fit the evaluation weights by logistic regression on positions from self-play games, instead of setting them by hand.
- **SPRT** for the small late-ladder gains.
- **Learning from more players:** fit the blindness and temperature model to real games at each rating band (Lichess open database), instead of calibrating against Stockfish only.

## Licence

MIT
