#!/usr/bin/env python3
"""Index churn bench: katniss-paneld + its indexing helper against a temp code root, replaying the file
changes that made the live helper restart all day (2026-11-26: 275 helper starts and a model load
each in 24 h). Nothing outside a temp folder is read or written; the worker is
`fake_worker.py` (same protocol, a 4 s "model load"), so no GPU and no model files are needed.

    python3 -I scripts/index-churn/bench.py --bin-dir target/release [--out result.json]

Scenario (seconds, divided by --scale; at --scale 1 it takes ~16 min):
  warm-up   the first index of the code root (not measured)
  agent     150 s: one of 4 files edited every 5 s; at 60 s a "branch switch" rewrites 40 files
  build     30 s: each second 20 files land in target/ (skipped by name) and 20 in build-x/
            (git-ignored, not skipped by name)
  isolated  6 single edits 90 s apart (longer than the 60 s linger: an agent between test runs)
  quiet     240 s; idle = when the last helper or worker was last seen

Measured: helper spawns and the most at once (from /proc), worker loads and the seconds a model was
resident (fake worker log + /proc), inputs embedded, what the panel's badge showed (status events
through the socket: progress going backwards within a pass, appearances, how many lasted under 2 s,
falls back to 0 %),
time from the last change to idle, and the code index at the end (pending, failed, files from a
vendored nested repo the parent repo ignores)."""
import argparse, json, os, pathlib, shutil, socket, sqlite3, subprocess, sys, tempfile, threading, time

here = pathlib.Path(__file__).resolve().parent


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def git_init(path):
    subprocess.run(["git", "-C", str(path), "init", "-q"], check=True)


def make_tree(root):
    code = root / "code"
    app = code / "app"
    for i in range(60):
        write(app / "src" / ("module_%02d.rs" % i), "pub fn handler_%d(x: u32) -> u32 {\n    x + %d\n}\n" % (i, i))
    write(app / ".gitignore", "/build-x/\n/third/\n/target/\n")
    git_init(app)
    vend = app / "third" / "engine"
    for i in range(300):
        write(vend / "src" / ("part_%03d.c" % i), "int part_%d(void) { return %d; }\n" % (i, i))
    git_init(vend)
    lib = code / "lib"
    for i in range(20):
        write(lib / ("tool_%02d.py" % i), "def tool_%d(x):\n    return x * %d\n" % (i, i))
    git_init(lib)
    files = root / "files"
    write(files / "notes.txt", "the harbour meeting notes\n")
    return code, app, lib, files


class Procs(threading.Thread):
    """Polls /proc every 50 ms for this run's helper and worker processes."""

    def __init__(self, helper_mark, worker_mark):
        super().__init__(daemon=True)
        self.helper_mark, self.worker_mark = helper_mark, worker_mark
        self.helpers, self.workers = {}, {}   # pid -> [first seen, last seen]
        self.max_helpers = 0
        self.stop = False
        self.lock = threading.Lock()

    def run(self):
        while not self.stop:
            now = time.time()
            live_h = 0
            for pid in os.listdir("/proc"):
                if not pid.isdigit():
                    continue
                try:
                    cmd = open("/proc/%s/cmdline" % pid, "rb").read().replace(b"\0", b" ").decode("utf-8", "replace")
                except OSError:
                    continue
                with self.lock:
                    if "index-service" in cmd and self.helper_mark in cmd:
                        self.helpers.setdefault(pid, [now, now])[1] = now
                        live_h += 1
                    elif self.worker_mark in cmd:
                        self.workers.setdefault(pid, [now, now])[1] = now
            self.max_helpers = max(self.max_helpers, live_h)
            time.sleep(0.05)

    def alive(self, table, within=0.3):
        now = time.time()
        with self.lock:
            return [p for p, (a, b) in table.items() if now - b < within]


def badge(st):
    """`Client.qml` activePass + `Panel.qml` activityBadge."""
    if st.get("paused_reason") or st.get("phase") == "paused":
        return "Indexing paused"
    if st.get("phase") not in ("indexing", "syncing"):
        return ""
    main = st.get("main") or {}
    if main.get("total", 0) > 0 and main.get("done", 0) < main["total"]:
        return "Indexing %d%%" % (main["done"] * 100 // main["total"])
    code = st.get("code") or {}
    if code.get("total", 0) > 0 and code.get("done", 0) < code["total"]:
        return "Indexing code %d%%" % (code["done"] * 100 // code["total"])
    return ""


class Status(threading.Thread):
    def __init__(self, sock_path):
        super().__init__(daemon=True)
        self.sock_path = sock_path
        self.events = []   # (time, status)
        self.lock = threading.Lock()

    def run(self):
        s = socket.socket(socket.AF_UNIX)
        for _ in range(200):
            try:
                s.connect(str(self.sock_path))
                break
            except OSError:
                time.sleep(0.05)
        s.sendall(b'{"id":1,"op":"hello","protocol":2,"client":"churn-bench","pid":1}\n'
                  b'{"id":2,"op":"subscribe","topics":["status"]}\n')
        buf = b""
        while True:
            chunk = s.recv(65536)
            if not chunk:
                return
            buf += chunk
            while b"\n" in buf:
                line, buf = buf.split(b"\n", 1)
                try:
                    v = json.loads(line)
                except ValueError:
                    continue
                if v.get("event") == "status":
                    with self.lock:
                        self.events.append((time.time(), v))

    def last(self):
        with self.lock:
            return self.events[-1][1] if self.events else {}

    def since(self, t0):
        with self.lock:
            return [(t, v) for t, v in self.events if t >= t0]


def badge_stats(events, end):
    """Progress going back within a pass, badge appearances (and how many lasted under 2 s), and
    the badge falling back to 0 % within 5 s of showing more (a restart, not a new pass)."""
    backwards = shows = short = reset = 0
    prev_code = None
    showing_since = None
    last_nonzero = None
    for t, st in events:
        code = st.get("code") or {}
        if code.get("total", 0) > 0:
            if prev_code and code.get("done", 0) < prev_code.get("done", 0):
                backwards += 1
            prev_code = code
        elif st.get("phase") == "idle":
            prev_code = None   # the pass is over; the next one starts from 0
        b = badge(st)
        if b.startswith("Indexing code"):
            pct = int(b.split()[-1].rstrip("%"))
            if pct == 0 and last_nonzero is not None and t - last_nonzero < 5:
                reset += 1
            if pct > 0:
                last_nonzero = t
            if showing_since is None:
                showing_since = t
                shows += 1
        elif showing_since is not None:
            if t - showing_since < 2.0:
                short += 1
            showing_since = None
    if showing_since is not None and end - showing_since < 2.0:
        short += 1
    return {"progress_backwards": backwards, "badge_appearances": shows, "badge_under_2s": short,
            "badge_back_to_0pct": reset}


def worker_log(path, t0):
    loads = embedded = 0
    if path.exists():
        for line in path.read_text().splitlines():
            parts = line.split()
            if float(parts[0]) < t0:
                continue
            if parts[2] == "load":
                loads += 1
            elif parts[2] in ("text", "image", "audio"):
                embedded += int(parts[3])
    return loads, embedded


def resident_seconds(table, t0, t1):
    total = 0.0
    for a, b in table.values():
        total += max(0.0, min(b, t1) - max(a, t0))
    return total


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin-dir", required=True, help="folder with katniss-paneld and katniss-panel")
    ap.add_argument("--scale", type=float, default=1.0, help="divide every scenario time by this")
    ap.add_argument("--out", help="write the result as JSON here")
    ap.add_argument("--keep", action="store_true", help="keep the temp folder")
    args = ap.parse_args()
    bins = pathlib.Path(args.bin_dir).resolve()
    k = args.scale
    root = pathlib.Path(tempfile.mkdtemp(prefix="katniss-panel-churn-"))
    code, app, lib, files = make_tree(root)
    models = root / "models"
    models.mkdir()
    for name in ("embeddinggemma-2-Q8_0.gguf", "mmproj-embeddinggemma-2-Q8_0.gguf"):
        (models / name).write_bytes(b"")
    worker = root / "fake_worker.py"
    shutil.copy(here / "fake_worker.py", worker)
    worker.chmod(0o755)
    wlog = root / "worker.log"
    index = root / "index"
    cfg = "\n".join([
        'roots = ["%s"]' % files, "excluded_folders = []", "excluded_types = []",
        'index_dir = "%s"' % index, 'models_dir = "%s"' % models, 'hotkey = "SUPER + D"',
        "index_on_battery = true", "encoder_idle_seconds = 600", "onboarded = true",
        'code_roots = ["%s"]' % code, "code_excluded = []", 'code_editor = ""',
        "code_quiet_seconds = 2", 'index_speed = "full"', "[ui]", "reduce_motion = false", ""])
    (root / "config.toml").write_text(cfg)
    for d in ("tmp", "home", "data", "sys", "cache", "state"):
        (root / d).mkdir()
    env = dict(os.environ)
    env.update({
        "HOME": str(root / "home"), "TMPDIR": str(root / "tmp"), "XDG_RUNTIME_DIR": str(root),
        "XDG_CONFIG_HOME": str(root), "XDG_CACHE_HOME": str(root / "cache"), "XDG_DATA_HOME": str(root / "data"),
        "XDG_DATA_DIRS": str(root / "sys"), "OMARCHY_PATH": str(root / "omarchy"),
        "WAYLAND_DISPLAY": "katniss-panel-test-no-compositor", "KATNISS_PANEL": str(bins / "katniss-panel"),
        "KATNISS_PANEL_NO_SCOPE": "1", "KATNISS_PANEL_WORKER": str(worker), "KATNISS_PANEL_MODELS": str(models),
        "KATNISS_PANEL_LINGER": str(60 / k), "FAKE_WORKER_LOG": str(wlog),
        "FAKE_WORKER_LOAD": str(4 / k), "FAKE_WORKER_TEXT": "0.02",
    })
    sock = root / "katniss-paneld.sock"
    daemon = subprocess.Popen([str(bins / "katniss-paneld"), "--socket", str(sock), "--index", str(index),
                               "--config", str(root / "config.toml"), "--state-dir", str(root / "state")],
                              env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=open(root / "katniss-paneld.log", "w"))
    procs = Procs(str(index), str(worker))
    procs.start()
    status = Status(sock)
    try:
        for _ in range(200):
            if sock.exists():
                break
            time.sleep(0.05)
        status.start()
        # Warm-up: the first index, then idle (no helper, no worker).
        deadline = time.time() + 600
        while time.time() < deadline:
            time.sleep(1)
            if status.last().get("counts", {}).get("code", 0) > 0 and not procs.alive(procs.helpers) \
                    and not procs.alive(procs.workers):
                break
        time.sleep(2)
        with procs.lock:
            procs.helpers.clear()
            procs.workers.clear()
            procs.max_helpers = 0
        t0 = time.time()
        stamp = [0]

        def edit(path):
            stamp[0] += 1
            with open(path, "a") as f:
                f.write("// edit %d\n" % stamp[0])

        def sleep(s):
            time.sleep(s / k)

        # agent
        for step in range(30):
            edit(app / "src" / ("module_%02d.rs" % (step % 4)))
            if step == 12:
                for i in range(10, 50):
                    edit(app / "src" / ("module_%02d.rs" % i))
            sleep(5)
        # build
        for step in range(30):
            for i in range(20):
                write(app / "target" / "debug" / ("o%d_%d.rs" % (step, i)), "fn x() {}\n")
                write(app / "build-x" / ("gen%d_%d.c" % (step, i)), "int g(void) { return 0; }\n")
            sleep(1)
        # isolated
        for step in range(6):
            edit(lib / ("tool_%02d.py" % step))
            last_change = time.time()
            if step < 5:
                sleep(90)
        # quiet: a fixed wait, then the last moment a helper or worker was seen
        sleep(240)
        t1 = time.time()
        procs.stop = True
        loads, embedded = worker_log(wlog, t0)
        db = sqlite3.connect("file:%s?mode=ro" % (index / "code.sqlite"), uri=True)
        states = dict(db.execute("SELECT state, COUNT(*) FROM files GROUP BY state").fetchall())
        vendored = db.execute("SELECT COUNT(*) FROM files WHERE path LIKE ?", ("%/third/engine/%",)).fetchone()[0]
        build_x = db.execute("SELECT COUNT(*) FROM files WHERE path LIKE ?", ("%/build-x/%",)).fetchone()[0]
        db.close()
        result = {
            "bin_dir": str(bins), "scale": k, "seconds": round(t1 - t0, 1),
            "helper_spawns": len(procs.helpers), "max_helpers_at_once": procs.max_helpers,
            "worker_loads": loads, "model_resident_s": round(resident_seconds(procs.workers, t0, t1), 1),
            "helper_alive_s": round(resident_seconds(procs.helpers, t0, t1), 1),
            "inputs_embedded": embedded,
            "idle_after_last_change_s": round(max([b for _, b in procs.helpers.values()]
                                                  + [b for _, b in procs.workers.values()]
                                                  + [last_change]) - last_change, 1),
            "code_index": {"states": states, "vendored_rows": vendored, "build_x_rows": build_x},
        }
        result.update(badge_stats(status.since(t0), t1))
        print(json.dumps(result, indent=2))
        if args.out:
            pathlib.Path(args.out).write_text(json.dumps(result, indent=2) + "\n")
    finally:
        procs.stop = True
        daemon.terminate()
        try:
            daemon.wait(10)
        except subprocess.TimeoutExpired:
            daemon.kill()
        time.sleep(0.5)
        for table in (procs.helpers, procs.workers):
            for pid in list(table):
                try:
                    os.kill(int(pid), 9)
                except OSError:
                    pass
        if args.keep:
            print("kept", root, file=sys.stderr)
        else:
            shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    main()
