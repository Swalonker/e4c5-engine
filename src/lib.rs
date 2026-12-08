//! e4c5: a small chess engine that plays to teach.
//!
//! The engine part (board, move generation, search, evaluation) is a classic
//! alpha-beta engine. The `coach` module builds on top of it: it plays at the
//! learner's level, steers toward positions that test their weak spots,
//! spots "puzzle moments" and reviews their games.

#![allow(clippy::needless_range_loop)]

pub mod api;
pub mod bitboard;
pub mod board;
pub mod clock;
pub mod coach;
pub mod eval;
pub mod movegen;
pub mod san;
pub mod search;
pub mod types;
#[cfg(not(target_arch = "wasm32"))]
pub mod uci;
#[cfg(target_arch = "wasm32")]
pub mod wasm;
