//! Puzzle moments: during a game, spot when the position holds the same idea
//! as a puzzle the player practised, announce it, and check their answer.
//!
//! Similarity is deliberately explainable. A puzzle matches when the winning
//! idea has the same motif, and the score grows when the same piece does the
//! work, it hits the same kinds of targets, and the material on the board
//! looks alike.

use super::analysis::{find_tactic, Tactic};
use super::motifs::{classify, Motif};
use super::profile::{Profile, Puzzle};
use crate::bitboard::*;
use crate::board::Board;
use crate::movegen::parse_uci_move;
use crate::search::Searcher;
use crate::types::*;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Moment {
    pub puzzle_id: String,
    pub motif: Motif,
    /// 0..1, how much the position looks like the puzzle.
    pub similarity: f64,
    #[serde(serialize_with = "super::analysis::ser_move")]
    pub solution: Move,
    #[serde(serialize_with = "super::analysis::ser_moves")]
    pub line: Vec<Move>,
    /// Text for the big banner.
    pub announcement: String,
    /// A gentle hint if the player is stuck.
    pub hint: String,
}

pub const MIN_SIMILARITY: f64 = 0.5;

/// Features of a tactic used for matching.
#[derive(Debug, Clone)]
struct Shape {
    motifs: Vec<Motif>,
    piece: PieceKind,
    targets: Vec<PieceKind>,
    material: [i32; 5],
}

fn shape_of(b: &mut Board, line: &[Move], mate: bool) -> Option<Shape> {
    let first = *line.first()?;
    let piece = b.piece_at(first.from())?.kind;
    let motifs = classify(b, line, mate);
    b.make_move(first);
    let p = b.piece_at(first.to())?;
    let att = attacks(p.kind, p.color, first.to(), b.occupied()) & b.occ[p.color.flip().idx()];
    let mut targets: Vec<PieceKind> = squares(att)
        .filter_map(|s| b.piece_at(s).map(|x| x.kind))
        .collect();
    b.unmake_move();
    targets.sort();
    targets.dedup();
    let mut material = [0; 5];
    for (k, m) in material.iter_mut().enumerate() {
        *m = (b.pieces[0][k].count_ones() + b.pieces[1][k].count_ones()) as i32;
    }
    Some(Shape {
        motifs,
        piece,
        targets,
        material,
    })
}

fn similarity(a: &Shape, b: &Shape) -> f64 {
    if !a.motifs.iter().any(|m| b.motifs.contains(m)) {
        return 0.0;
    }
    let mut s = 0.4;
    if a.piece == b.piece {
        s += 0.25;
    }
    let inter = a.targets.iter().filter(|t| b.targets.contains(t)).count() as f64;
    let union = (a.targets.len() + b.targets.len()) as f64 - inter;
    if union > 0.0 {
        s += 0.2 * inter / union;
    }
    let diff: i32 = a
        .material
        .iter()
        .zip(b.material.iter())
        .map(|(x, y)| (x - y).abs())
        .sum();
    let total: i32 = a
        .material
        .iter()
        .chain(b.material.iter())
        .sum::<i32>()
        .max(1);
    s += 0.15 * (1.0 - diff as f64 / total as f64);
    s.min(1.0)
}

/// Shape of a practised puzzle's solution.
fn puzzle_shape(p: &Puzzle) -> Option<Shape> {
    let mut b = Board::from_fen(&p.fen).ok()?;
    let mut line = Vec::new();
    let mut tmp = b.clone();
    for s in &p.moves {
        let m = parse_uci_move(&mut tmp, s)?;
        tmp.make_move(m);
        line.push(m);
    }
    let mate = p
        .themes
        .iter()
        .any(|t| t.starts_with("mate") || t == "backRankMate");
    let mut shape = shape_of(&mut b, &line, mate)?;
    // Trust the puzzle's own theme tags as well as our classifier.
    for t in &p.themes {
        if let Some(m) = Motif::from_key(t) {
            shape.motifs.push(m);
        }
    }
    shape.motifs.sort();
    shape.motifs.dedup();
    Some(shape)
}

/// Checks the current position (player to move) for a puzzle moment.
pub fn detect(
    searcher: &mut Searcher,
    b: &mut Board,
    profile: &Profile,
    depth: u32,
) -> Option<Moment> {
    if profile.puzzles.is_empty() {
        return None;
    }
    let tactic: Tactic = find_tactic(searcher, b, depth)?;
    let here = shape_of(b, &tactic.pv, tactic.mate)?;
    let mut best: Option<(f64, &Puzzle, Motif)> = None;
    for p in &profile.puzzles {
        let Some(shape) = puzzle_shape(p) else {
            continue;
        };
        let sim = similarity(&here, &shape);
        if sim >= MIN_SIMILARITY && best.as_ref().map(|b| sim > b.0).unwrap_or(true) {
            let motif = here
                .motifs
                .iter()
                .copied()
                .find(|m| shape.motifs.contains(m))
                .unwrap();
            best = Some((sim, p, motif));
        }
    }
    let (sim, p, motif) = best?;
    let piece = b
        .piece_at(tactic.mv.from())
        .map(|x| x.kind.name())
        .unwrap_or("pieces");
    Some(Moment {
        puzzle_id: p.id.clone(),
        motif,
        similarity: (sim * 100.0).round() / 100.0,
        solution: tactic.mv,
        line: tactic.pv.clone(),
        announcement: format!(
            "Puzzle moment! You've seen this idea before: there's a {} on the board.",
            motif.name()
        ),
        hint: format!("Look at what your {piece} can do."),
    })
}

/// Whether the move the player chose solves the moment. Another move that
/// wins just as much also counts.
pub fn is_solved(searcher: &mut Searcher, b: &mut Board, moment: &Moment, played: Move) -> bool {
    if played == moment.solution {
        return true;
    }
    let scores = searcher.score_root_moves(b, 4, 50);
    let best = scores[0].score;
    scores
        .iter()
        .any(|s| s.mv == played && s.exact && best - s.score <= 30)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::SearchConfig;

    fn profile_with_fork_puzzle() -> Profile {
        let mut p = Profile::new("me", 1200.0);
        // Knight fork of king and rook, practised earlier.
        p.puzzles.push(Puzzle {
            id: "fork-1".into(),
            fen: "r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1".into(),
            moves: vec!["b5c7".into(), "e8d7".into(), "c7a8".into()],
            themes: vec!["fork".into()],
        });
        p
    }

    #[test]
    fn recognises_a_similar_fork() {
        // Different squares, same idea: Nc7+ forks the king on e8 and the rook on a6.
        let mut b2 = Board::from_fen("4k3/8/r7/3N4/8/8/8/4K3 w - - 0 1").unwrap();
        let mut s = Searcher::new(SearchConfig::default(), 4);
        let m = detect(&mut s, &mut b2, &profile_with_fork_puzzle(), 4).expect("moment");
        assert_eq!(m.puzzle_id, "fork-1");
        assert_eq!(m.motif, Motif::Fork);
        assert_eq!(m.solution.uci(), "d5c7");
        assert!(m.similarity >= 0.8);
        let solution = m.solution;
        assert!(is_solved(&mut s, &mut b2, &m, solution));
        let wrong = parse_uci_move(&mut b2, "e1d2").unwrap();
        assert!(!is_solved(&mut s, &mut b2, &m, wrong));
    }

    #[test]
    fn no_moment_without_matching_theme() {
        let mut p = profile_with_fork_puzzle();
        p.puzzles[0].themes = vec!["backRankMate".into()];
        p.puzzles[0].fen = "6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1".into();
        p.puzzles[0].moves = vec!["d1d8".into()];
        let mut b = Board::from_fen("4k3/8/r7/3N4/8/8/8/4K3 w - - 0 1").unwrap();
        let mut s = Searcher::new(SearchConfig::default(), 4);
        assert!(detect(&mut s, &mut b, &p, 4).is_none());
    }
}
