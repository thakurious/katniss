use katniss_hands::exec::{Exec, Fake, Out, Run};
use katniss_hands::windows::{
    apply, parse_clients, parse_monitors, parse_workspaces, plan_tidy, resolve, restore_plan,
    snapshot, wait_new, Act, Found, Window,
};

const CLIENTS: &str = r##"[
 {"address":"0xaa01","mapped":true,"hidden":false,"class":"google-chrome","title":"Invoice 1042 - Acme Billing","workspace":{"id":2},"floating":false,"pid":11},
 {"address":"0xaa02","mapped":true,"hidden":false,"class":"slack","title":"#payouts | Acme","workspace":{"id":3},"floating":false,"pid":12},
 {"address":"0xaa03","mapped":true,"hidden":false,"class":"com.t3tools.T3Code","title":"T3 Code","workspace":{"id":1},"floating":false,"pid":13},
 {"address":"0xaa04","mapped":true,"hidden":false,"class":"google-chrome","title":"GitHub","workspace":{"id":2},"floating":true,"pid":14},
 {"address":"0xaa05","mapped":false,"hidden":false,"class":"ghost","title":"unmapped","workspace":{"id":9},"floating":false,"pid":15}
]"##;

fn ws() -> Vec<Window> {
    parse_clients(CLIENTS, Some("0xaa03"))
}

#[test]
fn the_model_sees_apps_and_handles_never_titles() {
    let w = ws();
    assert_eq!(w.len(), 4, "an unmapped window isn't open");
    let shown = serde_json::to_string(&w.iter().map(Window::public).collect::<Vec<_>>()).unwrap();
    for secret in ["Invoice", "Acme", "payouts", "GitHub", "title"] {
        assert!(!shown.contains(secret), "{secret} leaked: {shown}");
    }
    assert!(shown.contains("0xaa01") && shown.contains("google-chrome"));
}

#[test]
fn a_window_is_found_by_app_by_handle_or_by_a_title_matched_here() {
    let w = ws();
    assert!(matches!(resolve(&w, "slack", None), Found::One(x) if x.address == "0xaa02"));
    assert!(matches!(resolve(&w, "t3", None), Found::One(x) if x.address == "0xaa03"));
    assert!(matches!(resolve(&w, "0xaa04", None), Found::One(x) if x.address == "0xaa04"));
    assert!(matches!(resolve(&w, "active", None), Found::One(x) if x.address == "0xaa03"));
    // By title, which only the host reads: "my invoice".
    assert!(matches!(resolve(&w, "invoice", None), Found::One(x) if x.address == "0xaa01"));
    // Two of one app asks; a workspace narrows.
    assert!(matches!(resolve(&w, "chrome", None), Found::Many(m) if m.len() == 2));
    assert!(matches!(resolve(&w, "chrome", Some(3)), Found::None));
    assert!(matches!(resolve(&w, "zebra", None), Found::None));
}

#[test]
fn acts_are_lua_with_validated_handles_and_the_persons_focus_is_put_back() {
    let w = ws();
    let f = Fake::default();
    let slack = w.iter().find(|x| x.class == "slack").unwrap();
    apply(&f, &Act::Move(5), Some(slack), &w).unwrap();
    let ran = f.ran();
    // One call, no focus change: the window field is honored (probed live on Hyprland 0.56.2).
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(ran[0].contains(
        "hl.dsp.window.move({ workspace = \"5\", follow = false, window = \"address:0xaa02\" })"
    ));
    let f = Fake::default();
    apply(&f, &Act::Float("toggle"), Some(slack), &w).unwrap();
    assert!(f.ran()[0]
        .contains("hl.dsp.window.float({ action = \"toggle\", window = \"address:0xaa02\" })"));
    let f = Fake::default();
    apply(&f, &Act::Close, Some(slack), &w).unwrap();
    assert!(f.ran().iter().any(|l| l.ends_with("hl.dsp.window.close()")));
    // A hostile handle never reaches Lua; a workspace outside 1..99 is refused.
    let evil = Window {
        address: "0x1\" }) os.execute(\"x\") --".into(),
        ..slack.clone()
    };
    let f = Fake::default();
    assert!(apply(&f, &Act::Focus, Some(&evil), &w).is_err());
    assert!(apply(&f, &Act::Float("toggle"), Some(&evil), &w).is_err());
    assert!(apply(&f, &Act::Workspace(0), None, &w).is_err());
    assert!(apply(&f, &Act::Move(500), Some(slack), &w).is_err());
    assert!(f.ran().is_empty(), "nothing was sent");
    // Hyprland's own error is carried.
    let f = Fake::default();
    f.answer(
        "hyprctl dispatch",
        Out {
            code: Some(0),
            stdout: "error: window not found\n".into(),
            ..Out::default()
        },
    );
    assert!(apply(&f, &Act::Focus, Some(slack), &w)
        .unwrap_err()
        .to_string()
        .contains("window not found"));
}

#[test]
fn the_new_acts_name_their_window_and_validate_what_reaches_lua() {
    let w = ws();
    let f = Fake::default();
    let chrome = w.iter().find(|x| x.address == "0xaa01").unwrap();
    apply(
        &f,
        &Act::Fullscreen("maximized", "toggle"),
        Some(chrome),
        &w,
    )
    .unwrap();
    apply(&f, &Act::Pin, Some(chrome), &w).unwrap();
    apply(&f, &Act::Center, Some(chrome), &w).unwrap();
    // A tiled window is floated before it is given a size or a place.
    apply(&f, &Act::Resize(800, 600), Some(chrome), &w).unwrap();
    apply(&f, &Act::Place(10, 20), Some(chrome), &w).unwrap();
    apply(&f, &Act::ToMonitor("DP-1".into()), Some(chrome), &w).unwrap();
    apply(&f, &Act::Special("scratch".into()), None, &w).unwrap();
    let ran = f.ran().join("\n");
    for want in [
        "hl.dsp.window.fullscreen({ mode = \"maximized\", action = \"toggle\", window = \"address:0xaa01\" })",
        "hl.dsp.window.pin({ window = \"address:0xaa01\" })",
        "hl.dsp.window.center({ window = \"address:0xaa01\" })",
        "hl.dsp.window.float({ action = \"enable\", window = \"address:0xaa01\" })",
        "hl.dsp.window.resize({ x = 800, y = 600, window = \"address:0xaa01\" })",
        "hl.dsp.window.move({ x = 10, y = 20, window = \"address:0xaa01\" })",
        "hl.dsp.window.move({ monitor = \"DP-1\", window = \"address:0xaa01\" })",
        "hl.dsp.workspace.toggle_special(\"scratch\")",
    ] {
        assert!(ran.contains(want), "{want} missing in {ran}");
    }
    // Nothing odd reaches Lua.
    let g = Fake::default();
    assert!(apply(&g, &Act::Resize(5, 600), Some(chrome), &w).is_err());
    assert!(apply(
        &g,
        &Act::ToMonitor("x\") os.execute(\"y".into()),
        Some(chrome),
        &w
    )
    .is_err());
    assert!(apply(&g, &Act::Special("a\"b".into()), None, &w).is_err());
    assert!(apply(&g, &Act::Fullscreen("weird", "toggle"), Some(chrome), &w).is_err());
    assert!(g.ran().is_empty());
}

#[test]
fn workspaces_and_monitors_never_carry_a_title() {
    let wsj = r#"[{"id":2,"name":"2","monitor":"eDP-1","windows":2,"lastwindowtitle":"Invoice 1042 - Acme","tiledLayout":"dwindle"},
                  {"id":1,"name":"1","monitor":"eDP-1","windows":1,"lastwindowtitle":"secret thing","tiledLayout":"master"}]"#;
    let list = parse_workspaces(wsj);
    assert_eq!(list.iter().map(|w| w.id).collect::<Vec<_>>(), vec![1, 2]);
    let shown =
        serde_json::to_string(&list.iter().map(|w| w.public()).collect::<Vec<_>>()).unwrap();
    assert!(
        !shown.contains("Invoice") && !shown.contains("secret"),
        "{shown}"
    );
    assert!(shown.contains("master"));
    let m = parse_monitors(
        r#"[{"name":"eDP-1","width":1920,"height":1200,"scale":1.25,"focused":true,"activeWorkspace":{"id":1}}]"#,
    );
    assert_eq!(m[0].workspace, 1);
    assert!(m[0].focused);
}

fn win(address: &str, class: &str, workspace: i64, floating: bool, size: (i64, i64)) -> Window {
    Window {
        address: address.into(),
        class: class.into(),
        title: String::new(),
        workspace,
        floating,
        focused: false,
        pinned: false,
        fullscreen: 0,
        pid: 1,
        at: (0, 0),
        size,
    }
}

#[test]
fn tidying_sends_strays_home_tiles_big_floats_and_closes_nothing() {
    let all = vec![
        // Chrome lives on 2 (two windows there); one stray on 1.
        win("0x1", "google-chrome", 1, false, (900, 900)),
        win("0x2", "google-chrome", 2, false, (900, 900)),
        win("0x3", "google-chrome", 2, false, (900, 900)),
        // The editor is alone: never moved.
        win("0x4", "code", 1, false, (900, 900)),
        // Slack: one here, one elsewhere: a tie stays.
        win("0x5", "slack", 1, false, (900, 900)),
        win("0x6", "slack", 3, false, (900, 900)),
        // A big floating terminal gets tiled; a small floating dialog stays.
        win("0x7", "foot", 1, true, (1500, 900)),
        win("0x8", "pavucontrol", 1, true, (500, 400)),
    ];
    let plan = plan_tidy(&all, 1, (1920, 1200));
    assert_eq!(plan.moves.len(), 1, "{plan:?}");
    assert_eq!(
        (plan.moves[0].address.as_str(), plan.moves[0].to),
        ("0x1", 2)
    );
    assert_eq!(plan.tile, vec![("0x7".to_string(), "foot".to_string())]);
    // A tidy workspace has nothing to do.
    assert!(plan_tidy(&all, 3, (1920, 1200)).is_empty());
    // The layout it saw puts every window back where it was.
    let before = snapshot(&all, 100);
    let mut now = all.clone();
    now[0].workspace = 2;
    now[6].floating = false;
    let back = restore_plan(&now, &before);
    assert_eq!(back.len(), 2);
    assert!(back
        .iter()
        .any(|(w, ws, fl)| w.address == "0x1" && *ws == 1 && !*fl));
    assert!(back.iter().any(|(w, _, fl)| w.address == "0x7" && *fl));
    // A window that has since closed is skipped.
    now.remove(0);
    assert_eq!(restore_plan(&now, &before).len(), 1);
}

/// An exec whose window list grows on the third look: an app that takes a moment to show its window.
struct Slow(std::sync::Mutex<u32>);
impl Exec for Slow {
    fn run(&self, r: &Run) -> katniss_hands::Result<Out> {
        let line = r.argv.join(" ");
        let mut n = self.0.lock().unwrap();
        let stdout = if line.contains("-j clients") {
            *n += 1;
            let extra = if *n >= 3 {
                r#",{"address":"0xbb01","mapped":true,"hidden":false,"class":"mpv","title":"x","workspace":{"id":1},"floating":false,"pid":9}"#
            } else {
                ""
            };
            format!(
                r#"[{{"address":"0xaa03","mapped":true,"hidden":false,"class":"code","title":"t","workspace":{{"id":1}},"floating":false,"pid":3}}{extra}]"#
            )
        } else {
            "{}".to_string()
        };
        Ok(Out {
            code: Some(0),
            stdout,
            ..Out::default()
        })
    }
}

#[test]
fn a_new_window_is_waited_for_and_an_app_that_shows_none_times_out() {
    let ms = std::time::Duration::from_millis;
    let slow = Slow(std::sync::Mutex::new(0));
    let fresh = wait_new(&slow, &["0xaa03".to_string()], ms(2_000), ms(5));
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].class, "mpv");
    // Nothing new: an empty answer after the timeout, not a hang.
    let none = wait_new(
        &slow,
        &["0xaa03".to_string(), "0xbb01".to_string()],
        ms(30),
        ms(5),
    );
    assert!(none.is_empty());
}
