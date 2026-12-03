use katniss_hands::exec::Fake;
use katniss_hands::keys::{click, combo_argv, parse_combo, verdict};
use katniss_hands::policy::{Decision, Rails};
use katniss_hands::screen::{argv, may_look};
use katniss_hands::windows::Window;

fn win(class: &str, title: &str) -> Window {
    Window {
        address: "0xaa01".into(),
        class: class.into(),
        title: title.into(),
        workspace: 1,
        floating: false,
        focused: true,
        pinned: false,
        fullscreen: 0,
        pid: 1,
        at: (100, 50),
        size: (800, 600),
    }
}

#[test]
fn combos_are_validated_and_become_wtype_arguments() {
    let (m, k) = parse_combo("ctrl+shift+t").unwrap();
    assert_eq!(
        combo_argv(&m, &k),
        ["wtype", "-M", "ctrl", "-M", "shift", "-k", "t", "-m", "shift", "-m", "ctrl"]
    );
    assert_eq!(parse_combo("Enter").unwrap().1, "Return");
    assert_eq!(parse_combo("super+Up").unwrap().1, "Up");
    assert_eq!(parse_combo("F5").unwrap().1, "F5");
    for bad in [
        "",
        "ctrl+",
        "hyper+a",
        "ctrl+shift+nonsense",
        "ctrl+aa",
        "a;rm -rf /",
    ] {
        assert!(parse_combo(bad).is_err(), "{bad}");
    }
}

#[test]
fn typing_into_a_terminal_a_password_manager_or_the_polkit_dialog_is_refused() {
    for class in [
        "com.mitchellh.ghostty",
        "foot",
        "kitty",
        "org.keepassxc.KeePassXC",
        "polkit-gnome-authentication-agent-1",
        "hyprlock",
        "Alacritty",
    ] {
        let v = verdict(&win(class, "x"), Some("hello"), None);
        assert!(
            matches!(Rails::default().decide(&v, false), Decision::Never { .. }),
            "{class}"
        );
    }
    let r = Rails::default();
    assert!(matches!(
        r.decide(
            &verdict(&win("google-chrome", "t"), Some("hello"), None),
            false
        ),
        Decision::Run { .. }
    ));
    // Enter can send: asks. So can a newline in the text.
    for (text, combo) in [
        (None, Some("Enter")),
        (Some("hi\n"), None),
        (None, Some("ctrl+Return")),
    ] {
        let c = combo.map(|c| parse_combo(c).unwrap());
        let v = verdict(&win("slack", "t"), text, c.as_ref());
        assert!(
            matches!(r.decide(&v, false), Decision::Ask { .. }),
            "{text:?} {combo:?}"
        );
    }
    // Closing shortcuts are a process rail; a Super shortcut is the desktop's.
    for combo in ["ctrl+q", "ctrl+w", "alt+F4", "super+q"] {
        let c = parse_combo(combo).unwrap();
        assert!(
            matches!(
                r.decide(&verdict(&win("google-chrome", "t"), None, Some(&c)), false),
                Decision::Ask { .. }
            ),
            "{combo}"
        );
    }
    let c = parse_combo("ctrl+s").unwrap();
    assert!(matches!(
        r.decide(&verdict(&win("slack", "t"), None, Some(&c)), false),
        Decision::Run { .. }
    ));
}

#[test]
fn a_click_is_a_cursor_move_and_a_press_and_release_on_that_window_inside_its_bounds() {
    let f = Fake::default();
    click(&f, &win("slack", "t"), 10, 20, "left").unwrap();
    let ran = f.ran();
    assert_eq!(ran.len(), 3, "{ran:?}");
    assert!(
        ran[0].contains("hl.dsp.cursor.move({ x = 110, y = 70 })"),
        "inside the window, in layout coordinates"
    );
    assert!(ran[1].contains("key = \"mouse:272\", state = \"down\", window = \"address:0xaa01\""));
    assert!(ran[2].contains("state = \"up\""));
    let f = Fake::default();
    assert!(
        click(&f, &win("slack", "t"), 900, 20, "left").is_err()
            && click(&f, &win("slack", "t"), -1, 5, "left").is_err()
    );
    assert!(click(&f, &win("slack", "t"), 1, 1, "turbo").is_err());
    assert!(f.ran().is_empty());
}

#[test]
fn a_look_is_a_window_crop_or_a_half_size_screen_and_secrets_and_private_windows_are_never_looked_at(
) {
    let w = win("slack", "t");
    assert_eq!(
        argv(Some(&w), std::path::Path::new("/x.png")),
        ["grim", "-g", "100,50 800x600", "/x.png"]
    );
    assert_eq!(
        argv(None, std::path::Path::new("/x.png")),
        ["grim", "-s", "0.5", "/x.png"]
    );
    assert!(may_look(&w).is_ok());
    assert!(may_look(&win("org.keepassxc.KeePassXC", "vault")).is_err());
    assert!(may_look(&win("google-chrome", "Bank - Private Browsing")).is_err());
    assert!(may_look(&win("firefox", "Mozilla Firefox (Private Browsing)")).is_err());
}
