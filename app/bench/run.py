"""Times GTK nevis and nevis-gpui on the same notes, the same way (ticket 01's gates).

Usage: python3 -I app/bench/run.py NOTES_DIR OUT.jsonl [app ...]   (apps: gtk gpui)

Needs both built with the timing hooks, from the repo root:
  cargo build --release -p nevis --features bench
  cargo build --release -p nevis-editor --features bench
and the notes from make_notes.py. Each run is a fresh process with NEVIS_BENCH=<mode> and
NEVIS_T0 (ns, just before the app's exec); it prints one `BENCH {json}` line and quits.

Timed runs go in a headless gamescope of their own at 120 Hz, never on the desktop: a
compositor may send no frame callbacks to a window on a hidden workspace, so after the first
frame nothing is drawn there. The idle run is the exception: it runs on the desktop under a
test app id (dev.shirvani.Nevis<Suffix>, kept on a workspace out of view, unfocused), which
is exactly "hidden". Every run has its own XDG_STATE_HOME, so no session or draft of the real
nevis is touched. Before each run it waits until the CPU package is under 62 C.
"""
import json
import os
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
APPS = {
    "gtk": (os.path.join(ROOT, "target/release/nevis-app"), "dev.shirvani.NevisTiming"),
    "gpui": (os.path.join(ROOT, "target/release/nevis-gpui"), "dev.shirvani.NevisGpuiTiming"),
}
# (mode, note, repeats)
RUNS = [
    ("open", "small.md", 5),
    ("open", "note-1mb.md", 5),
    ("open-rendered", "note-1mb.md", 5),  # GTK only: opened rendered, nevis's default
    ("type", "note-1mb.md", 2),
    ("type-frames", "note-1mb.md", 2),
    ("scroll", "note-10k.md", 2),
    ("idle", "small.md", 1),
]
SIZE = "1000"
GAMESCOPE = ["gamescope", "--backend", "headless", "--expose-wayland", "-W", SIZE, "-H", SIZE,
             "-w", SIZE, "-h", SIZE, "-r", "120", "--"]


def pkg_temp():
    for zone in os.listdir("/sys/class/thermal"):
        try:
            if open(f"/sys/class/thermal/{zone}/type").read().strip() == "x86_pkg_temp":
                return int(open(f"/sys/class/thermal/{zone}/temp").read()) / 1000
        except OSError:
            pass
    return 0


def cool():
    while pkg_temp() > 62:
        time.sleep(2)
    time.sleep(1)


def run(app, mode, note, state):
    binary, app_id = APPS[app]
    env = dict(os.environ, NEVIS_BENCH=mode, NEVIS_APP_ID=app_id, XDG_STATE_HOME=state)
    if mode == "open-rendered":
        env.update(NEVIS_BENCH="open", NEVIS_BENCH_RENDERED="1")
    # NEVIS_T0 is taken inside gamescope, once it is up, right before the app's exec.
    command = ["sh", "-c", 'NEVIS_T0=$(date +%s%N) exec "$0" "$1"', binary, note]
    if mode != "idle":
        command = GAMESCOPE + command
    try:
        out = subprocess.run(command, env=env, capture_output=True, text=True, timeout=240)
    except subprocess.TimeoutExpired:
        return {"app": app, "mode": mode, "error": "timeout"}
    for line in out.stdout.splitlines():
        if line.startswith("BENCH {"):
            result = json.loads(line[len("BENCH "):])
            result["app"], result["note"], result["run"] = app, os.path.basename(note), mode
            return result
    return {"app": app, "mode": mode, "error": (out.stderr or out.stdout)[-400:]}


def main():
    notes, out_path = sys.argv[1], sys.argv[2]
    apps = sys.argv[3:] or ["gtk", "gpui"]
    state = tempfile.mkdtemp(prefix="nevis-bench-state-")
    with open(out_path, "a", encoding="utf-8") as out:
        for mode, note, repeats in RUNS:
            for app in apps:
                if mode == "open-rendered" and app != "gtk":
                    continue
                for _ in range(repeats):
                    cool()
                    result = run(app, mode, os.path.join(notes, note), state)
                    print(json.dumps(result), flush=True)
                    out.write(json.dumps(result) + "\n")
                    out.flush()


if __name__ == "__main__":
    main()
