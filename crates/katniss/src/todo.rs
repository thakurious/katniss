//! `katniss todo …` (PLAN A7): the task list from the terminal. Every command is a daemon op, so the list
//! is the same one Katniss shows and the vault's `Todos.md` is written from.

use std::process::ExitCode;

use clap::Subcommand;
use katniss_core::paths::Paths;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum TodoCmd {
    /// Add a todo. A trailing date word ("fri", "tomorrow", "next week") becomes the due date.
    Add {
        /// What to do.
        #[arg(required = true)]
        text: Vec<String>,
        /// Due date: fri, tomorrow, +3d, 2026-12-01.
        #[arg(long)]
        due: Option<String>,
        /// Project (id, key or name).
        #[arg(long)]
        project: Option<String>,
        /// Whose it is, when not yours.
        #[arg(long)]
        owner: Option<String>,
        /// Jira key as an alias (found in the text when not given).
        #[arg(long)]
        jira: Option<String>,
    },
    /// List todos (open and waiting unless told otherwise).
    List {
        /// open, waiting, done, suggested or all.
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        project: Option<String>,
        /// Words in the text, or a Jira key.
        #[arg(long)]
        text: Option<String>,
    },
    /// Mark a todo done.
    Done { todo: i64 },
    /// Put a done or waiting todo back to open (also accepts a suggested one).
    Reopen { todo: i64 },
    /// Mark a todo as waiting on someone else.
    Waiting { todo: i64 },
    /// Drop a todo (or a suggestion).
    Drop { todo: i64 },
    /// Move a todo's date: tomorrow, next week, fri, 2026-12-01.
    Snooze { todo: i64, until: String },
    /// Change a todo.
    Edit {
        todo: i64,
        #[arg(long)]
        text: Option<String>,
        /// A date word, or "" to clear it.
        #[arg(long)]
        due: Option<String>,
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        jira: Option<String>,
    },
}

fn line(t: &Value) -> String {
    let mark = match t["status"].as_str().unwrap_or("") {
        "done" => "x",
        "waiting" => "~",
        "suggested" => "?",
        _ => " ",
    };
    let mut meta = Vec::new();
    if let Some(d) = t["due"].as_str() {
        meta.push(format!("due {d}"));
    }
    if let Some(p) = t["project"].as_str() {
        meta.push(p.to_string());
    }
    if t["owner"].as_str().is_some_and(|o| o != "me") {
        meta.push(format!("for {}", t["owner"].as_str().unwrap_or("")));
    }
    if let Some(j) = t["jira"].as_str() {
        meta.push(j.to_string());
    }
    if let Some(s) = t["source_label"].as_str() {
        meta.push(s.to_string());
    }
    if t["also"].as_i64().unwrap_or(0) > 0 {
        meta.push(format!(
            "also mentioned in {}",
            t["also_in"].as_array().map_or(String::new(), |a| a
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "))
        ));
    }
    format!(
        "{:>4} [{mark}] {}{}\n",
        t["todo"],
        t["text"].as_str().unwrap_or(""),
        if meta.is_empty() {
            String::new()
        } else {
            format!("  ({})", meta.join(" · "))
        }
    )
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &TodoCmd) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    match cmd {
        TodoCmd::Add {
            text,
            due,
            project,
            owner,
            jira,
        } => {
            let mut p = json!({"text": text.join(" "), "parse_date": due.is_none()});
            for (k, v) in [
                ("due", due),
                ("project", project),
                ("owner", owner),
                ("jira", jira),
            ] {
                if let Some(v) = v {
                    p[k] = json!(v);
                }
            }
            let r = c.call("todo_add", p)?;
            crate::print(cli.json, &r, || {
                if r["created"] == json!(true) {
                    format!("Added.\n{}", line(&r["todo"]))
                } else {
                    format!("Already on your list:\n{}", line(&r["todo"]))
                }
            });
        }
        TodoCmd::List {
            status,
            project,
            text,
        } => {
            let mut p = json!({});
            for (k, v) in [("status", status), ("project", project), ("text", text)] {
                if let Some(v) = v {
                    p[k] = json!(v);
                }
            }
            let r = c.call("todo_list", p)?;
            crate::print(cli.json, &r, || {
                let list = r["todos"].as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    return "Nothing here.\n".into();
                }
                list.iter().map(line).collect()
            });
        }
        TodoCmd::Done { todo } => status(cli, &mut c, *todo, "done")?,
        TodoCmd::Reopen { todo } => status(cli, &mut c, *todo, "open")?,
        TodoCmd::Waiting { todo } => status(cli, &mut c, *todo, "waiting")?,
        TodoCmd::Drop { todo } => status(cli, &mut c, *todo, "dropped")?,
        TodoCmd::Snooze { todo, until } => {
            let r = c.call("todo_snooze", json!({"todo": todo, "until": until}))?;
            crate::print(cli.json, &r, || line(&r["todo"]));
        }
        TodoCmd::Edit {
            todo,
            text,
            due,
            owner,
            project,
            jira,
        } => {
            let mut p = json!({"todo": todo});
            for (k, v) in [
                ("text", text),
                ("due", due),
                ("owner", owner),
                ("project", project),
                ("jira", jira),
            ] {
                if let Some(v) = v {
                    p[k] = json!(v);
                }
            }
            let r = c.call("todo_update", p)?;
            crate::print(cli.json, &r, || line(&r["todo"]));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn status(cli: &crate::Cli, c: &mut Client, todo: i64, status: &str) -> anyhow::Result<()> {
    let r = c.call("todo_status", json!({"todo": todo, "status": status}))?;
    crate::print(cli.json, &r, || line(&r["todo"]));
    Ok(())
}
