//! The secrets keeper as one of her hands (D83): `hands {action: keep, do: find|use|status, …}`. She finds a login by the words
//! of a site and has it delivered; **the value never reaches her**: `find` returns site and username only, and `use` hands the
//! password to the clipboard, a window, a file or the voice from here, and answers with what it did, never what it was.
//! A copy to the clipboard runs at once (kept out of clipboard history, cleared after 30 seconds) unless the turn read
//! outside text; typing it, saying it and writing it to a file are previews the person confirms every time. Adding,
//! importing and removing are `katniss keep` in the terminal, never a tool. The phone refuses the whole of `hands`.

use super::*;
use katniss_keep::{Entry, FileKey, Keep, Keyring};

/// How long a copied password stays on the clipboard.
const CLEAR_AFTER: Duration = Duration::from_secs(30);
/// The longest password she will say aloud (spelled out it must fit a short spoken line).
const SPEAK_MAX: usize = 60;

pub(super) fn keeper(d: &Daemon) -> Keep {
    if cfg!(test) {
        Keep::new(
            d.paths.keep_file(),
            Box::new(FileKey(d.paths.data_dir.join("keep.key"))),
        )
    } else {
        Keep::new(d.paths.keep_file(), Box::new(Keyring))
    }
}

fn nowish(site: &str, user: &str) -> String {
    if user.is_empty() {
        site.to_string()
    } else {
        format!("{site} ({user})")
    }
}

fn read_spec<'a>(what: String) -> Spec<'a> {
    let mut verdict = Verdict::default();
    verdict
        .found
        .push((Reach::Read, "looks up a login's name".into()));
    Spec {
        action: "keep",
        what,
        verdict,
        cwd: None,
        always_ask: None,
    }
}

fn quiet() -> Out {
    Out {
        code: Some(0),
        ..Out::default()
    }
}

pub(super) fn action_keep(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    match str_of(p, "do").unwrap_or("find") {
        "status" => status(d, p, confirmed),
        "find" => find(d, p, confirmed),
        "use" => use_it(d, p, confirmed),
        other => Err(bad(format!(
            "{other:?} isn't a keep action: find, use or status"
        ))),
    }
}

fn load(d: &Daemon) -> Result<katniss_keep::Vault, (Code, String)> {
    keeper(d)
        .load()
        .map_err(|e| (Code::NotReady, e.to_string()))
}

fn status(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let spec = read_spec("count the logins I keep".into());
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let n = load(d)?.entries.len();
    let said = match n {
        0 => "I don't keep any logins yet. You can import them from your browser with the keep command in the terminal.".to_string(),
        1 => "I keep one login.".to_string(),
        n => format!("I keep {n} logins."),
    };
    let mut r = finish(d, p, &spec, &ran, &quiet(), began, said)?;
    r["kept"] = json!(n);
    Ok(r)
}

fn find(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let q = str_of(p, "query")
        .ok_or_else(|| bad("\"query\" (the site or the words of it) is required"))?;
    let spec = read_spec(format!("look up my logins for \u{201c}{q}\u{201d}"));
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let vault = load(d)?;
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(8)
        .clamp(1, 20) as usize;
    let hits = vault.find(q, limit);
    let said = match hits.as_slice() {
        [] => format!("I don't have a login for \u{201c}{q}\u{201d}."),
        [e] => format!("I have one for {}.", nowish(&e.site, &e.username)),
        many => format!(
            "I have {} for that: {}.",
            many.len(),
            many.iter()
                .map(|e| nowish(&e.site, &e.username))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let mut r = finish(d, p, &spec, &ran, &quiet(), began, said)?;
    r["found"] = json!(!hits.is_empty());
    r["logins"] = json!(hits.iter().map(|e| e.public()).collect::<Vec<_>>());
    Ok(r)
}

/// A password said so it can be heard and written down: letters by name with their case, digits and symbols in words,
/// in groups of four.
pub(super) fn spell(s: &str) -> String {
    let word = |c: char| -> String {
        match c {
            'a'..='z' => c.to_string(),
            'A'..='Z' => format!("capital {}", c.to_ascii_lowercase()),
            '0'..='9' => c.to_string(),
            '-' => "dash".into(),
            '_' => "underscore".into(),
            '.' => "dot".into(),
            ',' => "comma".into(),
            '@' => "at".into(),
            '#' => "hash".into(),
            '$' => "dollar".into(),
            '%' => "percent".into(),
            '^' => "caret".into(),
            '&' => "ampersand".into(),
            '*' => "star".into(),
            '(' => "open bracket".into(),
            ')' => "close bracket".into(),
            '!' => "exclamation mark".into(),
            '?' => "question mark".into(),
            '+' => "plus".into(),
            '=' => "equals".into(),
            '/' => "slash".into(),
            '\\' => "backslash".into(),
            ':' => "colon".into(),
            ';' => "semicolon".into(),
            '\'' => "apostrophe".into(),
            '"' => "quote".into(),
            '<' => "less than".into(),
            '>' => "greater than".into(),
            '~' => "tilde".into(),
            '`' => "backtick".into(),
            '|' => "bar".into(),
            '[' => "open square bracket".into(),
            ']' => "close square bracket".into(),
            '{' => "open brace".into(),
            '}' => "close brace".into(),
            ' ' => "space".into(),
            other => format!("the character {other}"),
        }
    };
    s.chars()
        .collect::<Vec<_>>()
        .chunks(4)
        .map(|g| g.iter().map(|c| word(*c)).collect::<Vec<_>>().join(", "))
        .collect::<Vec<_>>()
        .join(". ")
}

/// Clears the clipboard if it still holds `secret` (the person may have copied something since).
pub(super) fn clear_if_held(ex: &dyn Exec, secret: &str) -> bool {
    let held = ex
        .run(&Run {
            argv: vec!["wl-paste".into(), "--no-newline".into()],
            timeout: Some(Duration::from_secs(3)),
            ..Run::default()
        })
        .ok()
        .filter(Out::ok);
    if held.is_some_and(|o| o.stdout == secret) {
        let _ = ex.run(&Run {
            argv: vec!["wl-copy".into(), "--clear".into()],
            timeout: Some(Duration::from_secs(3)),
            null_output: true,
            ..Run::default()
        });
        return true;
    }
    false
}

fn clear_later(secret: String) {
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(CLEAR_AFTER);
        clear_if_held(machine().as_ref(), &secret);
    });
}

fn pick<'a>(vault: &'a katniss_keep::Vault, p: &Map<String, Value>) -> Result<&'a Entry, Value> {
    let hits: Vec<&Entry> = match str_of(p, "item") {
        Some(id) => vault.get(id).into_iter().collect(),
        None => vault.find(str_of(p, "query").unwrap_or(""), 6),
    };
    match hits.as_slice() {
        [] => Err(json!({"found": false, "delivered": false,
            "said": format!("I don't have a login for \u{201c}{}\u{201d}.", str_of(p, "query").or_else(|| str_of(p, "item")).unwrap_or(""))})),
        [e] => Ok(e),
        many => Err(json!({"ambiguous": true, "delivered": false,
            "logins": many.iter().map(|e| e.public()).collect::<Vec<_>>(),
            "said": format!("Which one? I have {}.", many.iter().map(|e| nowish(&e.site, &e.username)).collect::<Vec<_>>().join(", "))})),
    }
}

fn use_it(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    if str_of(p, "query").is_none() && str_of(p, "item").is_none() {
        return Err(bad(
            "\"query\" (the site) or \"item\" (a login's id) is required",
        ));
    }
    let to = str_of(p, "to").unwrap_or("clipboard");
    let field = str_of(p, "field").unwrap_or("password");
    if !matches!(field, "password" | "username") {
        return Err(bad("\"field\" is password or username"));
    }
    let vault = load(d)?;
    let e = match pick(&vault, p) {
        Ok(e) => e,
        Err(reply) => return Ok(reply),
    };
    let secret: String = if field == "username" {
        e.username.clone()
    } else {
        e.password.clone()
    };
    let who = nowish(&e.site, &e.username);
    let ex = machine();
    let mut verdict = Verdict::default();
    let mut always: Option<String> = None;
    let mut window: Option<windows::Window> = None;
    let mut path: Option<PathBuf> = None;
    let what = match to {
        "clipboard" => {
            verdict.found.push((
                Reach::Write,
                format!("puts the {field} for {who} on your clipboard"),
            ));
            format!("put the {field} for {who} on the clipboard")
        }
        "type" => {
            let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
            let said = str_of(p, "target").unwrap_or("active");
            let w = match windows::resolve(&all, said, None) {
                windows::Found::One(w) => w.clone(),
                windows::Found::Many(m) => {
                    return Ok(
                        json!({"ambiguous": true, "delivered": false, "windows": m.iter().map(|w| w.public()).collect::<Vec<_>>(),
                        "said": format!("Which window? {} of them match; say the handle or the workspace.", m.len())}),
                    )
                }
                windows::Found::None => {
                    return Ok(json!({"found": false, "delivered": false,
                        "said": format!("I don't see a window like \u{201c}{said}\u{201d}.")}))
                }
            };
            // The same refusals as her typing: never into a terminal, a password manager or the polkit dialog.
            verdict.found.extend(
                katniss_hands::keys::verdict(&w, Some("x"), None)
                    .found
                    .into_iter()
                    .filter(|(r, _)| *r == Reach::Never),
            );
            verdict.found.push((
                Reach::Write,
                format!("types the {field} for {who} into the {} window", w.class),
            ));
            always = Some(format!(
                "it would type the {field} for {who} into the {} window",
                w.class
            ));
            let what = format!("type the {field} for {who} into the {} window", w.class);
            window = Some(w);
            what
        }
        "file" => {
            let said =
                str_of(p, "path").ok_or_else(|| bad("\"path\" (where to write it) is required"))?;
            let target = resolve_path(d, p, said);
            if target.exists() {
                return Ok(
                    json!({"delivered": false, "said": format!("{} already exists, so I didn't write over it. Pick another name.", target.display())}),
                );
            }
            verdict = file_verdict(d, &[], &[&target], &[]);
            always = Some(format!(
                "it would write the {field} for {who} into {}",
                target.display()
            ));
            let what = format!("write the {field} for {who} into {}", target.display());
            path = Some(target);
            what
        }
        "speak" => {
            if secret.chars().count() > SPEAK_MAX {
                return Ok(
                    json!({"delivered": false, "said": "That one is too long to say aloud. I can put it on the clipboard instead."}),
                );
            }
            verdict
                .found
                .push((Reach::Write, format!("says the {field} for {who} aloud")));
            always = Some(format!(
                "it would say the {field} for {who} aloud, so anyone nearby hears it"
            ));
            format!("say the {field} for {who} aloud")
        }
        other => {
            return Err(bad(format!(
                "{other:?} isn't a place to put it: clipboard, type, file or speak"
            )))
        }
    };
    let spec = Spec {
        action: "keep",
        what,
        verdict,
        cwd: None,
        always_ask: always,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let said = match to {
        "clipboard" => {
            let o = ex
                .run(&Run {
                    argv: vec!["wl-copy".into(), "--sensitive".into()],
                    stdin: Some(secret.clone().into_bytes()),
                    timeout: Some(Duration::from_secs(5)),
                    // wl-copy leaves a server holding the clipboard: its output is not waited for.
                    null_output: true,
                    ..Run::default()
                })
                .map_err(|e| (Code::Io, e.to_string()))?;
            if !o.ok() {
                return Err((Code::Io, "the clipboard didn't take it".into()));
            }
            clear_later(secret.clone());
            format!(
                "Copied the {field} for {who}. It clears from the clipboard in {} seconds.",
                CLEAR_AFTER.as_secs()
            )
        }
        "type" => {
            let w = window.ok_or_else(|| (Code::Io, "no window".to_string()))?;
            let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
            windows::apply(ex.as_ref(), &windows::Act::Focus, Some(&w), &all)
                .map_err(|e| (Code::Io, e.to_string()))?;
            let o = ex
                .run(&Run {
                    argv: vec!["wtype".into(), "-".into()],
                    stdin: Some(secret.clone().into_bytes()),
                    timeout: Some(Duration::from_secs(10)),
                    ..Run::default()
                })
                .map_err(|e| (Code::Io, e.to_string()))?;
            if !o.ok() {
                return Err((Code::Io, "typing it failed".into()));
            }
            format!(
                "Typed the {field} for {who} into the {} window. I didn't press Enter.",
                w.class
            )
        }
        "file" => {
            let t = path.ok_or_else(|| (Code::Io, "no path".to_string()))?;
            katniss_keep::write_private(&t, secret.as_bytes())
                .map_err(|e| (Code::Io, e.to_string()))?;
            format!(
                "Wrote the {field} for {who} to {}, readable only by you.",
                t.display()
            )
        }
        _ => {
            let mut q = Map::new();
            q.insert(
                "text".into(),
                json!(format!("The {field} for {}. {}.", e.site, spell(&secret))),
            );
            crate::voice_ops::preview(d, &q).map_err(|(_, m)| (Code::Io, m))?;
            format!("Said the {field} for {who} aloud.")
        }
    };
    // From now on this value is scrubbed from anything bound for a model, the index or the vault.
    katniss_core::redact::watch(&secret);
    let mut r = finish(d, p, &spec, &ran, &quiet(), began, said)?;
    r["delivered"] = json!(true);
    r["to"] = json!(to);
    r["login"] = e.public();
    Ok(r)
}
