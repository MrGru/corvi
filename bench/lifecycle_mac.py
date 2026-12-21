#!/usr/bin/env python3
"""NT-007 on the real macOS app: window open/close cycles, focus and clipboard.

  cargo build --release -p nsh-app-corvi
  python3 bench/lifecycle_mac.py [cycles] [vault]

Each cycle starts the app on `vault` (default fixtures/S), waits for the
first note in the editor (log line "note shown:"), checks the app is the
frontmost process (it took the focus) and that the clipboard still holds
what was put there before, then quits it (SIGTERM, as Quit does) and checks
it exited cleanly. The app's storage (`dev.corvi.notes`) is put back as it
was afterwards. Writes bench-results/lifecycle-mac.json. Windows open on
screen while it runs.
"""

import json, os, shutil, signal, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/release/nsh-app-corvi"
STORAGE = Path.home() / "Library/Application Support/dev.corvi.notes/storage.json"


def sh(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True).stdout.strip()


def frontmost_pid():
    out = sh("osascript", "-e", 'tell application "System Events" to get unix id of first process whose frontmost is true')
    return int(out) if out.isdigit() else None


def main():
    cycles = int(sys.argv[1]) if len(sys.argv) > 1 else 100
    vault = Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "fixtures" / "S"
    backup = STORAGE.read_bytes() if STORAGE.exists() else None
    marker = f"corvi-clipboard-{time.time_ns()}"
    subprocess.run(["pbcopy"], input=marker, text=True)
    starts, focus_misses, clip_lost, bad_exits = [], [], [], []
    try:
        for i in range(cycles):
            env = dict(os.environ, CORVI_VAULT=str(vault), RUST_LOG="nsh_app_corvi=info")
            t0 = time.perf_counter()
            p = subprocess.Popen([str(BIN)], env=env, stderr=subprocess.PIPE, stdout=subprocess.DEVNULL, text=True)
            for line in p.stderr:
                if "note shown:" in line:
                    break
            else:
                bad_exits.append((i, p.wait(), "no note shown"))
                continue
            starts.append((time.perf_counter() - t0) * 1000)
            time.sleep(0.4)
            if frontmost_pid() != p.pid:
                focus_misses.append(i)
            if sh("pbpaste") != marker:
                clip_lost.append(i)
                subprocess.run(["pbcopy"], input=marker, text=True)
            p.send_signal(signal.SIGTERM)
            try:
                code = p.wait(5)
            except subprocess.TimeoutExpired:
                p.kill()
                code = "hung"
            # 0, or killed by the signal we sent, is a clean quit.
            if code not in (0, -signal.SIGTERM):
                bad_exits.append((i, code, "exit"))
            print(f"{i + 1}/{cycles}", flush=True, end="\r")
    finally:
        if backup is not None:
            STORAGE.write_bytes(backup)
    starts.sort()
    result = {
        "schema": 1,
        "what": "NT-007: real AppKit window opened and quit per cycle; focus = app frontmost after its first note shows; "
        "clipboard = text copied before is still there",
        "machine": {"model": sh("sysctl", "-n", "hw.model"), "os": sh("sw_vers", "-productVersion")},
        "vault": str(vault.relative_to(ROOT) if vault.is_relative_to(ROOT) else vault.name),
        "cycles": cycles,
        "completed": len(starts),
        "start_to_note_ms": {"p50": starts[len(starts) // 2], "p95": starts[int(len(starts) * 0.95) - 1], "max": starts[-1]}
        if starts
        else None,
        "focus_misses": focus_misses,
        "focus_note": "macOS 14+ cooperative activation keeps a script-started app behind the app the user is in, "
        "so misses here are expected; check focus on a Dock or Finder launch by hand",
        "clipboard_lost": clip_lost,
        "bad_exits": bad_exits,
    }
    out = ROOT / "bench-results/lifecycle-mac.json"
    out.write_text(json.dumps(result, indent=2, ensure_ascii=False))
    print(json.dumps(result, indent=2, ensure_ascii=False))
    print("→", out)
    sys.exit(1 if bad_exits or clip_lost else 0)


if __name__ == "__main__":
    main()
