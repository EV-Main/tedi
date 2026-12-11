//! A search completed as it is typed: what the word at the caret could become, GitHub's search bar's way.

use std::{
	collections::{BTreeMap, HashMap},
	ops::Range,
};

use strum::IntoEnumIterator as _;

use super::{Asking, Board, Facet, Filter, Is, Within, takes};
use crate::{
	labels::{HOURS, Type},
	workflow::{Bucket, Trees},
};

/// Days a dated facet offers, whatever the cards hold.
const DAYS: [&str; 5] = ["@today", ">=@today-1w", ">=@today-1m", "<@today-1m", "<@today-1y"];

/// Every value each facet offers as a clause of it is typed, the most taken first: what the cards within take, then
/// what any card may. Read once per board and scope: typing only reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Offers(HashMap<Facet, Vec<(String, usize)>>);
impl Offers {
	pub fn new(within: &Within, board: &Board, me: Option<&str>, workflows: &Trees) -> Self {
		let asking = Asking::new(&board.cards, me);
		let held: Vec<_> = board.cards.iter().filter(|c| within.holds(c, &asking)).collect();
		let mut counted: HashMap<Facet, BTreeMap<String, usize>> = HashMap::new();
		for card in &held {
			for facet in Facet::iter().filter(|f| !dated(*f)) {
				for value in takes(card, facet, &asking) {
					*counted.entry(facet).or_default().entry(value.to_string()).or_default() += 1;
				}
			}
		}
		let count = |facet: Facet, value: &str| {
			let filter = Filter::parse(facet, value).expect("an offered value parses");
			held.iter().filter(|c| filter.holds(c, &asking)).count()
		};
		let mut offered: HashMap<Facet, Vec<String>> = HashMap::new();
		for facet in Facet::iter() {
			let any: Vec<String> = match facet {
				Facet::Repo => board.cards.iter().filter_map(|c| c.link.project().owner().map(|o| format!("{o}/*"))).collect(),
				Facet::Assignee => board.assignable.values().flatten().cloned().chain(["none".into()]).collect(),
				Facet::Author | Facet::Mentions => vec!["none".into()],
				Facet::State => workflows.iter().flat_map(|(name, w)| paths(name, &w.buckets)).collect(),
				Facet::Type => Type::iter().map(|t| t.to_string()["t:".len()..].to_string()).chain(["none".into()]).collect(),
				Facet::Importance => (0..=9).map(|i| i.to_string()).chain(["none".into()]).collect(),
				Facet::Hours => HOURS.iter().map(u16::to_string).chain(["none".into()]).collect(),
				Facet::Label => board.colors.values().flat_map(|c| c.keys().cloned()).collect(),
				Facet::Is => Is::iter().map(|is| is.to_string()).collect(),
				Facet::Created | Facet::Updated => DAYS.map(str::to_string).to_vec(),
				Facet::Closed => DAYS.into_iter().chain(["none"]).map(str::to_string).collect(),
			};
			let people = matches!(facet, Facet::Assignee | Facet::Author | Facet::Mentions);
			offered.insert(facet, (people && me.is_some()).then(|| "@me".to_string()).into_iter().chain(any).collect());
		}
		let offers = Facet::iter()
			.map(|facet| {
				let mut values = counted.remove(&facet).unwrap_or_default();
				for value in offered.remove(&facet).expect("offered for each facet") {
					if let std::collections::btree_map::Entry::Vacant(at) = values.entry(value) {
						let n = count(facet, at.key());
						at.insert(n);
					}
				}
				let mut values: Vec<(String, usize)> = values.into_iter().filter(|(v, _)| !v.contains(char::is_whitespace)).collect(); // a word ends at a space
				values.sort_by(|(a, an), (b, bn)| bn.cmp(an).then_with(|| a.cmp(b)));
				(facet, values)
			})
			.collect();
		Self(offers)
	}

	/// What the word around `caret` (a byte offset into `typed`) could become; `None` where nothing completes it.
	pub fn complete(&self, typed: &str, caret: usize) -> Option<Completion> {
		let start = typed[..caret]
			.rfind(char::is_whitespace)
			.map_or(0, |i| i + typed[i..].chars().next().expect("found there").len_utf8());
		let end = typed[caret..].find(char::is_whitespace).map_or(typed.len(), |i| caret + i);
		let mut from = start;
		while let Some(rest) = typed[from..caret].strip_prefix('(').or_else(|| typed[from..caret].strip_prefix("-(")) {
			from = caret - rest.len();
		}
		if typed[from..caret].starts_with('-') {
			from += 1;
		}
		let word = &typed[from..caret];
		let offers = match word.split_once(':') {
			None => {
				let keys = Facet::iter().filter(|f| self.0.contains_key(f)).map(|f| (f.to_string(), Offer::Key(f)));
				let ops = ["OR", "AND"].into_iter().filter(|_| !word.is_empty()).map(|op| (op.to_string(), Offer::Operator(op)));
				let labels = self.bare_labels().filter(|_| !word.is_empty());
				pick(word, keys.chain(ops).chain(labels), false)
			}
			Some((key, value)) => match key.parse::<Facet>() {
				Ok(facet) => {
					let item = value.rfind(',').filter(|&i| !value[..i].ends_with('\\')).map_or(0, |i| i + 1);
					from += key.len() + 1 + item;
					let taken: Vec<&str> = value[..item].split(',').collect();
					let values = self.0[&facet].iter().filter(|(v, _)| !taken.contains(&v.as_str())).map(|(value, count)| {
						(
							value.clone(),
							Offer::Value {
								facet,
								value: value.clone(),
								count: *count,
							},
						)
					});
					pick(&value[item..], values, true)
				}
				Err(_) => pick(word, self.bare_labels(), true),
			},
		};
		(!offers.is_empty()).then_some(Completion { at: from..end, offers })
	}

	fn bare_labels(&self) -> impl Iterator<Item = (String, Offer)> {
		self.0[&Facet::Label]
			.iter()
			.filter(|(l, _)| l.split_once(':').is_some_and(|(k, _)| k.parse::<Facet>().is_err()))
			.map(|(label, count)| {
				(
					label.clone(),
					Offer::Label {
						label: label.clone(),
						count: *count,
					},
				)
			})
	}
}

/// The span of what is typed a pick replaces, and the picks, best first.
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
	pub at: Range<usize>,
	pub offers: Vec<Offer>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
	/// `key:`, opening its values.
	Key(Facet),
	/// A value of the facet, and how many cards here take it.
	Value {
		facet: Facet,
		value: String,
		count: usize,
	},
	/// A label written bare, `c:ci`: no facet goes by its prefix.
	Label {
		label: String,
		count: usize,
	},
	Operator(&'static str),
}
impl Offer {
	/// What replaces the span.
	pub fn text(&self) -> String {
		match self {
			Offer::Key(facet) => format!("{facet}:"),
			Offer::Value { value, .. } | Offer::Label { label: value, .. } => value.replace(',', "\\,"),
			Offer::Operator(op) => op.to_string(),
		}
	}

	/// Whether the clause stands once it is picked: a space follows it.
	pub fn ends(&self) -> bool {
		!matches!(self, Offer::Key(_))
	}
}

/// Those whose name starts with `typed`, then (`within`) those holding it, case aside; in the order given within each.
fn pick(typed: &str, named: impl Iterator<Item = (String, Offer)>, within: bool) -> Vec<Offer> {
	let typed = typed.to_lowercase();
	let (mut starts, mut holds) = (Vec::new(), Vec::new());
	for (name, offer) in named {
		let name = name.to_lowercase();
		match () {
			_ if name.starts_with(&typed) => starts.push(offer),
			_ if within && name.contains(&typed) => holds.push(offer),
			_ => {}
		}
	}
	starts.extend(holds);
	starts
}

fn dated(facet: Facet) -> bool {
	matches!(facet, Facet::Created | Facet::Updated | Facet::Closed)
}

/// `workflow/bucket…` of each bucket, a parent before its children.
fn paths(workflow: &str, buckets: &[Bucket]) -> Vec<String> {
	buckets
		.iter()
		.flat_map(|b| {
			let at = format!("{workflow}/{}", b.name);
			std::iter::once(at.clone()).chain(paths(&at, &b.buckets))
		})
		.collect()
}
