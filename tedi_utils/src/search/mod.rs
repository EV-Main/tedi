//! Ranked search over titled documents; grammar and ranking rule in docs/ARCHITECTURE.md#search.

#[cfg(feature = "picker")]
mod picker;
mod query;

use std::{borrow::Cow, cell::RefCell, cmp::Reverse};

use query::{Prepared, Query};

/// One searchable item. Selection maps back by its index in the input, which is also the final tiebreak.
#[derive(Clone, Debug)]
pub struct Candidate<'a> {
	pub title: Cow<'a, str>,
	/// Containing scopes, outermost first; the row shows them before the title.
	pub context: Vec<String>,
	pub body: Cow<'a, str>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SearchKind {
	#[default]
	Fuzzy,
	Exact,
	/// One regex over the displayed row.
	Regex,
	/// [`Self::Regex`], anchored to the whole row.
	RegexLine,
}
impl TryFrom<u8> for SearchKind {
	type Error = &'static str;

	fn try_from(count: u8) -> Result<Self, Self::Error> {
		match count {
			0 => Ok(Self::Fuzzy),
			1 => Ok(Self::Exact),
			2 => Ok(Self::Regex),
			3 => Ok(Self::RegexLine),
			_ => Err("--exact / -e can be specified at most 3 times"),
		}
	}
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
	#[error("invalid regex: {0}")]
	InvalidRegex(#[from] regex::Error),
	#[cfg(feature = "picker")]
	#[error("selection aborted")]
	Aborted,
	#[cfg(feature = "picker")]
	#[error("picker failed: {0}")]
	Picker(Box<dyn std::error::Error + Send + Sync>),
}

/// Indices of the candidates matching `query`, best first.
pub fn rank(candidates: Vec<Candidate<'_>>, kind: SearchKind, query: &str) -> Result<Vec<usize>, SearchError> {
	let mut ranking = Ranking::try_new(kind, query)?;
	for (index, candidate) in candidates.into_iter().enumerate() {
		ranking.feed(index, candidate);
	}
	Ok(ranking.finish())
}

/// [`rank`] over candidates fed one at a time, each under an index of its own, which is also the final tiebreak.
pub struct Ranking {
	query: Query,
	/// `(score, index, in_row)`
	scored: Vec<(i32, usize, bool)>,
}
impl Ranking {
	pub fn try_new(kind: SearchKind, query: &str) -> Result<Self, SearchError> {
		Ok(Self {
			query: Query::parse(kind, query)?,
			scored: Vec::new(),
		})
	}

	pub fn feed(&mut self, index: usize, candidate: Candidate<'_>) {
		let prepared = Prepared::new(index, candidate);
		if let Some(hit) = with_matcher(|m| self.query.score(&prepared, m)) {
			self.scored.push((hit.score, prepared.index, hit.in_row));
		}
	}

	/// Indices of the matches, best first.
	pub fn finish(self) -> Vec<usize> {
		self.sorted().map(|(index, _)| index).collect()
	}

	/// `(index, in_row)` of the matches, best first.
	fn sorted(mut self) -> impl Iterator<Item = (usize, bool)> {
		self.scored.sort_by_key(|&(score, index, _)| (Reverse(score), index));
		self.scored.into_iter().map(|(_, index, in_row)| (index, in_row))
	}
}

/// 0 matches → `None`; 1, or 1 with every term contiguous in its row → it; else interactive picker over all candidates, prefilled with `query`.
#[cfg(feature = "picker")]
pub async fn pick(candidates: Vec<Candidate<'static>>, kind: SearchKind, query: Option<&str>) -> Result<Option<usize>, SearchError> {
	let prepared = |candidates: Vec<Candidate<'static>>| candidates.into_iter().enumerate().map(|(i, c)| Prepared::new(i, c)).collect();
	let Some(q) = query else {
		return picker::run(prepared(candidates), kind, "").await;
	};
	let mut ranking = Ranking::try_new(kind, q)?;
	for (index, candidate) in candidates.iter().cloned().enumerate() {
		ranking.feed(index, candidate);
	}
	let shortlist: Vec<(usize, bool)> = ranking.sorted().collect();
	let in_row: Vec<usize> = shortlist.iter().filter_map(|&(index, in_row)| in_row.then_some(index)).collect();
	match (&shortlist[..], &in_row[..]) {
		([], _) => Ok(None),
		([(only, _)], _) | (_, [only]) => Ok(Some(*only)),
		_ => picker::run(prepared(candidates), kind, q).await,
	}
}

thread_local! {
	static MATCHER: RefCell<nucleo_matcher::Matcher> = RefCell::new(nucleo_matcher::Matcher::default());
}
/// `nucleo_matcher::Matcher` needs `&mut` and is costly to build, so each thread keeps one.
fn with_matcher<R>(f: impl FnOnce(&mut nucleo_matcher::Matcher) -> R) -> R {
	MATCHER.with(|m| f(&mut m.borrow_mut()))
}
