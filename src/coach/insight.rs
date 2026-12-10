//! "What is going on in this position?" The facts a coach would point at,
//! as data the board can draw: what the last move changed, loose pieces,
//! pins, the danger round each king, who controls which squares, the
//! opponent's threat, your checks/captures/pawn breaks, and whether this is a
//! crucial moment (a chance for you, a threat against you, or only one good
//! move).
//!
//! Every fact is something a player can learn to see for themselves over the
//! board; the engine only decides which ones matter right now.

use super::analysis::{material, Tactic};
use super::motifs::classify;
use super::motifs::Motif;
use crate::bitboard::*;
use crate::board::Board;
use crate::eval::PIECE_VALUE;
use crate::movegen::legal_moves;
use crate::san::to_san;
use crate::search::RootScore;
use crate::search::{Searcher, INF, MATE_BOUND};
use crate::types::*;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct SquarePiece {
    pub square: String,
    pub piece: String,
    pub color: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct LastMove {
    pub san: String,
    pub piece: String,
    pub from: String,
    pub to: String,
    /// Squares the moved piece attacks now.
    pub covers: Vec<String>,
    /// Pieces of the side to move that the moved piece attacks.
    pub targets: Vec<SquarePiece>,
    pub gives_check: bool,
    /// Squares newly attacked by *other* pieces of the mover (opened lines).
    pub opened: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Loose {
    pub square: String,
    pub piece: String,
    pub color: String,
    pub attackers: u32,
    pub defenders: u32,
    /// Attacked and can be won (no defender, or a cheaper attacker).
    pub hanging: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Pin {
    pub pinned: String,
    pub pinned_piece: String,
    pub by: String,
    pub behind: String,
    pub behind_piece: String,
    /// Pinned to the king: the piece may not move at all.
    pub absolute: bool,
    /// Colour of the pinned piece.
    pub color: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct KingDanger {
    pub color: String,
    pub king: String,
    /// Squares next to the king and how many enemy pieces hit each.
    pub zone: Vec<(String, u32)>,
    pub attacked_squares: u32,
    pub escape_squares: u32,
    pub pawn_shield: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub san: String,
    pub uci: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Threat {
    pub motif: Motif,
    pub san: String,
    pub uci: String,
    pub line: Vec<String>,
    /// What it wins, in pawns (or mate).
    pub wins: String,
    /// The same in centipawns (STAKE_MATE for a mate).
    pub gain: i32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CrucialKind {
    /// You have a tactic.
    Chance,
    /// The opponent threatens something.
    Danger,
    /// Only one move keeps the position; the rest lose a lot.
    OnlyMove,
}

#[derive(Clone, Debug, Serialize)]
pub struct Crucial {
    pub kind: CrucialKind,
    pub headline: String,
    /// The move that handles it (shown only when asked).
    pub answer_san: String,
    pub answer_uci: String,
    pub motif: Option<Motif>,
    /// How much is at stake, in centipawns (STAKE_MATE for a mate): what the
    /// right move gains or saves compared with an ordinary move. The app
    /// uses it to decide how loudly, and whether, to announce the moment.
    pub stake: i32,
}

/// The stake reported when a mate is involved.
pub const STAKE_MATE: i32 = 10_000;

#[derive(Clone, Debug, Serialize)]
pub struct Insight {
    pub to_move: String,
    pub last_move: Option<LastMove>,
    pub loose: Vec<Loose>,
    pub pins: Vec<Pin>,
    pub kings: Vec<KingDanger>,
    /// Per square a1..h8: white attackers minus black attackers.
    pub control: Vec<i32>,
    pub threat: Option<Threat>,
    pub checks: Vec<Candidate>,
    pub captures: Vec<Candidate>,
    pub pawn_breaks: Vec<Candidate>,
    pub crucial: Option<Crucial>,
}

fn color_name(c: Color) -> String {
    if c == Color::White {
        "white".into()
    } else {
        "black".into()
    }
}

fn attacks_of_side(b: &Board, c: Color, except: Option<Square>) -> Bitboard {
    let occ = b.occupied();
    let mut all = 0;
    for kind in ALL_KINDS {
        for sq in squares(b.piece_bb(c, kind)) {
            if Some(sq) != except {
                all |= attacks(kind, c, sq, occ);
            }
        }
    }
    all
}

fn count_attackers(b: &Board, sq: Square, by: Color) -> u32 {
    (b.attackers_to(sq, b.occupied()) & b.occ[by.idx()]).count_ones()
}

fn cheapest_attacker(b: &Board, sq: Square, by: Color) -> Option<i32> {
    squares(b.attackers_to(sq, b.occupied()) & b.occ[by.idx()])
        .filter_map(|s| b.piece_at(s).map(|p| PIECE_VALUE[p.kind.idx()]))
        .min()
}

fn loose_pieces(b: &Board) -> Vec<Loose> {
    let mut out = Vec::new();
    for c in [Color::White, Color::Black] {
        for sq in squares(b.occ[c.idx()] & !b.piece_bb(c, PieceKind::King)) {
            let p = b.piece_at(sq).unwrap();
            let attackers = count_attackers(b, sq, c.flip());
            if attackers == 0 {
                continue;
            }
            let defenders = count_attackers(b, sq, c);
            let cheaper = cheapest_attacker(b, sq, c.flip())
                .map(|v| v < PIECE_VALUE[p.kind.idx()])
                .unwrap_or(false);
            out.push(Loose {
                square: square_name(sq),
                piece: p.kind.name().into(),
                color: color_name(c),
                attackers,
                defenders,
                hanging: defenders == 0 || cheaper,
            });
        }
    }
    out
}

fn all_pins(b: &Board) -> Vec<Pin> {
    let mut out = Vec::new();
    let occ = b.occupied();
    for us in [Color::White, Color::Black] {
        let them = us.flip();
        for kind in [PieceKind::Bishop, PieceKind::Rook, PieceKind::Queen] {
            for from in squares(b.piece_bb(us, kind)) {
                let direct = attacks(kind, us, from, occ);
                for front in squares(direct & b.occ[them.idx()]) {
                    let xray =
                        attacks(kind, us, from, occ & !bit(front)) & !direct & b.occ[them.idx()];
                    for back in squares(xray) {
                        if line(from, back) & bit(front) == 0 {
                            continue;
                        }
                        let fp = b.piece_at(front).unwrap();
                        let bp = b.piece_at(back).unwrap();
                        let absolute = bp.kind == PieceKind::King;
                        if fp.kind == PieceKind::King
                            || (!absolute
                                && PIECE_VALUE[bp.kind.idx()] <= PIECE_VALUE[fp.kind.idx()])
                        {
                            continue;
                        }
                        out.push(Pin {
                            pinned: square_name(front),
                            pinned_piece: fp.kind.name().into(),
                            by: square_name(from),
                            behind: square_name(back),
                            behind_piece: bp.kind.name().into(),
                            absolute,
                            color: color_name(them),
                        });
                    }
                }
            }
        }
    }
    out
}

fn king_danger(b: &Board, c: Color) -> KingDanger {
    let k = b.king_square(c);
    let zone_bb = king_attacks(k);
    let mut zone = Vec::new();
    let mut attacked = 0;
    let mut escapes = 0;
    for sq in squares(zone_bb) {
        let n = count_attackers(b, sq, c.flip());
        if n > 0 {
            attacked += 1;
        } else if b.piece_at(sq).map(|p| p.color != c).unwrap_or(true) {
            escapes += 1;
        }
        zone.push((square_name(sq), n));
    }
    let ahead = if c == Color::White {
        zone_bb
            & !rank_mask(rank_of(k))
            & !(if rank_of(k) > 0 {
                rank_mask(rank_of(k) - 1)
            } else {
                0
            })
    } else {
        zone_bb
            & !rank_mask(rank_of(k))
            & !(if rank_of(k) < 7 {
                rank_mask(rank_of(k) + 1)
            } else {
                0
            })
    };
    KingDanger {
        color: color_name(c),
        king: square_name(k),
        zone,
        attacked_squares: attacked,
        escape_squares: escapes,
        pawn_shield: (ahead & b.piece_bb(c, PieceKind::Pawn)).count_ones(),
    }
}

fn control_map(b: &Board) -> Vec<i32> {
    let occ = b.occupied();
    let mut v = vec![0i32; 64];
    for c in [Color::White, Color::Black] {
        let sign = if c == Color::White { 1 } else { -1 };
        for kind in ALL_KINDS {
            for sq in squares(b.piece_bb(c, kind)) {
                for t in squares(attacks(kind, c, sq, occ)) {
                    v[t as usize] += sign;
                }
            }
        }
    }
    v
}

fn wins_text(t: &Tactic, before: i32) -> String {
    if t.mate {
        "checkmate".into()
    } else {
        format!(
            "{:.1} pawns",
            ((t.score - before).max(0) as f64 / 100.0).max(1.0)
        )
    }
}

/// How much a crucial idea must win, over the material on the board (cp).
const CRUCIAL_WIN: i32 = 150;
/// How much better than an ordinary move it must be, so it can be missed (cp).
const CRUCIAL_EDGE: i32 = 150;
/// An attacking chance before any material falls: the best move must leave
/// you at least this well off (cp) ...
const FORCE_GOOD: i32 = 120;
/// ... and an ordinary move must throw away at least this much of it (cp).
const FORCE_EDGE: i32 = 200;
/// Extra plies for the chance search, so a win shows a few moves early.
const CHANCE_EXTRA: u32 = 2;
/// Time limit for that deeper search (ms); it stops at a shallower depth.
const CHANCE_MS: u64 = 1200;

/// A winning idea for the side to move, judged more loosely than a puzzle:
/// it need not be the only good move (two pieces may take the same hanging
/// queen), but it must win material or mate, and an ordinary move must miss it.
fn winning_idea(b: &mut Board, scores: &[RootScore]) -> Option<Tactic> {
    let best = scores.first()?;
    if scores.len() < 2 {
        return None;
    }
    let mate = best.score >= MATE_BOUND;
    let typical = scores[scores.len() / 2].score;
    let baseline = material(b)
        + b.last_captured()
            .map(|p| PIECE_VALUE[p.kind.idx()])
            .unwrap_or(0);
    let wins = best.score - baseline >= CRUCIAL_WIN;
    if !(mate && typical < MATE_BOUND) && !(wins && best.score - typical >= CRUCIAL_EDGE) {
        return None;
    }
    Some(Tactic {
        mv: best.mv,
        pv: best.pv.clone(),
        gain: best.score - typical,
        score: best.score,
        mate,
        motifs: classify(b, &best.pv, mate),
    })
}

fn idea_for_side_to_move(
    searcher: &mut Searcher,
    b: &mut Board,
    depth: u32,
) -> (Vec<RootScore>, Option<Tactic>) {
    if legal_moves(b).len() < 2 {
        return (Vec::new(), None);
    }
    let scores = searcher.score_root_moves(b, depth, 300);
    let t = winning_idea(b, &scores);
    (scores, t)
}

/// Everything the board should be able to show for the side to move.
/// `depth` is used for the tactic and threat searches.
pub fn insight(searcher: &mut Searcher, b: &mut Board, depth: u32) -> Insight {
    let us = b.side;
    let them = us.flip();

    // What did the last move change?
    let last_move = b.last_move().filter(|m| !m.is_null()).map(|m| {
        let to = m.to();
        let p = b.piece_at(to).expect("moved piece");
        let occ = b.occupied();
        let covers_bb = attacks(p.kind, p.color, to, occ);
        let targets = squares(covers_bb & b.occ[us.idx()])
            .map(|s| SquarePiece {
                square: square_name(s),
                piece: b.piece_at(s).unwrap().kind.name().into(),
                color: color_name(us),
            })
            .collect();
        // Lines opened for the mover's other pieces.
        let after_others = attacks_of_side(b, them, Some(to));
        b.unmake_move();
        let before_others = attacks_of_side(b, them, Some(m.from()));
        let san = to_san(b, m);
        b.make_move(m);
        LastMove {
            san,
            piece: p.kind.name().into(),
            from: square_name(m.from()),
            to: square_name(to),
            covers: squares(covers_bb).map(square_name).collect(),
            targets,
            gives_check: b.in_check(),
            opened: squares(after_others & !before_others)
                .map(square_name)
                .collect(),
        }
    });

    // Your candidate forcing moves: checks, captures, pawn breaks.
    let legal = legal_moves(b);
    let mut checks = Vec::new();
    let mut captures = Vec::new();
    let mut pawn_breaks = Vec::new();
    for &m in legal.iter() {
        let capture = b.piece_at(m.to()).is_some() || m.flag() == flag::EN_PASSANT;
        let is_pawn = b
            .piece_at(m.from())
            .map(|p| p.kind == PieceKind::Pawn)
            .unwrap_or(false);
        let san = to_san(b, m);
        let cand = Candidate {
            san: san.clone(),
            uci: m.uci(),
        };
        if san.ends_with('+') || san.ends_with('#') {
            checks.push(cand.clone());
        }
        if capture {
            captures.push(cand.clone());
        } else if is_pawn && pawn_attacks(us, m.to()) & b.piece_bb(them, PieceKind::Pawn) != 0 {
            pawn_breaks.push(cand);
        }
    }

    // The opponent's threat: what would they win if you passed?
    let threat = if b.in_check() {
        None
    } else {
        let before = -material(b);
        b.make_null();
        let (_, t) = idea_for_side_to_move(searcher, b, depth.min(4));
        let out = t
            .filter(|t| t.mate || t.score - before >= CRUCIAL_WIN)
            .map(|t| {
                let line = san_line(b, &t.pv, 4);
                Threat {
                    motif: t.motifs.first().copied().unwrap_or(Motif::WinsMaterial),
                    san: line.first().cloned().unwrap_or_default(),
                    uci: t.mv.uci(),
                    wins: wins_text(&t, before),
                    gain: if t.mate { STAKE_MATE } else { (t.score - before).max(0) },
                    line,
                }
            });
        b.unmake_move();
        out
    };

    // Your chance, and how many moves are good. Searched a little deeper,
    // so a win of material shows up a few moves before it happens.
    searcher.set_deadline(Some(CHANCE_MS));
    let (scores, chance) = idea_for_side_to_move(searcher, b, depth + CHANCE_EXTRA);
    searcher.set_deadline(None);
    // No material yet, but one move forces a clearly better position.
    let forced = if chance.is_none() && scores.len() > 1 {
        let best = &scores[0];
        let typical = scores[scores.len() / 2].score;
        // Count a piece just taken as yours, so a plain recapture is no chance.
        let baseline = material(b)
            + b.last_captured()
                .map(|p| PIECE_VALUE[p.kind.idx()])
                .unwrap_or(0);
        (best.score >= FORCE_GOOD
            && best.score - baseline.max(0) >= FORCE_GOOD && best.score < MATE_BOUND && best.score - typical >= FORCE_EDGE)
            .then(|| best.clone())
    } else {
        None
    };
    let crucial = if let Some(t) = &chance {
        let m = t.motifs.first().copied().unwrap_or(Motif::WinsMaterial);
        let baseline = material(b)
            + b.last_captured()
                .map(|p| PIECE_VALUE[p.kind.idx()])
                .unwrap_or(0);
        Some(Crucial {
            kind: CrucialKind::Chance,
            headline: if t.mate {
                "There is a checkmate for you!".into()
            } else {
                match m {
                    Motif::WinsMaterial => "You can win material here.".into(),
                    _ => format!("You have a winning idea: a {}.", m.name()),
                }
            },
            answer_san: to_san(b, t.mv),
            answer_uci: t.mv.uci(),
            motif: Some(m),
            stake: if t.mate { STAKE_MATE } else { t.gain.min(t.score - baseline).max(0) },
        })
    } else if let Some(best) = forced {
        Some(Crucial {
            kind: CrucialKind::Chance,
            headline: "Attacking chance: you can force a better position here.".into(),
            answer_san: to_san(b, best.mv),
            answer_uci: best.mv.uci(),
            motif: None,
            // Positional, so it weighs less than material of the same size.
            stake: (best.score - scores[scores.len() / 2].score) / 2,
        })
    } else if legal.len() > 1 && !scores.is_empty() {
        let best = &scores[0];
        let second = scores.get(1).map(|s| s.score).unwrap_or(-INF);
        let typical = scores[scores.len() / 2].score;
        // Only one move holds, or (in check) the way out matters a lot.
        let losing_without = best.score > -MATE_BOUND
            && (best.score - second >= 200
                || (b.in_check() && best.score - typical >= CRUCIAL_EDGE));
        // A threat counts when an ordinary move would let it happen.
        let missable = best.score - typical >= CRUCIAL_EDGE;
        if let Some(t) = threat.as_ref().filter(|_| missable) {
            Some(Crucial {
                kind: CrucialKind::Danger,
                headline: format!("Danger! They threaten {} ({}).", t.san, t.motif.name()),
                answer_san: to_san(b, best.mv),
                answer_uci: best.mv.uci(),
                motif: Some(t.motif),
                stake: t.gain.min((best.score - typical).max(0)).max(if t.gain >= STAKE_MATE && best.score - typical >= 500 { STAKE_MATE } else { 0 }),
            })
        } else if losing_without {
            Some(Crucial {
                kind: CrucialKind::OnlyMove,
                headline: if b.in_check() && best.score - second < 200 {
                    "Careful: you are in check, and how you get out matters.".into()
                } else {
                    "Careful: only one move holds the position here.".into()
                },
                answer_san: to_san(b, best.mv),
                answer_uci: best.mv.uci(),
                motif: None,
                stake: (best.score - second).max(0).min(STAKE_MATE),
            })
        } else {
            None
        }
    } else {
        None
    };

    Insight {
        to_move: color_name(us),
        last_move,
        loose: loose_pieces(b),
        pins: all_pins(b),
        kings: vec![king_danger(b, us), king_danger(b, them)],
        control: control_map(b),
        threat,
        checks,
        captures,
        pawn_breaks,
        crucial,
    }
}

fn san_line(b: &mut Board, line: &[Move], max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut n = 0;
    for &m in line.iter().take(max) {
        if !legal_moves(b).contains(m) {
            break;
        }
        out.push(to_san(b, m));
        b.make_move(m);
        n += 1;
    }
    for _ in 0..n {
        b.unmake_move();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movegen::parse_uci_move;
    use crate::search::SearchConfig;

    fn after(fen: &str, moves: &[&str]) -> Board {
        let mut b = Board::from_fen(fen).unwrap();
        for m in moves {
            let mv = parse_uci_move(&mut b, m).unwrap();
            b.make_move(mv);
        }
        b
    }

    #[test]
    fn describes_last_move_and_threat() {
        // 1.e4 e5 2.Bc4 Nc6 3.Qh5: the queen hits f7 and e5, and threatens Qxf7#.
        let mut b = after(
            crate::board::START_FEN,
            &["e2e4", "e7e5", "f1c4", "b8c6", "d1h5"],
        );
        let mut s = Searcher::new(SearchConfig::default(), 8);
        let i = insight(&mut s, &mut b, 4);
        let lm = i.last_move.unwrap();
        assert_eq!(lm.piece, "queen");
        assert!(lm.covers.contains(&"f7".to_string()));
        assert!(lm.targets.iter().any(|t| t.square == "e5"));
        let t = i.threat.expect("Qxf7# threat");
        assert_eq!(t.uci, "h5f7");
        assert_eq!(t.wins, "checkmate");
        assert!(matches!(i.crucial.unwrap().kind, CrucialKind::Danger));
    }

    #[test]
    fn finds_pin_and_chance() {
        // Bb5 pins the c6 knight to the king; Black to move has no tactic, White's pin is listed.
        let mut b = after("4k3/8/2n5/8/8/8/8/4KB2 w - - 0 1", &["f1b5"]);
        let mut s = Searcher::new(SearchConfig::default(), 8);
        let i = insight(&mut s, &mut b, 4);
        let pin = i.pins.iter().find(|p| p.pinned == "c6").expect("pin");
        assert!(pin.absolute);
        // A fork chance for White.
        let mut b = Board::from_fen("4k3/8/r7/3N4/8/8/8/4K3 w - - 0 1").unwrap();
        let i = insight(&mut s, &mut b, 4);
        let c = i.crucial.unwrap();
        assert!(matches!(c.kind, CrucialKind::Chance));
        assert_eq!(c.answer_uci, "d5c7");
    }

    #[test]
    fn quiet_start_is_not_crucial() {
        let mut b = Board::startpos();
        let mut s = Searcher::new(SearchConfig::default(), 8);
        let i = insight(&mut s, &mut b, 4);
        assert!(i.crucial.is_none());
        assert!(i.loose.is_empty());
        assert_eq!(i.control.len(), 64);
        assert_eq!(i.kings.len(), 2);
    }
}

#[cfg(test)]
mod crucial_tests {
    use super::*;
    use crate::search::SearchConfig;

    fn crucial(fen: &str) -> Option<Crucial> {
        let mut b = Board::from_fen(fen).unwrap();
        let mut s = Searcher::new(SearchConfig::default(), 8);
        insight(&mut s, &mut b, 4).crucial
    }

    #[test]
    fn hanging_queen_two_takers_is_a_chance() {
        // Black's queen on d4 can be taken by the knight and the queen.
        let c = crucial("4k3/8/8/8/3q4/2N5/8/3QK3 w - - 0 1").expect("crucial");
        assert!(matches!(c.kind, CrucialKind::Chance));
    }

    #[test]
    fn attacked_queen_is_danger() {
        // The white queen on d4 is attacked by a knight and a bishop.
        let c = crucial("4k3/8/2n5/8/3Q4/8/6b1/4K3 w - - 0 1");
        assert!(c.is_some());
    }
}
