//! Universal Chess Interface, so the engine works in any chess GUI and in
//! match runners. Besides the standard options it exposes:
//! - `UCI_LimitStrength` / `UCI_Elo`: play as the coach at that level;
//! - `Coach_Profile`: path to a player profile JSON for coaching moments;
//! - `Feature_*`: switch search/eval ideas off, for the strength ladder.

use crate::board::Board;
use crate::coach::level::{choose_move, params_for, SteerOptions};
use crate::coach::profile::Profile;
use crate::coach::rng::Rng;
use crate::movegen::parse_uci_move;
use crate::search::{Limits, SearchConfig, SearchInfo, Searcher, MATE, MATE_BOUND};
use std::io::{self, BufRead, Write};
use std::thread::JoinHandle;

const NAME: &str = concat!("e4c5 ", env!("CARGO_PKG_VERSION"));

struct Options {
    hash_mb: usize,
    limit_strength: bool,
    elo: u32,
    profile: Option<Profile>,
    seed: u64,
}

fn uci_score(score: i32) -> String {
    if score.abs() >= MATE_BOUND {
        let plies = MATE - score.abs();
        let moves = (plies + 1) / 2;
        format!("mate {}", if score > 0 { moves } else { -moves })
    } else {
        format!("cp {score}")
    }
}

fn print_info(i: &SearchInfo) {
    let nps = (i.nodes * 1000).checked_div(i.ms).unwrap_or(0);
    let pv: Vec<String> = i.pv.iter().map(|m| m.uci()).collect();
    println!(
        "info depth {} seldepth {} score {} nodes {} nps {} time {} pv {}",
        i.depth,
        i.seldepth,
        uci_score(i.score),
        i.nodes,
        nps,
        i.ms,
        pv.join(" ")
    );
}

const FEATURES: [&str; 13] = [
    "Quiescence",
    "TT",
    "Ordering",
    "KillersHistory",
    "PVS",
    "NullMove",
    "LMR",
    "CheckExtension",
    "EvalPST",
    "EvalPawns",
    "EvalMobility",
    "EvalKingSafety",
    "EvalPieces",
];

fn set_feature(cfg: &mut SearchConfig, name: &str, on: bool) -> bool {
    match name {
        "Quiescence" => cfg.quiescence = on,
        "TT" => cfg.tt = on,
        "Ordering" => cfg.ordering = on,
        "KillersHistory" => cfg.killers_history = on,
        "PVS" => cfg.pvs = on,
        "NullMove" => cfg.null_move = on,
        "LMR" => cfg.lmr = on,
        "CheckExtension" => cfg.check_extension = on,
        "EvalPST" => cfg.eval.pst = on,
        "EvalPawns" => cfg.eval.pawns = on,
        "EvalMobility" => cfg.eval.mobility = on,
        "EvalKingSafety" => cfg.eval.king_safety = on,
        "EvalPieces" => cfg.eval.pieces = on,
        _ => return false,
    }
    true
}

pub fn run() {
    let stdin = io::stdin();
    let mut board = Board::startpos();
    let mut opts = Options {
        hash_mb: 32,
        limit_strength: false,
        elo: 1500,
        profile: None,
        seed: 1,
    };
    let mut searcher = Some(Searcher::new(SearchConfig::default(), opts.hash_mb));
    let mut running: Option<JoinHandle<Searcher>> = None;
    let mut stop_flag = searcher.as_ref().unwrap().stop_handle();
    let mut rng = Rng::new(opts.seed);

    let join = |running: &mut Option<JoinHandle<Searcher>>, searcher: &mut Option<Searcher>| {
        if let Some(h) = running.take() {
            *searcher = Some(h.join().expect("search thread"));
        }
    };

    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(&cmd) = tokens.first() else { continue };
        match cmd {
            "uci" => {
                println!("id name {NAME}");
                println!("id author Swalonker");
                println!("option name Hash type spin default 32 min 1 max 1024");
                println!("option name UCI_LimitStrength type check default false");
                println!("option name UCI_Elo type spin default 1500 min 400 max 2400");
                println!("option name Coach_Profile type string default <empty>");
                println!("option name Coach_Seed type spin default 1 min 0 max 1000000");
                for f in FEATURES {
                    println!("option name Feature_{f} type check default true");
                }
                println!("uciok");
            }
            "isready" => println!("readyok"),
            "ucinewgame" => {
                join(&mut running, &mut searcher);
                if let Some(s) = searcher.as_mut() {
                    s.new_game();
                }
                rng = Rng::new(opts.seed);
            }
            "setoption" => {
                join(&mut running, &mut searcher);
                let name_idx = tokens.iter().position(|t| *t == "name");
                let value_idx = tokens.iter().position(|t| *t == "value");
                let (Some(ni), Some(vi)) = (name_idx, value_idx) else {
                    continue;
                };
                let name = tokens[ni + 1..vi].join(" ");
                let value = tokens[vi + 1..].join(" ");
                let s = searcher.as_mut().unwrap();
                match name.as_str() {
                    "Hash" => {
                        opts.hash_mb = value.parse().unwrap_or(32);
                        s.resize_tt(opts.hash_mb);
                    }
                    "UCI_LimitStrength" => opts.limit_strength = value == "true",
                    "UCI_Elo" => opts.elo = value.parse().unwrap_or(1500),
                    "Coach_Seed" => {
                        opts.seed = value.parse().unwrap_or(1);
                        rng = Rng::new(opts.seed);
                    }
                    "Coach_Profile" => {
                        opts.profile = std::fs::read_to_string(&value)
                            .ok()
                            .and_then(|t| Profile::from_json(&t).ok());
                        if opts.profile.is_none() && !value.is_empty() && value != "<empty>" {
                            println!("info string could not read profile {value}");
                        }
                    }
                    n if n.starts_with("Feature_") => {
                        if !set_feature(&mut s.cfg, &n["Feature_".len()..], value == "true") {
                            println!("info string unknown option {n}");
                        }
                    }
                    _ => println!("info string unknown option {name}"),
                }
            }
            "position" => {
                join(&mut running, &mut searcher);
                let moves_idx = tokens.iter().position(|t| *t == "moves");
                let base = if tokens.get(1) == Some(&"fen") {
                    let end = moves_idx.unwrap_or(tokens.len());
                    Board::from_fen(&tokens[2..end].join(" "))
                } else {
                    Ok(Board::startpos())
                };
                match base {
                    Ok(b) => board = b,
                    Err(e) => {
                        println!("info string {e}");
                        continue;
                    }
                }
                if let Some(mi) = moves_idx {
                    for s in &tokens[mi + 1..] {
                        match parse_uci_move(&mut board, s) {
                            Some(m) => board.make_move(m),
                            None => {
                                println!("info string illegal move {s}");
                                break;
                            }
                        }
                    }
                }
            }
            "go" => {
                join(&mut running, &mut searcher);
                let mut s = searcher.take().unwrap();
                stop_flag = s.stop_handle();
                let get = |k: &str| {
                    tokens
                        .iter()
                        .position(|t| *t == k)
                        .and_then(|i| tokens.get(i + 1))
                        .and_then(|v| v.parse::<u64>().ok())
                };
                let white = board.side == crate::types::Color::White;
                let limits = if tokens.contains(&"infinite") {
                    Limits::default()
                } else if let Some(d) = get("depth") {
                    Limits::depth(d as u32)
                } else if let Some(n) = get("nodes") {
                    Limits::nodes(n)
                } else if let Some(t) = get("movetime") {
                    Limits::movetime(t)
                } else if let Some(t) = get(if white { "wtime" } else { "btime" }) {
                    Limits::from_clock(
                        t,
                        get(if white { "winc" } else { "binc" }).unwrap_or(0),
                        get("movestogo"),
                    )
                } else {
                    Limits::depth(6)
                };

                if opts.limit_strength {
                    // Coach mode: pick a level-appropriate move (fast, synchronous).
                    let level = params_for(opts.elo);
                    let mut b = board.clone();
                    // Respect the clock: a human-level move needs no more than its share of it.
                    s.set_deadline(
                        limits
                            .hard_ms
                            .map(|h| h.min(limits.soft_ms.unwrap_or(h) * 2)),
                    );
                    let c = choose_move(
                        &mut s,
                        &mut b,
                        &level,
                        opts.profile.as_ref(),
                        &SteerOptions::default(),
                        &mut rng,
                    );
                    println!(
                        "info depth {} score {} pv {}",
                        level.depth,
                        uci_score(c.score),
                        c.mv.uci()
                    );
                    if let Some(m) = c.motif {
                        println!("info string coach {:?} {}", c.kind, m.key());
                    }
                    println!("bestmove {}", c.mv.uci());
                    s.set_deadline(None);
                    searcher = Some(s);
                    continue;
                }

                let mut b = board.clone();
                running = Some(std::thread::spawn(move || {
                    let r = s.search(&mut b, limits, &mut |i| print_info(i));
                    println!("bestmove {}", r.best.uci());
                    io::stdout().flush().ok();
                    s
                }));
            }
            "stop" => {
                stop_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                join(&mut running, &mut searcher);
            }
            "d" => println!("{}\nFEN: {}", board.ascii(), board.fen()),
            "quit" => {
                stop_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                join(&mut running, &mut searcher);
                break;
            }
            _ => println!("info string unknown command {cmd}"),
        }
        io::stdout().flush().ok();
    }
}
