//! What the coach knows about a player: their rating, which tactical themes
//! they tend to miss, and which puzzles they have practised.
//!
//! Stored as JSON so the web app (Chess Coach) and the Python tools can read
//! and write the same file.

use super::motifs::Motif;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A puzzle the player has practised (for example from Chess Coach).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Puzzle {
    pub id: String,
    /// Position before the player's first move.
    pub fen: String,
    /// Solution in UCI notation, player's moves first.
    pub moves: Vec<String>,
    #[serde(default)]
    pub themes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct GameRecord {
    pub engine_elo: u32,
    /// 1.0 win, 0.5 draw, 0.0 loss, from the player's side.
    pub score: f64,
    #[serde(default)]
    pub moments_found: u32,
    #[serde(default)]
    pub moments_missed: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub name: String,
    /// The coach's running estimate of the player's playing strength.
    pub rating: f64,
    /// Motif key -> how often the player goes wrong with it (0 = never, 1 = always).
    #[serde(default)]
    pub weaknesses: BTreeMap<String, f64>,
    #[serde(default)]
    pub puzzles: Vec<Puzzle>,
    #[serde(default)]
    pub games: Vec<GameRecord>,
    /// Puzzle ids the player recognised in a real game.
    #[serde(default)]
    pub remembered: Vec<String>,
}

impl Profile {
    pub fn new(name: &str, rating: f64) -> Profile {
        Profile {
            name: name.to_string(),
            rating,
            weaknesses: BTreeMap::new(),
            puzzles: vec![],
            games: vec![],
            remembered: vec![],
        }
    }

    pub fn from_json(s: &str) -> Result<Profile, serde_json::Error> {
        serde_json::from_str(s)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("profile serialises")
    }

    pub fn weakness(&self, m: Motif) -> f64 {
        self.weaknesses.get(m.key()).copied().unwrap_or(0.0)
    }

    /// Motifs that appear in practised puzzles.
    pub fn practised_motifs(&self) -> Vec<Motif> {
        let mut v: Vec<Motif> = self
            .puzzles
            .iter()
            .flat_map(|p| p.themes.iter().filter_map(|t| Motif::from_key(t)))
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Records a mistake (`missed = true`) or a success with a motif, as an
    /// exponential moving average so recent games count most.
    pub fn observe(&mut self, m: Motif, missed: bool) {
        let w = self.weaknesses.entry(m.key().to_string()).or_insert(0.3);
        *w = 0.8 * *w + 0.2 * if missed { 1.0 } else { 0.0 };
    }

    /// Elo-style update after a game against the coach at `engine_elo`.
    /// The next game is set where the player is expected to score about 50%.
    pub fn record_game(
        &mut self,
        engine_elo: u32,
        score: f64,
        moments_found: u32,
        moments_missed: u32,
    ) {
        let expected = expected_score(self.rating, engine_elo as f64);
        // Larger steps for the first games, so the level settles quickly.
        let k = if self.games.len() < 5 { 80.0 } else { 32.0 };
        self.rating = (self.rating + k * (score - expected)).clamp(400.0, 2800.0);
        self.games.push(GameRecord {
            engine_elo,
            score,
            moments_found,
            moments_missed,
        });
    }

    /// Level for the next game: at the player's rating, so games are close.
    pub fn next_level(&self) -> u32 {
        self.rating.round() as u32
    }
}

pub fn expected_score(rating: f64, opponent: f64) -> f64 {
    1.0 / (1.0 + 10f64.powf((opponent - rating) / 400.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rating_goes_up_after_a_win() {
        let mut p = Profile::new("me", 1200.0);
        p.record_game(1200, 1.0, 0, 0);
        assert!(p.rating > 1200.0);
        assert!(p.next_level() > 1200);
    }

    #[test]
    fn weakness_moves_toward_observations() {
        let mut p = Profile::new("me", 1200.0);
        for _ in 0..10 {
            p.observe(Motif::Fork, true);
        }
        assert!(p.weakness(Motif::Fork) > 0.8);
        for _ in 0..10 {
            p.observe(Motif::Fork, false);
        }
        assert!(p.weakness(Motif::Fork) < 0.2);
    }

    #[test]
    fn json_roundtrip() {
        let mut p = Profile::new("me", 1500.0);
        p.observe(Motif::Pin, true);
        p.puzzles.push(Puzzle {
            id: "abc".into(),
            fen: crate::board::START_FEN.into(),
            moves: vec!["e2e4".into()],
            themes: vec!["fork".into()],
        });
        assert_eq!(Profile::from_json(&p.to_json()).unwrap(), p);
    }
}
