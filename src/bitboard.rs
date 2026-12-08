//! Bitboard helpers and attack tables.
//!
//! Sliding attacks use the classical ray approach: for each direction we look up
//! the precomputed ray from the square, find the first blocker with a bit scan,
//! and cut the ray behind it. It is simpler than magic bitboards and plenty fast
//! for an engine of this size.

use crate::types::*;
use std::sync::OnceLock;

pub type Bitboard = u64;

pub const FILE_A: Bitboard = 0x0101_0101_0101_0101;
pub const FILE_H: Bitboard = FILE_A << 7;
pub const RANK_1: Bitboard = 0xFF;
pub const RANK_2: Bitboard = RANK_1 << 8;
pub const RANK_4: Bitboard = RANK_1 << 24;
pub const RANK_5: Bitboard = RANK_1 << 32;
pub const RANK_7: Bitboard = RANK_1 << 48;
pub const RANK_8: Bitboard = RANK_1 << 56;

#[inline]
pub fn bit(sq: Square) -> Bitboard {
    1u64 << sq
}

#[inline]
pub fn lsb(b: Bitboard) -> Square {
    b.trailing_zeros() as Square
}

#[inline]
pub fn msb(b: Bitboard) -> Square {
    63 - b.leading_zeros() as Square
}

/// Iterate over the set squares of a bitboard.
pub struct Squares(pub Bitboard);

impl Iterator for Squares {
    type Item = Square;
    #[inline]
    fn next(&mut self) -> Option<Square> {
        if self.0 == 0 {
            None
        } else {
            let s = lsb(self.0);
            self.0 &= self.0 - 1;
            Some(s)
        }
    }
}

#[inline]
pub fn squares(b: Bitboard) -> Squares {
    Squares(b)
}

pub fn file_mask(file: u8) -> Bitboard {
    FILE_A << file
}

pub fn rank_mask(rank: u8) -> Bitboard {
    RANK_1 << (8 * rank)
}

// Directions: N, NE, E, SE, S, SW, W, NW
const DIRS: [(i8, i8); 8] = [
    (0, 1),
    (1, 1),
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-1, 0),
    (-1, 1),
];
// Directions with increasing square index (scan with lsb), others use msb.
const POSITIVE: [bool; 8] = [true, true, true, false, false, false, false, true];

pub struct Tables {
    pub knight: [Bitboard; 64],
    pub king: [Bitboard; 64],
    pub pawn_attacks: [[Bitboard; 64]; 2],
    pub rays: [[Bitboard; 64]; 8],
    /// Squares strictly between two squares on a line (0 if not aligned).
    pub between: Vec<[Bitboard; 64]>,
    /// Whole line through two squares (0 if not aligned).
    pub line: Vec<[Bitboard; 64]>,
}

fn build_tables() -> Tables {
    let mut t = Tables {
        knight: [0; 64],
        king: [0; 64],
        pawn_attacks: [[0; 64]; 2],
        rays: [[0; 64]; 8],
        between: vec![[0; 64]; 64],
        line: vec![[0; 64]; 64],
    };
    let on = |f: i8, r: i8| (0..8).contains(&f) && (0..8).contains(&r);
    for sq in 0..64u8 {
        let f = file_of(sq) as i8;
        let r = rank_of(sq) as i8;
        for (df, dr) in [
            (1, 2),
            (2, 1),
            (2, -1),
            (1, -2),
            (-1, -2),
            (-2, -1),
            (-2, 1),
            (-1, 2),
        ] {
            if on(f + df, r + dr) {
                t.knight[sq as usize] |= bit(make_square((f + df) as u8, (r + dr) as u8));
            }
        }
        for (df, dr) in DIRS {
            if on(f + df, r + dr) {
                t.king[sq as usize] |= bit(make_square((f + df) as u8, (r + dr) as u8));
            }
        }
        for df in [-1, 1] {
            if on(f + df, r + 1) {
                t.pawn_attacks[0][sq as usize] |= bit(make_square((f + df) as u8, (r + 1) as u8));
            }
            if on(f + df, r - 1) {
                t.pawn_attacks[1][sq as usize] |= bit(make_square((f + df) as u8, (r - 1) as u8));
            }
        }
        for (d, (df, dr)) in DIRS.iter().enumerate() {
            let (mut ff, mut rr) = (f + df, r + dr);
            while on(ff, rr) {
                t.rays[d][sq as usize] |= bit(make_square(ff as u8, rr as u8));
                ff += df;
                rr += dr;
            }
        }
    }
    for a in 0..64usize {
        for d in 0..8 {
            let opp = (d + 4) % 8;
            for b in squares(t.rays[d][a]) {
                let b = b as usize;
                t.between[a][b] = t.rays[d][a] & t.rays[opp][b];
                t.line[a][b] = t.rays[d][a] | t.rays[opp][a] | bit(a as u8);
            }
        }
    }
    t
}

static TABLES: OnceLock<Tables> = OnceLock::new();

#[inline]
pub fn tables() -> &'static Tables {
    TABLES.get_or_init(build_tables)
}

#[inline]
fn ray_attacks(sq: Square, occ: Bitboard, d: usize) -> Bitboard {
    let t = tables();
    let ray = t.rays[d][sq as usize];
    let blockers = ray & occ;
    if blockers == 0 {
        return ray;
    }
    let b = if POSITIVE[d] {
        lsb(blockers)
    } else {
        msb(blockers)
    };
    ray ^ t.rays[d][b as usize]
}

#[inline]
pub fn bishop_attacks(sq: Square, occ: Bitboard) -> Bitboard {
    ray_attacks(sq, occ, 1)
        | ray_attacks(sq, occ, 3)
        | ray_attacks(sq, occ, 5)
        | ray_attacks(sq, occ, 7)
}

#[inline]
pub fn rook_attacks(sq: Square, occ: Bitboard) -> Bitboard {
    ray_attacks(sq, occ, 0)
        | ray_attacks(sq, occ, 2)
        | ray_attacks(sq, occ, 4)
        | ray_attacks(sq, occ, 6)
}

#[inline]
pub fn queen_attacks(sq: Square, occ: Bitboard) -> Bitboard {
    bishop_attacks(sq, occ) | rook_attacks(sq, occ)
}

#[inline]
pub fn knight_attacks(sq: Square) -> Bitboard {
    tables().knight[sq as usize]
}

#[inline]
pub fn king_attacks(sq: Square) -> Bitboard {
    tables().king[sq as usize]
}

#[inline]
pub fn pawn_attacks(color: Color, sq: Square) -> Bitboard {
    tables().pawn_attacks[color.idx()][sq as usize]
}

#[inline]
pub fn between(a: Square, b: Square) -> Bitboard {
    tables().between[a as usize][b as usize]
}

#[inline]
pub fn line(a: Square, b: Square) -> Bitboard {
    tables().line[a as usize][b as usize]
}

pub fn attacks(kind: PieceKind, color: Color, sq: Square, occ: Bitboard) -> Bitboard {
    match kind {
        PieceKind::Pawn => pawn_attacks(color, sq),
        PieceKind::Knight => knight_attacks(sq),
        PieceKind::Bishop => bishop_attacks(sq, occ),
        PieceKind::Rook => rook_attacks(sq, occ),
        PieceKind::Queen => queen_attacks(sq, occ),
        PieceKind::King => king_attacks(sq),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rook_on_empty_board_sees_14_squares() {
        assert_eq!(
            rook_attacks(parse_square("d4").unwrap(), 0).count_ones(),
            14
        );
    }

    #[test]
    fn bishop_stops_at_blocker() {
        let occ = bit(parse_square("f6").unwrap());
        let a = bishop_attacks(parse_square("d4").unwrap(), occ);
        assert!(a & bit(parse_square("f6").unwrap()) != 0);
        assert!(a & bit(parse_square("g7").unwrap()) == 0);
    }

    #[test]
    fn between_squares() {
        let b = between(parse_square("a1").unwrap(), parse_square("d4").unwrap());
        assert_eq!(b, bit(9) | bit(18));
    }
}
