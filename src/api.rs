//! JSON API used by the web app (through WebAssembly) and by `e4c5 api`.
//!
//! One request in, one response out, both JSON. Keeping the whole coaching
//! interface behind this function means the browser and native builds run
//! exactly the same code, and it can be tested without a browser.

use crate::board::{Board, START_FEN};
use crate::coach::level::{choose_move, params_for, SteerOptions};
use crate::coach::moments;
use crate::coach::profile::Profile;
use crate::coach::review::{review_game, update_profile, ReviewOptions};
use crate::coach::rng::Rng;
use crate::movegen::parse_uci_move;
use crate::san::to_san;
use crate::search::{Limits, SearchConfig, Searcher};
use crate::types::Color;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Request {
    /// The coach's move at a level, optionally steering with a profile.
    CoachMove {
        #[serde(default)]
        fen: Option<String>,
        #[serde(default)]
        moves: Vec<String>,
        elo: u32,
        #[serde(default)]
        profile: Option<Profile>,
        #[serde(default)]
        seed: Option<u64>,
        #[serde(default)]
        steer_rate: Option<f64>,
    },
    /// Full-strength analysis.
    Analyse {
        #[serde(default)]
        fen: Option<String>,
        #[serde(default)]
        moves: Vec<String>,
        #[serde(default)]
        depth: Option<u32>,
        #[serde(default)]
        nodes: Option<u64>,
    },
    /// Is there a puzzle moment for the side to move?
    Moment {
        #[serde(default)]
        fen: Option<String>,
        #[serde(default)]
        moves: Vec<String>,
        profile: Profile,
        #[serde(default)]
        depth: Option<u32>,
    },
    /// What is going on in the position: the facts the board can draw, and
    /// whether this is a crucial moment.
    Insight {
        #[serde(default)]
        fen: Option<String>,
        #[serde(default)]
        moves: Vec<String>,
        #[serde(default)]
        depth: Option<u32>,
    },
    /// Did the player's move solve the moment?
    CheckMoment {
        #[serde(default)]
        fen: Option<String>,
        #[serde(default)]
        moves: Vec<String>,
        solution: String,
        played: String,
    },
    /// Post-game review; also returns the updated profile if one is given.
    Review {
        #[serde(default)]
        fen: Option<String>,
        moves: Vec<String>,
        color: String,
        #[serde(default)]
        player: String,
        #[serde(default)]
        depth: Option<u32>,
        #[serde(default)]
        profile: Option<Profile>,
        #[serde(default)]
        all_moves: bool,
    },
    /// Updates the profile's rating after a game and returns the next level.
    RecordGame {
        profile: Profile,
        engine_elo: u32,
        score: f64,
        #[serde(default)]
        moments_found: u32,
        #[serde(default)]
        moments_missed: u32,
        #[serde(default)]
        remembered: Vec<String>,
    },
}

fn setup(fen: &Option<String>, moves: &[String]) -> Result<Board, String> {
    let mut b = Board::from_fen(fen.as_deref().unwrap_or(START_FEN)).map_err(|e| e.to_string())?;
    for m in moves {
        let mv = parse_uci_move(&mut b, m).ok_or_else(|| format!("illegal move {m}"))?;
        b.make_move(mv);
    }
    Ok(b)
}

/// Handles one JSON request and returns a JSON response. Errors come back
/// as `{"error": "..."}`.
pub fn handle(request: &str) -> String {
    match handle_inner(request) {
        Ok(v) => v.to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

fn handle_inner(request: &str) -> Result<Value, String> {
    let req: Request = serde_json::from_str(request).map_err(|e| format!("bad request: {e}"))?;
    match req {
        Request::CoachMove {
            fen,
            moves,
            elo,
            profile,
            seed,
            steer_rate,
        } => {
            let mut b = setup(&fen, &moves)?;
            if crate::movegen::legal_moves(&mut b).is_empty() {
                return Err("no legal moves".into());
            }
            let mut s = Searcher::new(SearchConfig::default(), 16);
            let mut rng = Rng::new(seed.unwrap_or(b.hash ^ moves.len() as u64));
            let steer = SteerOptions {
                rate: steer_rate.unwrap_or(0.35),
                ..Default::default()
            };
            let level = params_for(elo);
            let c = choose_move(&mut s, &mut b, &level, profile.as_ref(), &steer, &mut rng);
            let san = to_san(&mut b, c.mv);
            let mut v = serde_json::to_value(&c).map_err(|e| e.to_string())?;
            v["san"] = json!(san);
            v["level"] = serde_json::to_value(level).map_err(|e| e.to_string())?;
            Ok(v)
        }
        Request::Analyse {
            fen,
            moves,
            depth,
            nodes,
        } => {
            let mut b = setup(&fen, &moves)?;
            let mut s = Searcher::new(SearchConfig::default(), 16);
            let limits = match (depth, nodes) {
                (_, Some(n)) => Limits::nodes(n),
                (Some(d), None) => Limits::depth(d),
                (None, None) => Limits::depth(8),
            };
            let r = s.search(&mut b, limits, &mut |_| {});
            let san = if r.best.is_null() {
                String::new()
            } else {
                to_san(&mut b, r.best)
            };
            Ok(json!({
                "best": r.best.uci(), "san": san, "score": r.score, "depth": r.depth,
                "nodes": r.nodes, "pv": r.pv.iter().map(|m| m.uci()).collect::<Vec<_>>()
            }))
        }
        Request::Moment {
            fen,
            moves,
            profile,
            depth,
        } => {
            let mut b = setup(&fen, &moves)?;
            let mut s = Searcher::new(SearchConfig::default(), 16);
            let m = moments::detect(&mut s, &mut b, &profile, depth.unwrap_or(5));
            serde_json::to_value(m).map_err(|e| e.to_string())
        }
        Request::Insight { fen, moves, depth } => {
            let mut b = setup(&fen, &moves)?;
            if crate::movegen::legal_moves(&mut b).is_empty() {
                return Err("the game is over".into());
            }
            let mut s = Searcher::new(SearchConfig::default(), 16);
            let i = crate::coach::insight::insight(&mut s, &mut b, depth.unwrap_or(4));
            serde_json::to_value(i).map_err(|e| e.to_string())
        }
        Request::CheckMoment {
            fen,
            moves,
            solution,
            played,
        } => {
            let mut b = setup(&fen, &moves)?;
            let mut s = Searcher::new(SearchConfig::default(), 16);
            let sol = parse_uci_move(&mut b, &solution).ok_or("illegal solution")?;
            let mv = parse_uci_move(&mut b, &played).ok_or("illegal move")?;
            let moment = moments::Moment {
                puzzle_id: String::new(),
                motif: crate::coach::motifs::Motif::WinsMaterial,
                similarity: 0.0,
                solution: sol,
                line: vec![sol],
                announcement: String::new(),
                hint: String::new(),
            };
            Ok(json!({ "solved": moments::is_solved(&mut s, &mut b, &moment, mv) }))
        }
        Request::Review {
            fen,
            moves,
            color,
            player,
            depth,
            profile,
            all_moves,
        } => {
            let c = if color.eq_ignore_ascii_case("black") {
                Color::Black
            } else {
                Color::White
            };
            let r = review_game(
                fen.as_deref().unwrap_or(START_FEN),
                &moves,
                c,
                &player,
                &ReviewOptions {
                    depth: depth.unwrap_or(8),
                    all_moves,
                },
            )?;
            let mut v = serde_json::to_value(&r).map_err(|e| e.to_string())?;
            if let Some(mut p) = profile {
                update_profile(&mut p, &r);
                v["profile"] = serde_json::to_value(p).map_err(|e| e.to_string())?;
            }
            Ok(v)
        }
        Request::RecordGame {
            mut profile,
            engine_elo,
            score,
            moments_found,
            moments_missed,
            remembered,
        } => {
            profile.record_game(engine_elo, score, moments_found, moments_missed);
            for id in remembered {
                if !profile.remembered.contains(&id) {
                    profile.remembered.push(id);
                }
            }
            let next = profile.next_level();
            Ok(json!({ "profile": profile, "next_level": next }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coach_move_returns_a_legal_move() {
        let r: Value = serde_json::from_str(&handle(
            r#"{"cmd":"coach_move","moves":["e2e4"],"elo":1000,"seed":5}"#,
        ))
        .unwrap();
        assert!(r.get("error").is_none(), "{r}");
        let mut b = Board::startpos();
        let e4 = parse_uci_move(&mut b, "e2e4").unwrap();
        b.make_move(e4);
        assert!(parse_uci_move(&mut b, r["mv"].as_str().unwrap()).is_some());
        assert!(r["san"].is_string());
    }

    #[test]
    fn errors_are_reported() {
        let r: Value =
            serde_json::from_str(&handle(r#"{"cmd":"analyse","moves":["e2e5"]}"#)).unwrap();
        assert!(r["error"].as_str().unwrap().contains("illegal"));
        let r: Value = serde_json::from_str(&handle("not json")).unwrap();
        assert!(r["error"].is_string());
    }

    #[test]
    fn moment_roundtrip() {
        let req = json!({
            "cmd": "moment",
            "fen": "4k3/8/r7/3N4/8/8/8/4K3 w - - 0 1",
            "profile": {"name":"me","rating":1200,"puzzles":[{"id":"fork-1","fen":"r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1","moves":["b5c7"],"themes":["fork"]}]}
        });
        let r: Value = serde_json::from_str(&handle(&req.to_string())).unwrap();
        assert_eq!(r["puzzle_id"], "fork-1");
        let check = json!({"cmd":"check_moment","fen":"4k3/8/r7/3N4/8/8/8/4K3 w - - 0 1","solution":r["solution"],"played":"d5c7"});
        let c: Value = serde_json::from_str(&handle(&check.to_string())).unwrap();
        assert_eq!(c["solved"], true);
    }

    #[test]
    fn insight_finds_the_fork() {
        let req = json!({"cmd":"insight","fen":"r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1","depth":4});
        let r: Value = serde_json::from_str(&handle(&req.to_string())).unwrap();
        assert_eq!(r["crucial"]["answer_uci"], "b5c7");
        assert_eq!(r["control"].as_array().unwrap().len(), 64);
    }

    #[test]
    fn full_review_covers_both_sides() {
        let req = json!({"cmd":"review","moves":["e4","e5","Bc4","Nc6","Qh5","Nf6","Qxf7#"],"color":"black","depth":4,"all_moves":true});
        let r: Value = serde_json::from_str(&handle(&req.to_string())).unwrap();
        assert_eq!(r["moves"].as_array().unwrap().len(), 7);
        assert_eq!(r["evals"].as_array().unwrap().len(), 8);
        assert!(
            r["accuracy_by_side"]["white"].as_f64().unwrap()
                > r["accuracy_by_side"]["black"].as_f64().unwrap()
        );
        assert_eq!(r["moves"][5]["class"], "blunder");
    }

    #[test]
    fn record_game_moves_the_level() {
        let req = json!({"cmd":"record_game","profile":{"name":"me","rating":1200},"engine_elo":1200,"score":1.0});
        let r: Value = serde_json::from_str(&handle(&req.to_string())).unwrap();
        assert!(r["next_level"].as_u64().unwrap() > 1200);
    }
}
