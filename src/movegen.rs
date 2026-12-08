//! Move generation. Moves are generated pseudo-legally and filtered by
//! playing them and checking that the mover's king is not attacked.

use crate::bitboard::*;
use crate::board::*;
use crate::types::*;

/// Fixed-capacity move list (no heap allocation in the search).
#[derive(Clone)]
pub struct MoveList {
    moves: [Move; 256],
    len: usize,
}

impl Default for MoveList {
    fn default() -> Self {
        MoveList {
            moves: [Move::NULL; 256],
            len: 0,
        }
    }
}

impl MoveList {
    #[inline]
    pub fn push(&mut self, m: Move) {
        self.moves[self.len] = m;
        self.len += 1;
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    #[inline]
    pub fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [Move] {
        &mut self.moves[..self.len]
    }
    pub fn contains(&self, m: Move) -> bool {
        self.as_slice().contains(&m)
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Move> {
        self.as_slice().iter()
    }
}

fn push_pawn_moves(list: &mut MoveList, from: Square, to: Square, promo_rank: bool) {
    if promo_rank {
        for k in [
            PieceKind::Queen,
            PieceKind::Knight,
            PieceKind::Rook,
            PieceKind::Bishop,
        ] {
            list.push(Move::promo(from, to, k));
        }
    } else {
        list.push(Move::new(from, to, flag::QUIET));
    }
}

/// Generates pseudo-legal moves. With `captures_only`, only captures and
/// queen promotions (what quiescence search needs).
pub fn generate_pseudo(b: &Board, list: &mut MoveList, captures_only: bool) {
    let us = b.side;
    let them = us.flip();
    let own = b.occ[us.idx()];
    let enemy = b.occ[them.idx()];
    let occ = own | enemy;
    let targets = if captures_only { enemy } else { !own };

    // Pawns.
    let pawns = b.piece_bb(us, PieceKind::Pawn);
    let (up, start_rank, promo_from) = match us {
        Color::White => (8i8, RANK_2, RANK_7),
        Color::Black => (-8i8, RANK_7, RANK_2),
    };
    for from in squares(pawns) {
        let promo = bit(from) & promo_from != 0;
        let one = (from as i8 + up) as Square;
        if occ & bit(one) == 0 {
            if promo {
                if captures_only {
                    list.push(Move::promo(from, one, PieceKind::Queen));
                } else {
                    push_pawn_moves(list, from, one, true);
                }
            } else if !captures_only {
                list.push(Move::new(from, one, flag::QUIET));
                if bit(from) & start_rank != 0 {
                    let two = (one as i8 + up) as Square;
                    if occ & bit(two) == 0 {
                        list.push(Move::new(from, two, flag::DOUBLE_PUSH));
                    }
                }
            }
        }
        for to in squares(pawn_attacks(us, from) & enemy) {
            if promo && captures_only {
                list.push(Move::promo(from, to, PieceKind::Queen));
            } else {
                push_pawn_moves(list, from, to, promo);
            }
        }
        if let Some(ep) = b.ep {
            if pawn_attacks(us, from) & bit(ep) != 0 {
                list.push(Move::new(from, ep, flag::EN_PASSANT));
            }
        }
    }

    // Pieces.
    for kind in [
        PieceKind::Knight,
        PieceKind::Bishop,
        PieceKind::Rook,
        PieceKind::Queen,
        PieceKind::King,
    ] {
        for from in squares(b.piece_bb(us, kind)) {
            for to in squares(attacks(kind, us, from, occ) & targets) {
                list.push(Move::new(from, to, flag::QUIET));
            }
        }
    }

    // Castling.
    if !captures_only && b.castling != 0 {
        let (k_right, q_right, base) = match us {
            Color::White => (WK, WQ, 0u8),
            Color::Black => (BK, BQ, 56u8),
        };
        let king = base + 4;
        if b.castling & k_right != 0
            && occ & (bit(base + 5) | bit(base + 6)) == 0
            && !b.is_attacked(king, them)
            && !b.is_attacked(base + 5, them)
            && !b.is_attacked(base + 6, them)
        {
            list.push(Move::new(king, base + 6, flag::CASTLE));
        }
        if b.castling & q_right != 0
            && occ & (bit(base + 1) | bit(base + 2) | bit(base + 3)) == 0
            && !b.is_attacked(king, them)
            && !b.is_attacked(base + 3, them)
            && !b.is_attacked(base + 2, them)
        {
            list.push(Move::new(king, base + 2, flag::CASTLE));
        }
    }
}

/// True if the side that just moved left its own king in check.
#[inline]
pub fn left_king_in_check(b: &Board) -> bool {
    let mover = b.side.flip();
    b.is_attacked(b.king_square(mover), b.side)
}

/// All legal moves in the position.
pub fn legal_moves(b: &mut Board) -> MoveList {
    let mut pseudo = MoveList::default();
    generate_pseudo(b, &mut pseudo, false);
    let mut legal = MoveList::default();
    for &m in pseudo.iter() {
        b.make_move(m);
        if !left_king_in_check(b) {
            legal.push(m);
        }
        b.unmake_move();
    }
    legal
}

/// Finds the legal move matching a UCI string like "e2e4" or "e7e8q".
pub fn parse_uci_move(b: &mut Board, s: &str) -> Option<Move> {
    legal_moves(b).iter().copied().find(|m| m.uci() == s)
}

/// Counts leaf nodes at `depth` (the standard move generator correctness test).
pub fn perft(b: &mut Board, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let mut list = MoveList::default();
    generate_pseudo(b, &mut list, false);
    let mut n = 0;
    for &m in list.iter() {
        b.make_move(m);
        if !left_king_in_check(b) {
            n += if depth == 1 { 1 } else { perft(b, depth - 1) };
        }
        b.unmake_move();
    }
    n
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameResult {
    Ongoing,
    WhiteWins,
    BlackWins,
    Draw(&'static str),
}

/// Game state from the rules (mate, stalemate, 50 moves, material, threefold).
pub fn game_result(b: &mut Board, threefold: bool) -> GameResult {
    if legal_moves(b).is_empty() {
        return if b.in_check() {
            if b.side == Color::White {
                GameResult::BlackWins
            } else {
                GameResult::WhiteWins
            }
        } else {
            GameResult::Draw("stalemate")
        };
    }
    if b.halfmove >= 100 {
        return GameResult::Draw("fifty-move rule");
    }
    if b.insufficient_material() {
        return GameResult::Draw("insufficient material");
    }
    if threefold && b.repetition_count() >= 3 {
        return GameResult::Draw("threefold repetition");
    }
    GameResult::Ongoing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perft_fen(fen: &str, depth: u32) -> u64 {
        perft(&mut Board::from_fen(fen).unwrap(), depth)
    }

    // Reference numbers from the Chess Programming Wiki perft results page.
    #[test]
    fn perft_startpos() {
        assert_eq!(perft_fen(START_FEN, 1), 20);
        assert_eq!(perft_fen(START_FEN, 2), 400);
        assert_eq!(perft_fen(START_FEN, 3), 8_902);
        assert_eq!(perft_fen(START_FEN, 4), 197_281);
    }

    #[test]
    fn perft_kiwipete() {
        let fen = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";
        assert_eq!(perft_fen(fen, 1), 48);
        assert_eq!(perft_fen(fen, 2), 2_039);
        assert_eq!(perft_fen(fen, 3), 97_862);
    }

    #[test]
    fn perft_position3() {
        let fen = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";
        assert_eq!(perft_fen(fen, 4), 43_238);
        assert_eq!(perft_fen(fen, 5), 674_624);
    }

    #[test]
    fn perft_position4() {
        let fen = "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1";
        assert_eq!(perft_fen(fen, 3), 9_467);
    }

    #[test]
    fn perft_position5() {
        let fen = "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8";
        assert_eq!(perft_fen(fen, 3), 62_379);
    }

    #[test]
    fn checkmate_detected() {
        let mut b =
            Board::from_fen("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3")
                .unwrap();
        assert_eq!(game_result(&mut b, true), GameResult::BlackWins);
    }

    #[test]
    fn hash_is_restored_after_unmake() {
        let mut b =
            Board::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
                .unwrap();
        let h = b.hash;
        for m in legal_moves(&mut b).iter() {
            b.make_move(*m);
            let fresh = Board::from_fen(&b.fen()).unwrap();
            assert_eq!(b.hash, fresh.hash, "incremental hash differs after {m}");
            b.unmake_move();
            assert_eq!(b.hash, h);
        }
    }
}
