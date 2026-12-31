"""One-off release acceptance on a fresh GitHub-hosted Windows runner."""
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import time
import psutil

if os.getenv("GITHUB_ACTIONS") != "true" or os.getenv("RUNNER_OS") != "Windows":
    raise SystemExit("Disposable Windows runner only")

target = Path(os.environ["RUNNER_TEMP"]) / "GstatUpgrade"
database = Path(os.environ["LOCALAPPDATA"]) / "in.rajveer.gstat/history.sqlite"
assert not database.exists() and not target.exists()
previous, = Path("src-tauri/target/release/bundle/nsis").glob("*0.9.9*.exe")
api = ctypes.windll.user32
api.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]
api.FindWindowW.restype = wintypes.HWND
api.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]


def widget():
    return api.FindWindowW(None, "GSTAT Case Tracker")


def install(path):
    subprocess.run([path.resolve(), "/S", f"/D={target}"], timeout=150, check=True)
    return next(p for p in target.glob("*.exe") if "uninstall" not in p.name.lower())


def query(sql):
    with sqlite3.connect(database) as db:
        return db.execute(sql).fetchall()


def wait(check, seconds=90):
    end = time.monotonic() + seconds
    while not check():
        assert app.poll() is None, "Unexpected app exit"
        if time.monotonic() > end:
            raise TimeoutError("Window or database did not reach expected state")
        time.sleep(1)


def sample(label):
    root = psutil.Process(app.pid)
    processes = [root, *root.children(recursive=True)]
    start = time.monotonic()
    for process in processes:
        process.cpu_percent()
    time.sleep(5)
    cpu = private = count = 0
    for process in processes:
        try:
            cpu += process.cpu_percent()
            private += process.memory_info().private
            count += 1
        except psutil.NoSuchProcess:
            pass
    print(f"{label} over {time.monotonic()-start:.1f}s, {count} processes, "
          f"{private/1048576:.1f} MiB private, {cpu:.1f}% of one logical CPU", flush=True)


history = "SELECT observation_id,time_ms,figures FROM attempts ORDER BY id"
preferences = json.dumps({"theme": "Dark", "individual": {"pins": ["delhi"]}})
app = subprocess.Popen([install(previous)])
try:
    wait(lambda: widget() and database.exists() and query(history))
finally:
    app.terminate()
    app.wait(timeout=15)

before = query(history)
print("Prior attempts", len(before), flush=True)
with sqlite3.connect(database) as db:
    db.execute("INSERT OR REPLACE INTO settings VALUES ('preferences', ?)", (preferences,))
    # Make the once-daily update due immediately on this test profile.
    db.execute("DELETE FROM settings WHERE key='rules_checked'")

exe = install(Path("candidate.exe"))
assert query(history) == before
start = time.monotonic()
initial_size = database.stat().st_size
app = subprocess.Popen([exe])
try:
    wait(lambda: widget() and len(query(history)) > len(before), 150)
    assert query(history)[:len(before)] == before
    assert query("SELECT value FROM settings WHERE key='preferences'") == [(preferences,)]
    print("Upgrade retained history and preferences", flush=True)
    run, version = query("SELECT id,version FROM runs ORDER BY id DESC LIMIT 1")[0]
    print("Active rules version", version, flush=True)
    benches = len(json.loads(Path("src-tauri/rules.json").read_text())["benches"])
    def progress():
        return query(f"SELECT COUNT(DISTINCT bench), COUNT(DISTINCT CASE WHEN figures IS NOT NULL THEN bench END) FROM attempts WHERE run={run}")[0]
    wait(lambda: progress()[0] >= benches, 420)
    print("First pass (attempted, verified)", progress(), "seconds", round(time.monotonic()-start),
          "database growth in bytes", database.stat().st_size-initial_size, flush=True)
    if progress()[1] < benches:
        print(query(f"SELECT code,COUNT(*) FROM attempts WHERE run={run} GROUP BY code"), flush=True)
        wait(lambda: progress()[1] >= benches, 240)
    time.sleep(5)
    sample("Open")
    for cycle in range(3):
        assert api.PostMessageW(widget(), 0x0010, 0, 0)
        wait(lambda: not widget())
        time.sleep(3)
        sample(f"Tray {cycle+1}")
        subprocess.run([exe], check=True, timeout=20)
        wait(widget)
        time.sleep(3)
    sample("Reopened")
    assert query("SELECT MAX(id) FROM runs")[0][0] == run, "Unexpected extra run"
    assert query("PRAGMA integrity_check") == [("ok",)]
    assert version >= 2 and query("SELECT 1 FROM settings WHERE key='active_rules'")
    print("Passed live Windows TLS, signed update, integrity and single run", flush=True)
finally:
    app.terminate()
    app.wait(timeout=15)
