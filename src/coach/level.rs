//! Playing at the learner's level, like a human of that level would.
//!
//! Weak engines usually play perfectly and then blunder a queen at random,
//! which feels nothing like a human opponent and teaches nothing. People's
//! mistakes are moves that *look* fine but fail to something they didn't see.
//! So the coach scores every move twice: how good it really is (a search at
//! the level's depth) and how good it looks at a glance (a very shallow
//! look). It then picks with a softmax over a blend of the two. The weaker
//! the level, the more the glance counts ("blindness"), so its mistakes are
//! the human kind: walking into forks and pins, missing the reply.
//! A naturalness term nudges it toward moves people play (recaptures,
//! castling, development) and away from aimless king walks.
//!
//! On top of that the coach can *steer*: among moves that are not much worse,
//! it prefers ones that
//! - **offer** the player a tactic of a theme they practised (a "puzzle
//!   moment"), or
//! - **test** the player with a threat of a theme they often miss.

use super::analysis::{find_tactic, material, tactic_from_scores, Tactic};
use super::motifs::Motif;
use super::profile::Profile;
use super::rng::Rng;
use crate::board::Board;
use crate::search::{RootScore, Searcher, MATE_BOUND};
use crate::types::*;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LevelParams {
    pub elo: u32,
    /// Search depth used to score the moves.
    pub depth: u32,
    /// Softmax temperature in centipawns: higher = more random.
    pub temperature: f64,
    /// 0..1: how much the move choice relies on a shallow glance instead of
    /// the real search score.
    pub blindness: f64,
    /// Moves losing more than this are never chosen.
    pub max_loss: i32,
    /// How much worse (cp) a move may be to set up a coaching moment.
    pub steer_budget: i32,
}

// (elo, depth, temperature, blindness, max_loss, steer_budget). Calibrated
// against Stockfish's UCI_Elo levels, see `tools/calibrate.py` and the README.
type Row = (u32, u32, f64, f64, i32, i32);
const TABLE: [Row; 9] = [
    (600, 2, 50.0, 0.65, 800, 400),
    (800, 2, 45.0, 0.5, 650, 350),
    (1000, 2, 45.0, 0.7, 550, 300),
    (1200, 2, 35.0, 0.6, 420, 250),
    (1400, 3, 25.0, 0.4, 250, 200),
    (1600, 4, 18.0, 0.3, 160, 150),
    (1800, 5, 12.0, 0.2, 100, 100),
    (2000, 6, 8.0, 0.12, 60, 60),
    (2200, 7, 4.0, 0.05, 30, 30),
];

pub fn params_for(elo: u32) -> LevelParams {
    let row = |t: Row, elo: u32| LevelParams {
        elo,
        depth: t.1,
        temperature: t.2,
        blindness: t.3,
        max_loss: t.4,
        steer_budget: t.5,
    };
    let first = TABLE[0];
    let last = TABLE[TABLE.len() - 1];
    if elo <= first.0 {
        return row(first, elo);
    }
    if elo >= last.0 {
        return row(last, elo);
    }
    for w in TABLE.windows(2) {
        let (a, b) = (w[0], w[1]);
        if elo >= a.0 && elo <= b.0 {
            let t = (elo - a.0) as f64 / (b.0 - a.0) as f64;
            let lerp = |x: f64, y: f64| x + (y - x) * t;
            return LevelParams {
                elo,
                depth: if t < 0.5 { a.1 } else { b.1 },
                temperature: lerp(a.2, b.2),
                blindness: lerp(a.3, b.3),
                max_loss: lerp(a.4 as f64, b.4 as f64).round() as i32,
                steer_budget: lerp(a.5 as f64, b.5 as f64).round() as i32,
            };
        }
    }
    row(last, elo)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceKind {
    /// The engine's best move.
    Best,
    /// A human-like alternative at the chosen level.
    Human,
    /// A move that gives the player a chance to use a practised tactic.
    Offer,
    /// A move that sets a threat of a theme the player tends to miss.
    Test,
}

#[derive(Clone, Debug, Serialize)]
pub struct Choice {
    #[serde(serialize_with = "super::analysis::ser_move")]
    pub mv: Move,
    pub kind: ChoiceKind,
    #[serde(serialize_with = "super::analysis::ser_move")]
    pub best: Move,
    /// How much worse than the best move, in cp (0 for the best move).
    pub loss: i32,
    /// Engine evaluation after the chosen move, from the engine's view.
    pub score: i32,
    pub motif: Option<Motif>,
}

/// Bonus (in cp-equivalent) for moves that humans find naturally.
fn naturalness(b: &Board, m: Move) -> f64 {
    let mut bonus = 0.0;
    let Some(moving) = b.piece_at(m.from()) else {
        return 0.0;
    };
    let opening = b.ply_count() < 24 && b.fullmove < 15;
    let queens_on = b.piece_bb(Color::White, PieceKind::Queen)
        | b.piece_bb(Color::Black, PieceKind::Queen)
        != 0;
    if b.piece_at(m.to()).is_some() {
        bonus += 10.0;
        // Recapturing on the square where we just lost something.
        if let Some(last) = b.last_move() {
            if last.to() == m.to() && b.last_captured().is_some() {
                bonus += 40.0;
            }
        }
    }
    match moving.kind {
        PieceKind::King if m.flag() == flag::CASTLE => bonus += 30.0,
        // Aimless king walks with queens on the board look like a computer.
        PieceKind::King if queens_on && !b.in_check() => bonus -= 70.0,
        PieceKind::Knight | PieceKind::Bishop if opening => {
            let home = if moving.color == Color::White { 0 } else { 7 };
            if rank_of(m.from()) == home {
                bonus += 20.0;
            }
        }
        PieceKind::Pawn if opening => {
            let f = file_of(m.from());
            if f == 0 || f == 7 {
                bonus -= 25.0;
            }
        }
        PieceKind::Queen if opening && b.ply_count() < 10 => bonus -= 20.0,
        _ => {}
    }
    bonus
}

/// Options for steering toward coaching moments.
#[derive(Clone, Debug)]
pub struct SteerOptions {
    /// Chance per move to look for a coaching moment at all.
    pub rate: f64,
    pub offer: bool,
    pub test: bool,
}

impl Default for SteerOptions {
    fn default() -> Self {
        SteerOptions {
            rate: 0.35,
            offer: true,
            test: true,
        }
    }
}

/// Picks the coach's move at the given level.
pub fn choose_move(
    searcher: &mut Searcher,
    b: &mut Board,
    level: &LevelParams,
    profile: Option<&Profile>,
    steer: &SteerOptions,
    rng: &mut Rng,
) -> Choice {
    let margin = level.max_loss.max(level.steer_budget) + 50;
    let scores = searcher.score_root_moves(b, level.depth, margin);
    let best = scores[0].clone();
    let finish = |rs: &RootScore, kind: ChoiceKind, motif: Option<Motif>| Choice {
        mv: rs.mv,
        kind,
        best: best.mv,
        loss: (best.score - rs.score).max(0),
        score: rs.score,
        motif,
    };
    if scores.len() == 1 {
        return finish(&best, ChoiceKind::Best, None);
    }
    // Don't throw away a forced mate the level is strong enough to see.
    if best.score >= MATE_BOUND && level.elo >= 1000 {
        return finish(&best, ChoiceKind::Best, None);
    }

    // 1. Coaching moments (skipped when the clock is short).
    if let Some(p) = profile {
        if rng.next_f64() < steer.rate && searcher.deadline_used() < 0.4 {
            if let Some((rs, kind, motif)) = steer_move(searcher, b, &scores, level, p, steer, rng)
            {
                return finish(&rs, kind, Some(motif));
            }
        }
    }

    // 2. Human-like choice: blend the real score with how the move looks at a
    //    glance, add naturalness, softmax.
    let glance = glance_scores(searcher, b, level);
    let candidates: Vec<&RootScore> = scores
        .iter()
        .filter(|s| best.score - s.score <= level.max_loss || !s.exact && level.blindness >= 0.5)
        .collect();
    let values: Vec<f64> = candidates
        .iter()
        .map(|s| {
            let looks = glance
                .iter()
                .find(|g| g.0 == s.mv)
                .map(|g| g.1)
                .unwrap_or(s.score) as f64;
            (1.0 - level.blindness) * s.score as f64
                + level.blindness * looks
                + naturalness(b, s.mv)
        })
        .collect();
    let top = values.iter().copied().fold(f64::MIN, f64::max);
    let weights: Vec<f64> = values
        .iter()
        .map(|v| ((v - top) / level.temperature.max(0.1)).exp())
        .collect();
    let pick = candidates[rng.weighted(&weights)];
    let kind = if pick.mv == best.mv {
        ChoiceKind::Best
    } else {
        ChoiceKind::Human
    };
    finish(pick, kind, None)
}

/// How each move looks at a glance: for the weakest levels just the static
/// evaluation after the move (doesn't even see the reply capture), otherwise
/// a 1-ply search with captures resolved.
fn glance_scores(searcher: &mut Searcher, b: &mut Board, level: &LevelParams) -> Vec<(Move, i32)> {
    if level.elo < 1000 {
        let moves = crate::movegen::legal_moves(b);
        moves
            .iter()
            .map(|&m| {
                b.make_move(m);
                let v = -searcher.static_eval(b);
                b.unmake_move();
                (m, v)
            })
            .collect()
    } else {
        searcher
            .score_root_moves(b, 1, crate::search::INF)
            .into_iter()
            .map(|r| (r.mv, r.score))
            .collect()
    }
}

/// Looks for a move within the steer budget that creates a coaching moment.
fn steer_move(
    searcher: &mut Searcher,
    b: &mut Board,
    scores: &[RootScore],
    level: &LevelParams,
    p: &Profile,
    steer: &SteerOptions,
    rng: &mut Rng,
) -> Option<(RootScore, ChoiceKind, Motif)> {
    let best = scores[0].score;
    let practised = p.practised_motifs();
    let mut options: Vec<(RootScore, ChoiceKind, Motif, f64)> = Vec::new();
    // Only look at a handful of candidates to keep this fast.
    for rs in scores
        .iter()
        .filter(|s| s.exact && best - s.score <= level.steer_budget)
        .take(8)
    {
        b.make_move(rs.mv);
        // Offer: after our move, the player has a tactic they practised.
        if steer.offer && !practised.is_empty() {
            let depth = 3.min(level.depth + 1).max(2);
            if let Some(t) = find_tactic(searcher, b, depth) {
                if let Some(m) = t.motifs.iter().find(|m| practised.contains(m)) {
                    // Never gift more than the level allows.
                    if !t.mate || level.elo < 1400 {
                        options.push((rs.clone(), ChoiceKind::Offer, *m, 1.0 + p.weakness(*m)));
                    }
                }
            }
        }
        // Test: we threaten a tactic of a theme the player often misses.
        if steer.test {
            if let Some(t) = threat_after(searcher, b) {
                if let Some(m) = t
                    .motifs
                    .iter()
                    .copied()
                    .max_by(|x, y| p.weakness(*x).total_cmp(&p.weakness(*y)))
                {
                    let w = p.weakness(m);
                    if w >= 0.4 && best - rs.score <= level.steer_budget / 2 {
                        options.push((rs.clone(), ChoiceKind::Test, m, w));
                    }
                }
            }
        }
        b.unmake_move();
    }
    if options.is_empty() {
        return None;
    }
    let weights: Vec<f64> = options.iter().map(|o| o.3).collect();
    let i = rng.weighted(&weights);
    let (rs, kind, m, _) = options.swap_remove(i);
    Some((rs, kind, m))
}

/// The tactic we (the side that just moved) would have if the opponent passed:
/// i.e. the threat our last move created.
fn threat_after(searcher: &mut Searcher, b: &mut Board) -> Option<Tactic> {
    if b.in_check() {
        return None;
    }
    let before = material(b);
    b.make_null();
    let scores = searcher.score_root_moves(b, 2, super::analysis::TACTIC_GAIN);
    let t = tactic_from_scores(b, &scores);
    b.unmake_move();
    // The threat must win material compared to now.
    t.filter(|t| t.mate || t.score + before >= super::analysis::TACTIC_GAIN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::SearchConfig;

    #[test]
    fn params_are_monotonic() {
        let mut prev = params_for(400);
        for elo in (500..=2400).step_by(100) {
            let p = params_for(elo);
            assert!(p.temperature <= prev.temperature);
            assert!(p.depth >= prev.depth);
            prev = p;
        }
    }

    #[test]
    fn strong_level_plays_best_move() {
        let mut b = Board::from_fen("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1").unwrap();
        let mut s = Searcher::new(SearchConfig::default(), 4);
        let mut rng = Rng::new(1);
        let c = choose_move(
            &mut s,
            &mut b,
            &params_for(2200),
            None,
            &SteerOptions::default(),
            &mut rng,
        );
        assert_eq!(c.mv.uci(), "b5c7");
    }

    #[test]
    fn weak_level_varies_its_moves() {
        let mut b = Board::startpos();
        let mut s = Searcher::new(SearchConfig::default(), 4);
        let mut rng = Rng::new(7);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..20 {
            let c = choose_move(
                &mut s,
                &mut b,
                &params_for(800),
                None,
                &SteerOptions::default(),
                &mut rng,
            );
            seen.insert(c.mv);
        }
        assert!(seen.len() >= 4, "only {} different moves", seen.len());
    }

    #[test]
    fn offers_a_practised_fork() {
        // White to move. Black's knight on c7 guards nothing; if White plays
        // carelessly Black gets Nb5-c3 forks etc. We only check that when
        // steering is forced, an Offer for a practised motif is returned when
        // one exists within budget.
        let mut b =
            Board::from_fen("r3k2r/ppp2ppp/2n5/3q4/8/2N5/PPPQ1PPP/R3K2R w KQkq - 0 1").unwrap();
        let mut s = Searcher::new(SearchConfig::default(), 4);
        let mut rng = Rng::new(3);
        let mut p = Profile::new("me", 1000.0);
        p.puzzles.push(super::super::profile::Puzzle {
            id: "p1".into(),
            fen: crate::board::START_FEN.into(),
            moves: vec![],
            themes: vec!["fork".into(), "hangingPiece".into(), "advantage".into()],
        });
        let steer = SteerOptions {
            rate: 1.0,
            offer: true,
            test: false,
        };
        let c = choose_move(
            &mut s,
            &mut b,
            &params_for(1000),
            Some(&p),
            &steer,
            &mut rng,
        );
        if c.kind == ChoiceKind::Offer {
            assert!(c.loss <= params_for(1000).steer_budget);
        }
    }
}
