//! Standard Algebraic Notation (SAN) and a small PGN reader, so the coach can
//! read games and write reviews people can follow.

use crate::board::Board;
use crate::movegen::legal_moves;
use crate::types::*;

/// SAN for a legal move, e.g. "Nf3", "exd5", "O-O", "e8=Q+", "Qh4#".
pub fn to_san(b: &mut Board, m: Move) -> String {
    let piece = b.piece_at(m.from()).expect("SAN: no piece on from-square");
    let mut s = String::new();
    if m.flag() == flag::CASTLE {
        s.push_str(if file_of(m.to()) == 6 { "O-O" } else { "O-O-O" });
    } else {
        let capture = b.piece_at(m.to()).is_some() || m.flag() == flag::EN_PASSANT;
        if piece.kind == PieceKind::Pawn {
            if capture {
                s.push((b'a' + file_of(m.from())) as char);
            }
        } else {
            s.push(piece.kind.to_char().to_ascii_uppercase());
            // Disambiguation.
            let others: Vec<Move> = legal_moves(b)
                .iter()
                .copied()
                .filter(|o| {
                    o.to() == m.to()
                        && o.from() != m.from()
                        && b.piece_at(o.from()).map(|p| p.kind) == Some(piece.kind)
                })
                .collect();
            if !others.is_empty() {
                let same_file = others
                    .iter()
                    .any(|o| file_of(o.from()) == file_of(m.from()));
                let same_rank = others
                    .iter()
                    .any(|o| rank_of(o.from()) == rank_of(m.from()));
                if !same_file {
                    s.push((b'a' + file_of(m.from())) as char);
                } else if !same_rank {
                    s.push((b'1' + rank_of(m.from())) as char);
                } else {
                    s.push_str(&square_name(m.from()));
                }
            }
        }
        if capture {
            s.push('x');
        }
        s.push_str(&square_name(m.to()));
        if let Some(k) = m.promotion() {
            s.push('=');
            s.push(k.to_char().to_ascii_uppercase());
        }
    }
    b.make_move(m);
    if b.in_check() {
        s.push(if legal_moves(b).is_empty() { '#' } else { '+' });
    }
    b.unmake_move();
    s
}

/// Parses SAN (tolerant of "+", "#", "!", "?" and "0-0") into a legal move.
pub fn from_san(b: &mut Board, san: &str) -> Option<Move> {
    let clean: String = san
        .trim()
        .trim_end_matches(['+', '#', '!', '?'])
        .replace('0', "O");
    let legal = legal_moves(b);
    if clean == "O-O" || clean == "O-O-O" {
        let target_file = if clean == "O-O" { 6 } else { 2 };
        return legal
            .iter()
            .copied()
            .find(|m| m.flag() == flag::CASTLE && file_of(m.to()) == target_file);
    }
    // Exact match against our own SAN output first (handles almost everything).
    for &m in legal.iter() {
        let ours = to_san(b, m);
        if ours.trim_end_matches(['+', '#']) == clean {
            return Some(m);
        }
    }
    // Lenient fallback: e.g. "Ngf3" when no disambiguation is needed, or "e8Q".
    let bytes = clean.as_bytes();
    let kind = match bytes.first() {
        Some(c) if c.is_ascii_uppercase() => PieceKind::from_char(*c as char)?,
        _ => PieceKind::Pawn,
    };
    let promo = clean
        .split('=')
        .nth(1)
        .and_then(|p| p.chars().next())
        .and_then(PieceKind::from_char)
        .or_else(|| {
            let last = clean.chars().last()?;
            if kind == PieceKind::Pawn && last.is_ascii_uppercase() {
                PieceKind::from_char(last)
            } else {
                None
            }
        });
    let core: String = clean
        .split('=')
        .next()?
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    if core.len() < 2 {
        return None;
    }
    let to = parse_square(&core[core.len() - 2..])?;
    let hint = &core[..core.len() - 2];
    legal.iter().copied().find(|m| {
        m.to() == to
            && b.piece_at(m.from()).map(|p| p.kind) == Some(kind)
            && m.promotion() == promo
            && hint.chars().all(|c| {
                if c.is_ascii_digit() {
                    rank_of(m.from()) == c as u8 - b'1'
                } else if c == 'x' {
                    true
                } else {
                    file_of(m.from()) == c as u8 - b'a'
                }
            })
    })
}

/// A game read from PGN.
#[derive(Clone, Debug, Default)]
pub struct PgnGame {
    pub headers: Vec<(String, String)>,
    pub start_fen: Option<String>,
    pub moves: Vec<String>,
    pub result: String,
}

impl PgnGame {
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Reads every game in a PGN text. Comments, variations and NAGs are skipped.
pub fn parse_pgn(text: &str) -> Vec<PgnGame> {
    let mut games = Vec::new();
    let mut cur = PgnGame::default();
    let mut in_moves = false;
    let mut movetext = String::new();
    let flush = |cur: &mut PgnGame, movetext: &mut String, games: &mut Vec<PgnGame>| {
        let mut depth_paren = 0;
        let mut in_brace = false;
        let mut cleaned = String::new();
        for c in movetext.chars() {
            match c {
                '{' => in_brace = true,
                '}' => in_brace = false,
                '(' if !in_brace => depth_paren += 1,
                ')' if !in_brace => depth_paren -= 1,
                _ if !in_brace && depth_paren == 0 => cleaned.push(c),
                _ => {}
            }
        }
        for tok in cleaned.split_whitespace() {
            if ["1-0", "0-1", "1/2-1/2", "*"].contains(&tok) {
                cur.result = tok.to_string();
                continue;
            }
            if tok.starts_with('$') {
                continue;
            }
            let t = tok.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            if !t.is_empty() {
                cur.moves.push(t.to_string());
            }
        }
        if !cur.moves.is_empty() || !cur.headers.is_empty() {
            games.push(std::mem::take(cur));
        }
        movetext.clear();
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            if in_moves {
                flush(&mut cur, &mut movetext, &mut games);
                in_moves = false;
            }
            let inner = &line[1..line.len() - 1];
            if let Some((k, v)) = inner.split_once(' ') {
                let v = v.trim().trim_matches('"').to_string();
                if k == "FEN" {
                    cur.start_fen = Some(v.clone());
                }
                cur.headers.push((k.to_string(), v));
            }
        } else if !line.is_empty() {
            in_moves = true;
            movetext.push_str(line);
            movetext.push(' ');
        }
    }
    flush(&mut cur, &mut movetext, &mut games);
    games
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn san_roundtrip_on_kiwipete() {
        let mut b =
            Board::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
                .unwrap();
        for m in legal_moves(&mut b).iter() {
            let s = to_san(&mut b, *m);
            assert_eq!(from_san(&mut b, &s), Some(*m), "{s}");
        }
    }

    #[test]
    fn san_examples() {
        let mut b = Board::startpos();
        let m = from_san(&mut b, "Nf3").unwrap();
        assert_eq!(m.uci(), "g1f3");
        let mut b =
            Board::from_fen("rnbqkbnr/pppp1ppp/8/4p3/6P1/5P2/PPPPP2P/RNBQKBNR b KQkq - 0 2")
                .unwrap();
        let m = from_san(&mut b, "Qh4").unwrap();
        assert_eq!(to_san(&mut b, m), "Qh4#");
    }

    #[test]
    fn reads_pgn() {
        let pgn = r#"[Event "Test"]
[White "Me"]
[Black "You"]

1. e4 {best by test} e5 2. Nf3 (2. f4 exf4) Nc6 3. Bb5 a6 1-0
"#;
        let games = parse_pgn(pgn);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].moves, vec!["e4", "e5", "Nf3", "Nc6", "Bb5", "a6"]);
        assert_eq!(games[0].header("White"), Some("Me"));
        assert_eq!(games[0].result, "1-0");
    }
}
