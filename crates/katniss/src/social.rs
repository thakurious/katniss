//! `katniss social …` and `katniss post …` (A15; LinkedIn only for now): connect the account, pick the public
//! projects, and post text with images or a video. A post is shown exactly as it will appear and goes out only after a
//! typed yes from a person at a terminal (or ↵ in Katniss); an agent's shell has no terminal, so it can't send.

use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, Subcommand};
use katniss_connect::linkedin;
use katniss_connect::secrets;
use katniss_core::paths::Paths;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum SocialCmd {
    /// Accounts, posts waiting and with problems, public projects.
    Status,
    /// The first setup: connect LinkedIn, then pick which projects are public (posts about your work use only those).
    Setup,
    /// Sign in to a platform (linkedin). Asks for the app's client id and secret the first time.
    Connect {
        #[arg(default_value = "linkedin")]
        platform: String,
        /// Enter the app's client id and secret again.
        #[arg(long)]
        app: bool,
    },
    /// Remove the sign-in (and with --forget-app, the app's client id and secret).
    Disconnect {
        #[arg(default_value = "linkedin")]
        platform: String,
        #[arg(long)]
        forget_app: bool,
    },
    /// Every project and whether it is public.
    Projects,
}

#[derive(Subcommand)]
pub enum PostCmd {
    /// Posts, newest first.
    List {
        /// waiting, sent, problems or all.
        #[arg(long, default_value = "all")]
        scope: String,
    },
    /// One post: its text, files, state and links.
    Show { id: i64 },
    /// Send a waiting post (shows it, asks for a typed yes).
    Send { id: i64 },
    /// Send a failed or unknown post again, exactly as previewed.
    Retry { id: i64 },
    /// Throw a waiting post away.
    Discard { id: i64 },
    /// Delete a sent post from LinkedIn (asks first).
    Delete { id: i64 },
}

#[derive(Args)]
pub struct NewPost {
    /// The post's text, exactly as it should appear; `-` reads it from standard input.
    pub text: Option<String>,
    /// Read the text from a file.
    #[arg(long, conflicts_with = "text")]
    pub file: Option<std::path::PathBuf>,
    /// An image or video to attach; repeat for several images (LinkedIn: images or one video).
    #[arg(long = "media")]
    pub media: Vec<String>,
    /// Alt text, one per --media in the same order.
    #[arg(long = "alt")]
    pub alts: Vec<String>,
    /// Visible to your connections only (default: settings, normally anyone).
    #[arg(long, conflicts_with = "public")]
    pub connections: bool,
    /// Visible to anyone.
    #[arg(long)]
    pub public: bool,
    /// Prepare it and leave it waiting (send later with `katniss post send`, or ↵ in Katniss).
    #[arg(long)]
    pub draft: bool,
}

fn daemon(paths: &Paths) -> anyhow::Result<Client> {
    Client::connect(&paths.socket())
}

fn platform_ok(p: &str) -> anyhow::Result<()> {
    if p.eq_ignore_ascii_case("linkedin") {
        Ok(())
    } else {
        anyhow::bail!("{p} isn't supported yet: LinkedIn only for now")
    }
}

/// A line typed at the terminal itself (`/dev/tty`), so a confirmation can't come from a pipe or an agent's shell.
fn tty_line(prompt: &str, echo: bool) -> anyhow::Result<String> {
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map_err(|_| {
            anyhow::anyhow!("this needs a person at a terminal: press ↵ in Katniss instead")
        })?;
    let mut out = tty.try_clone()?;
    write!(out, "{prompt}")?;
    out.flush()?;
    let quiet = !echo
        && std::process::Command::new("stty")
            .arg("-echo")
            .stdin(tty.try_clone()?)
            .status()
            .is_ok_and(|s| s.success());
    let mut line = String::new();
    BufReader::new(tty.try_clone()?).read_line(&mut line)?;
    if quiet {
        let _ = std::process::Command::new("stty")
            .arg("echo")
            .stdin(tty.try_clone()?)
            .status();
        writeln!(out)?;
    }
    Ok(line.trim().to_string())
}

fn day_of(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%a %-d %b")
                .to_string()
        })
        .unwrap_or_else(|| "?".into())
}

fn account_line(a: &Value) -> String {
    let name = a["name"].as_str().unwrap_or("?");
    match a["state"].as_str().unwrap_or("") {
        "connected" => format!(
            "{name}: connected as {} · sign-in lasts until {} ({} days)",
            a["account"].as_str().unwrap_or("(name not read yet)"),
            a["expires_at"].as_i64().map(day_of).unwrap_or_default(),
            a["days_left"]
        ),
        "needs_app" => format!(
            "{name}: not set up: `katniss social connect linkedin` (docs/SOCIAL-SETUP.md §2)"
        ),
        "not_connected" => {
            format!("{name}: app stored, not signed in: `katniss social connect linkedin`")
        }
        "expired" => format!("{name}: the sign-in expired: `katniss social connect linkedin`"),
        other => format!(
            "{name}: {other}{}: `katniss social connect linkedin`",
            a["error"]
                .as_str()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default()
        ),
    }
}

/// Signs in from this process (the browser opens here), then has the daemon read and keep the account.
fn connect(paths: &Paths, platform: &str, re_app: bool) -> anyhow::Result<Value> {
    platform_ok(platform)?;
    let cfg = katniss_core::settings::load(paths)?;
    let s = secrets::from_config(&cfg.social.secrets, &paths.config_dir);
    let app = match linkedin::load_app(s.as_ref()) {
        Ok(a) if !re_app => a,
        _ => {
            println!(
                "The LinkedIn app's credentials are on its Auth tab (linkedin.com/developers/apps). They go to the {} and are \
                 never shown again.",
                if cfg.social.secrets == "file" { "secrets folder" } else { "keyring" }
            );
            let id = tty_line("Client ID: ", true)?;
            let secret = tty_line("Primary Client Secret (not shown): ", false)?;
            if id.is_empty() || secret.is_empty() {
                anyhow::bail!("both are needed");
            }
            let app = linkedin::App {
                client_id: id,
                client_secret: secret,
            };
            linkedin::store_app(s.as_ref(), &app)?;
            app
        }
    };
    let redirect = linkedin::redirect_uri(cfg.social.oauth_port);
    println!("A LinkedIn sign-in opens in your browser. Check it's your own account, then Allow. (Redirect: {redirect})");
    let open = |url: &str| {
        let ok = std::process::Command::new("xdg-open")
            .arg(url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok();
        if !ok {
            println!("Open this in a browser:\n{url}");
        }
    };
    let now = chrono::Utc::now().timestamp();
    let (token, scope) = linkedin::login(
        &cfg.social.linkedin.oauth_base,
        &app,
        cfg.social.oauth_port,
        s.as_ref(),
        &open,
        Duration::from_secs(300),
        now,
    )?;
    let mut r = daemon(paths)?.call_slow(
        "social_refresh",
        json!({"platform": "linkedin"}),
        Duration::from_secs(60),
    )?;
    r["scope"] = json!(scope);
    r["expires_at"] = json!(token.expires_at);
    Ok(r)
}

fn pick_projects(c: &mut Client) -> anyhow::Result<()> {
    let list = c.call("social_projects", json!({}))?;
    let projects: Vec<Value> = list["projects"].as_array().cloned().unwrap_or_default();
    if projects.is_empty() {
        println!("No projects yet: Katniss lists them once it has seen work in a repository.");
        return Ok(());
    }
    println!(
        "\nWhich projects are public? Posts about your work (\"About a feature\", the persona's material) use only these, \
         and the leak check warns when a post names any other. Nothing is public until you pick it."
    );
    for (i, p) in projects.iter().enumerate() {
        println!(
            "  {:>2}. [{}] {}  ({}){}",
            i + 1,
            if p["public"] == json!(true) { "x" } else { " " },
            p["name"].as_str().unwrap_or("?"),
            p["key"].as_str().unwrap_or("?"),
            p["last_ts"]
                .as_i64()
                .map(|t| format!(" · last active {}", day_of(t)))
                .unwrap_or_default()
        );
    }
    let answer = tty_line(
        "Numbers to make public, separated by spaces (- to change nothing; numbers already public stay unless you list them with a minus, like -3): ",
        true,
    )?;
    if answer.trim() == "-" || answer.trim().is_empty() {
        return Ok(());
    }
    for tok in answer.split_whitespace() {
        let (on, n) = match tok.strip_prefix('-') {
            Some(n) => (false, n),
            None => (true, tok),
        };
        let Some(p) = n
            .parse::<usize>()
            .ok()
            .and_then(|i| projects.get(i.wrapping_sub(1)))
        else {
            println!("  ignored {tok:?}");
            continue;
        };
        c.call(
            "social_project_public",
            json!({"project": p["id"], "on": on}),
        )?;
        println!(
            "  {} is {}",
            p["name"].as_str().unwrap_or("?"),
            if on { "public" } else { "private" }
        );
    }
    Ok(())
}

pub fn social(cli: &crate::Cli, paths: &Paths, cmd: &SocialCmd) -> anyhow::Result<ExitCode> {
    match cmd {
        SocialCmd::Status => {
            let r = daemon(paths)?.call("social_status", json!({}))?;
            crate::print(cli.json, &r, || {
                let mut t = String::new();
                for a in r["accounts"].as_array().into_iter().flatten() {
                    t.push_str(&account_line(a));
                    t.push('\n');
                }
                t.push_str(&format!(
                    "Posts: {} waiting · {} sending · {} with problems · {} posted\nPublic projects: {}\n",
                    r["waiting"], r["sending"], r["problems"], r["posted"], r["public_projects"]
                ));
                t
            });
        }
        SocialCmd::Setup => {
            let mut c = daemon(paths)?;
            let st = c.call("social_status", json!({}))?;
            let li = &st["accounts"][0];
            if li["state"] == "connected" {
                println!("{}", account_line(li));
            } else {
                let r = connect(paths, "linkedin", false)?;
                println!(
                    "Connected to LinkedIn as {}.",
                    r["account"].as_str().unwrap_or("?")
                );
            }
            pick_projects(&mut c)?;
            println!(
                "\nDone. Post with `katniss post \"…\"` (add --media for images or a video). The persona (your own voice for \
                 AI-written drafts) comes next in Katniss."
            );
        }
        SocialCmd::Connect { platform, app } => {
            let r = connect(paths, platform, *app)?;
            crate::print(cli.json, &r, || {
                format!(
                    "Connected to LinkedIn as {} · the sign-in lasts until {} (LinkedIn gives 60 days; Katniss reminds you a week before)\n",
                    r["account"].as_str().unwrap_or("?"),
                    r["expires_at"].as_i64().map(day_of).unwrap_or_default()
                )
            });
        }
        SocialCmd::Disconnect {
            platform,
            forget_app,
        } => {
            platform_ok(platform)?;
            let r = daemon(paths)?.call(
                "social_disconnect",
                json!({"platform": "linkedin", "forget_app": forget_app}),
            )?;
            crate::print(cli.json, &r, || {
                format!(
                    "LinkedIn disconnected{}. To revoke the app on LinkedIn's side: {}\n",
                    if *forget_app {
                        " and the app's credentials removed"
                    } else {
                        ""
                    },
                    r["revoke"].as_str().unwrap_or("")
                )
            });
        }
        SocialCmd::Projects => {
            let r = daemon(paths)?.call("social_projects", json!({}))?;
            crate::print(cli.json, &r, || {
                let mut t = String::new();
                for p in r["projects"].as_array().into_iter().flatten() {
                    t.push_str(&format!(
                        "{} {}  ({})\n",
                        if p["public"] == json!(true) {
                            "public "
                        } else {
                            "private"
                        },
                        p["name"].as_str().unwrap_or("?"),
                        p["key"].as_str().unwrap_or("?")
                    ));
                }
                if t.is_empty() {
                    t.push_str("no projects yet\n");
                }
                t
            });
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn show(r: &Value) -> String {
    let mut t = format!(
        "Post #{} · {}\n\n{}\n",
        r["post"],
        r["state"].as_str().unwrap_or("?"),
        r["preview"].as_str().unwrap_or("")
    );
    for target in r["full"]["targets"].as_array().into_iter().flatten() {
        if let Some(u) = target["url"].as_str() {
            t.push_str(&format!(
                "\n{}: {u}",
                target["platform"].as_str().unwrap_or("?")
            ));
        }
        if let Some(e) = target["error"].as_str() {
            t.push_str(&format!(
                "\n{}: {e}",
                target["platform"].as_str().unwrap_or("?")
            ));
        }
    }
    t.push('\n');
    t
}

/// Shows the preview, asks for a typed yes, confirms, then follows the post until it lands (or fails).
fn send_waiting(cli: &crate::Cli, paths: &Paths, r: &Value) -> anyhow::Result<ExitCode> {
    let blocked: Vec<&str> = r["blocked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !blocked.is_empty() {
        println!("{}", show(r));
        anyhow::bail!(
            "can't send: {}. Change it with `katniss post discard {}` and a new post",
            blocked.join("; "),
            r["post"]
        );
    }
    if !std::io::stdout().is_terminal() && cli.json {
        anyhow::bail!("sending needs a person at a terminal");
    }
    println!("{}", r["preview"].as_str().unwrap_or(""));
    let yes = tty_line("\nPost exactly this? Type yes: ", true)?;
    if yes != "yes" {
        println!(
            "Not sent. It waits as post #{} (`katniss post send {}`, or ↵ in Katniss).",
            r["post"], r["post"]
        );
        return Ok(ExitCode::FAILURE);
    }
    let action = r["action"]
        .as_i64()
        .ok_or_else(|| anyhow::anyhow!("this post has no action to send"))?;
    let out = daemon(paths)?.call_slow(
        "pending_confirm",
        json!({"action": action}),
        Duration::from_secs(60),
    )?;
    if let Some(e) = out["error"].as_str() {
        anyhow::bail!("not sent: {e}");
    }
    follow(cli, paths, r["post"].as_i64().unwrap_or(0))
}

fn follow(cli: &crate::Cli, paths: &Paths, post: i64) -> anyhow::Result<ExitCode> {
    let start = Instant::now();
    let mut last = String::new();
    loop {
        let g = daemon(paths)?.call("post_get", json!({"post": post}))?;
        let state = g["state"].as_str().unwrap_or("?").to_string();
        let target = g["full"]["targets"][0]["state"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let shown = format!("{state}/{target}");
        if shown != last && !cli.json {
            let words = match target.as_str() {
                "queued" => "queued",
                "uploading" => "uploading the media",
                "media_ready" => "media ready",
                "sending" => "sending",
                _ => "",
            };
            if !words.is_empty() {
                println!("… {words}");
            }
            last = shown;
        }
        if !["sending", "waiting"].contains(&state.as_str()) {
            crate::print(cli.json, &g, || {
                match state.as_str() {
                "posted" => format!(
                    "Posted: {}\n",
                    g["full"]["targets"][0]["url"].as_str().unwrap_or("(no link)")
                ),
                "unknown" => "Katniss can't tell whether it posted: the Inbox asks you (It posted / Send again).\n".into(),
                _ => format!(
                    "Not sent: {}\nRetry with `katniss post retry {post}`.\n",
                    g["full"]["targets"][0]["error"].as_str().unwrap_or("?")
                ),
            }
            });
            return Ok(if state == "posted" {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        if start.elapsed() > Duration::from_secs(900) {
            println!("Still {target} after 15 minutes; it carries on in the background (`katniss post show {post}`).");
            return Ok(ExitCode::SUCCESS);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

pub fn new_post(cli: &crate::Cli, paths: &Paths, a: &NewPost) -> anyhow::Result<ExitCode> {
    let text = match (&a.text, &a.file) {
        (_, Some(f)) => std::fs::read_to_string(f)?,
        (Some(t), None) if t == "-" => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s
        }
        (Some(t), None) => t.clone(),
        (None, None) => {
            anyhow::bail!("say what to post: katniss post \"…\" (or - to read it, or --file)")
        }
    };
    let text = text.trim_end().to_string();
    let media: Vec<Value> = a
        .media
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let abs = std::fs::canonicalize(m)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| m.clone());
            json!({"path": abs, "alt": a.alts.get(i)})
        })
        .collect();
    let mut params = json!({"text": text, "media": media, "created_by": "cli"});
    if a.connections {
        params["visibility"] = json!("CONNECTIONS");
    } else if a.public {
        params["visibility"] = json!("PUBLIC");
    }
    let r = daemon(paths)?.call_slow("post_create", params, Duration::from_secs(120))?;
    if a.draft {
        crate::print(cli.json, &r, || {
            format!(
                "{}\nIt waits as post #{}: `katniss post send {}`, or ↵ in Katniss.\n",
                show(&r),
                r["post"],
                r["post"]
            )
        });
        return Ok(ExitCode::SUCCESS);
    }
    send_waiting(cli, paths, &r)
}

pub fn post(cli: &crate::Cli, paths: &Paths, cmd: &PostCmd) -> anyhow::Result<ExitCode> {
    let mut c = daemon(paths)?;
    match cmd {
        PostCmd::List { scope } => {
            let r = c.call("post_list", json!({"scope": scope}))?;
            crate::print(cli.json, &r, || {
                let mut t = String::new();
                for p in r["posts"].as_array().into_iter().flatten() {
                    t.push_str(&format!(
                        "#{:<4} {:<9} {}  {}\n",
                        p["post"],
                        p["state"].as_str().unwrap_or("?"),
                        day_of(p["created_at"].as_i64().unwrap_or(0)),
                        p["first_line"].as_str().unwrap_or("")
                    ));
                }
                if t.is_empty() {
                    t.push_str("no posts\n");
                }
                t
            });
        }
        PostCmd::Show { id } => {
            let r = c.call("post_get", json!({"post": id}))?;
            crate::print(cli.json, &r, || show(&r));
        }
        PostCmd::Send { id } => {
            let r = c.call("post_get", json!({"post": id}))?;
            if r["state"] != "waiting" {
                anyhow::bail!(
                    "post #{id} is {}, not waiting",
                    r["state"].as_str().unwrap_or("?")
                );
            }
            return send_waiting(cli, paths, &r);
        }
        PostCmd::Retry { id } => {
            let r = c.call("post_get", json!({"post": id}))?;
            println!("{}", show(&r));
            if tty_line("Send this again? Type yes: ", true)? != "yes" {
                println!("Not sent.");
                return Ok(ExitCode::FAILURE);
            }
            c.call("post_retry", json!({"post": id}))?;
            return follow(cli, paths, *id);
        }
        PostCmd::Discard { id } => {
            let r = c.call("post_get", json!({"post": id}))?;
            let action = r["action"]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("post #{id} has no waiting action"))?;
            c.call("pending_discard", json!({"action": action}))?;
            crate::print(cli.json, &json!({"discarded": id}), || {
                format!("Post #{id} thrown away\n")
            });
        }
        PostCmd::Delete { id } => {
            let r = c.call("post_get", json!({"post": id}))?;
            println!("{}", show(&r));
            if tty_line(
                "Delete this from LinkedIn? It can't be undone. Type yes: ",
                true,
            )? != "yes"
            {
                println!("Kept.");
                return Ok(ExitCode::FAILURE);
            }
            let out = c.call_slow("post_delete", json!({"post": id}), Duration::from_secs(60))?;
            crate::print(cli.json, &out, || {
                format!("Post #{id} deleted from LinkedIn\n")
            });
        }
    }
    Ok(ExitCode::SUCCESS)
}
