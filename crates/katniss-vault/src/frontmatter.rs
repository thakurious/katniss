//! The YAML frontmatter of a note. Katniss owns a fixed set of keys per note; any other key in the file
//! is the user's and is carried through untouched. Values are single-line (scalars and inline lists),
//! so a key is always exactly one line and an update never has to parse YAML.

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Bool(bool),
    List(Vec<String>),
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.into())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}

impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Value::Int(n)
    }
}

fn scalar(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || " ._-/+@".contains(c))
        && !s.starts_with([' ', '-', '@'])
        && !s.ends_with(' ')
        && !matches!(
            s,
            "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "~"
        )
        && s.parse::<f64>().is_err();
    if plain {
        s.to_string()
    } else {
        let escaped = s
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        format!("\"{escaped}\"")
    }
}

fn value(v: &Value) -> String {
    match v {
        Value::Str(s) => scalar(s),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::List(l) => format!(
            "[{}]",
            l.iter().map(|s| scalar(s)).collect::<Vec<_>>().join(", ")
        ),
    }
}

pub fn line(k: &str, v: &Value) -> String {
    format!("{k}: {}", value(v))
}

/// A complete frontmatter block, ending with a newline.
pub fn render(keys: &[(String, Value)]) -> String {
    let mut out = String::from("---\n");
    for (k, v) in keys {
        out.push_str(&line(k, v));
        out.push('\n');
    }
    out.push_str("---\n");
    out
}

/// `text` with the managed keys set. A file without frontmatter is returned as it is: it isn't ours.
pub fn update(text: &str, keys: &[(String, Value)]) -> String {
    let Some(rest) = text.strip_prefix("---\n") else {
        return text.to_string();
    };
    let Some(end) = rest
        .find("\n---\n")
        .map(|i| i + 1)
        .or_else(|| rest.strip_suffix("\n---").map(|r| r.len() + 1))
    else {
        return text.to_string();
    };
    let (block, after) = rest.split_at(end);
    let mut lines: Vec<String> = block.lines().map(str::to_string).collect();
    for (k, v) in keys {
        let new = line(k, v);
        let prefix = format!("{k}:");
        // A note written before D47 carries `almanac_id`: the new key takes its line.
        let legacy = (k == "katniss_id").then_some(crate::LEGACY_ID);
        match lines
            .iter()
            .position(|l| l.starts_with(&prefix))
            .or_else(|| legacy.and_then(|old| lines.iter().position(|l| l.starts_with(old))))
        {
            Some(i) => lines[i] = new,
            None => lines.push(new),
        }
    }
    let mut out = String::from("---\n");
    for l in lines {
        out.push_str(&l);
        out.push('\n');
    }
    out.push_str(after);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(k: &str, v: Value) -> (String, Value) {
        (k.to_string(), v)
    }

    #[test]
    fn values_are_quoted_only_when_yaml_needs_it() {
        assert_eq!(value(&"plain words-1".into()), "plain words-1");
        assert_eq!(value(&"a: b".into()), "\"a: b\"");
        assert_eq!(value(&"[[Features/x]]".into()), "\"[[Features/x]]\"");
        assert_eq!(value(&"2026-11-23".into()), "2026-11-23");
        assert_eq!(value(&"123".into()), "\"123\"");
        assert_eq!(value(&"true".into()), "\"true\"");
        assert_eq!(value(&"say \"hi\"".into()), "\"say \\\"hi\\\"\"");
        assert_eq!(
            value(&Value::List(vec!["claude".into(), "t3 code".into()])),
            "[claude, t3 code]"
        );
    }

    #[test]
    fn update_changes_owned_keys_keeps_the_users_and_adds_new_ones() {
        let text = "---\nkatniss_id: s1\nstatus: active\ncssclasses: wide\n---\n\n# T\nbody\n";
        let out = update(
            text,
            &[
                k("katniss_id", "s1".into()),
                k("status", "merged".into()),
                k("project", "plat".into()),
            ],
        );
        assert_eq!(
            out,
            "---\nkatniss_id: s1\nstatus: merged\ncssclasses: wide\nproject: plat\n---\n\n# T\nbody\n"
        );
        // Idempotent.
        assert_eq!(
            update(
                &out,
                &[k("status", "merged".into()), k("project", "plat".into())]
            ),
            out
        );
        // No frontmatter: not ours, untouched.
        assert_eq!(update("# plain\n", &[k("a", "b".into())]), "# plain\n");
    }
}
