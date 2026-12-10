//! Post-game review: finds the player's mistakes, names the idea behind each
//! one ("you missed a fork", "this left your knight hanging"), shows the
//! better move and picks the key moments of the game.

use super::analysis::{find_tactic, win_chance, Tactic};
use super::motifs::{classify, Motif};
use super::profile::Profile;
use crate::board::Board;
use crate::movegen::legal_moves;
use crate::san::{from_san, to_san};
use crate::search::{Limits, SearchConfig, Searcher, MATE_BOUND};
use crate::types::*;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Best,
    Good,
    Inaccuracy,
    Mistake,
    Blunder,
}

impl Class {
    /// Classification by lost winning chances (as on Lichess).
    pub fn from_drop(drop: f64, is_best: bool) -> Class {
        if is_best {
            Class::Best
        } else if drop >= 0.3 {
            Class::Blunder
        } else if drop >= 0.2 {
            Class::Mistake
        } else if drop >= 0.1 {
            Class::Inaccuracy
        } else {
            Class::Good
        }
    }
    fn symbol(self) -> &'static str {
        match self {
            Class::Blunder => "??",
            Class::Mistake => "?",
            Class::Inaccuracy => "?!",
            _ => "",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct MoveReview {
    pub ply: usize,
    /// e.g. "12." or "12..."
    pub number: String,
    pub san: String,
    pub uci: String,
    pub fen_before: String,
    /// Evaluation before and after the move, from the player's side (cp).
    pub eval_before: i32,
    pub eval_after: i32,
    pub class: Class,
    pub best_san: String,
    pub best_line: Vec<String>,
    /// The tactic the player could have played instead.
    pub missed: Vec<Motif>,
    /// The tactic the move allowed the opponent.
    pub allowed: Vec<Motif>,
    pub explanation: String,
    /// "white" or "black": who played the move.
    pub mover: String,
    /// True for the reviewed player's own moves.
    pub mine: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct GameReview {
    pub player: String,
    pub color: String,
    pub accuracy: f64,
    pub counts: BTreeMap<String, usize>,
    /// Motif key -> how many times it came up in a mistake.
    pub themes: BTreeMap<String, usize>,
    /// Player's moves only.
    pub moves: Vec<MoveReview>,
    /// Indexes into `moves` of the three most costly moments.
    pub key_moments: Vec<usize>,
    pub summary: String,
    /// Evaluation of every position, White's point of view (cp, mates as ±2000).
    pub evals: Vec<i32>,
    /// Accuracy of each side ("white", "black"), when every move is reviewed.
    pub accuracy_by_side: BTreeMap<String, f64>,
}

pub struct ReviewOptions {
    pub depth: u32,
    /// Review the opponent's moves too (for a full game analysis).
    pub all_moves: bool,
}

impl Default for ReviewOptions {
    fn default() -> Self {
        ReviewOptions {
            depth: 8,
            all_moves: false,
        }
    }
}

fn san_line(b: &mut Board, line: &[Move], max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut played = 0;
    for &m in line.iter().take(max) {
        if !legal_moves(b).contains(m) {
            break;
        }
        out.push(to_san(b, m));
        b.make_move(m);
        played += 1;
    }
    for _ in 0..played {
        b.unmake_move();
    }
    out
}

fn move_number(ply: usize, start_white: bool, start_fullmove: u16) -> String {
    let offset = if start_white { 0 } else { 1 };
    let n = start_fullmove as usize + (ply + offset) / 2;
    if (ply + offset).is_multiple_of(2) {
        format!("{n}.")
    } else {
        format!("{n}...")
    }
}

fn explain(
    class: Class,
    missed: &Option<Tactic>,
    allowed: &Option<(Tactic, String)>,
    best_san: &str,
    played_san: &str,
) -> String {
    let mut parts = Vec::new();
    if let Some((t, piece_note)) = allowed {
        let m = t.motifs.first().copied().unwrap_or(Motif::WinsMaterial);
        let what = match m {
            Motif::Mate | Motif::BackRankMate => format!("{played_san} allows a {}.", m.name()),
            Motif::HangingPiece => format!("{played_san} leaves {piece_note} hanging."),
            Motif::WinsMaterial => format!("{played_san} allows a combination that wins material."),
            _ if piece_note == "material" => format!("{played_san} allows a {}.", m.name()),
            _ => format!(
                "{played_san} allows a {} that wins {}.",
                m.name(),
                piece_note
            ),
        };
        parts.push(what);
    }
    if let Some(t) = missed {
        let m = t.motifs.first().copied().unwrap_or(Motif::WinsMaterial);
        if t.mate {
            parts.push(format!("You had a {} starting with {best_san}.", m.name()));
        } else {
            parts.push(format!(
                "You missed a {}: {best_san} wins material.",
                m.name()
            ));
        }
    }
    if parts.is_empty() {
        let s = match class {
            Class::Blunder => "This throws away a big part of your advantage.",
            Class::Mistake => "This makes your position clearly worse.",
            Class::Inaccuracy => "There was a more accurate move.",
            _ => "",
        };
        parts.push(s.to_string());
        if !best_san.is_empty()
            && matches!(class, Class::Blunder | Class::Mistake | Class::Inaccuracy)
        {
            parts.push(format!("Better was {best_san}."));
        }
    } else if missed.is_none() && !best_san.is_empty() {
        parts.push(format!("Better was {best_san}."));
    }
    parts.join(" ")
}

/// Reviews a game for `player_color`. `moves` are SAN or UCI strings.
pub fn review_game(
    start_fen: &str,
    moves: &[String],
    player_color: Color,
    player_name: &str,
    opts: &ReviewOptions,
) -> Result<GameReview, String> {
    let mut b = Board::from_fen(start_fen).map_err(|e| e.to_string())?;
    let start_white = b.side == Color::White;
    let start_fullmove = b.fullmove;
    let mut searcher = Searcher::new(SearchConfig::default(), 32);

    // Parse all moves first.
    let mut parsed = Vec::new();
    {
        let mut tmp = b.clone();
        for s in moves {
            let m = from_san(&mut tmp, s)
                .or_else(|| crate::movegen::parse_uci_move(&mut tmp, s))
                .ok_or_else(|| {
                    format!(
                        "illegal or unreadable move '{s}' at ply {}",
                        parsed.len() + 1
                    )
                })?;
            tmp.make_move(m);
            parsed.push(m);
        }
    }

    // Evaluate every position once (side to move's view).
    let mut evals = Vec::with_capacity(parsed.len() + 1);
    let mut bests = Vec::with_capacity(parsed.len() + 1);
    {
        let mut tmp = b.clone();
        for i in 0..=parsed.len() {
            if legal_moves(&mut tmp).is_empty() {
                evals.push(if tmp.in_check() {
                    -crate::search::MATE
                } else {
                    0
                });
                bests.push(None);
            } else {
                let r = searcher.search(&mut tmp, Limits::depth(opts.depth), &mut |_| {});
                evals.push(r.score);
                bests.push(Some(r));
            }
            if i < parsed.len() {
                tmp.make_move(parsed[i]);
            }
        }
    }

    let mut reviews = Vec::new();
    let mut themes: BTreeMap<String, usize> = BTreeMap::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut accuracy_sum = 0.0;
    let mut n_player = 0;
    let mut side_sum = [0.0f64; 2];
    let mut side_n = [0usize; 2];

    for (i, &m) in parsed.iter().enumerate() {
        let mine = b.side == player_color;
        if !mine && !opts.all_moves {
            b.make_move(m);
            continue;
        }
        let mover = b.side;
        let before = evals[i];
        let after = -evals[i + 1];
        let best = bests[i].clone();
        let is_best = best.as_ref().map(|r| r.best == m).unwrap_or(true);
        let wc_before = win_chance(before);
        let wc_after = win_chance(after);
        let drop = (wc_before - wc_after).max(0.0);
        let class = Class::from_drop(drop, is_best || before - after <= 10);
        let san = to_san(&mut b, m);
        let fen_before = b.fen();
        let (best_san, best_line) = match &best {
            Some(r) if !r.best.is_null() => {
                let line = san_line(&mut b, &r.pv, 6);
                (line.first().cloned().unwrap_or_default(), line)
            }
            _ => (String::new(), vec![]),
        };

        let mut missed = None;
        let mut allowed = None;
        if matches!(class, Class::Mistake | Class::Blunder | Class::Inaccuracy) {
            // Did the player have a tactic here?
            if let Some(t) = find_tactic(&mut searcher, &mut b, opts.depth.min(6)) {
                if t.mv != m {
                    missed = Some(t);
                }
            }
            // Did the move hand the opponent a tactic?
            b.make_move(m);
            if let Some(r) = &bests[i + 1] {
                let gain = evals[i + 1] - (-before);
                if gain >= 100 || evals[i + 1] >= MATE_BOUND {
                    let mate = evals[i + 1] >= MATE_BOUND;
                    let motifs = classify(&mut b, &r.pv, mate);
                    // Which of our pieces does the reply win?
                    let piece_note = r
                        .pv
                        .first()
                        .and_then(|reply| b.piece_at(reply.to()))
                        .map(|p| format!("your {} on {}", p.kind.name(), square_name(r.pv[0].to())))
                        .unwrap_or_else(|| "material".to_string());
                    allowed = Some((
                        Tactic {
                            mv: r.best,
                            pv: r.pv.clone(),
                            gain,
                            score: evals[i + 1],
                            mate,
                            motifs,
                        },
                        piece_note,
                    ));
                }
            }
            b.unmake_move();
        }

        let explanation = explain(class, &missed, &allowed, &best_san, &san);
        let mv_missed = missed
            .as_ref()
            .map(|t| t.motifs.clone())
            .unwrap_or_default();
        let mv_allowed = allowed
            .as_ref()
            .map(|(t, _)| t.motifs.clone())
            .unwrap_or_default();
        let acc = (103.1668 * (-0.04354 * drop * 100.0).exp() - 3.1669).clamp(0.0, 100.0);
        side_sum[mover.idx()] += acc;
        side_n[mover.idx()] += 1;
        if mine {
            for mo in mv_missed.iter().chain(mv_allowed.iter()) {
                *themes.entry(mo.key().to_string()).or_default() += 1;
            }
            *counts
                .entry(format!("{:?}", class).to_lowercase())
                .or_default() += 1;
            accuracy_sum += acc;
            n_player += 1;
        }

        reviews.push(MoveReview {
            ply: i,
            number: move_number(i, start_white, start_fullmove),
            san: format!("{san}{}", class.symbol()),
            uci: m.uci(),
            fen_before,
            eval_before: before,
            eval_after: after,
            class,
            best_san,
            best_line,
            missed: mv_missed,
            allowed: mv_allowed,
            explanation,
            mover: if mover == Color::White {
                "white".into()
            } else {
                "black".into()
            },
            mine,
        });
        b.make_move(m);
    }

    // Key moments: the biggest drops in winning chances.
    let mut order: Vec<usize> = (0..reviews.len())
        .filter(|&i| reviews[i].mine && reviews[i].class >= Class::Inaccuracy)
        .collect();
    order.sort_by(|&a, &c| {
        let da = win_chance(reviews[a].eval_before) - win_chance(reviews[a].eval_after);
        let dc = win_chance(reviews[c].eval_before) - win_chance(reviews[c].eval_after);
        dc.total_cmp(&da)
    });
    order.truncate(3);
    order.sort();

    let accuracy = if n_player > 0 {
        (accuracy_sum / n_player as f64 * 10.0).round() / 10.0
    } else {
        100.0
    };
    let summary = summarise(&counts, &themes, accuracy);
    // Every position from White's side, for the evaluation graph.
    let evals_white: Vec<i32> = evals
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            let e = e.clamp(-2000, 2000);
            if (i % 2 == 0) == start_white {
                e
            } else {
                -e
            }
        })
        .collect();
    let mut accuracy_by_side = BTreeMap::new();
    for (c, name) in [(Color::White, "white"), (Color::Black, "black")] {
        if side_n[c.idx()] > 0 {
            let a = side_sum[c.idx()] / side_n[c.idx()] as f64;
            accuracy_by_side.insert(name.to_string(), (a * 10.0).round() / 10.0);
        }
    }
    Ok(GameReview {
        player: player_name.to_string(),
        color: if player_color == Color::White {
            "white".into()
        } else {
            "black".into()
        },
        accuracy,
        counts,
        themes,
        moves: reviews,
        key_moments: order,
        summary,
        evals: evals_white,
        accuracy_by_side,
    })
}

fn summarise(
    counts: &BTreeMap<String, usize>,
    themes: &BTreeMap<String, usize>,
    accuracy: f64,
) -> String {
    let g = |k: &str| counts.get(k).copied().unwrap_or(0);
    let mut s = format!(
        "Accuracy {accuracy:.1}%. {} blunder(s), {} mistake(s), {} inaccuracy(ies).",
        g("blunder"),
        g("mistake"),
        g("inaccuracy")
    );
    // "Winning material" is the catch-all, not a theme worth naming.
    if let Some((k, n)) = themes
        .iter()
        .filter(|(k, _)| k.as_str() != "advantage")
        .max_by_key(|(_, n)| **n)
    {
        let name = Motif::from_key(k).map(|m| m.name()).unwrap_or(k.as_str());
        s.push_str(&format!(" The theme that cost you most: {name} ({n}x)."));
    }
    s
}

/// Feeds a review into the player's profile: themes they went wrong with
/// count as weaknesses, tactics they found count as strengths.
pub fn update_profile(p: &mut Profile, review: &GameReview) {
    for mv in review.moves.iter().filter(|m| m.mine) {
        for m in mv.missed.iter().chain(mv.allowed.iter()) {
            p.observe(*m, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::START_FEN;

    fn moves(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn scholars_mate_review_flags_the_blunder() {
        let r = review_game(
            START_FEN,
            &moves("e4 e5 Bc4 Nc6 Qh5 Nf6 Qxf7#"),
            Color::Black,
            "me",
            &ReviewOptions {
                depth: 5,
                ..Default::default()
            },
        )
        .unwrap();
        let nf6 = r.moves.iter().find(|m| m.san.starts_with("Nf6")).unwrap();
        assert_eq!(nf6.class, Class::Blunder);
        assert!(nf6.allowed.contains(&Motif::Mate), "{:?}", nf6);
        assert!(nf6.explanation.contains("checkmate"), "{}", nf6.explanation);
        assert_eq!(r.key_moments.len(), 1);
    }

    #[test]
    fn hanging_piece_is_named() {
        // 1.e4 e5 2.Nf3 Qh4?? hangs the queen to Nxh4.
        let r = review_game(
            START_FEN,
            &moves("e4 e5 Nf3 Qh4"),
            Color::Black,
            "me",
            &ReviewOptions {
                depth: 5,
                ..Default::default()
            },
        )
        .unwrap();
        let q = r.moves.last().unwrap();
        assert_eq!(q.class, Class::Blunder);
        assert!(q.explanation.contains("queen on h4"), "{}", q.explanation);
    }

    #[test]
    fn rejects_illegal_moves() {
        assert!(review_game(
            START_FEN,
            &moves("e5"),
            Color::White,
            "me",
            &ReviewOptions::default()
        )
        .is_err());
    }
}
