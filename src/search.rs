//! Alpha-beta search.
//!
//! Negamax with principal variation search, quiescence search, a
//! transposition table, move ordering (TT move, MVV-LVA, killers, history),
//! null-move pruning, late move reductions and check extensions. Every
//! technique can be switched off in `SearchConfig` so its Elo value can be
//! measured on its own.

use crate::board::Board;
use crate::clock::Clock;
use crate::eval::{evaluate, EvalConfig, PIECE_VALUE};
use crate::movegen::{generate_pseudo, left_king_in_check, MoveList};
use crate::types::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const INF: i32 = 32_000;
pub const MATE: i32 = 31_000;
pub const MATE_BOUND: i32 = MATE - 1_000;
pub const MAX_PLY: usize = 128;

#[derive(Clone, Copy, Debug)]
pub struct SearchConfig {
    pub quiescence: bool,
    pub tt: bool,
    pub ordering: bool,
    pub killers_history: bool,
    pub pvs: bool,
    pub null_move: bool,
    pub lmr: bool,
    pub check_extension: bool,
    pub eval: EvalConfig,
}

impl Default for SearchConfig {
    fn default() -> Self {
        SearchConfig {
            quiescence: true,
            tt: true,
            ordering: true,
            killers_history: true,
            pvs: true,
            null_move: true,
            lmr: true,
            check_extension: true,
            eval: EvalConfig::default(),
        }
    }
}

impl SearchConfig {
    /// Plain alpha-beta with material-only evaluation: the bottom of the ladder.
    pub fn baseline() -> Self {
        SearchConfig {
            quiescence: false,
            tt: false,
            ordering: false,
            killers_history: false,
            pvs: false,
            null_move: false,
            lmr: false,
            check_extension: false,
            eval: EvalConfig::material_only(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    pub depth: Option<u32>,
    pub nodes: Option<u64>,
    /// Stop starting new iterations after this many ms.
    pub soft_ms: Option<u64>,
    /// Abort the search after this many ms.
    pub hard_ms: Option<u64>,
}

impl Limits {
    pub fn depth(d: u32) -> Limits {
        Limits {
            depth: Some(d),
            ..Default::default()
        }
    }
    pub fn movetime(ms: u64) -> Limits {
        Limits {
            soft_ms: None,
            hard_ms: Some(ms),
            ..Default::default()
        }
    }
    pub fn nodes(n: u64) -> Limits {
        Limits {
            nodes: Some(n),
            ..Default::default()
        }
    }
    /// Time control from a game clock.
    pub fn from_clock(remaining_ms: u64, inc_ms: u64, moves_to_go: Option<u64>) -> Limits {
        let mtg = moves_to_go.unwrap_or(30).clamp(1, 40);
        let reserve = remaining_ms.saturating_sub(50);
        let soft = (reserve / mtg + inc_ms * 3 / 4).min(reserve / 2);
        let hard = (soft * 3).min(reserve / 2).max(soft);
        Limits {
            soft_ms: Some(soft.max(1)),
            hard_ms: Some(hard.max(1)),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SearchInfo {
    pub depth: u32,
    pub seldepth: u32,
    pub score: i32,
    pub nodes: u64,
    pub ms: u64,
    pub pv: Vec<Move>,
}

#[derive(Clone, Debug)]
pub struct SearchResult {
    pub best: Move,
    pub score: i32,
    pub depth: u32,
    pub nodes: u64,
    pub pv: Vec<Move>,
}

/// One root move with its score, from the side to move's point of view.
#[derive(Clone, Debug)]
pub struct RootScore {
    pub mv: Move,
    pub score: i32,
    /// False when the score is only an upper bound (the move is clearly worse).
    pub exact: bool,
    pub pv: Vec<Move>,
}

// ---------------------------------------------------------------------------
// Transposition table

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bound {
    Exact,
    Lower,
    Upper,
}

#[derive(Clone, Copy)]
struct TTEntry {
    key: u64,
    mv: Move,
    score: i32,
    depth: i8,
    bound: Bound,
}

pub struct TranspositionTable {
    entries: Vec<Option<TTEntry>>,
}

impl TranspositionTable {
    pub fn new(mb: usize) -> Self {
        let n = (mb.max(1) * 1024 * 1024) / std::mem::size_of::<Option<TTEntry>>();
        TranspositionTable {
            entries: vec![None; n.next_power_of_two() / 2],
        }
    }
    pub fn clear(&mut self) {
        self.entries.iter_mut().for_each(|e| *e = None);
    }
    #[inline]
    fn index(&self, key: u64) -> usize {
        (key as usize) & (self.entries.len() - 1)
    }
    #[inline]
    fn probe(&self, key: u64) -> Option<TTEntry> {
        self.entries[self.index(key)].filter(|e| e.key == key)
    }
    #[inline]
    fn store(&mut self, key: u64, mv: Move, score: i32, depth: i32, bound: Bound) {
        let i = self.index(key);
        // Depth-preferred replacement, but always replace stale positions.
        if let Some(old) = self.entries[i] {
            if old.key == key && old.depth as i32 > depth && bound != Bound::Exact {
                return;
            }
        }
        let mv = if mv.is_null() {
            self.entries[i]
                .filter(|e| e.key == key)
                .map(|e| e.mv)
                .unwrap_or(mv)
        } else {
            mv
        };
        self.entries[i] = Some(TTEntry {
            key,
            mv,
            score,
            depth: depth.clamp(-1, 127) as i8,
            bound,
        });
    }
}

#[inline]
fn score_to_tt(score: i32, ply: usize) -> i32 {
    if score >= MATE_BOUND {
        score + ply as i32
    } else if score <= -MATE_BOUND {
        score - ply as i32
    } else {
        score
    }
}

#[inline]
fn score_from_tt(score: i32, ply: usize) -> i32 {
    if score >= MATE_BOUND {
        score - ply as i32
    } else if score <= -MATE_BOUND {
        score + ply as i32
    } else {
        score
    }
}

// ---------------------------------------------------------------------------
// Searcher

pub struct Searcher {
    pub cfg: SearchConfig,
    tt: TranspositionTable,
    killers: [[Move; 2]; MAX_PLY],
    history: Box<[[[i32; 64]; 64]; 2]>,
    pv: Vec<[Move; MAX_PLY]>,
    pv_len: [usize; MAX_PLY],
    nodes: u64,
    seldepth: u32,
    stop: Arc<AtomicBool>,
    aborted: bool,
    clock: Clock,
    hard_ms: Option<u64>,
    node_limit: Option<u64>,
    /// Root moves to exclude (used to find the second best move etc.).
    pub excluded_root: Vec<Move>,
    /// Time budget for `score_root_moves` calls: (start, ms).
    deadline: Option<(Clock, u64)>,
}

impl Searcher {
    pub fn new(cfg: SearchConfig, tt_mb: usize) -> Self {
        Searcher {
            cfg,
            tt: TranspositionTable::new(tt_mb),
            killers: [[Move::NULL; 2]; MAX_PLY],
            history: Box::new([[[0; 64]; 64]; 2]),
            pv: vec![[Move::NULL; MAX_PLY]; MAX_PLY],
            pv_len: [0; MAX_PLY],
            nodes: 0,
            seldepth: 0,
            stop: Arc::new(AtomicBool::new(false)),
            aborted: false,
            clock: Clock::start(),
            hard_ms: None,
            node_limit: None,
            excluded_root: Vec::new(),
            deadline: None,
        }
    }

    /// Gives the coach's move choice (`score_root_moves` calls) a time budget
    /// starting now; `None` removes it.
    pub fn set_deadline(&mut self, ms: Option<u64>) {
        self.deadline = ms.map(|m| (Clock::start(), m));
    }

    /// Fraction of the deadline already used (0 without a deadline).
    pub fn deadline_used(&self) -> f64 {
        self.deadline
            .map(|(c, ms)| c.elapsed_ms() as f64 / ms.max(1) as f64)
            .unwrap_or(0.0)
    }

    pub fn stop_handle(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    pub fn new_game(&mut self) {
        self.tt.clear();
        self.history
            .iter_mut()
            .for_each(|a| a.iter_mut().for_each(|r| r.fill(0)));
    }

    pub fn resize_tt(&mut self, mb: usize) {
        self.tt = TranspositionTable::new(mb);
    }

    pub fn nodes(&self) -> u64 {
        self.nodes
    }

    /// Static evaluation from the side to move's point of view.
    pub fn static_eval(&self, b: &Board) -> i32 {
        evaluate(b, &self.cfg.eval)
    }

    /// Iterative deepening search.
    pub fn search(
        &mut self,
        b: &mut Board,
        limits: Limits,
        on_info: &mut dyn FnMut(&SearchInfo),
    ) -> SearchResult {
        self.stop.store(false, Ordering::Relaxed);
        self.aborted = false;
        self.nodes = 0;
        self.clock = Clock::start();
        self.hard_ms = limits.hard_ms;
        self.node_limit = limits.nodes;
        self.killers = [[Move::NULL; 2]; MAX_PLY];
        for side in self.history.iter_mut() {
            for row in side.iter_mut() {
                for v in row.iter_mut() {
                    *v /= 8;
                }
            }
        }

        let max_depth = limits
            .depth
            .unwrap_or(MAX_PLY as u32 - 2)
            .min(MAX_PLY as u32 - 2);
        let mut best = SearchResult {
            best: Move::NULL,
            score: 0,
            depth: 0,
            nodes: 0,
            pv: vec![],
        };
        // Always have a legal move to return.
        {
            let legal = crate::movegen::legal_moves(b);
            if let Some(m) = legal.iter().find(|m| !self.excluded_root.contains(m)) {
                best.best = *m;
            }
        }

        for depth in 1..=max_depth {
            self.seldepth = 0;
            let score = self.negamax(b, depth as i32, -INF, INF, 0, true);
            if self.aborted && depth > 1 {
                break;
            }
            if self.pv_len[0] > 0 {
                best.best = self.pv[0][0];
                best.pv = self.pv[0][..self.pv_len[0]].to_vec();
            }
            best.score = score;
            best.depth = depth;
            best.nodes = self.nodes;
            on_info(&SearchInfo {
                depth,
                seldepth: self.seldepth,
                score,
                nodes: self.nodes,
                ms: self.clock.elapsed_ms(),
                pv: best.pv.clone(),
            });
            if self.aborted {
                break;
            }
            if let Some(soft) = limits.soft_ms {
                // An iteration costs a few times the previous one; don't start
                // one we can't finish.
                if self.clock.elapsed_ms() * 2 > soft {
                    break;
                }
            }
            if score.abs() >= MATE_BOUND && depth as i32 > MATE - score.abs() + 2 {
                break;
            }
        }
        best.nodes = self.nodes;
        best
    }

    /// Scores every legal root move (a "multi-PV" search). Moves within
    /// `margin` cp of the best get exact scores; worse moves get an upper bound
    /// (`exact = false`). Sorted best first. Used by the coach, which needs to
    /// know how good each alternative is, not only the best one.
    pub fn score_root_moves(&mut self, b: &mut Board, depth: u32, margin: i32) -> Vec<RootScore> {
        self.stop.store(false, Ordering::Relaxed);
        self.aborted = false;
        // With a deadline (see `set_deadline`) depth 1 always completes, and
        // deeper iterations are abandoned when time runs out.
        let deadline = self
            .deadline
            .map(|(start, ms)| ms.saturating_sub(start.elapsed_ms()));
        self.clock = Clock::start();
        self.hard_ms = None;
        self.node_limit = None;
        let legal = crate::movegen::legal_moves(b);
        let mut scores: Vec<RootScore> = legal
            .iter()
            .map(|&mv| RootScore {
                mv,
                score: 0,
                exact: true,
                pv: vec![mv],
            })
            .collect();
        for d in 1..=depth.max(1) {
            if d > 1 {
                if let Some(left) = deadline {
                    // The next iteration costs several times this one.
                    if self.clock.elapsed_ms() * 4 > left {
                        break;
                    }
                    self.hard_ms = Some(left);
                }
            }
            let previous = scores.clone();
            // Search the previous best first so the window is tight.
            scores.sort_by_key(|s| std::cmp::Reverse(s.score));
            let mut best = -INF;
            for rs in scores.iter_mut() {
                b.make_move(rs.mv);
                let alpha = if best == -INF { -INF } else { best - margin };
                let s = -self.negamax(b, d as i32 - 1, -INF, -alpha, 1, true);
                rs.pv = std::iter::once(rs.mv)
                    .chain(self.pv[1][..self.pv_len[1]].iter().copied())
                    .collect();
                b.unmake_move();
                rs.score = s;
                rs.exact = s > alpha || best == -INF;
                best = best.max(s);
                if self.aborted {
                    break;
                }
            }
            if self.aborted {
                scores = previous;
                self.aborted = false;
                break;
            }
        }
        self.hard_ms = None;
        scores.sort_by_key(|s| std::cmp::Reverse(s.score));
        scores
    }

    #[inline]
    fn should_stop(&mut self) -> bool {
        if self.aborted {
            return true;
        }
        if self.nodes & 1023 == 0 {
            if self.stop.load(Ordering::Relaxed) {
                self.aborted = true;
            }
            if let Some(h) = self.hard_ms {
                if self.clock.elapsed_ms() >= h {
                    self.aborted = true;
                }
            }
        }
        if let Some(n) = self.node_limit {
            if self.nodes >= n {
                self.aborted = true;
            }
        }
        self.aborted
    }

    fn order_score(&self, b: &Board, m: Move, tt_move: Move, ply: usize) -> i32 {
        if m == tt_move {
            return 10_000_000;
        }
        if !self.cfg.ordering {
            return 0;
        }
        let attacker = b.piece_at(m.from()).map(|p| p.kind.idx()).unwrap_or(0);
        let victim = if m.flag() == flag::EN_PASSANT {
            Some(0)
        } else {
            b.piece_at(m.to()).map(|p| p.kind.idx())
        };
        if let Some(v) = victim {
            return 1_000_000 + PIECE_VALUE[v] * 10 - attacker as i32;
        }
        if let Some(PieceKind::Queen) = m.promotion() {
            return 900_000;
        }
        if self.cfg.killers_history {
            if self.killers[ply][0] == m {
                return 800_000;
            }
            if self.killers[ply][1] == m {
                return 700_000;
            }
            return self.history[b.side.idx()][m.from() as usize][m.to() as usize];
        }
        0
    }

    fn sort_moves(&self, b: &Board, list: &mut MoveList, tt_move: Move, ply: usize) {
        let mut scored: Vec<(i32, Move)> = list
            .iter()
            .map(|&m| (self.order_score(b, m, tt_move, ply), m))
            .collect();
        scored.sort_by_key(|s| std::cmp::Reverse(s.0));
        for (i, (_, m)) in scored.into_iter().enumerate() {
            list.as_mut_slice()[i] = m;
        }
    }

    fn negamax(
        &mut self,
        b: &mut Board,
        mut depth: i32,
        mut alpha: i32,
        beta: i32,
        ply: usize,
        allow_null: bool,
    ) -> i32 {
        self.pv_len[ply] = 0;
        let root = ply == 0;
        let in_check = b.in_check();
        if self.cfg.check_extension && in_check && ply < MAX_PLY / 2 {
            depth += 1;
        }
        if depth <= 0 {
            return if self.cfg.quiescence {
                self.quiesce(b, alpha, beta, ply)
            } else {
                self.leaf_eval(b, ply)
            };
        }
        self.nodes += 1;
        if self.should_stop() {
            return 0;
        }
        if ply >= MAX_PLY - 1 {
            return evaluate(b, &self.cfg.eval);
        }
        if !root && (b.is_repetition() || b.is_draw_by_rule()) {
            return 0;
        }

        // Mate distance pruning keeps mate scores tidy.
        let alpha_orig = alpha;
        let pv_node = beta - alpha > 1;

        let mut tt_move = Move::NULL;
        if self.cfg.tt {
            if let Some(e) = self.tt.probe(b.hash) {
                tt_move = e.mv;
                if !root && !pv_node && e.depth as i32 >= depth {
                    let s = score_from_tt(e.score, ply);
                    match e.bound {
                        Bound::Exact => return s,
                        Bound::Lower if s >= beta => return s,
                        Bound::Upper if s <= alpha => return s,
                        _ => {}
                    }
                }
            }
        }

        // Null-move pruning: if passing still fails high, this node is too good.
        if self.cfg.null_move
            && allow_null
            && !pv_node
            && !in_check
            && depth >= 3
            && b.has_non_pawn_material(b.side)
            && evaluate(b, &self.cfg.eval) >= beta
        {
            let r = 2 + depth / 4;
            b.make_null();
            let score = -self.negamax(b, depth - 1 - r, -beta, -beta + 1, ply + 1, false);
            b.unmake_move();
            if self.aborted {
                return 0;
            }
            if score >= beta && score < MATE_BOUND {
                return score;
            }
        }

        let mut list = MoveList::default();
        generate_pseudo(b, &mut list, false);
        self.sort_moves(b, &mut list, tt_move, ply);

        let mut best_score = -INF;
        let mut best_move = Move::NULL;
        let mut legal = 0;

        for i in 0..list.len() {
            let m = list.as_slice()[i];
            if root && self.excluded_root.contains(&m) {
                continue;
            }
            let is_capture = b.piece_at(m.to()).is_some() || m.flag() == flag::EN_PASSANT;
            let is_quiet = !is_capture && m.promotion().is_none();
            b.make_move(m);
            if left_king_in_check(b) {
                b.unmake_move();
                continue;
            }
            legal += 1;
            let gives_check = b.in_check();

            let mut score;
            if legal == 1 || !self.cfg.pvs {
                score = -self.negamax(b, depth - 1, -beta, -alpha, ply + 1, true);
            } else {
                // Late move reductions for quiet moves ordered late.
                let mut reduction = 0;
                if self.cfg.lmr && depth >= 3 && legal > 3 && is_quiet && !in_check && !gives_check
                {
                    reduction = 1 + (legal > 8) as i32 + (depth > 6) as i32;
                    reduction = reduction.min(depth - 2);
                }
                score = -self.negamax(b, depth - 1 - reduction, -alpha - 1, -alpha, ply + 1, true);
                if score > alpha && reduction > 0 {
                    score = -self.negamax(b, depth - 1, -alpha - 1, -alpha, ply + 1, true);
                }
                if score > alpha && score < beta {
                    score = -self.negamax(b, depth - 1, -beta, -alpha, ply + 1, true);
                }
            }
            b.unmake_move();
            if self.aborted {
                return 0;
            }

            if score > best_score {
                best_score = score;
                best_move = m;
                if score > alpha {
                    alpha = score;
                    // Update the principal variation.
                    self.pv[ply][0] = m;
                    let child_len = self.pv_len[ply + 1];
                    for j in 0..child_len {
                        self.pv[ply][j + 1] = self.pv[ply + 1][j];
                    }
                    self.pv_len[ply] = child_len + 1;
                }
            }
            if alpha >= beta {
                if is_quiet && self.cfg.killers_history {
                    if self.killers[ply][0] != m {
                        self.killers[ply][1] = self.killers[ply][0];
                        self.killers[ply][0] = m;
                    }
                    let h = &mut self.history[b.side.idx()][m.from() as usize][m.to() as usize];
                    *h = (*h + depth * depth).min(600_000);
                }
                break;
            }
        }

        if legal == 0 {
            return if in_check { -MATE + ply as i32 } else { 0 };
        }

        if self.cfg.tt {
            let bound = if best_score >= beta {
                Bound::Lower
            } else if best_score > alpha_orig {
                Bound::Exact
            } else {
                Bound::Upper
            };
            self.tt.store(
                b.hash,
                best_move,
                score_to_tt(best_score, ply),
                depth,
                bound,
            );
        }
        best_score
    }

    /// Evaluation at depth 0 without quiescence (only used by the baseline).
    fn leaf_eval(&mut self, b: &mut Board, ply: usize) -> i32 {
        self.nodes += 1;
        self.seldepth = self.seldepth.max(ply as u32);
        evaluate(b, &self.cfg.eval)
    }

    /// Resolves captures so the evaluation is never taken mid-exchange.
    fn quiesce(&mut self, b: &mut Board, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        self.nodes += 1;
        self.seldepth = self.seldepth.max(ply as u32);
        if self.should_stop() {
            return 0;
        }
        let stand_pat = evaluate(b, &self.cfg.eval);
        if ply >= MAX_PLY - 1 {
            return stand_pat;
        }
        if stand_pat >= beta {
            return stand_pat;
        }
        if stand_pat > alpha {
            alpha = stand_pat;
        }
        let mut list = MoveList::default();
        generate_pseudo(b, &mut list, true);
        self.sort_moves(b, &mut list, Move::NULL, ply);
        let mut best = stand_pat;
        for &m in list.iter() {
            // Delta pruning: even winning this piece can't raise alpha.
            if self.cfg.ordering {
                let victim = b
                    .piece_at(m.to())
                    .map(|p| PIECE_VALUE[p.kind.idx()])
                    .unwrap_or(100);
                if stand_pat + victim + 200 < alpha && m.promotion().is_none() {
                    continue;
                }
            }
            b.make_move(m);
            if left_king_in_check(b) {
                b.unmake_move();
                continue;
            }
            let score = -self.quiesce(b, -beta, -alpha, ply + 1);
            b.unmake_move();
            if self.aborted {
                return 0;
            }
            if score > best {
                best = score;
                if score > alpha {
                    alpha = score;
                    if alpha >= beta {
                        break;
                    }
                }
            }
        }
        best
    }
}

/// Human readable score for logs: "+1.25" or "#3" / "#-2".
pub fn format_score(score: i32) -> String {
    if score.abs() >= MATE_BOUND {
        let plies = MATE - score.abs();
        let moves = (plies + 1) / 2;
        if score > 0 {
            format!("#{}", moves)
        } else {
            format!("#-{}", moves)
        }
    } else {
        format!("{:+.2}", score as f64 / 100.0)
    }
}

/// Convenience: best move at a fixed depth with default settings.
pub fn best_move(b: &mut Board, depth: u32) -> SearchResult {
    let mut s = Searcher::new(SearchConfig::default(), 16);
    s.search(b, Limits::depth(depth), &mut |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movegen::parse_uci_move;

    fn bm(fen: &str, depth: u32) -> SearchResult {
        best_move(&mut Board::from_fen(fen).unwrap(), depth)
    }

    #[test]
    fn finds_mate_in_one() {
        let r = bm("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1", 3);
        assert_eq!(r.best.uci(), "d1d8");
        assert_eq!(r.score, MATE - 1);
    }

    #[test]
    fn finds_mate_in_two() {
        // Scholar's mate pattern: Qxf7#.
        let r = bm(
            "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4",
            3,
        );
        assert_eq!(r.best.uci(), "h5f7");
    }

    #[test]
    fn wins_hanging_queen() {
        let r = bm(
            "rnb1kbnr/pppp1ppp/8/4p1q1/4P3/3P4/PPP2PPP/RNBQKBNR w KQkq - 1 3",
            4,
        );
        assert_eq!(r.best.uci(), "c1g5");
    }

    #[test]
    fn knight_fork() {
        // Nc7+ forks king and rook.
        let r = bm("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", 4);
        assert_eq!(r.best.uci(), "b5c7");
    }

    #[test]
    fn avoids_stalemate_when_winning() {
        let mut b = Board::from_fen("7k/8/6Q1/8/8/8/8/6K1 w - - 0 1").unwrap();
        let r = best_move(&mut b, 4);
        b.make_move(r.best);
        // Qf7 would be stalemate; a winning engine must keep the game going.
        assert!(!crate::movegen::legal_moves(&mut b).is_empty() || b.in_check());
        assert_ne!(r.best.uci(), "g6f7");
    }

    #[test]
    fn baseline_config_still_plays_legal_moves() {
        let mut b = Board::startpos();
        let mut s = Searcher::new(SearchConfig::baseline(), 1);
        let r = s.search(&mut b, Limits::depth(3), &mut |_| {});
        assert!(parse_uci_move(&mut b, &r.best.uci()).is_some());
    }

    #[test]
    fn respects_node_limit() {
        let mut b = Board::startpos();
        let mut s = Searcher::new(SearchConfig::default(), 1);
        let r = s.search(&mut b, Limits::nodes(5_000), &mut |_| {});
        assert!(r.nodes < 7_000);
        assert!(!r.best.is_null());
    }
}
