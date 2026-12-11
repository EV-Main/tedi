#![doc = include_str!("../README.md")]

mod abi;
mod builtin;
mod dylib;
mod script;

use std::{
	collections::HashMap,
	path::{Path, PathBuf},
};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tedi_core::{
	board::Card,
	conflict::{Field, FieldEdit, list},
	workflow::{Bucket, Hook as Named, State, Workflow, WorkflowError},
};

const PRESETS: [(&str, &str); 2] = [
	("kanban", include_str!("../presets/kanban.toml")),
	("pull_requests", include_str!("../presets/pull_requests.toml")),
];

/// Who moves a card.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mover {
	Person(String),
	/// A workflow's rule, on a pull.
	Rule,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
	#[error("no preset {0}: tedi ships {shipped}", shipped = PRESETS.map(|(name, _)| name).join(", "))]
	Preset(String),
	#[error("reading {}", .0.display())]
	Read(PathBuf, #[source] std::io::Error),
	#[error(transparent)]
	Toml(#[from] toml::de::Error),
	#[error(transparent)]
	Workflow(#[from] WorkflowError),
	#[error("{at}: {why}")]
	Hook { at: String, why: String },
}

/// A hook asked for what its call doesn't allow; the move it was part of lands nothing.
#[derive(Debug, thiserror::Error)]
#[error("{at}: {why}")]
pub struct HookError {
	at: String,
	why: String,
}

/// What entering a bucket comes to.
#[derive(Debug, PartialEq)]
pub enum Entered {
	/// Every edit asked for that changes something, each made against the card the hooks were shown.
	Edits(Vec<FieldEdit>),
	/// The first refusal, in its hook's words.
	Rejected(String),
}

/// A workflow as a config names it: `preset:<name>` or a workflow file's path, or written out in place.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Spec {
	Named(String),
	Inline(Workflow),
}
impl std::fmt::Display for Spec {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Spec::Named(named) => f.write_str(named),
			Spec::Inline(_) => f.write_str("inline"),
		}
	}
}

/// A workflow's hooks, loaded. Only the instance's operator configures one: a library is code run in their process.
pub struct Hooks {
	/// By bucket path.
	on_enter: HashMap<Vec<String>, Vec<Loaded1>>,
	rules: Vec<Loaded1>,
}
impl Hooks {
	/// A library a workflow file names is found relative to the file.
	pub fn load(spec: &Spec) -> Result<(Workflow, Self), LoadError> {
		let named = match spec {
			Spec::Inline(workflow) => return Self::try_new(workflow.clone(), None),
			Spec::Named(named) => named,
		};
		match named.strip_prefix("preset:") {
			Some(name) => {
				let (_, src) = PRESETS.iter().find(|(n, _)| *n == name).ok_or_else(|| LoadError::Preset(name.into()))?;
				Self::try_new(toml::from_str(src)?, None)
			}
			None => {
				let path = Path::new(named);
				let src = std::fs::read_to_string(path).map_err(|e| LoadError::Read(path.into(), e))?;
				Self::try_new(toml::from_str(&src)?, path.parent())
			}
		}
	}

	/// `dir`: where a relative library path is relative to; none: no relative path is.
	fn try_new(workflow: Workflow, dir: Option<&Path>) -> Result<(Workflow, Self), LoadError> {
		workflow.check()?;
		let load = |named: &Named, role: Role, at: String| -> Result<Loaded1, LoadError> {
			let hook: Box<dyn Hook> = match named {
				Named::Builtin { builtin, params } => Box::new(builtin::Builtin::load(builtin, params, role, &workflow).map_err(|why| LoadError::Hook { at: at.clone(), why })?),
				Named::Script { script, .. } => Box::new(script::Script::load(script, role).map_err(|why| LoadError::Hook { at: at.clone(), why })?),
				Named::Dylib { lib, symbol, .. } => {
					let lib = match (lib.is_relative(), dir) {
						(true, Some(dir)) => dir.join(lib),
						(true, None) => {
							return Err(LoadError::Hook {
								at: at.clone(),
								why: format!("{} is relative, and a workflow outside a file has nothing to be relative to", lib.display()),
							});
						}
						(false, _) => lib.clone(),
					};
					Box::new(dylib::Dylib::load(&lib, symbol, role).map_err(|why| LoadError::Hook { at: at.clone(), why })?)
				}
			};
			let (Named::Builtin { params, .. } | Named::Dylib { params, .. } | Named::Script { params, .. }) = named;
			Ok(Loaded1 { at, params: params.clone(), hook })
		};
		fn walk(buckets: &[Bucket], at: &mut Vec<String>, out: &mut Vec<(Vec<String>, Vec<Named>)>) {
			for b in buckets {
				at.push(b.name.clone());
				out.push((at.clone(), b.on_enter.clone()));
				walk(&b.buckets, at, out);
				at.pop();
			}
		}
		let mut nodes = Vec::new();
		walk(&workflow.buckets, &mut Vec::new(), &mut nodes);
		let mut on_enter = HashMap::new();
		for (path, hooks) in nodes {
			let loaded = hooks
				.iter()
				.enumerate()
				.map(|(i, h)| load(h, Role::OnEnter, format!("{}.on_enter[{i}]", path.join("/"))))
				.collect::<Result<Vec<_>, _>>()?;
			on_enter.insert(path, loaded);
		}
		let rules = workflow
			.rules
			.iter()
			.enumerate()
			.map(|(i, h)| load(h, Role::Rule, format!("rules[{i}]")))
			.collect::<Result<Vec<_>, _>>()?;
		Ok((workflow, Self { on_enter, rules }))
	}

	/// Every `on_enter` hook of the buckets a move from `from` (`None`: no state) to `to` enters (those on `to`'s
	/// path below where the two part), outermost first, each shown the same card.
	pub fn enter(&self, workflow: &Workflow, card: &Card, from: Option<&State>, to: &State, mover: &Mover, now: Timestamp) -> Result<Entered, HookError> {
		let mut edits = Vec::new();
		for bucket in self.entered(from, to) {
			for loaded in &self.on_enter[&bucket] {
				let mut out = Buffer::default();
				self.call(loaded, workflow, card, now, Moment::Entering { from, to, mover }, &mut out)?;
				if let Some(why) = out.rejected {
					return Ok(Entered::Rejected(why));
				}
				edits.extend(out.edits.into_iter().map(|(field, new)| FieldEdit {
					field,
					seen: read(field, card),
					new,
				}));
			}
		}
		edits.retain(|e| e.new != e.seen);
		Ok(Entered::Edits(edits))
	}

	/// Where the first rule moving `card` off `current` (`None`: no state) sends it.
	pub fn rule(&self, workflow: &Workflow, card: &Card, current: Option<&State>, now: Timestamp) -> Result<Option<State>, HookError> {
		for loaded in &self.rules {
			let mut out = Buffer::default();
			self.call(loaded, workflow, card, now, Moment::Pulled { current }, &mut out)?;
			if let Some(to) = out.move_to
				&& Some(&to) != current
			{
				workflow.leaf(&to).map_err(|e| HookError {
					at: loaded.at.clone(),
					why: e.to_string(),
				})?;
				return Ok(Some(to));
			}
		}
		Ok(None)
	}

	fn entered(&self, from: Option<&State>, to: &State) -> Vec<Vec<String>> {
		let shared = from.map_or(0, |from| from.names().iter().zip(to.names()).take_while(|(a, b)| a == b).count());
		(shared + 1..=to.names().len()).map(|n| to.names()[..n].to_vec()).collect()
	}

	fn call(&self, loaded: &Loaded1, workflow: &Workflow, card: &Card, now: Timestamp, at: Moment, out: &mut Buffer) -> Result<(), HookError> {
		let ctx = Ctx {
			workflow,
			card,
			params: &loaded.params,
			now,
			at,
		};
		loaded.hook.call(&ctx, out).map_err(|why| HookError { at: loaded.at.clone(), why })
	}
}

trait Hook: Send + Sync {
	fn call(&self, ctx: &Ctx, out: &mut Buffer) -> Result<(), String>;
}

/// A hook with its parameters, and where the workflow names it, for errors.
struct Loaded1 {
	at: String,
	params: serde_json::Map<String, serde_json::Value>,
	hook: Box<dyn Hook>,
}

struct Ctx<'a> {
	workflow: &'a Workflow,
	card: &'a Card,
	params: &'a serde_json::Map<String, serde_json::Value>,
	now: Timestamp,
	at: Moment<'a>,
}
impl Ctx<'_> {
	/// What a hook reads: the card, its params, the workflow, now, and the move (entering) or the current state (a rule).
	fn read(&self) -> serde_json::Map<String, serde_json::Value> {
		let mut read = serde_json::json!({
			"card": self.card,
			"params": self.params,
			"workflow": self.workflow,
			"now": self.now,
		});
		match &self.at {
			Moment::Entering { from, to, mover } => read["move"] = serde_json::json!({ "from": from, "to": to, "mover": mover }),
			Moment::Pulled { current } => read["current"] = serde_json::json!(current),
		}
		match read {
			serde_json::Value::Object(read) => read,
			_ => unreachable!("built as an object"),
		}
	}
}
enum Moment<'a> {
	Entering { from: Option<&'a State>, to: &'a State, mover: &'a Mover },
	Pulled { current: Option<&'a State> },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
	OnEnter,
	Rule,
}

#[derive(Default)]
struct Buffer {
	edits: Vec<(Field, String)>,
	rejected: Option<String>,
	move_to: Option<State>,
}
impl Buffer {
	/// What a hook outside the builtins asked for, by name.
	fn ask(&mut self, edits: Vec<(String, String)>, rejected: Option<String>, move_to: Option<String>) -> Result<(), String> {
		for (field, value) in edits {
			self.edit(field.parse().map_err(|_| format!("no field {field:?}"))?, value)?;
		}
		self.rejected = rejected;
		self.move_to = move_to.map(|p| p.parse()).transpose().map_err(|e| format!("move_to: {e}"))?;
		Ok(())
	}

	fn edit(&mut self, field: Field, value: String) -> Result<(), String> {
		match field {
			Field::Title | Field::Labels | Field::Assignees | Field::Body | Field::State | Field::Related => {
				self.edits.push((field, value));
				Ok(())
			}
			Field::Comments | Field::SubIssues | Field::Parent => Err(format!("{field} is not edited by a hook")),
		}
	}
}

/// What `Field::read` renders of the stored issue a card was made from.
fn read(field: Field, card: &Card) -> String {
	match field {
		Field::Title => card.title.clone(),
		Field::Labels => list(&card.labels),
		Field::Assignees => list(&card.assignees),
		Field::Body => card.body.clone().expect("hooks run on cards read from the store, bodies and all"),
		Field::State => card.state.to_checkbox_contents(),
		Field::Related => list(&card.related.iter().map(ToString::to_string).collect::<Vec<_>>()),
		Field::Comments | Field::SubIssues | Field::Parent => unreachable!("buffered only once checked writable"),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn presets_load() {
		for (name, _) in PRESETS {
			Hooks::load(&Spec::Named(format!("preset:{name}"))).unwrap_or_else(|e| panic!("{name}: {e}"));
		}
	}
}
