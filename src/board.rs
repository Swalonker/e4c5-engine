//! Board representation: bitboards per piece plus a mailbox, with
//! incremental Zobrist hashing and make/unmake.

use crate::bitboard::*;
use crate::types::*;
use std::sync::OnceLock;

pub const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

pub const WK: u8 = 1;
pub const WQ: u8 = 2;
pub const BK: u8 = 4;
pub const BQ: u8 = 8;

struct Zobrist {
    piece: [[[u64; 64]; 6]; 2],
    castling: [u64; 16],
    ep_file: [u64; 8],
    side: u64,
}

fn zobrist() -> &'static Zobrist {
    static Z: OnceLock<Zobrist> = OnceLock::new();
    Z.get_or_init(|| {
        // xorshift64* with a fixed seed so hashes are reproducible.
        let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            s.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        let mut z = Zobrist {
            piece: [[[0; 64]; 6]; 2],
            castling: [0; 16],
            ep_file: [0; 8],
            side: 0,
        };
        for c in 0..2 {
            for k in 0..6 {
                for sq in 0..64 {
                    z.piece[c][k][sq] = next();
                }
            }
        }
        for v in z.castling.iter_mut() {
            *v = next();
        }
        for v in z.ep_file.iter_mut() {
            *v = next();
        }
        z.side = next();
        z
    })
}

/// Castling rights that survive a move touching each square.
fn castle_mask(sq: Square) -> u8 {
    match sq {
        0 => !WQ,
        4 => !(WK | WQ),
        7 => !WK,
        56 => !BQ,
        60 => !(BK | BQ),
        63 => !BK,
        _ => 0xFF,
    }
}

#[derive(Clone, Copy, Debug)]
struct Undo {
    mv: Move,
    captured: Option<Piece>,
    castling: u8,
    ep: Option<Square>,
    halfmove: u16,
    hash: u64,
}

#[derive(Clone)]
pub struct Board {
    pub pieces: [[Bitboard; 6]; 2],
    pub occ: [Bitboard; 2],
    pub mailbox: [Option<Piece>; 64],
    pub side: Color,
    pub castling: u8,
    pub ep: Option<Square>,
    pub halfmove: u16,
    pub fullmove: u16,
    pub hash: u64,
    history: Vec<Undo>,
}

#[derive(Debug)]
pub struct FenError(pub String);

impl std::fmt::Display for FenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid FEN: {}", self.0)
    }
}

impl std::error::Error for FenError {}

impl Default for Board {
    fn default() -> Self {
        Board::startpos()
    }
}

impl Board {
    fn empty() -> Board {
        Board {
            pieces: [[0; 6]; 2],
            occ: [0; 2],
            mailbox: [None; 64],
            side: Color::White,
            castling: 0,
            ep: None,
            halfmove: 0,
            fullmove: 1,
            hash: 0,
            history: Vec::with_capacity(256),
        }
    }

    pub fn startpos() -> Board {
        Board::from_fen(START_FEN).expect("start FEN is valid")
    }

    pub fn from_fen(fen: &str) -> Result<Board, FenError> {
        let mut b = Board::empty();
        let parts: Vec<&str> = fen.split_whitespace().collect();
        if parts.len() < 4 {
            return Err(FenError(format!("expected at least 4 fields: {fen}")));
        }
        let rows: Vec<&str> = parts[0].split('/').collect();
        if rows.len() != 8 {
            return Err(FenError("board must have 8 ranks".into()));
        }
        for (i, row) in rows.iter().enumerate() {
            let rank = 7 - i as u8;
            let mut file = 0u8;
            for c in row.chars() {
                if let Some(d) = c.to_digit(10) {
                    file += d as u8;
                } else {
                    let kind = PieceKind::from_char(c)
                        .ok_or_else(|| FenError(format!("bad piece {c}")))?;
                    let color = if c.is_ascii_uppercase() {
                        Color::White
                    } else {
                        Color::Black
                    };
                    if file > 7 {
                        return Err(FenError("rank too long".into()));
                    }
                    b.put(Piece::new(color, kind), make_square(file, rank));
                    file += 1;
                }
            }
            if file != 8 {
                return Err(FenError(format!("rank {} has {} files", rank + 1, file)));
            }
        }
        b.side = match parts[1] {
            "w" => Color::White,
            "b" => Color::Black,
            s => return Err(FenError(format!("bad side {s}"))),
        };
        for c in parts[2].chars() {
            b.castling |= match c {
                'K' => WK,
                'Q' => WQ,
                'k' => BK,
                'q' => BQ,
                '-' => 0,
                _ => return Err(FenError(format!("bad castling {c}"))),
            };
        }
        b.ep = if parts[3] == "-" {
            None
        } else {
            parse_square(parts[3])
        };
        if let Some(ep) = b.ep {
            if !b.ep_capturable(ep) {
                b.ep = None;
            }
        }
        b.halfmove = parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
        b.fullmove = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(1);
        if b.pieces[0][5].count_ones() != 1 || b.pieces[1][5].count_ones() != 1 {
            return Err(FenError("each side needs exactly one king".into()));
        }
        if b.is_attacked(b.king_square(b.side.flip()), b.side) {
            return Err(FenError("the side not to move is in check".into()));
        }
        b.hash = b.compute_hash();
        Ok(b)
    }

    pub fn fen(&self) -> String {
        let mut s = String::new();
        for rank in (0..8).rev() {
            let mut empty = 0;
            for file in 0..8 {
                match self.mailbox[make_square(file, rank) as usize] {
                    Some(p) => {
                        if empty > 0 {
                            s.push_str(&empty.to_string());
                            empty = 0;
                        }
                        s.push(p.to_char());
                    }
                    None => empty += 1,
                }
            }
            if empty > 0 {
                s.push_str(&empty.to_string());
            }
            if rank > 0 {
                s.push('/');
            }
        }
        s.push(' ');
        s.push(if self.side == Color::White { 'w' } else { 'b' });
        s.push(' ');
        if self.castling == 0 {
            s.push('-');
        } else {
            for (f, c) in [(WK, 'K'), (WQ, 'Q'), (BK, 'k'), (BQ, 'q')] {
                if self.castling & f != 0 {
                    s.push(c);
                }
            }
        }
        s.push(' ');
        match self.ep {
            Some(sq) => s.push_str(&square_name(sq)),
            None => s.push('-'),
        }
        s.push_str(&format!(" {} {}", self.halfmove, self.fullmove));
        s
    }

    fn compute_hash(&self) -> u64 {
        let z = zobrist();
        let mut h = 0;
        for sq in 0..64 {
            if let Some(p) = self.mailbox[sq] {
                h ^= z.piece[p.color.idx()][p.kind.idx()][sq];
            }
        }
        h ^= z.castling[self.castling as usize];
        if let Some(ep) = self.ep {
            h ^= z.ep_file[file_of(ep) as usize];
        }
        if self.side == Color::Black {
            h ^= z.side;
        }
        h
    }

    #[inline]
    fn put(&mut self, p: Piece, sq: Square) {
        self.pieces[p.color.idx()][p.kind.idx()] |= bit(sq);
        self.occ[p.color.idx()] |= bit(sq);
        self.mailbox[sq as usize] = Some(p);
    }

    #[inline]
    fn remove(&mut self, sq: Square) -> Option<Piece> {
        let p = self.mailbox[sq as usize]?;
        self.pieces[p.color.idx()][p.kind.idx()] &= !bit(sq);
        self.occ[p.color.idx()] &= !bit(sq);
        self.mailbox[sq as usize] = None;
        Some(p)
    }

    #[inline]
    pub fn occupied(&self) -> Bitboard {
        self.occ[0] | self.occ[1]
    }

    #[inline]
    pub fn piece_bb(&self, color: Color, kind: PieceKind) -> Bitboard {
        self.pieces[color.idx()][kind.idx()]
    }

    #[inline]
    pub fn piece_at(&self, sq: Square) -> Option<Piece> {
        self.mailbox[sq as usize]
    }

    #[inline]
    pub fn king_square(&self, color: Color) -> Square {
        lsb(self.pieces[color.idx()][PieceKind::King.idx()])
    }

    /// All pieces of both colours attacking `sq` given occupancy `occ`.
    pub fn attackers_to(&self, sq: Square, occ: Bitboard) -> Bitboard {
        let p = &self.pieces;
        let bishops = p[0][2] | p[0][4] | p[1][2] | p[1][4];
        let rooks = p[0][3] | p[0][4] | p[1][3] | p[1][4];
        (pawn_attacks(Color::Black, sq) & p[0][0])
            | (pawn_attacks(Color::White, sq) & p[1][0])
            | (knight_attacks(sq) & (p[0][1] | p[1][1]))
            | (king_attacks(sq) & (p[0][5] | p[1][5]))
            | (bishop_attacks(sq, occ) & bishops)
            | (rook_attacks(sq, occ) & rooks)
    }

    #[inline]
    pub fn is_attacked(&self, sq: Square, by: Color) -> bool {
        self.attackers_to(sq, self.occupied()) & self.occ[by.idx()] != 0
    }

    #[inline]
    pub fn in_check(&self) -> bool {
        self.is_attacked(self.king_square(self.side), self.side.flip())
    }

    /// Whether a pawn of the side to move could capture en passant on `ep`.
    fn ep_capturable(&self, ep: Square) -> bool {
        pawn_attacks(self.side.flip(), ep) & self.piece_bb(self.side, PieceKind::Pawn) != 0
    }

    /// Plays a pseudo-legal move. Use `is_legal_after` / movegen to filter.
    pub fn make_move(&mut self, mv: Move) {
        let z = zobrist();
        let us = self.side;
        let them = us.flip();
        let from = mv.from();
        let to = mv.to();
        let moving = self.mailbox[from as usize].expect("no piece on from-square");
        let mut undo = Undo {
            mv,
            captured: None,
            castling: self.castling,
            ep: self.ep,
            halfmove: self.halfmove,
            hash: self.hash,
        };

        let mut h = self.hash;
        h ^= z.castling[self.castling as usize];
        if let Some(ep) = self.ep {
            h ^= z.ep_file[file_of(ep) as usize];
        }

        self.halfmove += 1;

        // Captures.
        let cap_sq = if mv.flag() == flag::EN_PASSANT {
            if us == Color::White {
                to - 8
            } else {
                to + 8
            }
        } else {
            to
        };
        if let Some(cap) = self.remove(cap_sq) {
            h ^= z.piece[cap.color.idx()][cap.kind.idx()][cap_sq as usize];
            undo.captured = Some(cap);
            self.halfmove = 0;
        }

        // Move the piece (with promotion).
        self.remove(from);
        h ^= z.piece[us.idx()][moving.kind.idx()][from as usize];
        let placed = match mv.promotion() {
            Some(k) => Piece::new(us, k),
            None => moving,
        };
        self.put(placed, to);
        h ^= z.piece[us.idx()][placed.kind.idx()][to as usize];

        if moving.kind == PieceKind::Pawn {
            self.halfmove = 0;
        }

        // Castling: move the rook too.
        if mv.flag() == flag::CASTLE {
            let (rf, rt) = match to {
                6 => (7, 5),
                2 => (0, 3),
                62 => (63, 61),
                58 => (56, 59),
                _ => unreachable!("bad castle target"),
            };
            let rook = self.remove(rf).expect("castling rook");
            self.put(rook, rt);
            h ^= z.piece[us.idx()][3][rf as usize] ^ z.piece[us.idx()][3][rt as usize];
        }

        self.castling &= castle_mask(from) & castle_mask(to);
        h ^= z.castling[self.castling as usize];

        self.side = them;
        self.ep = None;
        if mv.flag() == flag::DOUBLE_PUSH {
            let ep = if us == Color::White {
                from + 8
            } else {
                from - 8
            };
            if self.ep_capturable(ep) {
                self.ep = Some(ep);
                h ^= z.ep_file[file_of(ep) as usize];
            }
        }
        h ^= z.side;
        if us == Color::Black {
            self.fullmove += 1;
        }
        self.hash = h;
        self.history.push(undo);
    }

    pub fn unmake_move(&mut self) {
        let u = self.history.pop().expect("unmake with empty history");
        let mv = u.mv;
        self.side = self.side.flip();
        let us = self.side;
        if us == Color::Black {
            self.fullmove -= 1;
        }
        if mv.is_null() {
            self.ep = u.ep;
            self.hash = u.hash;
            self.halfmove = u.halfmove;
            return;
        }
        let from = mv.from();
        let to = mv.to();
        let placed = self.remove(to).expect("piece on to-square");
        let original = if mv.promotion().is_some() {
            Piece::new(us, PieceKind::Pawn)
        } else {
            placed
        };
        self.put(original, from);
        if mv.flag() == flag::CASTLE {
            let (rf, rt) = match to {
                6 => (7, 5),
                2 => (0, 3),
                62 => (63, 61),
                58 => (56, 59),
                _ => unreachable!(),
            };
            let rook = self.remove(rt).expect("castled rook");
            self.put(rook, rf);
        }
        if let Some(cap) = u.captured {
            let cap_sq = if mv.flag() == flag::EN_PASSANT {
                if us == Color::White {
                    to - 8
                } else {
                    to + 8
                }
            } else {
                to
            };
            self.put(cap, cap_sq);
        }
        self.castling = u.castling;
        self.ep = u.ep;
        self.halfmove = u.halfmove;
        self.hash = u.hash;
    }

    /// Passes the turn (used by null-move pruning).
    pub fn make_null(&mut self) {
        let z = zobrist();
        self.history.push(Undo {
            mv: Move::NULL,
            captured: None,
            castling: self.castling,
            ep: self.ep,
            halfmove: self.halfmove,
            hash: self.hash,
        });
        if let Some(ep) = self.ep {
            self.hash ^= z.ep_file[file_of(ep) as usize];
        }
        self.ep = None;
        self.hash ^= z.side;
        self.halfmove += 1;
        if self.side == Color::Black {
            self.fullmove += 1;
        }
        self.side = self.side.flip();
    }

    /// Number of plies played since the board was set up.
    pub fn ply_count(&self) -> usize {
        self.history.len()
    }

    pub fn last_move(&self) -> Option<Move> {
        self.history.last().map(|u| u.mv)
    }

    /// Piece captured by the last move, if any.
    pub fn last_captured(&self) -> Option<Piece> {
        self.history.last().and_then(|u| u.captured)
    }

    /// True if the current position occurred before (since the last
    /// irreversible move). One earlier occurrence counts as a draw in search.
    pub fn is_repetition(&self) -> bool {
        let n = self.history.len();
        let limit = (self.halfmove as usize).min(n);
        let mut i = 2;
        while i <= limit {
            if self.history[n - i].hash == self.hash {
                return true;
            }
            i += 2;
        }
        false
    }

    /// How many times the current position has occurred (including now).
    pub fn repetition_count(&self) -> usize {
        let n = self.history.len();
        let limit = (self.halfmove as usize).min(n);
        let mut count = 1;
        let mut i = 2;
        while i <= limit {
            if self.history[n - i].hash == self.hash {
                count += 1;
            }
            i += 2;
        }
        count
    }

    /// Fifty-move rule or insufficient material.
    pub fn is_draw_by_rule(&self) -> bool {
        if self.halfmove >= 100 {
            return true;
        }
        self.insufficient_material()
    }

    pub fn insufficient_material(&self) -> bool {
        let p = &self.pieces;
        if p[0][0] | p[1][0] | p[0][3] | p[1][3] | p[0][4] | p[1][4] != 0 {
            return false;
        }
        let minors = (p[0][1] | p[0][2] | p[1][1] | p[1][2]).count_ones();
        minors <= 1
    }

    /// Material of non-pawn pieces for `color` (used for null-move safety and phase).
    pub fn has_non_pawn_material(&self, color: Color) -> bool {
        let p = &self.pieces[color.idx()];
        p[1] | p[2] | p[3] | p[4] != 0
    }

    /// Pretty board for debugging.
    pub fn ascii(&self) -> String {
        let mut s = String::new();
        for rank in (0..8).rev() {
            s.push_str(&format!("{} ", rank + 1));
            for file in 0..8 {
                let c = self.mailbox[make_square(file, rank) as usize]
                    .map(|p| p.to_char())
                    .unwrap_or('.');
                s.push(c);
                s.push(' ');
            }
            s.push('\n');
        }
        s.push_str("  a b c d e f g h\n");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fen_roundtrip() {
        for fen in [
            START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        ] {
            assert_eq!(Board::from_fen(fen).unwrap().fen(), fen);
        }
    }

    #[test]
    fn rejects_bad_fen() {
        assert!(Board::from_fen("8/8/8/8/8/8/8/8 w - - 0 1").is_err());
        assert!(Board::from_fen("garbage").is_err());
    }
}
