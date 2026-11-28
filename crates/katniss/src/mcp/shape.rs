//! What a tool result looks like when it reaches the model: every string redacted once more (what Katniss stores
//! already was; this is the last gate before text leaves for an agent) and the whole capped at a size, by
//! dropping the tail of the biggest list or cutting the longest text, never by cutting JSON in the middle.

use katniss_core::redact::redact;
use serde_json::Value;

/// Redacts every string in `v` in place.
pub fn redact_all(v: &mut Value) {
    match v {
        Value::String(s) => {
            let r = redact(s);
            if r.changed() {
                *s = r.text;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact_all),
        Value::Object(o) => o.values_mut().for_each(redact_all),
        _ => {}
    }
}

#[derive(Clone)]
enum Step {
    Key(String),
    Index(usize),
}

fn size(v: &Value) -> usize {
    serde_json::to_string(v).map_or(0, |s| s.len())
}

fn walk(
    v: &Value,
    path: &mut Vec<Step>,
    arrays: &mut (usize, Vec<Step>),
    strings: &mut (usize, Vec<Step>),
) {
    match v {
        Value::Array(a) => {
            if a.len() > 1 && size(v) > arrays.0 {
                *arrays = (size(v), path.clone());
            }
            for (i, x) in a.iter().enumerate() {
                path.push(Step::Index(i));
                walk(x, path, arrays, strings);
                path.pop();
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                path.push(Step::Key(k.clone()));
                walk(x, path, arrays, strings);
                path.pop();
            }
        }
        Value::String(s) if s.len() > strings.0 => *strings = (s.len(), path.clone()),
        _ => {}
    }
}

fn at<'a>(v: &'a mut Value, path: &[Step]) -> Option<&'a mut Value> {
    let mut cur = v;
    for s in path {
        cur = match s {
            Step::Key(k) => cur.get_mut(k)?,
            Step::Index(i) => cur.get_mut(*i)?,
        };
    }
    Some(cur)
}

/// Shrinks `v` until its JSON is at most `cap` bytes. Returns whether anything was cut.
pub fn fit(v: &mut Value, cap: usize) -> bool {
    let mut cut = false;
    // Room for the note that says something was cut.
    let target = cap.saturating_sub(160);
    for _ in 0..200 {
        if size(v) <= target {
            break;
        }
        let (mut arrays, mut strings) = ((0, vec![]), (0, vec![]));
        walk(v, &mut vec![], &mut arrays, &mut strings);
        // A list of many items shrinks first; a lone huge text is cut by a third.
        if arrays.0 >= strings.0 && arrays.0 > 0 {
            if let Some(Value::Array(a)) = at(v, &arrays.1) {
                let keep = (a.len() / 2).max(1);
                a.truncate(keep);
                cut = true;
                continue;
            }
        }
        if strings.0 > 0 {
            if let Some(Value::String(s)) = at(v, &strings.1) {
                let to = s.len() * 2 / 3;
                let mut end = to.min(s.len());
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                s.truncate(end);
                s.push_str(" …[cut]");
                cut = true;
                continue;
            }
        }
        break;
    }
    if cut {
        if let Value::Object(o) = v {
            o.insert(
                "_truncated".into(),
                Value::String("this answer was cut to fit; ask again with a narrower question or a smaller limit".into()),
            );
        }
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn secrets_are_redacted_everywhere_in_the_result() {
        let mut v = json!({"a": ["key sk-ant-api03-abcdefghijklmnopqrstuvwx"], "b": {"c": "fine"}});
        redact_all(&mut v);
        assert!(!v
            .to_string()
            .contains("sk-ant-api03-abcdefghijklmnopqrstuvwx"));
        assert_eq!(v["b"]["c"], "fine");
    }

    #[test]
    fn a_big_list_loses_its_tail_and_says_so_and_a_big_text_is_cut_not_the_json() {
        let items: Vec<Value> = (0..400)
            .map(|i| json!({"n": i, "text": "word ".repeat(20)}))
            .collect();
        let mut v = json!({"hits": items});
        assert!(fit(&mut v, 4000));
        let s = serde_json::to_string(&v).unwrap();
        assert!(s.len() <= 4000, "{}", s.len());
        assert!(
            v["hits"].as_array().unwrap().len() < 400 && v["hits"][0]["n"] == 0,
            "the newest stay"
        );
        assert!(v["_truncated"].is_string());
        serde_json::from_str::<Value>(&s).unwrap();

        let mut t = json!({"markdown": "x".repeat(50_000)});
        assert!(fit(&mut t, 5000));
        assert!(serde_json::to_string(&t).unwrap().len() <= 5000);
        assert!(t["markdown"].as_str().unwrap().ends_with("…[cut]"));

        let mut small = json!({"a": 1});
        assert!(!fit(&mut small, 5000));
        assert!(small.get("_truncated").is_none());
    }
}
