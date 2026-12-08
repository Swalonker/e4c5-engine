//! Shared analysis helpers for the coach: material counts and
//! "is there a tactic here?" detection.

use super::motifs::{classify, Motif};
use crate::board::Board;
use crate::eval::PIECE_VALUE;
use crate::search::{RootScore, Searcher, MATE_BOUND};
use crate::types::*;
use serde::Serialize;

/// Material balance (pawn = 100) from the side to move's point of view.
pub fn material(b: &Board) -> i32 {
    let mut s = 0;
    for k in 0..5 {
        s += PIECE_VALUE[k]
            * (b.pieces[b.side.idx()][k].count_ones() as i32
                - b.pieces[b.side.flip().idx()][k].count_ones() as i32);
    }
    s
}

/// A winning idea for the side to move.
#[derive(Clone, Debug, Serialize)]
pub struct Tactic {
    #[serde(serialize_with = "ser_move")]
    pub mv: Move,
    #[serde(serialize_with = "ser_moves")]
    pub pv: Vec<Move>,
    /// How much better the best move is than the next best (cp).
    pub gain: i32,
    pub score: i32,
    pub mate: bool,
    pub motifs: Vec<Motif>,
}

pub fn ser_move<S: serde::Serializer>(m: &Move, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&m.uci())
}

pub fn ser_moves<S: serde::Serializer>(m: &[Move], s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = s.serialize_seq(Some(m.len()))?;
    for x in m {
        seq.serialize_element(&x.uci())?;
    }
    seq.end()
}

/// Minimum edge over the second-best move for a position to count as a tactic.
pub const TACTIC_GAIN: i32 = 150;

/// Looks for a tactic given already-computed root scores.
pub fn tactic_from_scores(b: &mut Board, scores: &[RootScore]) -> Option<Tactic> {
    let best = scores.first()?;
    let mate = best.score >= MATE_BOUND;
    let second = scores
        .get(1)
        .map(|s| s.score)
        .unwrap_or(-crate::search::INF);
    let gain = (best.score - second).min(10_000);
    if gain < TACTIC_GAIN && !(mate && second < MATE_BOUND) {
        return None;
    }
    // A plain recapture is not a tactic: compare with the material before the
    // opponent's last capture.
    let baseline = material(b)
        + b.last_captured()
            .map(|p| PIECE_VALUE[p.kind.idx()])
            .unwrap_or(0);
    if !mate && best.score - baseline < TACTIC_GAIN {
        return None;
    }
    let motifs = classify(b, &best.pv, mate);
    Some(Tactic {
        mv: best.mv,
        pv: best.pv.clone(),
        gain,
        score: best.score,
        mate,
        motifs,
    })
}

/// Searches the position and returns the tactic for the side to move, if any.
pub fn find_tactic(searcher: &mut Searcher, b: &mut Board, depth: u32) -> Option<Tactic> {
    if crate::movegen::legal_moves(b).len() < 2 {
        return None;
    }
    let scores = searcher.score_root_moves(b, depth, TACTIC_GAIN);
    tactic_from_scores(b, &scores)
}

/// Winning chances in [0, 1] for a centipawn score (logistic, Lichess-style).
pub fn win_chance(cp: i32) -> f64 {
    if cp >= MATE_BOUND {
        return 1.0;
    }
    if cp <= -MATE_BOUND {
        return 0.0;
    }
    1.0 / (1.0 + (-0.00368208 * cp as f64).exp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::SearchConfig;

    #[test]
    fn finds_fork_tactic() {
        let mut b = Board::from_fen("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1").unwrap();
        let mut s = Searcher::new(SearchConfig::default(), 4);
        let t = find_tactic(&mut s, &mut b, 4).expect("tactic");
        assert_eq!(t.mv.uci(), "b5c7");
        assert!(t.motifs.contains(&Motif::Fork));
    }

    #[test]
    fn quiet_opening_has_no_tactic() {
        let mut b = Board::startpos();
        let mut s = Searcher::new(SearchConfig::default(), 4);
        assert!(find_tactic(&mut s, &mut b, 3).is_none());
    }

    #[test]
    fn recapture_is_not_a_tactic() {
        // 1.e4 d5 2.exd5: Black just lost a pawn and recaptures with the queen.
        let mut b = Board::startpos();
        for m in ["e2e4", "d7d5", "e4d5"] {
            let mv = crate::movegen::parse_uci_move(&mut b, m).unwrap();
            b.make_move(mv);
        }
        let mut s = Searcher::new(SearchConfig::default(), 4);
        assert!(find_tactic(&mut s, &mut b, 4).is_none());
    }
}
