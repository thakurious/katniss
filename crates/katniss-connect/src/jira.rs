//! Jira Cloud REST v3 (A12.2). Credentials are read from the `jira-mcp` file at call time and never copied or
//! printed. The read methods take `&self` only; every write takes a [`Confirmed`], the value that only
//! `integrations::confirm` (the human's ↵) makes, so a bug elsewhere cannot send one by accident.

use std::path::Path;

use katniss_core::integrations::Confirmed;
use serde_json::{json, Value};

use crate::http::{client, exec, with_query, Error};

const WHO: &str = "Jira";

pub struct Creds {
    pub host: String,
    pub email: String,
    api_token: String,
    pub daily_limit_secs: Option<i64>,
    /// The custom field that holds story points (`customfield_10016` on most Cloud sites).
    pub story_points_field: String,
}

impl Creds {
    pub fn new(host: &str, email: &str, api_token: &str, daily_limit_hours: Option<f64>) -> Self {
        Self {
            host: host.trim().trim_end_matches('/').to_string(),
            email: email.into(),
            api_token: api_token.into(),
            daily_limit_secs: daily_limit_hours
                .map(|h| (h * 3600.0) as i64)
                .filter(|s| *s > 0),
            story_points_field: "customfield_10016".into(),
        }
    }

    pub fn with_story_points_field(mut self, field: &str) -> Self {
        if !field.is_empty() {
            self.story_points_field = field.into();
        }
        self
    }

    /// Reads the `jira-mcp` credentials file. The error names the file, never its contents.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|_| {
            Error::Setup(format!(
                "no Jira credentials at {} (run `jira-mcp configure`)",
                path.display()
            ))
        })?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Setup(format!("{} isn't valid JSON", path.display())))?;
        let field = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
        let (Some(host), Some(email), Some(token)) =
            (field("host"), field("email"), field("api_token"))
        else {
            return Err(Error::Setup(format!(
                "{} needs host, email and api_token",
                path.display()
            )));
        };
        Ok(Self::new(
            host,
            email,
            token,
            v.get("daily_worklog_limit_hours").and_then(Value::as_f64),
        )
        .with_story_points_field(field("story_points_field").unwrap_or("")))
    }
}

pub struct Jira {
    base: String,
    email: String,
    token: String,
    pub daily_limit_secs: Option<i64>,
    story_points_field: String,
    /// The Sprint custom field, found once by name (it differs between sites).
    sprint_field: std::sync::OnceLock<String>,
    http: reqwest::blocking::Client,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sprint {
    pub id: i64,
    pub name: String,
    /// `active`, `future` or `closed`.
    pub state: String,
    pub start: Option<i64>,
    pub end: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub key: String,
    pub summary: String,
    pub status: String,
    pub status_category: String,
    pub issue_type: String,
    pub project: String,
    pub due: Option<String>,
    pub estimate_secs: Option<i64>,
    pub spent_secs: Option<i64>,
    pub updated: Option<String>,
    pub url: String,
    pub status_id: String,
    /// The active sprint the issue is in (else the last one it was in).
    pub sprint: Option<Sprint>,
    pub story_points: Option<f64>,
    pub remaining_secs: Option<i64>,
    pub labels: Vec<String>,
    pub priority: Option<String>,
    pub description: String,
    pub assignee: Option<String>,
    pub reporter: Option<String>,
    pub parent: Option<(String, String)>,
    pub components: Vec<String>,
    pub fix_versions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Worklog {
    pub id: String,
    pub issue: String,
    pub mine: bool,
    pub started: String,
    pub seconds: i64,
    pub comment: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub id: String,
    pub name: String,
    pub to_name: String,
    pub to_category: String,
}

const FIELDS: &[&str] = &[
    "summary",
    "description",
    "status",
    "issuetype",
    "project",
    "duedate",
    "timeoriginalestimate",
    "timeestimate",
    "timespent",
    "updated",
    "labels",
    "priority",
    "assignee",
    "reporter",
    "parent",
    "components",
    "fixVersions",
];

impl Jira {
    pub fn new(c: &Creds) -> Self {
        Self {
            base: format!("{}/rest/api/3", c.host),
            email: c.email.clone(),
            token: c.api_token.clone(),
            daily_limit_secs: c.daily_limit_secs,
            story_points_field: c.story_points_field.clone(),
            sprint_field: std::sync::OnceLock::new(),
            http: client(30),
        }
    }

    /// The id of the Sprint field (`customfield_10020` on most sites), found by name once per client.
    fn sprint_field(&self) -> &str {
        self.sprint_field.get_or_init(|| {
            self.get("field", &[])
                .ok()
                .and_then(|v| {
                    v.as_array()?
                        .iter()
                        .find(|f| {
                            f["name"] == "Sprint"
                                && f["schema"]["custom"]
                                    .as_str()
                                    .is_some_and(|c| c.contains("gh-sprint"))
                        })
                        .and_then(|f| f["id"].as_str().map(String::from))
                })
                .unwrap_or_else(|| "customfield_10020".into())
        })
    }

    fn field_list(&self) -> Vec<String> {
        let mut f: Vec<String> = FIELDS.iter().map(|s| (*s).to_string()).collect();
        f.push(self.story_points_field.clone());
        f.push(self.sprint_field().to_string());
        f
    }

    fn host(&self) -> &str {
        self.base.trim_end_matches("/rest/api/3")
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, Error> {
        exec(
            WHO,
            self.http
                .get(with_query(&format!("{}/{path}", self.base), query))
                .basic_auth(&self.email, Some(&self.token)),
        )
    }

    fn post(&self, path: &str, body: &Value, query: &[(&str, String)]) -> Result<Value, Error> {
        exec(
            WHO,
            self.http
                .post(with_query(&format!("{}/{path}", self.base), query))
                .basic_auth(&self.email, Some(&self.token))
                .json(body),
        )
    }

    fn put(&self, path: &str, body: &Value) -> Result<Value, Error> {
        exec(
            WHO,
            self.http
                .put(format!("{}/{path}", self.base))
                .basic_auth(&self.email, Some(&self.token))
                .json(body),
        )
    }

    // ---- reads --------------------------------------------------------------------------------------------

    /// The signed-in account id (to tell my worklogs from other people's) and display name.
    pub fn myself(&self) -> Result<(String, String), Error> {
        let v = self.get("myself", &[])?;
        Ok((
            v["accountId"].as_str().unwrap_or_default().to_string(),
            v["displayName"].as_str().unwrap_or_default().to_string(),
        ))
    }

    /// The issues a JQL finds, newest page first, at most `max`. A read: nothing here changes Jira.
    pub fn search(&self, jql: &str, max: usize) -> Result<Vec<Issue>, Error> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        let fields = self.field_list();
        while out.len() < max {
            let mut body =
                json!({"jql": jql, "maxResults": 50.min(max - out.len()), "fields": fields});
            if let Some(t) = &token {
                body["nextPageToken"] = json!(t);
            }
            let v = self.post("search/jql", &body, &[])?;
            let batch = v["issues"].as_array().cloned().unwrap_or_default();
            if batch.is_empty() {
                break;
            }
            out.extend(batch.iter().map(|i| self.issue_of(i)));
            token = v["nextPageToken"].as_str().map(String::from);
            if token.is_none() || v["isLast"].as_bool() == Some(true) {
                break;
            }
        }
        out.truncate(max);
        Ok(out)
    }

    fn issue_of(&self, i: &Value) -> Issue {
        let f = &i["fields"];
        let key = i["key"].as_str().unwrap_or_default().to_string();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let names = |v: &Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x["name"].as_str().map(String::from))
                .collect()
        };
        let sprints: Vec<Sprint> = f[self.sprint_field()]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| Sprint {
                id: s["id"].as_i64().unwrap_or(0),
                name: text(&s["name"]),
                state: text(&s["state"]),
                start: s["startDate"].as_str().and_then(parse_started),
                end: s["endDate"].as_str().and_then(parse_started),
            })
            .collect();
        let sprint = sprints
            .iter()
            .find(|s| s.state == "active")
            .or(sprints.last())
            .cloned();
        Issue {
            url: format!("{}/browse/{key}", self.host()),
            summary: text(&f["summary"]),
            status: text(&f["status"]["name"]),
            status_id: text(&f["status"]["id"]),
            status_category: text(&f["status"]["statusCategory"]["key"]),
            issue_type: text(&f["issuetype"]["name"]),
            project: text(&f["project"]["key"]),
            due: f["duedate"].as_str().map(String::from),
            estimate_secs: f["timeoriginalestimate"].as_i64(),
            remaining_secs: f["timeestimate"].as_i64(),
            spent_secs: f["timespent"].as_i64(),
            updated: f["updated"].as_str().map(String::from),
            sprint,
            story_points: f[self.story_points_field.as_str()].as_f64(),
            labels: f["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_str().map(String::from))
                .collect(),
            priority: f["priority"]["name"].as_str().map(String::from),
            description: adf_text(&f["description"]),
            assignee: f["assignee"]["displayName"].as_str().map(String::from),
            reporter: f["reporter"]["displayName"].as_str().map(String::from),
            parent: f["parent"]["key"]
                .as_str()
                .map(|k| (k.to_string(), text(&f["parent"]["fields"]["summary"]))),
            components: names(&f["components"]),
            fix_versions: names(&f["fixVersions"]),
            key,
        }
    }

    /// One issue as Jira holds it now (to check nothing changed under an edit before it is sent).
    pub fn issue(&self, key: &str) -> Result<Issue, Error> {
        let fields = self.field_list().join(",");
        let v = self.get(&format!("issue/{key}"), &[("fields", fields)])?;
        Ok(self.issue_of(&v))
    }

    /// The priority names this site offers, highest first.
    pub fn priorities(&self) -> Result<Vec<String>, Error> {
        let v = self.get("priority", &[])?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["name"].as_str().map(String::from))
            .collect())
    }

    /// The worklogs of one issue; `mine` compares the author with `me` (an account id).
    pub fn worklogs(&self, key: &str, me: &str) -> Result<Vec<Worklog>, Error> {
        let v = self.get(&format!("issue/{key}/worklog"), &[])?;
        Ok(v["worklogs"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|w| Worklog {
                id: w["id"].as_str().unwrap_or_default().to_string(),
                issue: key.to_string(),
                mine: !me.is_empty() && w["author"]["accountId"].as_str() == Some(me),
                started: w["started"].as_str().unwrap_or_default().to_string(),
                seconds: w["timeSpentSeconds"].as_i64().unwrap_or(0),
                comment: adf_text(&w["comment"]),
            })
            .collect())
    }

    pub fn transitions(&self, key: &str) -> Result<Vec<Transition>, Error> {
        let v = self.get(&format!("issue/{key}/transitions"), &[])?;
        Ok(v["transitions"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|t| Transition {
                id: t["id"].as_str().unwrap_or_default().to_string(),
                name: t["name"].as_str().unwrap_or_default().to_string(),
                to_name: t["to"]["name"].as_str().unwrap_or_default().to_string(),
                to_category: t["to"]["statusCategory"]["key"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            })
            .collect())
    }

    // ---- writes: each needs the human's confirmation ---------------------------------------------------------

    /// Adds a worklog of `seconds` starting at `started` (Jira's `2026-11-25T10:15:00.000+0530`). Returns its id.
    pub fn add_worklog(
        &self,
        _confirmed: &Confirmed,
        key: &str,
        seconds: i64,
        started: &str,
        comment: &str,
    ) -> Result<String, Error> {
        let mut body = json!({"timeSpentSeconds": seconds, "started": started});
        if !comment.trim().is_empty() {
            body["comment"] = text_to_adf(comment);
        }
        let v = self.post(
            &format!("issue/{key}/worklog"),
            &body,
            &[("adjustEstimate", "auto".into())],
        )?;
        Ok(v["id"].as_str().unwrap_or_default().to_string())
    }

    /// Changes fields of an issue (Jira's own field names and shapes: see `jira_sync::field_payload`).
    pub fn update_fields(
        &self,
        _confirmed: &Confirmed,
        key: &str,
        fields: &Value,
    ) -> Result<(), Error> {
        self.put(&format!("issue/{key}"), &json!({"fields": fields}))
            .map(|_| ())
    }

    /// The custom field story points are written to.
    pub fn story_points_field(&self) -> &str {
        &self.story_points_field
    }

    /// Moves an issue to the status that the transition `id` leads to.
    pub fn transition(&self, _confirmed: &Confirmed, key: &str, id: &str) -> Result<(), Error> {
        self.post(
            &format!("issue/{key}/transitions"),
            &json!({"transition": {"id": id}}),
            &[],
        )
        .map(|_| ())
    }

    pub fn comment(&self, _confirmed: &Confirmed, key: &str, text: &str) -> Result<String, Error> {
        let v = self.post(
            &format!("issue/{key}/comment"),
            &json!({"body": text_to_adf(text)}),
            &[],
        )?;
        Ok(v["id"].as_str().unwrap_or_default().to_string())
    }
}

/// Plain text in Jira's document format (one paragraph per line).
pub fn text_to_adf(text: &str) -> Value {
    let content: Vec<Value> = text
        .split('\n')
        .map(|l| {
            if l.is_empty() {
                json!({"type": "paragraph", "content": []})
            } else {
                json!({"type": "paragraph", "content": [{"type": "text", "text": l}]})
            }
        })
        .collect();
    json!({"type": "doc", "version": 1, "content": content})
}

/// The text of a Jira document (a worklog comment), paragraphs joined by newlines.
pub fn adf_text(v: &Value) -> String {
    fn walk(n: &Value, out: &mut String) {
        if let Some(t) = n["text"].as_str() {
            out.push_str(t);
        }
        if let Some(c) = n["content"].as_array() {
            for child in c {
                walk(child, out);
            }
            if n["type"] == "paragraph" {
                out.push('\n');
            }
        }
    }
    let mut out = String::new();
    match v {
        Value::String(s) => return s.clone(),
        Value::Null => {}
        v => walk(v, &mut out),
    }
    out.trim().to_string()
}

/// Jira's `started` for a Unix time in the given zone: `2026-11-25T10:15:00.000+0530`.
pub fn started_at(ts: i64, tz: chrono_tz::Tz) -> String {
    use chrono::TimeZone;
    tz.timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S.000%z").to_string())
        .unwrap_or_default()
}

/// The Unix time of a Jira timestamp: a worklog's `2026-11-25T10:15:00.000+0530`, or a sprint's `2026-11-17T04:00:00.000Z`.
pub fn parse_started(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z")
        .or_else(|_| chrono::DateTime::parse_from_rfc3339(s))
        .ok()
        .map(|d| d.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn started_round_trips_and_adf_reads_back() {
        let tz: chrono_tz::Tz = "Asia/Kolkata".parse().unwrap();
        let s = started_at(1_764_000_000, tz);
        assert!(s.ends_with("+0530"), "{s}");
        assert_eq!(parse_started(&s), Some(1_764_000_000));
        assert_eq!(
            parse_started("2026-11-17T04:00:00.000Z"),
            Some(1_794_888_000)
        );
        assert_eq!(adf_text(&text_to_adf("a\n\nb")), "a\n\nb");
    }
}
