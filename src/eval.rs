//! Hand-written evaluation.
//!
//! Every term is scored twice, for the middlegame and the endgame, and the two
//! are blended by the game phase ("tapered eval"). Each group of terms can be
//! switched off through `EvalConfig`, which is how the strength ladder in the
//! README measures what each idea is worth.

use crate::bitboard::*;
use crate::board::Board;
use crate::types::*;

#[derive(Clone, Copy, Debug)]
pub struct EvalConfig {
    pub pst: bool,
    pub pawns: bool,
    pub mobility: bool,
    pub king_safety: bool,
    pub pieces: bool,
}

impl Default for EvalConfig {
    fn default() -> Self {
        EvalConfig {
            pst: true,
            pawns: true,
            mobility: true,
            king_safety: true,
            pieces: true,
        }
    }
}

impl EvalConfig {
    pub fn material_only() -> Self {
        EvalConfig {
            pst: false,
            pawns: false,
            mobility: false,
            king_safety: false,
            pieces: false,
        }
    }
}

/// Score in centipawns: (middlegame, endgame).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct S(pub i32, pub i32);

impl std::ops::Add for S {
    type Output = S;
    fn add(self, o: S) -> S {
        S(self.0 + o.0, self.1 + o.1)
    }
}
impl std::ops::AddAssign for S {
    fn add_assign(&mut self, o: S) {
        self.0 += o.0;
        self.1 += o.1;
    }
}
impl std::ops::Sub for S {
    type Output = S;
    fn sub(self, o: S) -> S {
        S(self.0 - o.0, self.1 - o.1)
    }
}
impl std::ops::Mul<i32> for S {
    type Output = S;
    fn mul(self, k: i32) -> S {
        S(self.0 * k, self.1 * k)
    }
}

pub const MATERIAL: [S; 6] = [
    S(100, 120),
    S(320, 300),
    S(330, 320),
    S(500, 530),
    S(950, 960),
    S(0, 0),
];

/// Simple values used by the coach and move ordering.
pub const PIECE_VALUE: [i32; 6] = [100, 320, 330, 500, 950, 20_000];

const PHASE_WEIGHT: [i32; 6] = [0, 1, 1, 2, 4, 0];
pub const MAX_PHASE: i32 = 24;

// Piece-square tables from White's point of view, a8 first (as printed).
#[rustfmt::skip]
const PAWN_MG: [i32; 64] = [
     0,  0,  0,  0,  0,  0,  0,  0,
    50, 50, 50, 50, 50, 50, 50, 50,
    10, 10, 20, 30, 30, 20, 10, 10,
     5,  5, 10, 25, 25, 10,  5,  5,
     0,  0,  0, 20, 20,  0,  0,  0,
     5, -5,-10,  0,  0,-10, -5,  5,
     5, 10, 10,-20,-20, 10, 10,  5,
     0,  0,  0,  0,  0,  0,  0,  0,
];
#[rustfmt::skip]
const PAWN_EG: [i32; 64] = [
     0,  0,  0,  0,  0,  0,  0,  0,
    80, 80, 80, 80, 80, 80, 80, 80,
    50, 50, 50, 50, 50, 50, 50, 50,
    30, 30, 30, 30, 30, 30, 30, 30,
    15, 15, 15, 15, 15, 15, 15, 15,
     5,  5,  5,  5,  5,  5,  5,  5,
     0,  0,  0,  0,  0,  0,  0,  0,
     0,  0,  0,  0,  0,  0,  0,  0,
];
#[rustfmt::skip]
const KNIGHT: [i32; 64] = [
   -50,-40,-30,-30,-30,-30,-40,-50,
   -40,-20,  0,  0,  0,  0,-20,-40,
   -30,  0, 10, 15, 15, 10,  0,-30,
   -30,  5, 15, 20, 20, 15,  5,-30,
   -30,  0, 15, 20, 20, 15,  0,-30,
   -30,  5, 10, 15, 15, 10,  5,-30,
   -40,-20,  0,  5,  5,  0,-20,-40,
   -50,-40,-30,-30,-30,-30,-40,-50,
];
#[rustfmt::skip]
const BISHOP: [i32; 64] = [
   -20,-10,-10,-10,-10,-10,-10,-20,
   -10,  0,  0,  0,  0,  0,  0,-10,
   -10,  0,  5, 10, 10,  5,  0,-10,
   -10,  5,  5, 10, 10,  5,  5,-10,
   -10,  0, 10, 10, 10, 10,  0,-10,
   -10, 10, 10, 10, 10, 10, 10,-10,
   -10,  5,  0,  0,  0,  0,  5,-10,
   -20,-10,-10,-10,-10,-10,-10,-20,
];
#[rustfmt::skip]
const ROOK: [i32; 64] = [
     0,  0,  0,  0,  0,  0,  0,  0,
     5, 10, 10, 10, 10, 10, 10,  5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
    -5,  0,  0,  0,  0,  0,  0, -5,
     0,  0,  0,  5,  5,  0,  0,  0,
];
#[rustfmt::skip]
const QUEEN: [i32; 64] = [
   -20,-10,-10, -5, -5,-10,-10,-20,
   -10,  0,  0,  0,  0,  0,  0,-10,
   -10,  0,  5,  5,  5,  5,  0,-10,
    -5,  0,  5,  5,  5,  5,  0, -5,
     0,  0,  5,  5,  5,  5,  0, -5,
   -10,  5,  5,  5,  5,  5,  0,-10,
   -10,  0,  5,  0,  0,  0,  0,-10,
   -20,-10,-10, -5, -5,-10,-10,-20,
];
#[rustfmt::skip]
const KING_MG: [i32; 64] = [
   -30,-40,-40,-50,-50,-40,-40,-30,
   -30,-40,-40,-50,-50,-40,-40,-30,
   -30,-40,-40,-50,-50,-40,-40,-30,
   -30,-40,-40,-50,-50,-40,-40,-30,
   -20,-30,-30,-40,-40,-30,-30,-20,
   -10,-20,-20,-20,-20,-20,-20,-10,
    20, 20,  0,  0,  0,  0, 20, 20,
    20, 30, 10,  0,  0, 10, 30, 20,
];
#[rustfmt::skip]
const KING_EG: [i32; 64] = [
   -50,-40,-30,-20,-20,-30,-40,-50,
   -30,-20,-10,  0,  0,-10,-20,-30,
   -30,-10, 20, 30, 30, 20,-10,-30,
   -30,-10, 30, 40, 40, 30,-10,-30,
   -30,-10, 30, 40, 40, 30,-10,-30,
   -30,-10, 20, 30, 30, 20,-10,-30,
   -30,-30,  0,  0,  0,  0,-30,-30,
   -50,-30,-30,-30,-30,-30,-30,-50,
];

#[inline]
fn pst_index(color: Color, sq: Square) -> usize {
    // Tables are written with a8 at index 0. For White flip the rank.
    match color {
        Color::White => (sq ^ 56) as usize,
        Color::Black => sq as usize,
    }
}

fn pst(kind: PieceKind, color: Color, sq: Square) -> S {
    let i = pst_index(color, sq);
    match kind {
        PieceKind::Pawn => S(PAWN_MG[i], PAWN_EG[i]),
        PieceKind::Knight => S(KNIGHT[i], KNIGHT[i]),
        PieceKind::Bishop => S(BISHOP[i], BISHOP[i]),
        PieceKind::Rook => S(ROOK[i], ROOK[i] / 2),
        PieceKind::Queen => S(QUEEN[i], QUEEN[i]),
        PieceKind::King => S(KING_MG[i], KING_EG[i]),
    }
}

// Pawn structure.
const DOUBLED: S = S(-10, -25);
const ISOLATED: S = S(-12, -15);
const PASSED: [S; 8] = [
    S(0, 0),
    S(0, 5),
    S(5, 10),
    S(10, 20),
    S(20, 40),
    S(35, 70),
    S(60, 110),
    S(0, 0),
];
// Mobility: (bonus per reachable safe square, baseline squares).
const MOBILITY: [(S, i32); 6] = [
    (S(0, 0), 0),
    (S(4, 4), 4),
    (S(5, 5), 6),
    (S(2, 4), 7),
    (S(1, 2), 13),
    (S(0, 0), 0),
];
const BISHOP_PAIR: S = S(30, 50);
const ROOK_OPEN: S = S(25, 10);
const ROOK_SEMI_OPEN: S = S(12, 6);
const TEMPO: i32 = 10;
// King safety: attack units per attacking piece kind, and the shield bonus.
const KING_ATTACK_UNITS: [i32; 6] = [0, 2, 2, 3, 5, 0];
const SHIELD: S = S(12, 0);

/// Scores broken down by idea, from White's point of view (tapered, cp).
#[derive(Clone, Debug, Default)]
pub struct Breakdown {
    pub material: i32,
    pub pst: i32,
    pub pawns: i32,
    pub mobility: i32,
    pub king_safety: i32,
    pub pieces: i32,
    pub total: i32,
}

pub fn phase(b: &Board) -> i32 {
    let mut p = 0;
    for c in 0..2 {
        for k in 1..5 {
            p += PHASE_WEIGHT[k] * b.pieces[c][k].count_ones() as i32;
        }
    }
    p.min(MAX_PHASE)
}

#[inline]
fn taper(s: S, phase: i32) -> i32 {
    (s.0 * phase + s.1 * (MAX_PHASE - phase)) / MAX_PHASE
}

fn passed_mask(color: Color, sq: Square) -> Bitboard {
    let f = file_of(sq);
    let mut files = file_mask(f);
    if f > 0 {
        files |= file_mask(f - 1);
    }
    if f < 7 {
        files |= file_mask(f + 1);
    }
    let r = rank_of(sq);
    let ahead = match color {
        Color::White => {
            if r >= 7 {
                0
            } else {
                !0u64 << (8 * (r + 1))
            }
        }
        Color::Black => {
            if r == 0 {
                0
            } else {
                !0u64 >> (8 * (8 - r))
            }
        }
    };
    files & ahead
}

fn pawn_terms(b: &Board, c: Color) -> S {
    let mine = b.piece_bb(c, PieceKind::Pawn);
    let theirs = b.piece_bb(c.flip(), PieceKind::Pawn);
    let mut s = S::default();
    for f in 0..8u8 {
        let n = (mine & file_mask(f)).count_ones() as i32;
        if n > 1 {
            s += DOUBLED * (n - 1);
        }
    }
    for sq in squares(mine) {
        let f = file_of(sq);
        let mut adj = 0;
        if f > 0 {
            adj |= file_mask(f - 1);
        }
        if f < 7 {
            adj |= file_mask(f + 1);
        }
        if mine & adj == 0 {
            s += ISOLATED;
        }
        if passed_mask(c, sq) & theirs == 0 {
            let rel_rank = if c == Color::White {
                rank_of(sq)
            } else {
                7 - rank_of(sq)
            };
            s += PASSED[rel_rank as usize];
        }
    }
    s
}

fn pawn_attack_span(b: &Board, c: Color) -> Bitboard {
    let p = b.piece_bb(c, PieceKind::Pawn);
    match c {
        Color::White => ((p & !FILE_A) << 7) | ((p & !FILE_H) << 9),
        Color::Black => ((p & !FILE_A) >> 9) | ((p & !FILE_H) >> 7),
    }
}

/// Evaluates the position. Returns centipawns from the side to move's view.
pub fn evaluate(b: &Board, cfg: &EvalConfig) -> i32 {
    let bd = breakdown(b, cfg);
    let score = if b.side == Color::White {
        bd.total
    } else {
        -bd.total
    };
    score + if cfg.pst { TEMPO } else { 0 }
}

/// Full evaluation with each idea's contribution (White's point of view).
pub fn breakdown(b: &Board, cfg: &EvalConfig) -> Breakdown {
    let ph = phase(b);
    let occ = b.occupied();
    let mut material = S::default();
    let mut psts = S::default();
    let mut pawns = S::default();
    let mut mobility = S::default();
    let mut king = S::default();
    let mut pieces = S::default();

    for c in [Color::White, Color::Black] {
        let sign = if c == Color::White { 1 } else { -1 };
        let them = c.flip();
        let enemy_pawn_attacks = pawn_attack_span(b, them);
        let own = b.occ[c.idx()];
        let enemy_king = b.king_square(them);
        let enemy_zone = king_attacks(enemy_king) | bit(enemy_king);
        let mut attack_units = 0;
        let mut attackers = 0;

        for kind in ALL_KINDS {
            for sq in squares(b.piece_bb(c, kind)) {
                material += MATERIAL[kind.idx()] * sign;
                if cfg.pst {
                    psts += pst(kind, c, sq) * sign;
                }
                if kind != PieceKind::Pawn && kind != PieceKind::King {
                    let att = attacks(kind, c, sq, occ);
                    if cfg.mobility {
                        let (w, base) = MOBILITY[kind.idx()];
                        let n = (att & !own & !enemy_pawn_attacks).count_ones() as i32;
                        mobility += w * ((n - base) * sign);
                    }
                    if cfg.king_safety && att & enemy_zone != 0 {
                        attackers += 1;
                        attack_units +=
                            KING_ATTACK_UNITS[kind.idx()] * (att & enemy_zone).count_ones() as i32;
                    }
                }
                if cfg.pieces && kind == PieceKind::Rook {
                    let f = file_mask(file_of(sq));
                    let my_pawns = b.piece_bb(c, PieceKind::Pawn);
                    let their_pawns = b.piece_bb(them, PieceKind::Pawn);
                    if f & my_pawns == 0 {
                        pieces += if f & their_pawns == 0 {
                            ROOK_OPEN
                        } else {
                            ROOK_SEMI_OPEN
                        } * sign;
                    }
                }
            }
        }
        if cfg.pieces && b.piece_bb(c, PieceKind::Bishop).count_ones() >= 2 {
            pieces += BISHOP_PAIR * sign;
        }
        if cfg.pawns {
            pawns += pawn_terms(b, c) * sign;
        }
        if cfg.king_safety {
            // Attack on the enemy king: grows quadratically with units, and
            // only counts once at least two pieces join in.
            if attackers >= 2 {
                let danger = (attack_units * attack_units / 4).min(500);
                king += S(danger, danger / 8) * sign;
            }
            // Own pawn shield in front of a castled king.
            let ks = b.king_square(c);
            let f = file_of(ks);
            let home = if c == Color::White {
                rank_of(ks) == 0
            } else {
                rank_of(ks) == 7
            };
            if home && (f <= 2 || f >= 5) {
                let mut files = file_mask(f);
                if f > 0 {
                    files |= file_mask(f - 1);
                }
                if f < 7 {
                    files |= file_mask(f + 1);
                }
                let ranks = if c == Color::White {
                    rank_mask(1) | rank_mask(2)
                } else {
                    rank_mask(6) | rank_mask(5)
                };
                let n = (files & ranks & b.piece_bb(c, PieceKind::Pawn)).count_ones() as i32;
                king += SHIELD * (n.min(3) * sign);
            }
        }
    }

    let t = |s: S| taper(s, ph);
    let bd = Breakdown {
        material: t(material),
        pst: t(psts),
        pawns: t(pawns),
        mobility: t(mobility),
        king_safety: t(king),
        pieces: t(pieces),
        total: 0,
    };
    let total = bd.material + bd.pst + bd.pawns + bd.mobility + bd.king_safety + bd.pieces;
    Breakdown { total, ..bd }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::START_FEN;

    #[test]
    fn start_position_is_balanced() {
        let b = Board::from_fen(START_FEN).unwrap();
        assert_eq!(breakdown(&b, &EvalConfig::default()).total, 0);
    }

    #[test]
    fn eval_is_symmetric() {
        // Same position with colours swapped must give the same side-to-move score.
        let a =
            Board::from_fen("r1bqkb1r/pppp1ppp/2n2n2/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4")
                .unwrap();
        let m =
            Board::from_fen("rnbqk2r/pppp1ppp/5n2/2b1p3/4P3/2N2N2/PPPP1PPP/R1BQKB1R b KQkq - 4 4")
                .unwrap();
        let cfg = EvalConfig::default();
        assert_eq!(evaluate(&a, &cfg), evaluate(&m, &cfg));
    }

    #[test]
    fn extra_queen_is_winning() {
        let b = Board::from_fen("4k3/8/8/8/8/8/8/3QK3 w - - 0 1").unwrap();
        assert!(evaluate(&b, &EvalConfig::default()) > 800);
    }

    #[test]
    fn passed_pawn_is_rewarded() {
        let passed = Board::from_fen("4k3/8/8/3P4/8/8/8/4K3 w - - 0 1").unwrap();
        let blocked = Board::from_fen("4k3/3p4/8/3P4/8/8/8/4K3 w - - 0 1").unwrap();
        let cfg = EvalConfig::default();
        assert!(breakdown(&passed, &cfg).pawns > breakdown(&blocked, &cfg).pawns);
    }
}
