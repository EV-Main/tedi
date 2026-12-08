#![doc = include_str!("../README.md")]

/// What a script author reads: this crate's README.
pub const HELP: &str = include_str!("../README.md");

use std::{cell::RefCell, collections::BTreeMap, fmt};

use allocative::Allocative;
use serde_json::{Map, Value as Json};
use starlark::{
	environment::{FrozenModule, GlobalsBuilder, LibraryExtension, Methods, MethodsBuilder, Module},
	eval::Evaluator,
	starlark_module,
	syntax::{AstModule, Dialect},
	values::{Heap, NoSerialize, ProvidesStaticType, StarlarkValue, Value, none::NoneType, starlark_value},
};

/// Calls and loop iterations one load or one call runs: past it, it fails.
const TICKS: u64 = 2_000_000;
/// What one load or one call's heap may hold: past it, it fails.
const HEAP: usize = 16 << 20;
/// Frames deep.
const STACK: usize = 100;

/// A view's cards, narrowed by a query.
pub type Cards = Box<dyn Fn(Option<&str>) -> Result<Json, String>>;

/// Who runs a program, and so which events it may handle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Role {
	/// A workflow's hook, on the server.
	Workflow,
	/// A view's, in the viewer's browser.
	View,
	/// A lens's, in the viewer's browser: no events, its defs each take a card. `me` and `now` are its globals.
	Lens { me: Option<String>, now: String },
}
impl Role {
	fn events(&self) -> &'static [Event] {
		match self {
			Role::Workflow => &[Event::OnEnter, Event::OnPull],
			Role::View => &[Event::OnChanged, Event::OnSeen],
			Role::Lens { .. } => &[],
		}
	}
}

/// A handler is the top-level `def` of its name.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Event {
	/// A move enters the bucket.
	OnEnter,
	/// A pull stores the card.
	OnPull,
	/// What the view shows changed.
	OnChanged,
	/// The view is on screen.
	OnSeen,
}
impl Event {
	fn name(self) -> &'static str {
		match self {
			Event::OnEnter => "on_enter",
			Event::OnPull => "on_pull",
			Event::OnChanged => "on_changed",
			Event::OnSeen => "on_seen",
		}
	}
}
impl fmt::Display for Event {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.name())
	}
}

/// What a box of a view shows on its tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Badge {
	Dot,
	Count(u32),
}

/// What a call asked for; the caller applies all of it, or, the call failing, none.
#[derive(Debug, Default, PartialEq)]
pub struct Writes {
	/// `(field, value)`, in the order asked.
	pub edits: Vec<(String, String)>,
	pub rejected: Option<String>,
	pub move_to: Option<String>,
	/// By box; `None`: the view's own.
	pub badges: BTreeMap<Option<String>, Badge>,
	pub memo: Option<Json>,
}

/// A script, run once: its handlers, ready to be called.
pub struct Program {
	module: FrozenModule,
	role: Role,
}
impl Program {
	/// Fails on what doesn't parse or run, and on any top-level `on_*` that isn't a handler of `role`'s.
	pub fn load(src: &str, role: Role) -> Result<Self, String> {
		let dialect = Dialect {
			enable_load: false,
			..Dialect::Standard
		};
		let ast = AstModule::parse(name(&role), src.to_owned(), &dialect).map_err(|e| e.to_string())?;
		let module = Module::with_temp_heap(|module| {
			if let Role::Lens { me, now } = &role {
				module.set("me", module.heap().alloc(me.as_deref().map_or(Json::Null, Json::from)));
				module.set("now", module.heap().alloc(now.as_str()));
			}
			{
				let mut eval = Evaluator::new(&module);
				capped(&mut eval);
				eval.eval_module(ast, &globals()).map_err(|e| e.to_string())?;
			}
			for name in module.names() {
				let name = name.as_str();
				if !name.starts_with("on_") {
					continue;
				}
				let events = role.events().iter().map(|e| e.name()).collect::<Vec<_>>().join(", ");
				match role.events().iter().find(|e| e.name() == name) {
					None if events.is_empty() => return Err(format!("{name}: a {} handles no events, each def of it takes a card", self::name(&role))),
					None => return Err(format!("{name} is no event of a {}: {events}", self::name(&role))),
					Some(_) if module.get(name).expect("listed").get_type() != "function" => return Err(format!("{name} is no def")),
					Some(_) => {}
				}
			}
			module.freeze().map_err(|e| format!("{e:?}"))
		})?;
		Ok(Self { module, role })
	}

	pub fn handles(&self, event: Event) -> bool {
		self.defines(event.name())
	}

	/// Whether it has a top-level `def` of this name.
	pub fn defines(&self, def: &str) -> bool {
		self.module.get_option(def).expect("a frozen module reads").is_some_and(|v| v.value().get_type() == "function")
	}

	/// A lens's `def` called on `card`, under the caps a call runs under.
	pub fn apply(&self, def: &str, card: &Json) -> Result<Json, String> {
		assert!(matches!(self.role, Role::Lens { .. }), "only a lens's defs take a card");
		if !self.defines(def) {
			return Err(format!("no def {def}"));
		}
		Module::with_temp_heap(|module| {
			let mut eval = Evaluator::new(&module);
			capped(&mut eval);
			let f = self.module.get(def).expect("it defines it");
			let out = eval
				.eval_function(module.heap().access_owned_frozen_value(&f), &[module.heap().alloc(card.clone())], &[])
				.map_err(|e| e.to_string())?;
			out.to_json_value().map_err(|e| format!("{def}: {e}"))
		})
	}

	/// Runs `event`'s handler, if it defines one, on a `ctx` reading `attrs` and querying `cards`.
	pub fn call(&self, event: Event, attrs: Map<String, Json>, cards: Option<Cards>) -> Result<Writes, String> {
		assert!(self.role.events().contains(&event), "{event} is no event of a {}", name(&self.role));
		if !self.handles(event) {
			return Ok(Writes::default());
		}
		let host = Host {
			cards,
			writes: RefCell::new(Writes::default()),
		};
		Module::with_temp_heap(|module| {
			let mut eval = Evaluator::new(&module);
			capped(&mut eval);
			eval.extra = Some(&host);
			let ctx = module.heap().alloc_simple(Ctx { event, attrs });
			let handler = self.module.get(event.name()).expect("it handles the event");
			eval.eval_function(module.heap().access_owned_frozen_value(&handler), &[ctx], &[])
				.map(drop)
				.map_err(|e| e.to_string())
		})?;
		Ok(host.writes.into_inner())
	}
}

fn name(role: &Role) -> &'static str {
	match role {
		Role::Workflow => "workflow",
		Role::View => "view",
		Role::Lens { .. } => "lens",
	}
}

fn globals() -> starlark::environment::Globals {
	GlobalsBuilder::extended_by(&[LibraryExtension::Json]).build()
}

fn capped(eval: &mut Evaluator) {
	eval.set_max_callstack_size(STACK).expect("set once, before running");
	eval.set_max_tick_count(TICKS).expect("set once, before running");
	eval.set_max_heap_size(HEAP).expect("set once, before running");
}

/// What a call's methods reach beyond their `ctx`.
#[derive(ProvidesStaticType)]
struct Host {
	cards: Option<Cards>,
	writes: RefCell<Writes>,
}

fn host<'a>(eval: &Evaluator<'_, 'a, '_>) -> &'a Host {
	eval.extra.expect("set for every call").downcast_ref::<Host>().expect("a call's extra is its host")
}

/// A handler's one argument.
#[derive(Allocative, Debug, NoSerialize, ProvidesStaticType)]
struct Ctx {
	#[allocative(skip)]
	event: Event,
	#[allocative(skip)]
	attrs: Map<String, Json>,
}
impl fmt::Display for Ctx {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("<ctx>")
	}
}

starlark::methods_static!(CTX_METHODS = ctx_methods);

#[starlark_value(type = "ctx", StarlarkTypeRepr, UnpackValue)]
impl<'v> StarlarkValue<'v> for Ctx {
	fn get_methods() -> Option<&'static Methods> {
		Some(CTX_METHODS.methods())
	}

	fn get_attr(&self, attribute: &str, heap: Heap<'v>) -> Option<Value<'v>> {
		self.attrs.get(attribute).map(|v| heap.alloc(v.clone()))
	}

	fn dir_attr(&self) -> Vec<String> {
		self.attrs.keys().cloned().collect()
	}
}

/// Refuses what `ctx`'s event doesn't do.
fn only(ctx: &Ctx, what: &str, events: &[Event]) -> anyhow::Result<()> {
	match events.contains(&ctx.event) {
		true => Ok(()),
		false => anyhow::bail!("ctx.{what}: only {} calls it", events.iter().map(|e| e.name()).collect::<Vec<_>>().join(", ")),
	}
}

#[starlark_module]
fn ctx_methods(builder: &mut MethodsBuilder) {
	/// The cards the view shows, narrowed by `query`, the board's own query syntax.
	fn cards<'v>(this: &Ctx, #[starlark(require = pos)] query: Option<&str>, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<Value<'v>> {
		only(this, "cards", &[Event::OnChanged, Event::OnSeen])?;
		let cards = host(eval).cards.as_ref().expect("a view's call is given its cards");
		let found = cards(query).map_err(anyhow::Error::msg)?;
		Ok(eval.heap().alloc(found))
	}

	/// `n` > 0: a count; `True`: a dot; `0` or `False`: none. On the view's tab, or on box `box`'s.
	fn badge<'v>(this: &Ctx, #[starlark(require = pos)] n: Value<'v>, #[starlark(require = named)] r#box: Option<&str>, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<NoneType> {
		let host = host(eval);
		only(this, "badge", &[Event::OnChanged])?;
		let badge = match (n.unpack_bool(), n.unpack_i32()) {
			(Some(true), _) => Some(Badge::Dot),
			(Some(false), _) | (_, Some(0)) => None,
			(_, Some(n)) if n > 0 => Some(Badge::Count(n as u32)),
			_ => anyhow::bail!("ctx.badge: a count above 0, or a bool, not {n}"),
		};
		let mut writes = host.writes.borrow_mut();
		let at = r#box.map(str::to_owned);
		match badge {
			Some(badge) => _ = writes.badges.insert(at, badge),
			None => _ = writes.badges.remove(&at),
		}
		Ok(NoneType)
	}

	/// What `ctx.memo` reads from now on, for this viewer.
	fn remember<'v>(this: &Ctx, #[starlark(require = pos)] value: Value<'v>, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<NoneType> {
		let host = host(eval);
		only(this, "remember", &[Event::OnSeen])?;
		host.writes.borrow_mut().memo = Some(value.to_json_value()?);
		Ok(NoneType)
	}

	/// The card's `field` set to `value`.
	fn edit<'v>(this: &Ctx, #[starlark(require = pos)] field: &str, #[starlark(require = pos)] value: &str, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<NoneType> {
		let host = host(eval);
		only(this, "edit", &[Event::OnEnter])?;
		host.writes.borrow_mut().edits.push((field.to_owned(), value.to_owned()));
		Ok(NoneType)
	}

	/// The move refused, in these words.
	fn reject<'v>(this: &Ctx, #[starlark(require = pos)] why: &str, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<NoneType> {
		let host = host(eval);
		only(this, "reject", &[Event::OnEnter])?;
		host.writes.borrow_mut().rejected = Some(why.to_owned());
		Ok(NoneType)
	}

	/// The card moved to the leaf at `path`.
	fn move_to<'v>(this: &Ctx, #[starlark(require = pos)] path: &str, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<NoneType> {
		let host = host(eval);
		only(this, "move_to", &[Event::OnPull])?;
		host.writes.borrow_mut().move_to = Some(path.to_owned());
		Ok(NoneType)
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn attrs(v: Json) -> Map<String, Json> {
		v.as_object().expect("an object").clone()
	}

	#[test]
	fn an_unknown_handler_fails_at_load() {
		let e = Program::load("def on_enterr(ctx):\n    pass\n", Role::Workflow).err().expect("refused"); // a program has no Debug to show
		assert!(e.contains("on_enterr is no event of a workflow"), "{e}");
		assert!(Program::load("def on_seen(ctx):\n    pass\n", Role::Workflow).is_err());
		assert!(Program::load("on_seen = 1\n", Role::View).is_err());
		let helpers = Program::load("def count(xs):\n    return len(xs)\ndef on_changed(ctx):\n    ctx.badge(count(ctx.cards()))\n", Role::View).unwrap();
		assert!(helpers.handles(Event::OnChanged));
		assert!(!helpers.handles(Event::OnSeen));
	}

	#[test]
	fn caps_end_a_run() {
		let forever = Program::load("def on_changed(ctx):\n    for i in range(1000000000):\n        pass\n", Role::View).unwrap();
		let cards = || -> Option<Cards> { Some(Box::new(|_| Ok(json!([])))) };
		let e = forever.call(Event::OnChanged, Map::new(), cards()).expect_err("capped");
		assert!(e.contains("ticks"), "{e}");
		let nested = Program::load(
			"def on_changed(ctx):\n    xs = list(range(1000))\n    ctx.badge(len([1 for a in xs for b in xs for c in xs if False]))\n",
			Role::View,
		)
		.unwrap();
		let e = nested.call(Event::OnChanged, Map::new(), cards()).expect_err("capped");
		assert!(e.contains("ticks"), "{e}");
		let greedy = Program::load(
			"def on_changed(ctx):\n    x = []\n    for i in range(100000):\n        x.append('x' * 1000 + str(i))\n",
			Role::View,
		)
		.unwrap();
		let e = greedy.call(Event::OnChanged, Map::new(), cards()).expect_err("capped");
		assert!(e.contains("Heap memory limit"), "{e}");
		assert!(Program::load("def f(n):\n    return f(n + 1)\nx = f(0)\n", Role::View).is_err());
	}

	#[test]
	fn writes_buffer_and_a_failed_call_has_none() {
		let src = "def on_enter(ctx):\n    ctx.edit('state', ctx.params['to'])\n    if ctx.card['title'] == 'x':\n        fail('no')\n";
		let p = Program::load(src, Role::Workflow).unwrap();
		let writes = p.call(Event::OnEnter, attrs(json!({"card": {"title": "a"}, "params": {"to": "done"}})), None).unwrap();
		assert_eq!(writes.edits, [("state".to_string(), "done".to_string())]);
		assert!(p.call(Event::OnEnter, attrs(json!({"card": {"title": "x"}, "params": {"to": "done"}})), None).is_err());
		let pull = Program::load("def on_pull(ctx):\n    ctx.edit('title', 'x')\n", Role::Workflow).unwrap();
		let e = pull.call(Event::OnPull, Map::new(), None).expect_err("refused");
		assert!(e.contains("only on_enter"), "{e}");
	}

	#[test]
	fn a_lens_keeps_and_keys_each_card() {
		let lens = || Role::Lens {
			me: Some("ann".into()),
			now: "2026-12-08T00:00:00Z".into(),
		};
		let e = Program::load("def on_changed(ctx):\n    pass\n", lens()).err().expect("refused");
		assert!(e.contains("handles no events"), "{e}");
		let src = "def keep(c):\n    return c['repo'] == 'lib' or me in c['assignees']\ndef urgency(c):\n    return (c['importance'] or 0, now[:4])\n";
		let p = Program::load(src, lens()).unwrap();
		assert!(p.defines("keep"));
		assert!(p.defines("urgency"));
		assert!(!p.defines("me"));
		assert_eq!(p.apply("keep", &json!({"repo": "app", "assignees": ["ann"]})), Ok(json!(true)));
		assert_eq!(p.apply("keep", &json!({"repo": "app", "assignees": []})), Ok(json!(false)));
		assert_eq!(p.apply("urgency", &json!({"importance": 7})), Ok(json!([7, "2026"])));
		assert!(p.apply("nope", &json!({})).is_err());
		let forever = Program::load("def keep(c):\n    for i in range(1000000000):\n        pass\n", lens()).unwrap();
		assert!(forever.apply("keep", &json!({})).expect_err("capped").contains("ticks"));
	}

	#[test]
	fn a_view_badges_its_boxes_and_remembers() {
		let src = "def on_changed(ctx):\n    ctx.badge(len(ctx.cards('is:pr')))\n    ctx.badge(True, box='review')\n    ctx.badge(0, box='draft')\ndef on_seen(ctx):\n    ctx.remember({'seen': [c['link'] for c in ctx.cards()], 'me': ctx.me})\n";
		let p = Program::load(src, Role::View).unwrap();
		let cards = || -> Option<Cards> {
			Some(Box::new(|q| {
				Ok(match q {
					Some("is:pr") => json!([{"link": "a"}, {"link": "b"}]),
					_ => json!([{"link": "a"}]),
				})
			}))
		};
		let changed = p.call(Event::OnChanged, Map::new(), cards()).unwrap();
		assert_eq!(changed.badges, BTreeMap::from([(None, Badge::Count(2)), (Some("review".into()), Badge::Dot)]));
		let seen = p.call(Event::OnSeen, attrs(json!({"me": "ann", "memo": null})), cards()).unwrap();
		assert_eq!(seen.memo, Some(json!({"seen": ["a"], "me": "ann"})));
	}
}
