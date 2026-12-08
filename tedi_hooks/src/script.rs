//! A hook written in Starlark, inline in the workflow.

use tedi_script::{Event, Program};

use crate::{Buffer, Ctx, Hook, Role};

pub(crate) struct Script {
	program: Program,
	event: Event,
}
impl Script {
	pub(crate) fn load(src: &str, role: Role) -> Result<Self, String> {
		let program = Program::load(src, tedi_script::Role::Workflow)?;
		let event = match role {
			Role::OnEnter => Event::OnEnter,
			Role::Rule => Event::OnPull,
		};
		match program.handles(event) {
			true => Ok(Self { program, event }),
			false => Err(format!("the script defines no {event}")),
		}
	}
}

impl Hook for Script {
	fn call(&self, ctx: &Ctx, out: &mut Buffer) -> Result<(), String> {
		let asked = self.program.call(self.event, ctx.read(), None)?;
		out.ask(asked.edits, asked.rejected, asked.move_to)
	}
}
