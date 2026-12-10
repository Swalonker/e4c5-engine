//! Command-line entry point.
//!
//! ```text
//! e4c5                      UCI mode (for GUIs and match runners)
//! e4c5 bench [depth]        fixed-depth search over test positions (nodes, speed)
//! e4c5 perft <depth> [fen]  move generator node count
//! e4c5 review <file.pgn> --player NAME [--depth N] [--profile p.json]
//! e4c5 moment --fen FEN --profile p.json [--depth N]
//! ```

use e4c5_engine::board::{Board, START_FEN};
use e4c5_engine::coach::moments;
use e4c5_engine::coach::profile::Profile;
use e4c5_engine::coach::review::{review_game, update_profile, ReviewOptions};
use e4c5_engine::movegen::perft;
use e4c5_engine::san::parse_pgn;
use e4c5_engine::search::{format_score, Limits, SearchConfig, Searcher};
use e4c5_engine::types::Color;
use std::time::Instant;

/// Positions for `bench`: a mix of openings, middlegames and endgames.
pub const BENCH_FENS: [&str; 12] = [
    START_FEN,
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "r1bqkb1r/pppp1ppp/2n2n2/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4",
    "rnbqkb1r/pp2pppp/3p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R b KQkq - 2 5",
    "r1bq1rk1/ppp2ppp/2np1n2/2b1p3/2B1P3/2NP1N2/PPP2PPP/R1BQ1RK1 w - - 0 7",
    "2rq1rk1/pp1bppbp/3p1np1/4n3/3NP3/1BN1BP2/PPPQ2PP/2KR3R w - - 9 13",
    "r2q1rk1/1b2bppp/p2ppn2/1p6/3BPP2/2NB4/PPPQ2PP/2KR3R w - - 0 13",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1",
    "8/8/4k3/8/2p5/8/B2P2K1/8 w - - 0 1",
    "r1b2rk1/2q1bppp/p2p1n2/np2p3/3PP3/5N1P/PPBN1PP1/R1BQR1K1 w - - 2 13",
    "4r1k1/1p3ppp/p1p5/2Pq4/1P1Pr3/P5Q1/5PPP/R4RK1 b - - 3 24",
];

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        None | Some("uci") => e4c5_engine::uci::run(),
        Some("bench") => {
            let depth = args.get(1).and_then(|d| d.parse().ok()).unwrap_or(8);
            let mut total = 0;
            let start = Instant::now();
            for fen in BENCH_FENS {
                let mut b = Board::from_fen(fen).unwrap();
                let mut s = Searcher::new(SearchConfig::default(), 16);
                let r = s.search(&mut b, Limits::depth(depth), &mut |_| {});
                println!(
                    "{:>10} nodes  {:>7}  {:<6} {}",
                    r.nodes,
                    format_score(r.score),
                    r.best.uci(),
                    fen
                );
                total += r.nodes;
            }
            let ms = start.elapsed().as_millis().max(1) as u64;
            println!("{} nodes {} nps", total, total * 1000 / ms);
        }
        Some("api") => {
            // One JSON request per stdin line, one JSON answer per line.
            use std::io::BufRead;
            for line in std::io::stdin().lock().lines() {
                let line = line.expect("stdin");
                if line.trim().is_empty() {
                    continue;
                }
                println!("{}", e4c5_engine::api::handle(&line));
            }
        }
        Some("perft") => {
            let depth = args.get(1).and_then(|d| d.parse().ok()).unwrap_or(5);
            let fen = if args.len() > 2 {
                args[2..].join(" ")
            } else {
                START_FEN.to_string()
            };
            let mut b = Board::from_fen(&fen).expect("valid FEN");
            let start = Instant::now();
            let n = perft(&mut b, depth);
            let ms = start.elapsed().as_millis().max(1) as u64;
            println!("perft({depth}) = {n}  ({} ms, {} Mnps)", ms, n / ms / 1000);
        }
        Some("review") => {
            let path = args
                .get(1)
                .expect("usage: e4c5 review <file.pgn> --player NAME");
            let player = arg(&args, "--player").unwrap_or_default();
            let depth = arg(&args, "--depth")
                .and_then(|d| d.parse().ok())
                .unwrap_or(8);
            let text = std::fs::read_to_string(path).expect("read PGN");
            let profile_path = arg(&args, "--profile");
            let mut profile = profile_path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| Profile::from_json(&t).ok())
                .unwrap_or_else(|| Profile::new(&player, 1200.0));
            let mut out = Vec::new();
            for g in parse_pgn(&text) {
                let white = g.header("White").unwrap_or("");
                let color = if !player.is_empty()
                    && g.header("Black")
                        .map(|b| b.eq_ignore_ascii_case(&player))
                        .unwrap_or(false)
                {
                    Color::Black
                } else if player.is_empty() || white.eq_ignore_ascii_case(&player) {
                    Color::White
                } else {
                    continue;
                };
                let fen = g.start_fen.clone().unwrap_or_else(|| START_FEN.to_string());
                match review_game(
                    &fen,
                    &g.moves,
                    color,
                    &player,
                    &ReviewOptions {
                        depth,
                        all_moves: false,
                    },
                ) {
                    Ok(r) => {
                        update_profile(&mut profile, &r);
                        out.push(r);
                    }
                    Err(e) => eprintln!("skipping game: {e}"),
                }
            }
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
            if let Some(p) = profile_path {
                std::fs::write(&p, profile.to_json()).expect("write profile");
            }
        }
        Some("moment") => {
            let fen = arg(&args, "--fen").expect("--fen required");
            let profile_path = arg(&args, "--profile").expect("--profile required");
            let depth = arg(&args, "--depth")
                .and_then(|d| d.parse().ok())
                .unwrap_or(5);
            let profile =
                Profile::from_json(&std::fs::read_to_string(profile_path).expect("read profile"))
                    .expect("valid profile");
            let mut b = Board::from_fen(&fen).expect("valid FEN");
            let mut s = Searcher::new(SearchConfig::default(), 16);
            let m = moments::detect(&mut s, &mut b, &profile, depth);
            println!("{}", serde_json::to_string_pretty(&m).unwrap());
        }
        Some(other) => {
            eprintln!("unknown command {other}; see the README for usage");
            std::process::exit(2);
        }
    }
}
