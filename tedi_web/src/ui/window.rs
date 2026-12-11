//! A scrolled list drawn as far as its viewport reaches: the rows out of sight take their room as padding.

use std::{collections::HashMap, ops::Range};

use tedi_core::IssueLink;

/// Drawn past each edge of the viewport, so a scroll lands on rows already there.
const AHEAD: f64 = 800.0;
/// A row's height until it is drawn and measured.
const GUESS: f64 = 120.0;

/// Where a scrolled list's viewport is, in px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Viewport {
	pub top: f64,
	pub height: f64,
}

/// The rows to draw, the room the rows above and below them take, and where the list ends.
pub(super) struct Window {
	pub rows: Range<usize>,
	pub before: f64,
	pub after: f64,
	pub end: f64,
}

/// Of the rows `keys` laid down from `start`, each followed by `gap`, those `seen` reaches.
pub(super) fn window<'a>(keys: impl Iterator<Item = &'a IssueLink>, heights: &HashMap<IssueLink, f64>, gap: f64, start: f64, seen: Viewport) -> Window {
	let (from, to) = (seen.top - AHEAD, seen.top + seen.height + AHEAD);
	let (mut at, mut before, mut after) = (start, 0.0, 0.0);
	let (mut first, mut last) = (None, 0);
	for (n, key) in keys.enumerate() {
		let room = heights.get(key).copied().unwrap_or(GUESS) + gap; // not drawn yet: guessed
		match (at + room < from, at > to) {
			(true, _) => {
				before += room;
				last = n + 1;
			}
			(_, true) => after += room,
			(false, false) => {
				first.get_or_insert(n);
				last = n + 1;
			}
		}
		at += room;
	}
	Window {
		rows: first.unwrap_or(last)..last,
		before,
		after,
		end: at,
	}
}
