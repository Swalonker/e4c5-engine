//! Basic chess types: colours, pieces, squares and moves.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    White = 0,
    Black = 1,
}

impl Color {
    #[inline]
    pub fn flip(self) -> Color {
        match self {
            Color::White => Color::Black,
            Color::Black => Color::White,
        }
    }
    #[inline]
    pub fn idx(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PieceKind {
    Pawn = 0,
    Knight = 1,
    Bishop = 2,
    Rook = 3,
    Queen = 4,
    King = 5,
}

pub const ALL_KINDS: [PieceKind; 6] = [
    PieceKind::Pawn,
    PieceKind::Knight,
    PieceKind::Bishop,
    PieceKind::Rook,
    PieceKind::Queen,
    PieceKind::King,
];

impl PieceKind {
    #[inline]
    pub fn idx(self) -> usize {
        self as usize
    }
    pub fn from_idx(i: usize) -> PieceKind {
        ALL_KINDS[i]
    }
    pub fn to_char(self) -> char {
        ['p', 'n', 'b', 'r', 'q', 'k'][self.idx()]
    }
    pub fn from_char(c: char) -> Option<PieceKind> {
        Some(match c.to_ascii_lowercase() {
            'p' => PieceKind::Pawn,
            'n' => PieceKind::Knight,
            'b' => PieceKind::Bishop,
            'r' => PieceKind::Rook,
            'q' => PieceKind::Queen,
            'k' => PieceKind::King,
            _ => return None,
        })
    }
    /// Human readable name, used by the coach's explanations.
    pub fn name(self) -> &'static str {
        ["pawn", "knight", "bishop", "rook", "queen", "king"][self.idx()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Piece {
    pub color: Color,
    pub kind: PieceKind,
}

impl Piece {
    pub fn new(color: Color, kind: PieceKind) -> Piece {
        Piece { color, kind }
    }
    pub fn to_char(self) -> char {
        let c = self.kind.to_char();
        if self.color == Color::White {
            c.to_ascii_uppercase()
        } else {
            c
        }
    }
}

/// Square index 0..64, a1 = 0, b1 = 1, ..., h8 = 63.
pub type Square = u8;

#[inline]
pub fn file_of(sq: Square) -> u8 {
    sq & 7
}
#[inline]
pub fn rank_of(sq: Square) -> u8 {
    sq >> 3
}
#[inline]
pub fn make_square(file: u8, rank: u8) -> Square {
    rank * 8 + file
}

pub fn square_name(sq: Square) -> String {
    let f = (b'a' + file_of(sq)) as char;
    let r = (b'1' + rank_of(sq)) as char;
    format!("{}{}", f, r)
}

pub fn parse_square(s: &str) -> Option<Square> {
    let b = s.as_bytes();
    if b.len() != 2 {
        return None;
    }
    let f = b[0].wrapping_sub(b'a');
    let r = b[1].wrapping_sub(b'1');
    if f < 8 && r < 8 {
        Some(make_square(f, r))
    } else {
        None
    }
}

/// Move flags.
pub mod flag {
    pub const QUIET: u8 = 0;
    pub const DOUBLE_PUSH: u8 = 1;
    pub const CASTLE: u8 = 2;
    pub const EN_PASSANT: u8 = 3;
    pub const PROMOTION: u8 = 4;
}

/// A move packed into 32 bits: from (6) | to (6) | flag (3) | promotion kind (3).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Move(pub u32);

impl Move {
    pub const NULL: Move = Move(0);

    #[inline]
    pub fn new(from: Square, to: Square, flag: u8) -> Move {
        Move(from as u32 | (to as u32) << 6 | (flag as u32) << 12)
    }
    #[inline]
    pub fn promo(from: Square, to: Square, kind: PieceKind) -> Move {
        Move(from as u32 | (to as u32) << 6 | (flag::PROMOTION as u32) << 12 | (kind as u32) << 15)
    }
    #[inline]
    pub fn from(self) -> Square {
        (self.0 & 63) as Square
    }
    #[inline]
    pub fn to(self) -> Square {
        ((self.0 >> 6) & 63) as Square
    }
    #[inline]
    pub fn flag(self) -> u8 {
        ((self.0 >> 12) & 7) as u8
    }
    #[inline]
    pub fn promotion(self) -> Option<PieceKind> {
        if self.flag() == flag::PROMOTION {
            Some(PieceKind::from_idx(((self.0 >> 15) & 7) as usize))
        } else {
            None
        }
    }
    #[inline]
    pub fn is_null(self) -> bool {
        self.0 == 0
    }
    /// Long algebraic notation used by UCI, e.g. "e2e4", "e7e8q".
    pub fn uci(self) -> String {
        if self.is_null() {
            return "0000".to_string();
        }
        let mut s = format!("{}{}", square_name(self.from()), square_name(self.to()));
        if let Some(k) = self.promotion() {
            s.push(k.to_char());
        }
        s
    }
}

impl fmt::Debug for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.uci())
    }
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.uci())
    }
}
