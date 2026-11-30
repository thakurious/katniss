//! Opt-in, against the T3 running on this machine (never in CI): Katniss's own event stream reads T3's milestones.
//! Read only, no model call. `cargo test -p katniss-connect --test t3_live_events -- --ignored --nocapture`
//! (needs T3 running and Katniss signed in to it: the token is read from the keyring, never printed).

use std::time::Duration;

#[test]
#[ignore]
fn the_live_stream_replays_and_follows_milestones() {
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    let url = katniss_connect::t3::endpoint("", &home).expect("T3 is running");
    let token = std::process::Command::new("secret-tool")
        .args([
            "lookup",
            "service",
            "katniss",
            "key",
            katniss_connect::t3::TOKEN,
        ])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap();
    assert!(!token.is_empty(), "Katniss isn't signed in to T3");
    let c = katniss_connect::t3::T3::new(&url, &token);
    let (mut active, mut events) = (0, Vec::new());
    // A cursor from another boot replays what T3 keeps; the stream then stays open, so its time runs out.
    let next = c
        .stream_events(
            "thread.run_settled",
            Some("old.0"),
            Duration::from_secs(4),
            &mut |what, p| match what {
                "active" => active += 1,
                "event" => events.push(p["data"].clone()),
                _ => {}
            },
        )
        .expect("the stream opens");
    println!(
        "active {active}, {} milestones replayed, cursor {:?}; newest: {} {} {}",
        events.len(),
        next,
        events
            .last()
            .map_or("", |e| e["occurredAt"].as_str().unwrap_or("")),
        events
            .last()
            .map_or("", |e| e["outcome"].as_str().unwrap_or("")),
        events
            .last()
            .map_or("", |e| e["type"].as_str().unwrap_or("")),
    );
    assert_eq!(active, 1);
    assert!(next.is_some());
    assert!(events.iter().all(|e| e["type"] == "thread.run_settled"));
}
