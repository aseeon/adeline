#!/usr/bin/env python3
"""Benchmark for opening files in Changes (docs/scope-changes-file-opening.md).

Builds Git repositories of three sizes in a temporary home, runs a control
build of Adeline in it (`adeline --control --hidden`) with its real engine, and
opens files through `adeline ui open`. Adeline times each open itself, from
input dispatch to the first drawn frame that shows the file's path, selectable
lines and a line unique to the expected content.

Usage:
    python scripts/bench-changes.py [--exe target/release/adeline] [--sizes small,medium,large]
        [--opens 100] [--seed 1] [--json results.json] [--keep]

Build the binary first: cargo build --release --locked --features control
"""

import argparse
import ctypes
import json
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SIZES = {"small": (6, 200), "medium": (50, 1000), "large": (200, 3000)}
UNCHANGED = 100
FOLDER = 10
TARGETS = {
    "prepared": (10, 20),
    "review": (16, 33),
    "cold": (25, 50),
}
REVIEW = ["first", "sequential", "backward", "reversal", "jumps"]
# Opens that fill the prepared set before it is measured.
WARMUP = {"prepared": 4}


def git(cwd, *args):
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True)


def body(path, lines):
    out = [f"// FILE {path}"]
    for i in range(1, lines):
        out.append(f"    let value_{i} = compute({i}, \"{path}\"); // line {i}")
    return out


def write(root, path, lines):
    target = root / path
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(("\n".join(lines) + "\n").encode())


def tree_order(paths):
    """Folders first, then files, each level sorted like adeline_docs::Tree."""
    root = {}
    for path in paths:
        node = root
        parts = path.split("/")
        for part in parts[:-1]:
            node = node.setdefault(part + "/", {})
        node[path] = None
    out = []

    def walk(node):
        key = lambda name: (name.rstrip("/").lower(), name)
        for name in sorted((n for n in node if n.endswith("/")), key=key):
            walk(node[name])
        for name in sorted((n for n in node if not n.endswith("/")), key=lambda n: key(n.split("/")[-1])):
            out.append(name)

    walk(root)
    return out


def make_repo(work, changed, lines):
    """Commit `changed + UNCHANGED` files, then change `changed` of them: one
    untracked, one renamed with an edit, one deleted, the rest modified with a
    one-line edit. Returns {path: (kind, unique line)}."""
    work.mkdir(parents=True)
    git(work, "init", "-q")
    git(work, "config", "user.email", "bench@example.com")
    git(work, "config", "user.name", "Bench")
    git(work, "config", "core.autocrlf", "false")
    total = changed - 1 + UNCHANGED
    paths = [f"d{i // FOLDER:02}/f{i:03}.rs" for i in range(total)]
    for path in paths:
        write(work, path, body(path, lines))
    git(work, "add", ".")
    git(work, "commit", "-qm", "base")
    files = {}
    tracked = paths[:changed - 1]
    deleted, renamed, modified = tracked[0], tracked[1], tracked[2:]
    (work / deleted).unlink()
    files[deleted] = ("deleted", f"FILE {deleted}")
    new_name = renamed.replace(".rs", "-moved.rs")
    git(work, "mv", renamed, new_name)
    text = body(renamed, lines)
    text[lines // 2] = f"    let edited = \"RENAMED {new_name}\";"
    write(work, new_name, text)
    files[new_name] = ("renamed", f"RENAMED {new_name}")
    for path in modified:
        text = body(path, lines)
        text[lines // 2] = f"    let edited = \"EDIT {path}\";"
        write(work, path, text)
        files[path] = ("modified", f"EDIT {path}")
    untracked = "new/added.rs"
    text = body(untracked, lines)
    text[0] = f"// NEW {untracked}"
    write(work, untracked, text)
    files[untracked] = ("untracked", f"NEW {untracked}")
    for path in paths[changed - 1:]:
        files[path] = ("unchanged", f"FILE {path}")
    return files


def populate(home, work):
    config = home / ".config" / "adeline"
    agent = config / "agents" / "fake"
    agent.mkdir(parents=True)
    fake = ROOT / "scripts" / "engine-check" / "fake_agent.py"
    agent.joinpath("agent.yml").write_text(
        "version: 1\nname: Fake\nharness: custom\n"
        f"command: {json.dumps(sys.executable)}\narguments: [{json.dumps(str(fake))}]\n"
    )
    project = config / "projects" / "bench"
    (project / "conversations").mkdir(parents=True)
    project.joinpath("project.yml").write_text(f"name: bench\ndirectory: {json.dumps(str(work))}\n")


class App:
    def __init__(self, exe, home):
        self.exe, self.env = exe, dict(os.environ, HOME=str(home), USERPROFILE=str(home))
        self.home = home
        self.process = subprocess.Popen([exe, "--control", "--hidden"], env=self.env)
        deadline = time.time() + 60
        while time.time() < deadline:
            listed = self.run("list", pid=False)
            if isinstance(listed, list) and any(i.get("pid") == self.process.pid for i in listed):
                return
            time.sleep(0.2)
        raise SystemExit("The control UI did not start")

    def run(self, *args, pid=True):
        command = [self.exe, "ui"] + (["--pid", str(self.process.pid)] if pid else []) + list(args)
        out = subprocess.run(command, env=self.env, capture_output=True, text=True, encoding="utf-8")
        try:
            return json.loads(out.stdout)
        except json.JSONDecodeError:
            return {"error": out.stdout + out.stderr}

    def open(self, steps, timeout=10000):
        opens = []
        for at in range(0, len(steps), 25):
            reply = self.run("open", json.dumps(steps[at:at + 25]), "--timeout", str(timeout))
            if "error" in reply:
                raise RuntimeError(reply["error"])
            opens += reply["opens"]
        return opens

    def quit(self):
        self.run("press", "ctrl-q" if sys.platform != "darwin" else "cmd-q")
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
        subprocess.run([self.exe, "engine", "stop"], env=self.env, capture_output=True)

    def memory_mb(self):
        return process_memory_mb(self.process.pid)

    def engine_pid(self):
        out = subprocess.run([self.exe, "engine", "status"], env=self.env, capture_output=True, text=True)
        for line in out.stdout.splitlines():
            if line.startswith("PID: "):
                return int(line[5:])
        return None

    def git_runs(self):
        runs = 0
        for log in self.home.rglob("engine*.log"):
            for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
                if "engine.changes.read" in line and "git.runs=" in line:
                    runs += int(line.split("git.runs=")[1].split()[0])
        return runs


def process_memory_mb(pid):
    """Peak working set on Windows, current resident size elsewhere."""
    if not pid:
        return None
    if sys.platform == "win32":
        class Counters(ctypes.Structure):
            _fields_ = [("cb", ctypes.c_ulong), ("PageFaultCount", ctypes.c_ulong)] + [
                (name, ctypes.c_size_t) for name in (
                    "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage",
                    "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage",
                    "PagefileUsage", "PeakPagefileUsage")]
        handle = ctypes.windll.kernel32.OpenProcess(0x1000 | 0x0010, False, pid)
        if not handle:
            return None
        counters = Counters()
        counters.cb = ctypes.sizeof(counters)
        ok = ctypes.windll.psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb)
        ctypes.windll.kernel32.CloseHandle(handle)
        print(f"  memory of {pid}: peak {counters.PeakWorkingSetSize / 2**20:.0f} MB, now "
              f"{counters.WorkingSetSize / 2**20:.0f} MB, private {counters.PagefileUsage / 2**20:.0f} MB")
        return counters.PeakWorkingSetSize / 2**20 if ok else None
    out = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True)
    return int(out.stdout.strip()) / 1024 if out.stdout.strip() else None


def step(files, path, keys="", select=False, after=200, forget=False):
    return {"keys": keys, "select": select, "path": path, "line": files[path][1],
            "after_ms": after, "forget": forget}


def scenarios(files, opens, rng):
    """Each scenario continues from the state the previous one left."""
    changed = tree_order([p for p, (kind, _) in files.items() if kind != "unchanged"])
    every = sorted(files)
    plan = {}
    state = {"at": None}

    def walk(count, forward):
        steps = []
        for _ in range(count):
            at = changed.index(state["at"]) if state["at"] in changed else None
            if at is None:
                at = 0 if forward else len(changed) - 1
            else:
                at = (at + (1 if forward else -1)) % len(changed)
            state["at"] = changed[at]
            steps.append(step(files, state["at"], keys="f8" if forward else "shift-f8"))
        return steps

    def jump(path, **kwargs):
        state["at"] = path
        return step(files, path, select=True, **kwargs)

    fresh = every[:]
    rng.shuffle(fresh)
    plan["first"] = [jump(p) for p in fresh[:opens]]
    plan["sequential"] = walk(opens, True)
    plan["backward"] = walk(opens, False)
    reversal = []
    for _ in range(opens // 2):
        reversal += walk(1, True)
        back = walk(1, False)
        back[0]["after_ms"] = 0
        reversal += back
    plan["reversal"] = reversal
    plan["jumps"] = [jump(rng.choice(every)) for _ in range(opens)]
    recent, prepared = [], []
    for _ in range(opens + WARMUP["prepared"]):
        if len(recent) < 4:
            path = rng.choice([p for p in every if p != state["at"] and p not in recent])
        else:
            path = rng.choice([p for p in recent if p != state["at"]])
        recent = ([path] + [p for p in recent if p != path])[:4]
        prepared.append(jump(path, after=100))
    plan["prepared"] = prepared
    kinds = {}
    for path, (kind, _) in files.items():
        kinds.setdefault(kind, []).append(path)
    cold = []
    order = ["modified", "unchanged", "untracked", "renamed", "deleted"]
    for i in range(opens):
        pool = [p for p in kinds[order[i % len(order)]] if p != state["at"]]
        cold.append(jump(rng.choice(pool), forget=True, after=150))
    plan["cold"] = cold
    return plan


def percentile(values, share):
    if not values:
        return None
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, round(share * len(ordered) + 0.5) - 1))]


def summary(opens):
    ms = [o["ms"] for o in opens]
    misses = [o["ms"] for o in opens if not o["hit"]]
    return {
        "n": len(ms),
        "median": statistics.median(ms) if ms else None,
        "p95": percentile(ms, 0.95),
        "max": max(ms) if ms else None,
        "hit_rate": sum(o["hit"] for o in opens) / len(opens) if opens else None,
        "miss_median": statistics.median(misses) if misses else None,
        "miss_p95": percentile(misses, 0.95),
        "input": statistics.median([o["input_ms"] for o in opens]) if opens else None,
        "draw": statistics.median([o["draw_ms"] for o in opens]) if opens else None,
    }


def fmt(value, digits=1):
    return "-" if value is None else f"{value:.{digits}f}"


def run_size(exe, name, opens, seed, keep):
    changed, lines = SIZES[name]
    base = Path(tempfile.mkdtemp(prefix=f"adeline-bench-{name}-"))
    home, work = base / "home", base / "bench"
    print(f"\n== {name}: {changed} changed files of {lines} lines, {UNCHANGED} unchanged ({base})", flush=True)
    files = make_repo(work, changed, lines)
    # Antivirus scans a new file on its first read (about 35 ms per file under
    # Windows Defender). Reading each file once measures Adeline, not the scan.
    for file in work.rglob("*"):
        if file.is_file():
            file.read_bytes()
    populate(home, work)
    started = time.perf_counter()
    app = App(exe, home)
    results = {"size": name, "scenarios": {}, "kinds": {}}
    try:
        app.run("press", "ctrl-3")
        first = tree_order([p for p, (k, _) in files.items() if k != "unchanged"])[0]
        for _ in range(120):
            try:
                app.open([step(files, first, keys="f8", after=0)], timeout=500)
                break
            except RuntimeError:
                time.sleep(0.25)
        else:
            raise SystemExit("Changes never showed the first file")
        results["start_to_first_diff_ms"] = (time.perf_counter() - started) * 1000
        app.run("press", "shift-f8")
        plan = scenarios(files, opens, random.Random(seed))
        reads = (0, 0)
        print(f"{'scenario':<11}{'n':>5}{'median':>9}{'p95':>9}{'max':>9}{'hits':>7}"
              f"{'miss med':>10}{'miss p95':>10}{'input':>7}{'draw':>7}{'reads':>7}{'KB':>9}{'git':>6}", flush=True)
        for scenario, steps in plan.items():
            git_before = app.git_runs()
            opened = app.open(steps)
            for o, s in zip(opened, steps):
                o["kind"] = files[s["path"]][0]
            opened = opened[WARMUP.get(scenario, 0):]
            row = summary(opened)
            row["git"] = app.git_runs() - git_before
            # Reads and bytes are running totals, so prefetch replies that land
            # between opens count too.
            row["reads"], row["kb"] = opened[-1]["reads"] - reads[0], (opened[-1]["bytes"] - reads[1]) / 1024
            reads = (opened[-1]["reads"], opened[-1]["bytes"])
            results["scenarios"][scenario] = {**row, "opens": opened}
            print(f"{scenario:<11}{row['n']:>5}{fmt(row['median']):>9}{fmt(row['p95']):>9}{fmt(row['max']):>9}"
                  f"{fmt(row['hit_rate'] * 100, 0) + '%':>7}{fmt(row['miss_median']):>10}"
                  f"{fmt(row['miss_p95']):>10}{fmt(row['input']):>7}{fmt(row['draw']):>7}"
                  f"{row['reads']:>7}{fmt(row['kb'], 0):>9}{row['git']:>6}", flush=True)
        cold = results["scenarios"]["cold"]["opens"]
        print("cold by kind: " + ", ".join(
            f"{kind} {fmt(statistics.median([o['ms'] for o in cold if o['kind'] == kind]))}/"
            f"{fmt(percentile([o['ms'] for o in cold if o['kind'] == kind], 0.95))}"
            for kind in ["modified", "unchanged", "untracked", "renamed", "deleted"]
            if any(o["kind"] == kind for o in cold)) + " ms (median/p95)")
        results["ui_memory_mb"] = app.memory_mb()
        results["engine_memory_mb"] = process_memory_mb(app.engine_pid())
        print(f"start to first diff {fmt(results['start_to_first_diff_ms'], 0)} ms, "
              f"UI memory {fmt(results['ui_memory_mb'], 0)} MB, "
              f"engine memory {fmt(results['engine_memory_mb'], 0)} MB", flush=True)
    finally:
        app.quit()
        if not keep:
            shutil.rmtree(base, ignore_errors=True)
    return results


def verdict(all_results):
    print("\n== Targets (median/p95 ms)")
    passed = True
    for result in all_results:
        scenarios_ = result["scenarios"]
        checks = [("prepared", ["prepared"]), ("review", REVIEW), ("cold", ["cold"])]
        for target, names in checks:
            limit = TARGETS[target]
            for name in names:
                row = scenarios_[name]
                ok = row["median"] <= limit[0] and row["p95"] <= limit[1]
                passed &= ok
                print(f"{result['size']:<7} {target:<9} {name:<11} {fmt(row['median']):>7} / "
                      f"{fmt(row['p95']):>7}  limit {limit[0]}/{limit[1]}  {'ok' if ok else 'FAIL'}")
    print("\nAll targets met." if passed else "\nSome targets missed.")
    return passed


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    default = ROOT / "target" / "release" / ("adeline.exe" if sys.platform == "win32" else "adeline")
    parser.add_argument("--exe", default=str(default))
    parser.add_argument("--sizes", default="small,medium,large")
    parser.add_argument("--opens", type=int, default=100)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--json")
    parser.add_argument("--keep", action="store_true", help="keep the temporary repositories")
    args = parser.parse_args()
    results = [run_size(args.exe, name, args.opens, args.seed, args.keep) for name in args.sizes.split(",")]
    passed = verdict(results)
    if args.json:
        Path(args.json).write_text(json.dumps(results, indent=1))
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
