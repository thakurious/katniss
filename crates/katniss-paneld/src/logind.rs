//! F7 PrepareForSleep without zbus: `gdbus monitor` plus sysfs resume poll.
//! Tests inject overflow (SIGUSR1) and sleep toggle (SIGUSR2).

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

static OVERFLOW_PTR: AtomicUsize = AtomicUsize::new(0);
static SLEEP_PTR: AtomicUsize = AtomicUsize::new(0);

extern "C" fn on_usr1(_: i32) {
    let p = OVERFLOW_PTR.load(Ordering::SeqCst);
    if p != 0 {
        unsafe { &*(p as *const AtomicBool) }.store(true, Ordering::SeqCst);
    }
}

extern "C" fn on_usr2(_: i32) {
    let p = SLEEP_PTR.load(Ordering::SeqCst);
    if p != 0 {
        let flag = unsafe { &*(p as *const AtomicBool) };
        let next = !flag.load(Ordering::SeqCst);
        flag.store(next, Ordering::SeqCst);
    }
}

pub fn bind_signals(overflow: &Arc<AtomicBool>, sleeping: &Arc<AtomicBool>) {
    OVERFLOW_PTR.store(Arc::as_ptr(overflow) as usize, Ordering::SeqCst);
    SLEEP_PTR.store(Arc::as_ptr(sleeping) as usize, Ordering::SeqCst);
    unsafe {
        libc::signal(libc::SIGUSR1, on_usr1 as *const () as usize);
        libc::signal(libc::SIGUSR2, on_usr2 as *const () as usize);
    }
}

/// A `systemd-inhibit --mode=delay` child holding a sleep delay lock, so logind waits (up to
/// `InhibitDelayMaxSec`, 5 s by default) for `on_sleep(true)` to finish before suspending.
///
/// The inhibited command is `cat` on a pipe we hold the write end of: when katniss-paneld exits in any
/// way (SIGKILL, a crash, a test harness), the pipe closes, `cat` ends, `systemd-inhibit` ends and
/// the lock goes. (`sleep infinity` outlived a killed katniss-paneld: every one of them kept a delay lock
/// and ~5 MB, and `PR_SET_PDEATHSIG` doesn't reach the grandchild.)
static DELAY_LOCK: Mutex<Option<Child>> = Mutex::new(None);

fn take_delay_lock() {
    let mut slot = DELAY_LOCK.lock().expect("delay lock");
    if let Some(child) = slot.as_mut() {
        if matches!(child.try_wait(), Ok(None)) {
            return;
        }
    }
    *slot = Command::new("systemd-inhibit")
        .args([
            "--what=sleep",
            "--mode=delay",
            "--who=katniss-paneld",
            "--why=Pause its watchdog for sleep",
            "cat",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok();
}

fn release_delay_lock() {
    if let Some(mut child) = DELAY_LOCK.lock().expect("delay lock").take() {
        // Closing the pipe ends `cat` (and with it the lock) even if the kill misses it.
        drop(child.stdin.take());
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// `on_sleep(true)` before sleep, `on_sleep(false)` after resume. A sleep delay lock is held
/// while awake, so `on_sleep(true)` runs before the system suspends; the lock is released once it
/// returns and taken again on resume.
pub fn start(on_sleep: impl Fn(bool) + Send + Sync + 'static) {
    let on_sleep = Arc::new(on_sleep);
    let gdbus = Arc::clone(&on_sleep);
    take_delay_lock();
    thread::spawn(move || {
        let mut cmd = Command::new("gdbus");
        cmd.args(["monitor", "--system", "--dest", "org.freedesktop.login1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: only prctl, which is async-signal-safe. This thread lives as long as the process
        // (it is the one that reads the monitor), so the death signal fires when katniss-paneld exits.
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0);
                Ok(())
            });
        }
        let Ok(mut child) = cmd.spawn() else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            return;
        };
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if !line.contains("PrepareForSleep") {
                continue;
            }
            let going = line.contains("true") || line.contains("True");
            gdbus(going);
            if going {
                release_delay_lock();
            } else {
                take_delay_lock();
            }
        }
    });
    let sys = Arc::clone(&on_sleep);
    thread::spawn(move || {
        let path = "/sys/power/suspend_stats/success";
        let mut last = std::fs::read_to_string(path).ok();
        loop {
            thread::sleep(Duration::from_secs(15));
            let now = std::fs::read_to_string(path).ok();
            if now != last && last.is_some() {
                sys(false);
            }
            last = now;
        }
    });
}
