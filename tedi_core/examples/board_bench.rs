//! Times the board model over a dumped `/api/board` stream:
//! `cargo r -p tedi_core --example board_bench -- board.ndjson <me> [query]...`
use std::time::Instant;

use tedi_core::board::{Board, Facet, Part, Query, Within};

fn main() {
	let mut args = std::env::args().skip(1);
	let path = args.next().expect("a dumped /api/board stream");
	let me = args.next().expect("whom @me names");
	let queries: Vec<String> = args.collect();
	let raw = std::fs::read_to_string(path).expect("readable");
	let t = Instant::now();
	let parts: Vec<Part> = raw.lines().map(|l| serde_json::from_str(l).expect("a part per line")).collect();
	let mut board = Board::default();
	board.extend(parts);
	println!("parse+extend: {:?}, {} cards", t.elapsed(), board.cards.len());
	let within = Within::default();
	for q in queries {
		let query: Query = q.parse().expect("parses");
		let t = Instant::now();
		let hits = query.run(&within, &board.cards, Some(&me)).expect("runs");
		let run = t.elapsed();
		let t = Instant::now();
		for facet in [Facet::Repo, Facet::Assignee, Facet::State, Facet::Label] {
			query.tally(facet, &within, &board.cards, Some(&me)).expect("tallies");
		}
		println!("{q:?}: run {run:?} ({} hits), 4 tallies {:?}", hits.len(), t.elapsed());
	}
}
