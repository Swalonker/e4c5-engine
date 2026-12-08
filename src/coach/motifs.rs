//! Names the tactical idea behind a move, so the coach can talk like a coach
//! ("missed a fork") instead of like an engine ("-2.3").
//!
//! The classifier looks at the position after the move (and the rest of the
//! engine's line) and checks simple, explainable patterns in order of how
//! instructive they are.

use crate::bitboard::*;
use crate::board::Board;
use crate::eval::PIECE_VALUE;
use crate::movegen::legal_moves;
use crate::types::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Motif {
    Mate,
    BackRankMate,
    Fork,
    Pin,
    Skewer,
    DiscoveredAttack,
    HangingPiece,
    Promotion,
    TrappedPiece,
    WinsMaterial,
}

impl Motif {
    pub fn name(self) -> &'static str {
        match self {
            Motif::Mate => "checkmate",
            Motif::BackRankMate => "back-rank mate",
            Motif::Fork => "fork",
            Motif::Pin => "pin",
            Motif::Skewer => "skewer",
            Motif::DiscoveredAttack => "discovered attack",
            Motif::HangingPiece => "hanging piece",
            Motif::Promotion => "pawn promotion",
            Motif::TrappedPiece => "trapped piece",
            Motif::WinsMaterial => "winning material",
        }
    }

    /// Key used in profiles and in Lichess puzzle themes.
    pub fn key(self) -> &'static str {
        match self {
            Motif::Mate => "mate",
            Motif::BackRankMate => "backRankMate",
            Motif::Fork => "fork",
            Motif::Pin => "pin",
            Motif::Skewer => "skewer",
            Motif::DiscoveredAttack => "discoveredAttack",
            Motif::HangingPiece => "hangingPiece",
            Motif::Promotion => "promotion",
            Motif::TrappedPiece => "trappedPiece",
            Motif::WinsMaterial => "advantage",
        }
    }

    pub fn from_key(k: &str) -> Option<Motif> {
        Some(match k {
            "mate" | "mateIn1" | "mateIn2" | "mateIn3" => Motif::Mate,
            "backRankMate" => Motif::BackRankMate,
            "fork" => Motif::Fork,
            "pin" => Motif::Pin,
            "skewer" => Motif::Skewer,
            "discoveredAttack" => Motif::DiscoveredAttack,
            "hangingPiece" => Motif::HangingPiece,
            "promotion" | "advancedPawn" => Motif::Promotion,
            "trappedPiece" => Motif::TrappedPiece,
            "advantage" | "crushing" => Motif::WinsMaterial,
            _ => return None,
        })
    }
}

/// Value used when deciding whether a target is worth attacking.
fn value(kind: PieceKind) -> i32 {
    PIECE_VALUE[kind.idx()]
}

/// Is `sq` (holding a piece of `owner`) defended by `owner`?
fn defended(b: &Board, sq: Square, owner: Color) -> bool {
    // Remove the piece itself so x-rays through it don't count.
    let occ = b.occupied();
    b.attackers_to(sq, occ) & b.occ[owner.idx()] != 0
}

/// Enemy pieces attacked by the piece on `sq` that are "real targets":
/// worth more than the attacker, or undefended, or the king.
fn targets_of(b: &Board, sq: Square) -> Vec<Square> {
    let p = match b.piece_at(sq) {
        Some(p) => p,
        None => return vec![],
    };
    let att = attacks(p.kind, p.color, sq, b.occupied());
    squares(att & b.occ[p.color.flip().idx()])
        .filter(|&t| {
            let victim = b.piece_at(t).unwrap();
            victim.kind == PieceKind::King
                || value(victim.kind) > value(p.kind)
                || (!defended(b, t, victim.color) && victim.kind != PieceKind::Pawn)
        })
        .collect()
}

fn is_back_rank_mate(b: &Board) -> bool {
    // Called on a checkmated position: the mated king sits on its back rank
    // and a rook or queen gives the check along that rank.
    let k = b.king_square(b.side);
    let back = if b.side == Color::White { 0 } else { 7 };
    if rank_of(k) != back {
        return false;
    }
    let checkers = b.attackers_to(k, b.occupied()) & b.occ[b.side.flip().idx()];
    squares(checkers).any(|c| {
        matches!(
            b.piece_at(c).map(|p| p.kind),
            Some(PieceKind::Rook) | Some(PieceKind::Queen)
        ) && rank_of(c) == back
    })
}

/// Classifies the tactic that starts with `line[0]` for the side to move.
/// `gain` is how much the line wins compared to the alternatives (cp);
/// `mate` tells whether the line ends in checkmate.
pub fn classify(b: &mut Board, pv: &[Move], mate: bool) -> Vec<Motif> {
    let mut found = Vec::new();
    let Some(&first) = pv.first() else {
        return found;
    };
    let us = b.side;
    let them = us.flip();

    // Play out the line to check for mate and promotions.
    if mate {
        let mut played = 0;
        for &m in pv {
            if !legal_moves(b).contains(m) {
                break;
            }
            b.make_move(m);
            played += 1;
        }
        let mated = legal_moves(b).is_empty() && b.in_check() && b.side == them;
        let back_rank = mated && is_back_rank_mate(b);
        for _ in 0..played {
            b.unmake_move();
        }
        if back_rank {
            found.push(Motif::BackRankMate);
        }
        found.push(Motif::Mate);
    }

    let moved_kind = b
        .piece_at(first.from())
        .map(|p| p.kind)
        .unwrap_or(PieceKind::Pawn);
    let captured = if first.flag() == flag::EN_PASSANT {
        Some(PieceKind::Pawn)
    } else {
        b.piece_at(first.to()).map(|p| p.kind)
    };
    let victim_defended = captured.is_some() && defended(b, first.to(), them);

    // Our sliders' targets before the move (for discovered attacks).
    let before_targets: Vec<(Square, Vec<Square>)> = squares(b.occ[us.idx()])
        .filter(|&s| s != first.from())
        .map(|s| (s, targets_of(b, s)))
        .collect();

    b.make_move(first);
    let to = first.to();
    let gives_check = b.in_check();

    // Fork: the moved piece hits two or more real targets.
    let tg = targets_of(b, to);
    let moved_safe = !defended(b, to, them)
        || b.piece_at(to)
            .map(|p| p.kind == PieceKind::Pawn)
            .unwrap_or(false);
    if tg.len() >= 2
        && (moved_safe
            || tg
                .iter()
                .any(|&t| b.piece_at(t).map(|p| p.kind) == Some(PieceKind::King)))
    {
        found.push(Motif::Fork);
    }

    // Discovered attack: another of our pieces now hits a new real target.
    let mut discovered = false;
    for (s, before) in &before_targets {
        if b.piece_at(*s).map(|p| p.color) != Some(us) {
            continue;
        }
        let after = targets_of(b, *s);
        if after.iter().any(|t| {
            !before.contains(t)
                && b.piece_at(*t)
                    .map(|p| value(p.kind) >= 300)
                    .unwrap_or(false)
        }) {
            discovered = true;
        }
    }
    if discovered && !found.contains(&Motif::Fork) {
        found.push(Motif::DiscoveredAttack);
    }

    // Pin and skewer: a slider attacks a piece with something valuable behind it.
    if let Some(p) = b.piece_at(to) {
        if matches!(
            p.kind,
            PieceKind::Bishop | PieceKind::Rook | PieceKind::Queen
        ) {
            let occ = b.occupied();
            for front in squares(attacks(p.kind, us, to, occ) & b.occ[them.idx()]) {
                let occ2 = occ & !bit(front);
                let behind = attacks(p.kind, us, to, occ2)
                    & !attacks(p.kind, us, to, occ)
                    & b.occ[them.idx()];
                for back in squares(behind) {
                    if line(to, back) & bit(front) == 0 {
                        continue;
                    }
                    let fv = value(b.piece_at(front).unwrap().kind);
                    let bv = value(b.piece_at(back).unwrap().kind);
                    if bv > fv && fv > value(PieceKind::Pawn) {
                        if !found.contains(&Motif::Pin) {
                            found.push(Motif::Pin);
                        }
                    } else if fv > bv
                        && fv >= value(PieceKind::Rook)
                        && bv >= value(PieceKind::Knight)
                        && !found.contains(&Motif::Skewer)
                    {
                        found.push(Motif::Skewer);
                    }
                }
            }
        }
    }

    let promo =
        first.promotion().is_some() || pv.iter().step_by(2).any(|m| m.promotion().is_some());
    b.unmake_move();

    if promo {
        found.push(Motif::Promotion);
    }

    // Hanging piece: capturing something that wasn't protected (or was worth more).
    if let Some(v) = captured {
        if (!victim_defended || value(v) > value(moved_kind) + 50)
            && (found.is_empty()
                || (found.len() == 1 && found[0] == Motif::DiscoveredAttack && !gives_check))
        {
            found.push(Motif::HangingPiece);
        }
    }

    if found.is_empty() {
        found.push(Motif::WinsMaterial);
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::best_move;

    fn motifs_of_best(fen: &str, depth: u32) -> Vec<Motif> {
        let mut b = Board::from_fen(fen).unwrap();
        let r = best_move(&mut b, depth);
        let mate = r.score.abs() >= crate::search::MATE_BOUND;
        classify(&mut b, &r.pv, mate)
    }

    #[test]
    fn detects_knight_fork() {
        assert!(motifs_of_best("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", 4).contains(&Motif::Fork));
    }

    #[test]
    fn detects_back_rank_mate() {
        let m = motifs_of_best("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1", 3);
        assert!(m.contains(&Motif::BackRankMate), "{m:?}");
    }

    #[test]
    fn detects_hanging_piece() {
        let m = motifs_of_best("4k3/8/8/3n4/8/8/8/3RK3 w - - 0 1", 3);
        assert!(m.contains(&Motif::HangingPiece), "{m:?}");
    }

    #[test]
    fn detects_pin() {
        // Bb5 pins the knight on c6 to the king on e8.
        let mut b = Board::from_fen("4k3/8/2n5/8/8/8/8/4KB2 w - - 0 1").unwrap();
        let mv = crate::movegen::parse_uci_move(&mut b, "f1b5").unwrap();
        assert!(classify(&mut b, &[mv], false).contains(&Motif::Pin));
    }

    #[test]
    fn detects_skewer() {
        // Ra1+ checks the king; the queen behind it falls next.
        let mut b = Board::from_fen("q7/8/8/k7/8/8/8/5RK1 w - - 0 1").unwrap();
        let mv = crate::movegen::parse_uci_move(&mut b, "f1a1").unwrap();
        assert!(classify(&mut b, &[mv], false).contains(&Motif::Skewer));
    }
}
