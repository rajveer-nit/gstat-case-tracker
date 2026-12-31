"""Exercise a downloaded NSIS artifact on a disposable GitHub Windows runner."""
import ctypes
from ctypes import wintypes
import os
from pathlib import Path
import sqlite3
import subprocess
import time
import winreg

if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_OS") != "Windows":
    raise SystemExit("Requires a disposable hosted runner")

installer, = Path("setup").resolve().glob("*.exe")
target = Path(os.environ["RUNNER_TEMP"]) / "GstatTest"
database = Path(os.environ["LOCALAPPDATA"]) / "in.rajveer.gstat/history.sqlite"
assert not database.exists()
windows = ctypes.windll.user32
windows.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]
windows.FindWindowW.restype = wintypes.HWND
windows.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]


def wait_for(check, label):
    for _ in range(120):
        if process.poll() is not None:
            raise RuntimeError(f"Exited during {label} with {process.returncode}")
        if check():
            print(f"Passed {label}", flush=True)
            return
        time.sleep(0.5)
    raise TimeoutError(label)


def widget():
    return windows.FindWindowW(None, "GSTAT Case Tracker")


def setting(key):
    if not database.exists():
        return None
    with sqlite3.connect(database) as db:
        result = db.execute("SELECT value FROM settings WHERE key=?", (key,)).fetchone()
    return result[0] if result else None


def install():
    subprocess.run([installer, "/S", f"/D={target}"], check=True, timeout=120)
    return next(p for p in target.glob("*.exe") if "uninstall" not in p.name.lower())


exe = install()
process = subprocess.Popen([exe])
try:
    wait_for(lambda: widget() and setting("visible") == "yes", "first launch")
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run") as key:
        entries = [winreg.EnumValue(key, i)[1] for i in range(winreg.QueryInfoKey(key)[1])]
        assert any("--signin" in value and exe.name.lower() in value.lower() for value in entries if isinstance(value, str))
    print("Passed startup registration")
    for _ in range(2):
        time.sleep(2)
        assert windows.PostMessageW(widget(), 0x0010, 0, 0)  # WM_CLOSE
        wait_for(lambda: not widget() and setting("visible") == "no", "close to tray")
        subprocess.run([exe], check=True, timeout=20)
        wait_for(lambda: widget() and setting("visible") == "yes", "single instance reopen")
    time.sleep(2)
    assert windows.PostMessageW(widget(), 0x0010, 0, 0)
    wait_for(lambda: not widget() and setting("visible") == "no", "remember hidden")
    with sqlite3.connect(database) as db:
        db.execute("INSERT INTO settings VALUES('smoke_test','retained')")
finally:
    process.terminate()
    process.wait(timeout=15)

exe = install()
process = subprocess.Popen([exe, "--signin"])
try:
    time.sleep(5)
    assert process.poll() is None and not widget()
    assert setting("smoke_test") == "retained" and setting("visible") == "no"
    print("Passed reinstall and hidden sign-in")
finally:
    process.terminate()
    process.wait(timeout=15)
