//! The Posts view, its Recent media grid, the LinkedIn card and public projects in Settings, and the Island while a
//! post goes out (A15, LinkedIn only for now). Every action is an `almanacd` op (VOICE.md V1): the view keeps only
//! what is on screen (the form being edited, a refused draft). A post leaves only through `pending_confirm` on its
//! pending action, after the person's ↵ on the exact preview.

use super::*;
use crate::trowel_posts as ui;

/// Where LinkedIn lists the person's own posts (for "Did it post?").
const LI_ACTIVITY: &str = almanac_connect::publish::LI_ACTIVITY;

impl Ext {
    fn local_fn(&self) -> impl Fn(i64) -> chrono::NaiveDateTime {
        let tz = self.clock.tz;
        move |ts| {
            chrono::DateTime::from_timestamp(ts, 0)
                .unwrap_or_default()
                .with_timezone(&tz)
                .naive_local()
        }
    }

    fn social_status(&self) -> Option<Value> {
        self.dcall("social_status", json!({})).ok()
    }

    fn view_of(&self, session: Option<u64>) -> Option<(String, Value, Option<i64>)> {
        let n = session?;
        let g = self.views.lock().unwrap_or_else(|e| e.into_inner());
        g.get(&n)
            .map(|v| (v.view.clone(), v.params.clone(), v.post_editing))
    }

    /// The Posts view's rows for a scope.
    pub(super) fn posts_view_rows(&self, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        let today = self.today_key();
        let local = self.local_fn();
        let status = self.social_status();
        let li = status.as_ref().map(|s| s["accounts"][0].clone());
        let days = li
            .as_ref()
            .filter(|l| l["state"] == "connected")
            .and_then(|l| l["days_left"].as_i64());
        let scope = if ui::SCOPES.contains(&chip) {
            chip
        } else {
            "write"
        };
        let mut rows = Vec::new();
        let list = if scope == "write" {
            if let Some(state) = li
                .as_ref()
                .and_then(|l| l["state"].as_str())
                .filter(|s| *s != "connected")
            {
                rows.push(ui::signin_row(state));
            }
            rows.push(ui::new_row());
            self.dcall("post_list", json!({"scope": "waiting", "limit": 1}))?
        } else {
            let l = self.dcall(
                "post_list",
                json!({"scope": scope, "text": text.trim(), "limit": 200}),
            )?;
            for p in l["posts"].as_array().into_iter().flatten() {
                let mut r = ui::post_row(p, &today, &local);
                if !self.ui4 {
                    // The Recent media grid needs ext-ui-4.
                    if let Some(a) = r["actions"].as_array_mut() {
                        a.retain(|x| x["id"] != "media");
                    }
                }
                rows.push(r);
            }
            l
        };
        let status_line = ui::status_line(&list["counts"], days);
        let mut counts = list["counts"].clone();
        counts["write"] = json!(1);
        Ok((rows, status_line, Some(counts)))
    }

    /// The Recent media grid pushed from a waiting post.
    pub(super) fn media_view_rows(&self, text: &str) -> anyhow::Result<ViewOut> {
        let today = self.today_key();
        let local = self.local_fn();
        let mut rows = Vec::new();
        let typed = ui::looks_like_path(text);
        if typed {
            rows.push(ui::typed_tile(text.trim()));
        }
        let found = self.dcall(
            "social_media",
            json!({"text": if typed { "" } else { text.trim() }, "limit": 48}),
        )?;
        rows.extend(
            found["media"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| ui::media_tile(m, &today, &local)),
        );
        let n = rows.len();
        Ok((
            rows,
            if n == 0 {
                "No pictures or videos found".into()
            } else {
                format!("{n} pictures and videos · \u{21b5} adds one to the post · Esc goes back")
            },
            None,
        ))
    }

    /// The rows Settings › Integrations adds for LinkedIn: its card, then the projects posts may use.
    pub(super) fn social_settings_rows(&self, text: &str) -> Vec<Value> {
        let needle = text.trim().to_lowercase();
        let mut rows = Vec::new();
        if let Some(st) = self.social_status() {
            if needle.is_empty() || "linkedin".contains(&needle) {
                rows.push(ui::card_row(&st));
            }
        }
        if let Ok(p) = self.dcall("social_projects", json!({})) {
            rows.extend(
                p["projects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| {
                        needle.is_empty()
                            || x["name"]
                                .as_str()
                                .unwrap_or("")
                                .to_lowercase()
                                .contains(&needle)
                    })
                    .map(ui::project_row),
            );
        }
        rows
    }

    /// The preview of a Posts, Recent media or LinkedIn Settings row; `None` when the row isn't one of them.
    pub(super) fn posts_preview(&self, row_id: &str, session: Option<u64>) -> Option<Value> {
        let today = self.today_key();
        let local = self.local_fn();
        let md = |t: String| json!({"type": "markdown", "markdown": t});
        if row_id == "pn|new" {
            let draft = session.and_then(|n| {
                self.views
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&n)
                    .and_then(|v| v.post_draft.clone())
            });
            let options = self
                .dcall("social_media", json!({"limit": 30}))
                .map(|f| ui::media_options(&f))
                .unwrap_or_default();
            let (values, error) = match &draft {
                Some((v, e)) => (Some(v), e.as_ref().map(|(f, m)| (f.as_str(), m.as_str()))),
                None => (None, None),
            };
            if let Some(n) = session {
                self.view_state(n, json!({"status": null}));
            }
            return Some(ui::compose_form(values, error, &options, "PUBLIC"));
        }
        if row_id == "pn|signin" {
            let st = self.social_status()?;
            return Some(ui::card_preview(&st, &today, &local));
        }
        if let Some(id) = row_id
            .strip_prefix("po|")
            .and_then(|x| x.parse::<i64>().ok())
        {
            let post = match self.dcall("post_get", json!({"post": id})) {
                Ok(p) => p,
                Err(e) => return Some(md(format!("Can't read this post: {e}"))),
            };
            let editing = self.view_of(session).and_then(|(_, _, e)| e) == Some(id);
            if editing && post["state"] == "waiting" {
                let options = self
                    .dcall("social_media", json!({"limit": 30}))
                    .map(|f| ui::media_options(&f))
                    .unwrap_or_default();
                return Some(ui::edit_form(&post, &options));
            }
            let who = self
                .social_status()
                .and_then(|s| s["accounts"][0]["account"].as_str().map(str::to_string));
            let p = ui::post_preview(&post, who.as_deref(), self.ui4, &today, &local);
            // A waiting post's length in the action bar; any other row gives the view its own status back.
            if let Some(n) = session {
                let status = (post["state"] == "waiting").then(|| ui::post_status(&post));
                self.view_state(n, json!({"status": status}));
            }
            return Some(p);
        }
        if let Some(path) = row_id.strip_prefix("pm|") {
            let found = self
                .dcall("social_media", json!({"limit": 200}))
                .ok()
                .and_then(|f| {
                    f["media"]
                        .as_array()?
                        .iter()
                        .find(|m| m["path"] == path)
                        .cloned()
                });
            return Some(match found {
                Some(m) => ui::media_preview(&m, &today, &local),
                None => md(format!(
                    "{} is added as it is: the preview checks it.",
                    b_escape(path)
                )),
            });
        }
        if row_id == "sl|linkedin" {
            return Some(match self.social_status() {
                Some(st) => ui::card_preview(&st, &today, &local),
                None => md("Almanac isn't answering.".into()),
            });
        }
        if let Some(id) = row_id.strip_prefix("pp|") {
            let p = self.dcall("social_projects", json!({})).ok().and_then(|v| {
                v["projects"]
                    .as_array()?
                    .iter()
                    .find(|x| x["id"].as_i64() == id.parse::<i64>().ok())
                    .cloned()
            });
            return Some(match p {
                Some(p) => ui::project_preview(&p, &today, &local),
                None => md("This project is gone.".into()),
            });
        }
        None
    }

    fn refresh_posts(self: &Arc<Self>, scope: Option<&str>) {
        if let Some(sc) = scope {
            let sessions: Vec<u64> = {
                let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
                g.iter_mut()
                    .filter(|(_, v)| v.view == "posts")
                    .map(|(n, v)| {
                        v.chip = sc.to_string();
                        *n
                    })
                    .collect()
            };
            for n in sessions {
                self.view_state(n, json!({"scope": sc}));
            }
        }
        self.refresh_views_of(&["posts", "inbox", "settings", "media"], None);
    }

    fn set_post_editing(self: &Arc<Self>, session: Option<u64>, id: Option<i64>) {
        if let Some(n) = session {
            let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let ok = {
                let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
                g.get_mut(&n).is_some_and(|v| {
                    v.post_editing = id;
                    v.gen = gen;
                    true
                })
            };
            if ok {
                self.push_view(n, gen, false);
            }
        }
    }

    /// Actions on the rows above. Returns false when the row isn't one of them.
    pub(super) fn posts_action(
        self: &Arc<Self>,
        row_id: &str,
        action: &str,
        form: &Value,
        session: Option<u64>,
    ) -> bool {
        if row_id == "pn|new" || row_id == "pn|signin" {
            match action {
                "post-preview" if form.is_object() => self.compose(form, session),
                "connect" => self.linkedin_card_action("connect"),
                "copy-setup" => self.linkedin_card_action("copy-setup"),
                _ => {}
            }
            return true;
        }
        if let Some(id) = row_id
            .strip_prefix("po|")
            .and_then(|x| x.parse::<i64>().ok())
        {
            self.post_action(id, action, form, session);
            return true;
        }
        if let Some(path) = row_id.strip_prefix("pm|") {
            if action == "add" {
                let post = self
                    .view_of(session)
                    .and_then(|(_, params, _)| params["post"].as_i64());
                let Some(post) = post else {
                    self.toast("Open Recent media from a waiting post (Ctrl+2) to add to it");
                    return true;
                };
                match self.dcall("post_edit", json!({"post": post, "add_media": [path]})) {
                    Ok(_) => self.toast(&format!(
                        "Added {} · Esc goes back",
                        almanac_core::social::file_name(path)
                    )),
                    Err(e) => self.toast(&format!("Can't add it: {e}")),
                }
                self.refresh_views_of(&["posts", "inbox"], None);
            }
            return true;
        }
        if row_id == "sl|linkedin" {
            self.linkedin_card_action(action);
            return true;
        }
        if let Some(id) = row_id
            .strip_prefix("pp|")
            .and_then(|x| x.parse::<i64>().ok())
        {
            let on = action == "public";
            if matches!(action, "public" | "private") {
                match self.dcall("social_project_public", json!({"project": id, "on": on})) {
                    Ok(v) => {
                        self.toast_undo(v["said"].as_str().unwrap_or("Done"), Undo::Public(id, !on))
                    }
                    Err(e) => self.toast(&format!("Can't: {e}")),
                }
                self.refresh_views_of(&["settings"], None);
            }
            return true;
        }
        false
    }

    fn compose(self: &Arc<Self>, form: &Value, session: Option<u64>) {
        let mut req = ui::form_request(form);
        req["created_by"] = json!("human");
        let r = self.dcall("post_create", req);
        let draft = match &r {
            Ok(_) => None,
            Err(e) => {
                let msg = e.to_string();
                Some((form.clone(), Some((ui::error_field(&msg).to_string(), msg))))
            }
        };
        if let Some(n) = session {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(v) = g.get_mut(&n) {
                v.post_draft = draft;
            }
        }
        match r {
            Ok(v) => {
                self.toast(if v["again"] == json!(true) {
                    "That post is already waiting: \u{21b5} on it posts it"
                } else {
                    "This is exactly what goes to LinkedIn · \u{21b5} posts it"
                });
                self.refresh_posts(Some("waiting"));
            }
            Err(e) => {
                self.toast(&format!("Not ready: {e}"));
                self.refresh_views_of(&["posts"], None);
            }
        }
    }

    fn post_action(self: &Arc<Self>, id: i64, action: &str, form: &Value, session: Option<u64>) {
        let post = match self.dcall("post_get", json!({"post": id})) {
            Ok(p) => p,
            Err(e) => {
                self.toast(&format!("Can't read this post: {e}"));
                return;
            }
        };
        let target = post["summary"]["targets"][0].clone();
        let url = target["url"].as_str().unwrap_or("").to_string();
        let text = post["full"]["texts"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let slow = |op: &str, params: Value| {
            Client::connect(&self.socket)
                .and_then(|mut c| c.call_slow(op, params, Duration::from_secs(120)))
        };
        match action {
            "post" => {
                if post["state"] != "waiting" {
                    self.toast(&format!(
                        "Not posted again: {}",
                        post["said"].as_str().unwrap_or("it isn't waiting any more")
                    ));
                    self.refresh_posts(None);
                    return;
                }
                let Some(a) = post["action"].as_i64() else {
                    self.toast("This post has nothing waiting to send");
                    return;
                };
                let _loading = self.loading(session);
                match slow("pending_confirm", json!({"action": a})) {
                    Ok(v) if v["error"].is_string() => self.toast(&format!(
                        "Not posted: {}",
                        v["error"].as_str().unwrap_or("")
                    )),
                    Ok(_) => self.toast("Posting to LinkedIn…"),
                    Err(e) => self.toast(&format!("Can't: {e}")),
                }
                self.refresh_posts(None);
            }
            "edit" => self.set_post_editing(session, Some(id)),
            "post-update" => {
                let req = ui::form_request(form);
                match self.dcall(
                    "post_edit",
                    json!({"post": id, "text": req["text"], "media": req["media"], "visibility": req["visibility"]}),
                ) {
                    Ok(v) => {
                        self.toast_undo(
                            "Updated · \u{21b5} posts it",
                            Undo::Post(id, v["previous"].clone()),
                        );
                        self.set_post_editing(session, None);
                        self.refresh_posts(None);
                    }
                    Err(e) => self.toast(&format!("Not changed: {e}")),
                }
            }
            "media" => self.push(session, "media", json!({"post": id})),
            "discard" => {
                let r = post["action"]
                    .as_i64()
                    .map(|a| self.dcall("pending_discard", json!({"action": a})));
                match r {
                    Some(Ok(_)) => self.toast("Thrown away"),
                    Some(Err(e)) => self.toast(&format!("Can't: {e}")),
                    None => self.toast("Nothing to throw away"),
                }
                self.refresh_posts(None);
            }
            "copy" => {
                if self.copy(&text) {
                    self.toast("Copied");
                }
            }
            "copy-link" if !url.is_empty() => {
                if self.copy(&url) {
                    self.toast("Link copied");
                }
            }
            "open" if !url.is_empty() => self.open_url(&url),
            "activity" => self.open_url(LI_ACTIVITY),
            "retry" => {
                match self.dcall("post_retry", json!({"post": id})) {
                    Ok(_) => self.toast("Posting to LinkedIn again…"),
                    Err(e) => self.toast(&format!("Can't: {e}")),
                }
                self.refresh_posts(None);
            }
            "it-posted" | "send-again" => {
                let answer = if action == "it-posted" {
                    "posted"
                } else {
                    "send_again"
                };
                match self.dcall(
                    "post_resolve",
                    json!({"post": id, "platform": "linkedin", "answer": answer}),
                ) {
                    Ok(v) => self.toast(v["said"].as_str().unwrap_or("Done")),
                    Err(e) => self.toast(&format!("Can't: {e}")),
                }
                self.refresh_posts(None);
            }
            "delete" => {
                match slow("post_delete", json!({"post": id})) {
                    Ok(_) => self.toast("Deleted from LinkedIn"),
                    Err(e) => self.toast(&format!("Can't delete it: {e}")),
                }
                self.refresh_posts(None);
            }
            _ => {}
        }
    }

    fn linkedin_card_action(self: &Arc<Self>, action: &str) {
        let r = match action {
            "connect" => self.dcall("social_connect", json!({"platform": "linkedin"})),
            "check" => self.dcall("social_refresh", json!({"platform": "linkedin"})),
            "disconnect" => self.dcall("social_disconnect", json!({"platform": "linkedin"})),
            "copy-setup" => {
                if self.copy("almanac social setup") {
                    self.toast("Copied: run it in a terminal");
                }
                return;
            }
            _ => return,
        };
        match r {
            Ok(v) => self.toast(v["said"].as_str().unwrap_or("Done")),
            Err(e) => self.toast(&format!("Can't: {e}")),
        }
        self.refresh_views_of(&["settings", "posts"], None);
    }

    /// The Island while a post goes out, then once when it has gone (or not).
    pub(super) fn posts_island(&self) {
        let Ok(l) = self.dcall("post_list", json!({"scope": "all", "limit": 10})) else {
            return;
        };
        let mut seen = self.alerted.lock().unwrap_or_else(|e| e.into_inner());
        for p in l["posts"].as_array().into_iter().flatten() {
            let id = p["post"].as_i64().unwrap_or(0);
            let key = format!("posting:{id}");
            if p["state"] == "sending" {
                seen.insert(key);
                self.island_post(ui::posting_activity(p));
            } else if seen.remove(&key) {
                match ui::done_activity(p) {
                    Some(a) => self.island_post(a),
                    None => {
                        let _ = self.trowel.send(
                            "island_dismiss",
                            json!({"activity_id": ui::activity_id(id)}),
                        );
                    }
                }
            }
        }
    }

    /// The Island's Open on a posted post.
    pub(super) fn post_island_action(&self, activity: &str) -> bool {
        let Some(id) = activity
            .strip_prefix("almanac-post-")
            .and_then(|x| x.parse::<i64>().ok())
        else {
            return false;
        };
        if let Some(url) = self
            .dcall("post_get", json!({"post": id}))
            .ok()
            .and_then(|p| {
                p["summary"]["targets"][0]["url"]
                    .as_str()
                    .map(str::to_string)
            })
        {
            self.open_url(&url);
        }
        let _ = self
            .trowel
            .send("island_dismiss", json!({"activity_id": activity}));
        true
    }
}

fn b_escape(s: &str) -> String {
    crate::trowel_blocks::escape_md(s)
}
