#!/usr/bin/env python3
"""Measurement C on the real macOS app (AppKit window), from outside the process.

  cargo build --release -p nsh-app-corvi
  python3 bench/real_mac.py [S M ...]

Per vault: 1 warm-up and 10 starts, each timed from spawn to the app's log
line "note shown:" (the first note loaded into the editor; the window is up
by then). Then one run left idle for 60 s, sampling CPU and RSS every second.
Writes bench-results/C-real-mac-m1.json. Windows open on screen while it runs.
"""

import json, os, platform, statistics, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/release/nsh-app-corvi"


def pct(xs, p):
    xs = sorted(xs)
    return xs[max(0, min(len(xs) - 1, round(len(xs) * p + 0.4999) - 1))]


def summary(xs):
    return {"n": len(xs), "p50": pct(xs, 0.5), "p95": pct(xs, 0.95), "max": max(xs)}


def launch(vault):
    env = dict(os.environ, CORVI_VAULT=str(vault), RUST_LOG="nsh_app_corvi=info")
    t0 = time.perf_counter()
    p = subprocess.Popen([str(BIN)], env=env, stderr=subprocess.PIPE, stdout=subprocess.DEVNULL, text=True)
    for line in p.stderr:
        if "note shown:" in line:
            return p, (time.perf_counter() - t0) * 1000
    raise RuntimeError(f"no note shown; exit {p.wait()}")


def stop(p):
    p.terminate()
    try:
        p.wait(5)
    except subprocess.TimeoutExpired:
        p.kill()


def sample(pid, seconds):
    cpu, rss = [], []
    for _ in range(seconds):
        time.sleep(1)
        out = subprocess.run(["ps", "-o", "%cpu=,rss=", "-p", str(pid)], capture_output=True, text=True).stdout.split()
        if len(out) == 2:
            cpu.append(float(out[0]))
            rss.append(float(out[1]) / 1024)
    return cpu, rss


def sh(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True).stdout.strip()


def main():
    sizes = sys.argv[1:] or ["S", "M"]
    result = {
        "schema": 1,
        "seed": 42,
        "measurement": "C on the real app (AppKit), measured from outside the process",
        "what": "start: spawn to first note loaded in the editor (log line), not to the first frame presented; "
        "CPU: ps %cpu of one core, sampled each second; RSS: ps rss",
        "machine": {
            "model": sh("sysctl", "-n", "hw.model"),
            "cpu": sh("sysctl", "-n", "machdep.cpu.brand_string"),
            "ram_gib": int(sh("sysctl", "-n", "hw.memsize")) / 2**30,
            "os": f"macOS {platform.mac_ver()[0]}",
            "display": "built-in, 60 Hz",
            "power": sh("pmset", "-g", "batt").splitlines()[0] if sh("pmset", "-g", "batt") else "",
            "build": "release",
        },
    }
    for size in sizes:
        vault = ROOT / "fixtures" / size
        starts = []
        for i in range(11):
            p, ms = launch(vault)
            time.sleep(1.5)  # let it settle so the next start is not racing this one's writes
            stop(p)
            if i:
                starts.append(ms)
        p, _ = launch(vault)
        time.sleep(10)  # index reconciled, first refresh done
        cpu, rss = sample(p.pid, 60)
        stop(p)
        result[size] = {
            "start_to_note_ms": summary(starts),
            "idle_60s": {
                "cpu_percent_mean": statistics.mean(cpu),
                "cpu_percent_max": max(cpu),
                "rss_mib_mean": statistics.mean(rss),
                "rss_mib_peak": max(rss),
                "rss_mib_growth": rss[-1] - rss[0],
            },
        }
        print(size, json.dumps(result[size], indent=2), flush=True)
    out = ROOT / "bench-results/C-real-mac-m1.json"
    out.write_text(json.dumps(result, indent=2, ensure_ascii=False))
    print("→", out)


if __name__ == "__main__":
    main()
