//! Gmail against a fake API and token endpoint (A12.4 acceptance): only the picked labels are read, twice gives the
//! same rows, bulk mail keeps no body, a revoked token is an Inbox warning, sign-in works with PKCE, and a composed
//! mail waits for ↵ and is built right.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use katniss_connect::fake::Server;
use katniss_connect::gmail::{self, Draft, Gmail};
use katniss_connect::google::{self, Client, FileVault, Vault};
use katniss_core::integrations as integ;
use serde_json::{json, Value};

const NOW: i64 = 1_764_000_000;

fn b64(s: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
}

fn mail(
    id: &str,
    thread: &str,
    labels: &[&str],
    from: &str,
    subject: &str,
    body: &str,
    extra: &[(&str, &str)],
) -> Value {
    let mut headers = vec![
        json!({"name": "From", "value": from}),
        json!({"name": "To", "value": "me@example.com"}),
        json!({"name": "Subject", "value": subject}),
    ];
    for (k, v) in extra {
        headers.push(json!({"name": k, "value": v}));
    }
    json!({"id": id, "threadId": thread, "labelIds": labels, "snippet": body, "internalDate": ((NOW - 600) * 1000).to_string(),
           "payload": {"mimeType": "text/plain", "headers": headers, "body": {"data": b64(body)}}})
}

fn api(mails: Vec<Value>, send_status: u16) -> Server {
    let mails = Arc::new(mails);
    Server::start(move |method, path, _body| {
        let route = path.split('?').next().unwrap();
        match (method, route) {
            ("GET", "/users/me/profile") => (200, json!({"emailAddress": "me@example.com"}).to_string()),
            ("GET", "/users/me/labels") => (200, json!({"labels": [{"id": "INBOX", "name": "INBOX"}, {"id": "Label_9", "name": "Clients"}]}).to_string()),
            ("GET", "/users/me/messages") => {
                let label = path.split("labelIds=").nth(1).and_then(|s| s.split('&').next()).unwrap_or("");
                let ids: Vec<Value> = mails
                    .iter()
                    .filter(|m| m["labelIds"].as_array().unwrap().iter().any(|l| l == label))
                    .map(|m| json!({"id": m["id"], "threadId": m["threadId"]}))
                    .collect();
                (200, json!({"messages": ids}).to_string())
            }
            ("GET", p) if p.starts_with("/users/me/messages/") => {
                let id = p.rsplit('/').next().unwrap();
                match mails.iter().find(|m| m["id"] == id) {
                    Some(m) => (200, m.to_string()),
                    None => (404, "{}".into()),
                }
            }
            ("POST", "/users/me/messages/send") => {
                if send_status == 200 { (200, json!({"id": "sent1"}).to_string()) } else { (403, json!({"error": {"message": "insufficient permissions"}}).to_string()) }
            }
            ("POST", "/users/me/drafts") => (200, json!({"id": "draft1"}).to_string()),
            _ => (404, "{}".into()),
        }
    })
}

fn world() -> Vec<Value> {
    vec![
        mail(
            "m1",
            "t1",
            &["INBOX"],
            "Pia N <pia@acme.com>",
            "Contract review",
            "Can you send the signed contract by Friday? key sk-ant-api03-abcdefghijklmnopqrstuvwx",
            &[],
        ),
        mail(
            "m2",
            "t2",
            &["INBOX", "CATEGORY_PROMOTIONS"],
            "Deals <deals@shop.com>",
            "50% off",
            "buy now",
            &[],
        ),
        mail(
            "m3",
            "t3",
            &["INBOX"],
            "GitHub <notifications@github.com>",
            "PR merged",
            "merged",
            &[("List-Id", "<x.github.com>")],
        ),
        mail(
            "m4",
            "t4",
            &["Label_9"],
            "Remy <ravi@client.io>",
            "Invoice",
            "please pay",
            &[],
        ),
        mail(
            "m5",
            "t5",
            &["SENT", "INBOX"],
            "me@example.com",
            "Re: Contract",
            "Will do. private body",
            &[],
        ),
    ]
}

#[test]
fn only_picked_labels_are_read_twice_gives_the_same_rows_and_bulk_keeps_no_body() {
    let s = api(world(), 200);
    let c = katniss_core::db::open_in_memory().unwrap();
    let g = Gmail::new(&s.base, "AT");
    assert_eq!(
        gmail::sync(&c, &g, 2, NOW).unwrap(),
        gmail::Report::default(),
        "nothing is read before a label is picked"
    );
    assert_eq!(s.count("GET /users/me/messages"), 0);

    integ::select(&c, "gmail", "label", "INBOX", "Inbox", None, 1).unwrap();
    let r = gmail::sync(&c, &g, 2, NOW).unwrap();
    assert_eq!((r.labels, r.new_mail, r.bulk), (1, 4, 2));
    let again = gmail::sync(&c, &g, 2, NOW + 60).unwrap();
    assert_eq!(again.new_mail, 0);
    let n: i64 = c
        .query_row("SELECT count(*) FROM gmail_messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 4);
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM gmail_messages WHERE id='m4'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0,
        "Clients wasn't picked"
    );

    let body: String = c
        .query_row("SELECT body FROM gmail_messages WHERE id='m1'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(
        body.contains("signed contract") && !body.contains("sk-ant-api03-abcdefghijklmnopqrstuvwx"),
        "{body}"
    );
    let bulk_bodies: i64 = c
        .query_row(
            "SELECT count(*) FROM gmail_messages WHERE bulk=1 AND body IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(bulk_bodies, 0);
    let (sent, sbody): (i64, Option<String>) = c
        .query_row(
            "SELECT sent, body FROM gmail_messages WHERE id='m5'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (sent, sbody),
        (1, None),
        "my sent mail is evidence by subject and recipient, never the body"
    );
    assert!(s.requests().iter().all(|r| r.auth == "Bearer AT"));
}

#[test]
fn a_revoked_token_is_an_inbox_warning() {
    let token = Server::start(|_, _, _| {
        (400, json!({"error": "invalid_grant", "error_description": "Token has been expired or revoked."}).to_string())
    });
    let dir = std::env::temp_dir().join(format!("katniss-gmail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let vault = FileVault(dir.join("tok"));
    vault.save("old-refresh").unwrap();
    let client = Client {
        id: "id".into(),
        secret: "s".into(),
        auth_uri: String::new(),
        token_uri: format!("{}/token", token.base),
    };
    let c = katniss_core::db::open_in_memory().unwrap();
    let e = google::access_token(&client, &vault).unwrap_err();
    assert!(e.is_auth());
    gmail::record_failure(&c, &e, NOW).unwrap();
    let title: String = c
        .query_row("SELECT title FROM inbox WHERE key='gmail:auth'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(title.contains("refused"));
    assert!(!format!("{e}").contains("old-refresh"));
}

#[test]
fn signing_in_uses_pkce_and_loopback_and_stores_the_refresh_token() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    let token = Server::start(move |_, _, body| {
        log.lock().unwrap().push(body.to_string());
        if body.contains("authorization_code") {
            (200, json!({"refresh_token": "R1", "access_token": "A1", "scope": "https://www.googleapis.com/auth/gmail.readonly"}).to_string())
        } else {
            (200, json!({"access_token": "A2"}).to_string())
        }
    });
    let dir = std::env::temp_dir().join(format!("katniss-gmail-login-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let vault = FileVault(dir.join("tok"));
    let client = Client {
        id: "cid".into(),
        secret: "sec".into(),
        auth_uri: "https://accounts.example/auth".into(),
        token_uri: format!("{}/token", token.base),
    };
    // The "browser": reads redirect_uri and state out of the URL and calls back with a code.
    let open = |url: &str| {
        let q = url.split_once('?').unwrap().1.to_string();
        let get = |k: &str| {
            q.split('&')
                .find_map(|p| p.strip_prefix(&format!("{k}=")))
                .unwrap()
                .to_string()
        };
        assert!(q.contains("code_challenge_method=S256") && q.contains("gmail.readonly"));
        let redirect = get("redirect_uri").replace("%3A", ":").replace("%2F", "/");
        let state = get("state");
        let addr = redirect
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            write!(
                s,
                "GET /?code=thecode&state={state} HTTP/1.1\r\nHost: x\r\n\r\n"
            )
            .unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
        });
    };
    let scope = google::login(
        &client,
        &vault,
        &[google::READONLY],
        &open,
        Duration::from_secs(5),
    )
    .unwrap();
    assert!(scope.contains("gmail.readonly"));
    assert_eq!(vault.load().as_deref(), Some("R1"));
    let body = seen.lock().unwrap()[0].clone();
    assert!(
        body.contains("code_verifier=") && body.contains("code=thecode"),
        "{body}"
    );
    assert_eq!(google::access_token(&client, &vault).unwrap(), "A2");
}

fn pending_mail(c: &rusqlite::Connection, d: &Draft, by: &str) -> i64 {
    gmail::propose_mail(c, d, by, NOW).unwrap()
}

#[test]
fn a_composed_mail_waits_for_enter_then_goes_out_once_threaded() {
    let s = api(world(), 200);
    let c = katniss_core::db::open_in_memory().unwrap();
    let g = Gmail::new(&s.base, "AT");
    integ::select(&c, "gmail", "label", "INBOX", "Inbox", None, 1).unwrap();
    gmail::sync(&c, &g, 2, NOW).unwrap();
    let d = Draft {
        to: "pia@acme.com".into(),
        subject: "Re: Contract review".into(),
        body: "Hi Pia,\nSigned copy attached tomorrow.\n\u{2014} S".into(),
        reply_to: Some("m1".into()),
        ..Draft::default()
    };
    let id = pending_mail(&c, &d, "agent:claude");
    assert_eq!(
        s.count("POST /users/me/messages/send"),
        0,
        "an agent can only ask"
    );
    let a = integ::get(&c, id).unwrap();
    assert_eq!(
        (a.state.as_str(), a.created_by.as_str()),
        ("pending", "agent:claude")
    );
    assert!(a.preview.contains("Signed copy attached tomorrow"));

    let conf = integ::confirm(&c, id).unwrap();
    let out = gmail::send(&c, &g, &conf);
    integ::finish(&c, conf, out, NOW + 5).unwrap();
    assert_eq!(s.count("POST /users/me/messages/send"), 1);
    let req = s
        .requests()
        .into_iter()
        .find(|r| r.line.starts_with("POST /users/me/messages/send"))
        .unwrap();
    let sent: Value = serde_json::from_str(&req.body).unwrap();
    assert_eq!(sent["threadId"], "t1");
    let raw = String::from_utf8(
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(sent["raw"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(
        raw.contains("To: pia@acme.com")
            && raw.contains("Subject: Re: Contract review")
            && raw.contains("From: me@example.com"),
        "{raw}"
    );
    assert!(
        integ::confirm(&c, id).is_err(),
        "a sent mail can't be sent again"
    );
}

#[test]
fn composing_without_the_permission_says_what_to_do_and_bad_addresses_are_refused() {
    let s = api(world(), 403);
    let c = katniss_core::db::open_in_memory().unwrap();
    let g = Gmail::new(&s.base, "AT");
    let bad = Draft {
        to: "not an address".into(),
        subject: "x".into(),
        body: "y".into(),
        ..Draft::default()
    };
    assert!(gmail::propose_mail(&c, &bad, "katniss-panel", NOW).is_err());
    let injected = Draft {
        to: "a@b.com\r\nBcc: x@y.com".into(),
        subject: "x".into(),
        body: "y".into(),
        ..Draft::default()
    };
    assert!(gmail::propose_mail(&c, &injected, "katniss-panel", NOW).is_err());
    let id = pending_mail(
        &c,
        &Draft {
            to: "a@b.com".into(),
            subject: "Hi".into(),
            body: "yo".into(),
            ..Draft::default()
        },
        "katniss-panel",
    );
    let conf = integ::confirm(&c, id).unwrap();
    let out = gmail::send(&c, &g, &conf);
    assert!(out
        .as_ref()
        .unwrap_err()
        .contains("gmail connect --compose"));
    integ::finish(&c, conf, out, NOW).unwrap();
    assert_eq!(
        integ::get(&c, id).unwrap().state,
        "pending",
        "it stays pending with the reason"
    );
}
