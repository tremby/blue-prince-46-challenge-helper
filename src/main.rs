//! The interactive solver: a line editor around [`pipes::repl::Repl`].

use pipes::repl::{Flow, Repl, split_words};
use rustyline::completion::{Completer, Pair};
use rustyline::config::Configurer;
use rustyline::error::ReadlineError;
use rustyline::highlight::Highlighter;
use rustyline::hint::Hinter;
use rustyline::history::DefaultHistory;
use rustyline::validate::Validator;
use rustyline::{Context, Editor, Helper};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

struct Completion {
	repl: Rc<RefCell<Repl>>,
}

impl Helper for Completion {}
impl Highlighter for Completion {}
impl Validator for Completion {}

impl Hinter for Completion {
	type Hint = String;
}

impl Completer for Completion {
	type Candidate = Pair;

	fn complete(
		&self,
		line: &str,
		pos: usize,
		_: &Context,
	) -> rustyline::Result<(usize, Vec<Pair>)> {
		let start = line[..pos].rfind([' ', '\t', ',']).map_or(0, |i| i + 1);
		let before = split_words(&line[..start])
			.unwrap_or_else(|_| line[..start].split_whitespace().map(String::from).collect());
		let words = self.repl.borrow().complete(&before, &line[start..pos]);
		Ok((
			start,
			words
				.into_iter()
				.map(|w| Pair {
					display: w.clone(),
					replacement: w,
				})
				.collect(),
		))
	}
}

fn history_file() -> Option<PathBuf> {
	std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".pipes_solver_history"))
}

fn terminal_width() -> usize {
	terminal_size::terminal_size().map_or(80, |(w, _)| w.0 as usize)
}

fn main() -> rustyline::Result<()> {
	let repl = Rc::new(RefCell::new(Repl::new()));
	let mut editor: Editor<Completion, DefaultHistory> = Editor::new()?;
	editor.set_helper(Some(Completion { repl: repl.clone() }));
	editor.set_max_history_size(2000)?;
	let history = history_file();
	if let Some(h) = &history {
		let _ = editor.load_history(h);
	}
	println!("Pipes puzzle solver. Type 'help' for commands.");
	loop {
		let line = match editor.readline("\n> ") {
			Ok(line) => line,
			Err(ReadlineError::Interrupted | ReadlineError::Eof) => {
				println!();
				break;
			}
			Err(e) => return Err(e),
		};
		let line = line.trim();
		if line.is_empty() {
			continue;
		}
		let _ = editor.add_history_entry(line);
		let mut out = String::new();
		let flow = {
			let mut r = repl.borrow_mut();
			r.width = terminal_width();
			r.execute(line, &mut out)
		};
		print!("{out}");
		if let Flow::Quit = flow {
			break;
		}
	}
	if let Some(h) = &history {
		let _ = editor.save_history(h);
	}
	Ok(())
}
