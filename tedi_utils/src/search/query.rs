use std::{borrow::Cow, sync::OnceLock};

use nucleo_matcher::{
	Matcher, Utf32Str, Utf32String,
	pattern::{Atom, AtomKind, CaseMatching, Normalization},
};
use regex::Regex;

use super::{Candidate, SearchKind};

const SEPARATOR: &str = " > ";

/// A candidate in the shape matching runs on.
pub(super) struct Prepared<'a> {
	pub index: usize,
	/// The displayed row: context, then title.
	pub line: String,
	/// Text, not `Utf32String`: it is never fuzzy-matched, and turning megabytes of it into graphemes dwarfs the search.
	pub body: Cow<'a, str>,
	/// `body` lowercased, once a term ignoring case and not of ASCII alone searches it.
	folded: OnceLock<String>,
	title: Utf32String,
	context: Utf32String,
	/// Char offset of the title within `line`.
	title_offset: usize,
}
impl<'a> Prepared<'a> {
	pub fn new(index: usize, c: Candidate<'a>) -> Self {
		let context = c.context.join(SEPARATOR);
		let line = match context.is_empty() {
			true => c.title.to_string(),
			false => format!("{context}{SEPARATOR}{}", c.title),
		};
		let title_offset = line.chars().count() - c.title.chars().count();
		Self {
			index,
			title: c.title.as_ref().into(),
			context: context.as_str().into(),
			body: c.body,
			folded: OnceLock::new(),
			line,
			title_offset,
		}
	}

	fn field(&self, field: Field) -> Utf32Str<'_> {
		match field {
			Field::Title => self.title.slice(..),
			Field::Context => self.context.slice(..),
			Field::Body => unreachable!("the body is searched as text"),
		}
	}
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Field {
	Body,
	Context,
	Title,
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Quality {
	Fuzzy,
	Substring,
	WordPrefix,
	WholeWord,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
	Fuzzy,
	Substring,
	Word,
	Prefix,
	Suffix,
	Equal,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Exclude {
	OwnTitle,
	Anywhere,
}

pub(super) struct Term {
	kind: Kind,
	exclude: Option<Exclude>,
	/// Case-folded unless the term is case-sensitive.
	needle: Vec<char>,
	/// The needle as the body is searched for it: lowercased as the body is, unless the term is case-sensitive.
	text: String,
	ignore_case: bool,
	atom: Atom,
}
impl Term {
	/// Best hit across fields by [`TermHit::key`]: the first contiguous one in field order, else the first scatter.
	fn hit(&self, c: &Prepared, m: &mut Matcher) -> Option<TermHit> {
		let mut scatter = None;
		for field in [Field::Title, Field::Context, Field::Body] {
			match self.hit_in(c, field, m) {
				Some(hit) if hit.quality != Quality::Fuzzy => return Some(hit),
				Some(hit) => {
					scatter.get_or_insert(hit);
				}
				None => {}
			}
		}
		scatter
	}

	fn hit_in(&self, c: &Prepared, field: Field, m: &mut Matcher) -> Option<TermHit> {
		if field == Field::Body {
			return self.hit_in_body(c);
		}
		let haystack = c.field(field);
		let mut indices = Vec::new();
		let score = self.atom.indices(haystack, m, &mut indices)?;
		let mut quality = classify(haystack, &indices);
		if let Some((start, q)) = self.occurrences(haystack, self.kind).max_by_key(|&(start, q)| (q, std::cmp::Reverse(start)))
			&& q > quality
		{
			quality = q;
			indices = (start as u32..(start + self.needle.len()) as u32).collect();
		}
		if self.kind == Kind::Word && quality != Quality::WholeWord {
			return None;
		}
		Some(TermHit { field, quality, score, indices })
	}

	/// The body is never fuzzy-matched (over long text a scatter hits almost everything): its best contiguous occurrence.
	fn hit_in_body(&self, c: &Prepared) -> Option<TermHit> {
		let needle = self.text.as_str();
		let blind = self.ignore_case && needle.is_ascii(); // found case-blind in the body as it is, no folding it
		let haystack = match self.ignore_case && !blind {
			true => c.folded.get_or_init(|| c.body.to_lowercase()).as_str(),
			false => c.body.as_ref(),
		};
		let at = move |&start: &usize| {
			let found = haystack.as_bytes().get(start..start + needle.len());
			found.is_some_and(|b| if blind { b.eq_ignore_ascii_case(needle.as_bytes()) } else { b == needle.as_bytes() })
		};
		let starts: Box<dyn Iterator<Item = usize>> = match self.kind {
			Kind::Prefix => Box::new(Some(0).into_iter().filter(at)),
			Kind::Suffix => Box::new(haystack.len().checked_sub(needle.len()).into_iter().filter(at)),
			Kind::Equal => Box::new((haystack.len() == needle.len()).then_some(0).into_iter().filter(at)),
			Kind::Fuzzy | Kind::Substring | Kind::Word if blind => {
				let first = needle.as_bytes()[0];
				Box::new(memchr::memchr2_iter(first.to_ascii_lowercase(), first.to_ascii_uppercase(), haystack.as_bytes()).filter(at))
			}
			Kind::Fuzzy | Kind::Substring | Kind::Word => Box::new(haystack.match_indices(needle).map(|(start, _)| start)),
		};
		let mut best = None;
		for start in starts {
			let quality = classify_text(haystack, start..start + needle.len());
			if best.is_none_or(|b| quality > b) {
				best = Some(quality);
			}
			if quality == Quality::WholeWord {
				break;
			}
		}
		let quality = best?;
		if self.kind == Kind::Word && quality != Quality::WholeWord {
			return None;
		}
		Some(TermHit {
			field: Field::Body,
			quality,
			score: 0, // no matcher reads it: its quality is all there is to rank by
			indices: Vec::new(),
		})
	}

	/// Contiguous occurrences of the needle allowed by `kind`'s anchoring, with their quality.
	fn occurrences<'a>(&'a self, haystack: Utf32Str<'a>, kind: Kind) -> impl Iterator<Item = (usize, Quality)> + 'a {
		let (len, n) = (haystack.len(), self.needle.len());
		let starts = match kind {
			Kind::Prefix => 0..usize::from(n <= len),
			Kind::Suffix => len.saturating_sub(n)..len.saturating_sub(n) + usize::from(n <= len),
			Kind::Equal => 0..usize::from(n == len),
			Kind::Fuzzy | Kind::Substring | Kind::Word => 0..(len + 1).saturating_sub(n),
		};
		starts
			.filter(move |&s| n > 0 && (0..n).all(|j| fold(haystack.get((s + j) as u32), self.ignore_case) == self.needle[j]))
			.map(move |s| {
				let indices: Vec<u32> = (s as u32..(s + n) as u32).collect();
				(s, classify(haystack, &indices))
			})
	}

	/// `None` for a term with nothing left to match (`!`, `'`, `^` while typing).
	fn parse(token: &str, exact_mode: bool) -> Option<Self> {
		let (exclude, rest) = if let Some(rest) = token.strip_prefix("!!") {
			(Some(Exclude::Anywhere), rest)
		} else if let Some(rest) = token.strip_prefix('!') {
			(Some(Exclude::OwnTitle), rest)
		} else {
			(None, token)
		};
		let (kind, needle) = if let Some(inner) = rest.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')).filter(|i| !i.is_empty()) {
			(Kind::Word, inner)
		} else if let Some(inner) = rest.strip_prefix('\'') {
			(if exact_mode { Kind::Fuzzy } else { Kind::Substring }, inner)
		} else if let Some(inner) = rest.strip_prefix('^').and_then(|r| r.strip_suffix('$')) {
			(Kind::Equal, inner)
		} else if let Some(inner) = rest.strip_prefix('^') {
			(Kind::Prefix, inner)
		} else if let Some(inner) = rest.strip_suffix('$') {
			(Kind::Suffix, inner)
		} else if exact_mode || exclude.is_some() {
			(Kind::Substring, rest)
		} else {
			(Kind::Fuzzy, rest)
		};
		if needle.is_empty() {
			return None;
		}
		let ignore_case = !needle.chars().any(char::is_uppercase);
		let case = match ignore_case {
			true => CaseMatching::Ignore,
			false => CaseMatching::Respect,
		};
		let atom_of = |kind: Kind| {
			let atom_kind = match kind {
				Kind::Fuzzy => AtomKind::Fuzzy,
				Kind::Substring | Kind::Word => AtomKind::Substring,
				Kind::Prefix => AtomKind::Prefix,
				Kind::Suffix => AtomKind::Postfix,
				Kind::Equal => AtomKind::Exact,
			};
			Atom::new(needle, case, Normalization::Never, atom_kind, false)
		};
		Some(Self {
			kind,
			exclude,
			needle: needle.chars().map(|c| fold(c, ignore_case)).collect(),
			text: if ignore_case { needle.to_lowercase() } else { needle.to_string() },
			ignore_case,
			atom: atom_of(kind),
		})
	}
}

pub(super) enum Query {
	/// AND of OR-groups.
	Terms(Vec<Vec<Term>>),
	Regex(Regex),
}
impl Query {
	pub fn parse(kind: SearchKind, query: &str) -> Result<Self, regex::Error> {
		let query = query.trim();
		match kind {
			SearchKind::Regex | SearchKind::RegexLine if !query.is_empty() => {
				let anchored = match kind {
					SearchKind::RegexLine => format!("^(?:{query})$"),
					_ => query.to_owned(),
				};
				let smartcase = match query.chars().any(char::is_uppercase) {
					true => anchored,
					false => format!("(?i){anchored}"),
				};
				Ok(Self::Regex(Regex::new(&smartcase)?))
			}
			_ => Ok(Self::Terms(parse_terms(query, kind == SearchKind::Exact))),
		}
	}

	pub fn score(&self, c: &Prepared, m: &mut Matcher) -> Option<Hit> {
		let terms = match self {
			Self::Regex(re) => {
				#[cfg(not(feature = "picker"))]
				return re.is_match(&c.line).then_some(Hit { score: 0, in_row: true });
				#[cfg(feature = "picker")]
				{
					let found = re.find(&c.line)?;
					let start = c.line[..found.start()].chars().count();
					return Some(Hit {
						score: 0,
						in_row: true,
						line_indices: (start..start + found.as_str().chars().count()).collect(),
					});
				}
			}
			Self::Terms(groups) => groups,
		};
		let mut fields = [0u32; 3];
		let (mut contiguous, mut quality, mut nucleo) = (0u32, 0u32, 0u32);
		let mut in_row = true;
		let mut line_indices = Vec::new();
		for group in terms {
			let mut satisfied = false;
			let mut best: Option<TermHit> = None;
			for term in group {
				match term.exclude {
					Some(scope) => {
						let scope: &[Field] = match scope {
							Exclude::OwnTitle => &[Field::Title],
							Exclude::Anywhere => &[Field::Title, Field::Context, Field::Body],
						};
						satisfied |= scope.iter().all(|&f| term.hit_in(c, f, m).is_none());
					}
					None =>
						if let Some(hit) = term.hit(c, m) {
							satisfied = true;
							if best.as_ref().is_none_or(|b| hit.key() > b.key()) {
								best = Some(hit);
							}
						},
				}
			}
			if !satisfied {
				return None;
			}
			let Some(hit) = best else { continue };
			contiguous += u32::from(hit.quality != Quality::Fuzzy);
			in_row &= hit.quality != Quality::Fuzzy && hit.field != Field::Body;
			fields[hit.field as usize] += 1;
			quality += hit.quality as u32;
			nucleo += u32::from(hit.score);
			match hit.field {
				Field::Title => line_indices.extend(hit.indices.iter().map(|&i| i as usize + c.title_offset)),
				Field::Context => line_indices.extend(hit.indices.iter().map(|&i| i as usize)),
				Field::Body => {}
			}
		}
		line_indices.sort_unstable();
		line_indices.dedup();
		let [body, context, title] = fields;
		Some(Hit {
			score: pack(contiguous, title, context, body, quality, nucleo),
			in_row,
			#[cfg(feature = "picker")]
			line_indices,
		})
	}

	/// Char ranges of `body` hit by the query's positive terms, in order.
	#[cfg(feature = "picker")]
	pub fn body_highlights(&self, body: &str) -> Vec<std::ops::Range<usize>> {
		let Self::Terms(groups) = self else { return Vec::new() };
		let body32 = Utf32String::from(body);
		let mut ranges: Vec<std::ops::Range<usize>> = groups
			.iter()
			.flatten()
			.filter(|t| t.exclude.is_none())
			.flat_map(|t| {
				let kind = match t.kind {
					Kind::Fuzzy => Kind::Substring,
					k => k,
				};
				t.occurrences(body32.slice(..), kind)
					.filter(move |&(_, q)| kind != Kind::Word || q == Quality::WholeWord)
					.map(|(start, _)| start..start + t.needle.len())
					.collect::<Vec<_>>()
			})
			.collect();
		ranges.sort_unstable_by_key(|r| r.start);
		ranges
	}
}

pub(super) struct Hit {
	pub score: i32,
	/// Every positive term sits contiguously in the displayed row.
	pub in_row: bool,
	/// Char indices into the displayed row.
	#[cfg(feature = "picker")]
	pub line_indices: Vec<usize>,
}

struct TermHit {
	field: Field,
	quality: Quality,
	score: u16,
	indices: Vec<u32>,
}
impl TermHit {
	/// A scatter is a typo rather than a hit, so it loses to any contiguous hit before fields compare.
	fn key(&self) -> (bool, Field, Quality, u16) {
		(self.quality != Quality::Fuzzy, self.field, self.quality, self.score)
	}
}

//#[codestyle::skip(swappable-args)]
/// Item score: contiguous hit count, per-field hit counts (title first), summed quality, summed nucleo score.
/// shortcut: components saturate (15 terms per count, 31 quality, 1023 nucleo), far past any typed query.
fn pack(contiguous: u32, title: u32, context: u32, body: u32, quality: u32, nucleo: u32) -> i32 {
	let sat = |v: u32, bits: u32| v.min((1 << bits) - 1);
	let packed = sat(contiguous, 4) << 27 | sat(title, 4) << 23 | sat(context, 4) << 19 | sat(body, 4) << 15 | sat(quality, 5) << 10 | sat(nucleo, 10);
	i32::try_from(packed).expect("31 bits fit")
}

/// Word boundaries are the string edges and non-alphanumeric neighbours.
fn classify(haystack: Utf32Str<'_>, indices: &[u32]) -> Quality {
	let (Some(&first), Some(&last)) = (indices.first(), indices.last()) else {
		return Quality::Fuzzy;
	};
	if (last - first) as usize + 1 != indices.len() {
		return Quality::Fuzzy;
	}
	let boundary = |i: Option<u32>| i.is_none_or(|i| i as usize >= haystack.len() || !haystack.get(i).is_alphanumeric());
	match (boundary(first.checked_sub(1)), boundary(Some(last + 1))) {
		(true, true) => Quality::WholeWord,
		(true, false) => Quality::WordPrefix,
		_ => Quality::Substring,
	}
}

/// [`classify`] over text: the bytes `found`.
fn classify_text(haystack: &str, found: std::ops::Range<usize>) -> Quality {
	let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
	match (boundary(haystack[..found.start].chars().next_back()), boundary(haystack[found.end..].chars().next())) {
		(true, true) => Quality::WholeWord,
		(true, false) => Quality::WordPrefix,
		_ => Quality::Substring,
	}
}

fn fold(c: char, ignore_case: bool) -> char {
	match ignore_case {
		true => c.to_lowercase().next().expect("to_lowercase yields at least one char"),
		false => c,
	}
}

/// Whitespace separates ANDed terms (`\ ` escapes it); a lone `|` ORs its neighbours.
fn parse_terms(query: &str, exact_mode: bool) -> Vec<Vec<Term>> {
	let mut tokens: Vec<String> = Vec::new();
	let mut current = String::new();
	let mut chars = query.chars().peekable();
	while let Some(c) = chars.next() {
		match c {
			'\\' if chars.peek() == Some(&' ') => current.push(chars.next().expect("peeked")),
			c if c.is_whitespace() =>
				if !current.is_empty() {
					tokens.push(std::mem::take(&mut current));
				},
			c => current.push(c),
		}
	}
	if !current.is_empty() {
		tokens.push(current);
	}

	let mut groups: Vec<Vec<Term>> = Vec::new();
	let mut join_next = false;
	for token in tokens {
		if token == "|" {
			join_next = !groups.is_empty();
			continue;
		}
		let Some(term) = Term::parse(&token, exact_mode) else { continue };
		match (join_next, groups.last_mut()) {
			(true, Some(group)) => group.push(term),
			_ => groups.push(vec![term]),
		}
		join_next = false;
	}
	groups
}

#[cfg(test)]
mod tests {
	use crate::search::{Candidate, SearchKind, rank};

	/// `(title, context, body)` candidates → titles of matches, best first.
	fn check(kind: SearchKind, query: &str, candidates: &[(&str, &str, &str)]) -> Vec<String> {
		let candidates: Vec<Candidate> = candidates
			.iter()
			.map(|(title, context, body)| Candidate {
				title: (*title).into(),
				context: context.split(" > ").filter(|s| !s.is_empty()).map(str::to_owned).collect(),
				body: (*body).into(),
			})
			.collect();
		rank(candidates.clone(), kind, query).unwrap().into_iter().map(|i| candidates[i].title.to_string()).collect()
	}
	use SearchKind::*;

	#[test]
	fn whole_word_beats_word_prefix() {
		assert_eq!(check(Fuzzy, "fix", &[("fixtures", "", ""), ("fix_button", "", "")]), ["fix_button", "fixtures"]);
	}

	#[test]
	fn own_title_beats_context_beats_body() {
		let items = [("child", "o/r > fix crash", ""), ("unrelated", "", "we fix it"), ("fix crash", "o/r", "")];
		assert_eq!(check(Fuzzy, "fix", &items), ["fix crash", "child", "unrelated"]);
	}

	#[test]
	fn scatter_loses_to_any_contiguous_hit() {
		let items = [("pay off student mortgage and loans", "", ""), ("child", "postman route", ""), ("permit", "", "the postman")];
		assert_eq!(check(Fuzzy, "postman", &items), ["child", "permit", "pay off student mortgage and loans"]);
	}

	#[test]
	fn more_terms_in_title_wins() {
		let items = [("fix a", "", "button"), ("fix b", "button", ""), ("fix button", "", "")];
		assert_eq!(check(Fuzzy, "fix button", &items), ["fix button", "fix b", "fix a"]);
	}

	#[test]
	fn ties_keep_input_order() {
		assert_eq!(check(Fuzzy, "a", &[("a 2", "", ""), ("a 1", "", "")]), ["a 2", "a 1"]);
		assert_eq!(check(Fuzzy, "", &[("x", "", ""), ("y", "", "")]), ["x", "y"]);
	}

	#[test]
	fn word_term() {
		assert_eq!(check(Fuzzy, "'fix'", &[("fixtures", "", ""), ("a fix-up", "", "")]), ["a fix-up"]);
	}

	#[test]
	fn fuzzy_never_scatters_over_body() {
		assert_eq!(check(Fuzzy, "fbr", &[("x", "", "foo bar"), ("foobar", "", "")]), ["foobar"]);
		assert_eq!(check(Fuzzy, "bar", &[("x", "", "foo bar")]), ["x"]);
	}

	#[test]
	fn exclusion_scopes() {
		let items = [("crash", "", ""), ("other", "", "a crash"), ("plain", "", "")];
		assert_eq!(check(Fuzzy, "!crash", &items), ["other", "plain"]);
		assert_eq!(check(Fuzzy, "!!crash", &items), ["plain"]);
	}

	#[test]
	fn or_groups() {
		let items = [("alpha", "", ""), ("beta", "", ""), ("gamma", "", "")];
		assert_eq!(check(Fuzzy, "alpha | gamma", &items), ["alpha", "gamma"]);
		assert_eq!(check(Fuzzy, "| alpha |", &items), ["alpha"]);
	}

	#[test]
	fn anchors_and_escapes() {
		let items = [("fix button", "", ""), ("quick fix", "", ""), ("fix", "", "")];
		assert_eq!(check(Fuzzy, "^fix", &items), ["fix button", "fix"]);
		assert_eq!(check(Fuzzy, "fix$", &items), ["quick fix", "fix"]);
		assert_eq!(check(Fuzzy, "^fix$", &items), ["fix"]);
		assert_eq!(check(Fuzzy, "fix\\ b", &items), ["fix button"]);
	}

	#[test]
	fn smartcase() {
		let items = [("Fix", "", ""), ("fix", "", "")];
		assert_eq!(check(Fuzzy, "fix", &items).len(), 2);
		assert_eq!(check(Fuzzy, "Fix", &items), ["Fix"]);
	}

	#[test]
	fn exact_mode_flips_quote_to_fuzzy() {
		let items = [("foo bar", "", ""), ("fbr", "", "")];
		assert_eq!(check(Exact, "fbr", &items), ["fbr"]);
		assert_eq!(check(Exact, "'fbr", &items), ["fbr", "foo bar"]);
	}

	#[test]
	fn regex_over_displayed_row() {
		let items = [("#2 beta", "o/r", "alpha"), ("#1 alpha", "o/r", "")];
		assert_eq!(check(Regex, "r > #\\d alpha", &items), ["#1 alpha"]);
		assert_eq!(check(RegexLine, "#1 alpha", &items), Vec::<String>::new());
		assert_eq!(check(RegexLine, "o/r > #1.*", &items), ["#1 alpha"]);
		assert!(rank(Vec::new(), Regex, "(").is_err());
	}
}
