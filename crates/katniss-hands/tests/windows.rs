use katniss_hands::exec::{Fake, Out};
use katniss_hands::windows::{apply, parse_clients, resolve, Act, Found, Window};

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
    assert_eq!(ran.len(), 3, "{ran:?}");
    assert!(ran[0].contains("hl.dsp.focus({ window = \"address:0xaa02\" })"));
    assert!(ran[1].contains("hl.dsp.window.move({ workspace = 5 })"));
    assert!(
        ran[2].contains("address:0xaa03"),
        "back to the window the person was in"
    );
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
