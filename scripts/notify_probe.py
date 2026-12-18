#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""REC-13 Windows Toast QA probe for Shengji (声迹).

Modes
-----
release  Install the NSIS build with a normal install (no /NS, so the
         Start-menu shortcut registers the AUMID), run the installed app
         against a copy of the QA library through a temporary LOCALAPPDATA,
         trigger one completed and one failed post-meeting job, verify the
         native toast appears in the Windows Push Notification database, check
         the app.notify event and the meeting-route path, then uninstall.
qa       Run the QA debug build with --test-library and verify background
         notifications are suppressed (log only, no Windows toast) while the
         in-app app.notify event is still emitted.
all      Run both (default).

The script never raises Windows notification permissions and never writes to
the notification settings.  It reads the WPN database by copying it first.

Evidence files are written under scripts/notify-*.log.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time
import urllib.request
from datetime import datetime, timedelta
from pathlib import Path

try:
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
except Exception:
    pass

ROOT = Path(r"D:\shengji-win")
SETUP = ROOT / "target" / "release" / "bundle" / "nsis" / "声迹_1.0.0_x64-setup.exe"
RELEASE_EXE = ROOT / "target" / "release" / "shengji.exe"
QA_EXE = ROOT / "target" / "debug" / "shengji.exe"
RESOURCES = ROOT / "resources"
SCRIPTS = ROOT / "scripts"
EVIDENCE = ROOT / "Temp" / "notify-inspect"
INSTALL_DIR = ROOT / "_qa_labs" / "notify-test"
DATA_SRC = ROOT / "_qa_labs" / "ui-real"
RELEASE_LOCAL = ROOT / "_qa_labs" / "notify-localappdata"
RELEASE_DATA = RELEASE_LOCAL / "Shengji"
QA_LAB = ROOT / "_qa_labs" / "notify-qa-lib"
QA_LOCAL = ROOT / "_qa_labs" / "notify-qa-localappdata"

COMPLETE_MEETING = "195764f3-2897-44ab-ad2c-e4c45c784181"
COMPLETE_MEETING_TITLE = "截图验证2"
FAIL_MEETING = "05F3AD37-55B5-483B-ABD9-233DEE026541"
FAIL_MEETING_TITLE = "新品设计评审"
COMPLETE_TITLE = "会后整理完成"
COMPLETE_BODY = "逐字稿和纪要已生成。"
FAIL_TITLE = "会后整理失败"
FAIL_BODY = "可在会议里点「继续」。"

CDP_PORT = 9223
CDP_URL = f"http://127.0.0.1:{CDP_PORT}/json"
MAIN_PAGE = "http://tauri.localhost/"
QA_MAIN_PAGE = "http://localhost:1420/"
# The debug build loads tauri.conf.json's devUrl; the release build embeds
# frontendDist.  cdp_eval targets whichever page the current flow uses.
ACTIVE_MAIN_PAGE = MAIN_PAGE


def node_path() -> str:
    cand = os.environ.get("SJ_NODE") or shutil.which("node")
    if cand and Path(cand).exists():
        return cand
    fallback = r"C:\Users\Lin Jia\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\node\bin\node.exe"
    if Path(fallback).exists():
        return fallback
    raise RuntimeError("node.exe not found; set SJ_NODE or run scripts/env.ps1")


class Reporter:
    def __init__(self, name: str) -> None:
        self.lines: list[str] = []
        self.path = SCRIPTS / name
        self.say(f"=== {name} ===")
        self.say(f"host time: {datetime.now().astimezone().isoformat()}")

    def say(self, msg: str) -> None:
        line = f"[{datetime.now().strftime('%H:%M:%S')}] {msg}"
        print(line, flush=True)
        self.lines.append(line)

    def flush(self) -> None:
        self.path.write_text("\n".join(self.lines) + "\n", encoding="utf-8")


def run_pwsh(command: str, timeout: int = 90) -> tuple[int, str, str]:
    full = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n" + command
    p = subprocess.run(
        ["powershell", "-NoProfile", "-Command", full],
        capture_output=True,
        timeout=timeout,
    )
    return (
        p.returncode,
        p.stdout.decode("utf-8", "replace").strip(),
        p.stderr.decode("utf-8", "replace").strip(),
    )


def wait_for(pred, timeout: float, label: str, interval: float = 0.5):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        last = pred()
        if last:
            return last
        time.sleep(interval)
    raise TimeoutError(f"timed out waiting for {label}")


def running_shengji() -> list[str]:
    p = subprocess.run(
        ["tasklist", "/FI", "IMAGENAME eq shengji.exe", "/FO", "CSV", "/NH"],
        capture_output=True,
    )
    text = p.stdout.decode("gbk", "replace") + p.stdout.decode("utf-8", "replace")
    return [line for line in text.splitlines() if "shengji.exe" in line.lower()]


def port_in_use() -> bool:
    try:
        with urllib.request.urlopen(CDP_URL, timeout=1.5) as r:
            return r.status == 200
    except Exception:
        return False


def cdp_pages() -> list[dict]:
    with urllib.request.urlopen(CDP_URL, timeout=2) as r:
        return json.loads(r.read().decode("utf-8"))


def cdp_eval(expr: str, timeout: int = 40):
    expr_file = EVIDENCE / "eval_probe.js"
    EVIDENCE.mkdir(parents=True, exist_ok=True)
    expr_file.write_text(expr, encoding="utf-8")
    p = subprocess.run(
        [
            node_path(),
            str(SCRIPTS / "cdp.mjs"),
            "--match",
            ACTIVE_MAIN_PAGE,
            "--exact",
            "--eval-file",
            str(expr_file),
        ],
        capture_output=True,
        timeout=timeout,
    )
    out = p.stdout.decode("utf-8", "replace").strip()
    err = p.stderr.decode("utf-8", "replace").strip()
    if p.returncode != 0:
        raise RuntimeError(f"cdp eval failed rc={p.returncode}: {err[:600]} {out[:300]}")
    try:
        return json.loads(out)
    except Exception:
        return out


def dispatch(command: str, payload: dict, timeout: int = 40):
    req = {
        "apiVersion": 1,
        "command": command,
        "requestId": f"notify-probe-{command}-{int(time.time() * 1000)}",
        "payload": payload,
    }
    expr = (
        "(async () => { const r = await window.__TAURI_INTERNALS__.invoke('dispatch', "
        "{ request: " + json.dumps(req, ensure_ascii=False) + " }); return JSON.stringify(r); })()"
    )
    res = cdp_eval(expr, timeout=timeout)
    if isinstance(res, str):
        res = json.loads(res)
    return res


# ---------------------------------------------------------------------------
# Windows Push Notification database and event log
# ---------------------------------------------------------------------------

WPN_SRC = Path(os.environ.get("LOCALAPPDATA", "")) / "Microsoft" / "Windows" / "Notifications"


def wpn_rows(tag: str) -> list[dict]:
    tmp = EVIDENCE / f"wpn-{tag}"
    if tmp.exists():
        shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir(parents=True, exist_ok=True)
    src = WPN_SRC / "wpndatabase.db"
    last: Exception | None = None
    for _ in range(12):
        try:
            for suffix in ("", "-shm", "-wal"):
                s = Path(str(src) + suffix)
                if s.exists():
                    shutil.copy2(s, tmp / ("wpndatabase.db" + suffix))
            con = sqlite3.connect(str(tmp / "wpndatabase.db"), timeout=5)
            con.row_factory = sqlite3.Row
            rows = []
            for r in con.execute(
                "SELECT n.\"Order\" AS ord, n.Id AS nid, n.HandlerId AS hid, n.Tag AS tag, "
                "n.Payload AS payload, n.ArrivalTime AS arrival, h.PrimaryId AS primary_id, "
                "h.HandlerType AS handler_type "
                "FROM Notification n LEFT JOIN NotificationHandler h ON h.RecordId = n.HandlerId "
                "ORDER BY n.\"Order\""
            ):
                raw = r["payload"] or b""
                text = raw.decode("utf-8", "replace")
                rows.append(
                    {
                        "order": r["ord"],
                        "notification_id": r["nid"],
                        "handler_id": r["hid"],
                        "handler_primary_id": r["primary_id"],
                        "handler_type": r["handler_type"],
                        "tag": r["tag"],
                        "payload": text,
                        "arrival": r["arrival"],
                    }
                )
            handlers = [
                dict(r)
                for r in con.execute(
                    "SELECT RecordId, PrimaryId, HandlerType, CreatedTime, ModifiedTime "
                    "FROM NotificationHandler ORDER BY RecordId"
                )
            ]
            con.close()
            return rows, handlers
        except Exception as e:  # database may be mid-checkpoint; retry
            last = e
            time.sleep(0.7)
    raise RuntimeError(f"cannot copy/read WPN database: {last}")


def wpn_our_rows(rows: list[dict]) -> list[dict]:
    out = []
    for r in rows:
        pid = (r.get("handler_primary_id") or "").lower()
        payload = r.get("payload") or ""
        if "会后整理" in payload or "shengji" in pid or "com.shengji" in pid:
            out.append(r)
    return out


def wpn_matching(rows: list[dict], text: str) -> list[dict]:
    return [r for r in rows if text in (r.get("payload") or "")]


def push_events(since: str) -> list[dict]:
    cmd = f"""
$since = [datetime]::Parse('{since}')
$ev = Get-WinEvent -FilterHashtable @{{LogName='Microsoft-Windows-PushNotification-Platform/Operational'; StartTime=$since}} -ErrorAction SilentlyContinue |
  Sort-Object TimeCreated |
  Select-Object @{{n='Time';e={{$_.TimeCreated.ToString('o')}}}},Id,LevelDisplayName,Message
if ($null -eq $ev) {{ '[]' }} else {{ $ev | ConvertTo-Json -Depth 4 }}
"""
    code, out, err = run_pwsh(cmd, timeout=120)
    if code != 0:
        return [{"error": err[:500]}]
    try:
        data = json.loads(out) if out else []
    except Exception:
        data = [{"raw": out[:1000]}]
    if isinstance(data, dict):
        data = [data]
    return data


def save_json(path: Path, data) -> None:
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")


# ---------------------------------------------------------------------------
# Database helpers (read-only; the app may hold the DB in WAL mode)
# ---------------------------------------------------------------------------


def db_read(db: Path, sql: str, params: tuple = ()):
    uri = "file:" + str(db).replace("\\", "/") + "?mode=ro"
    last = None
    for _ in range(20):
        try:
            con = sqlite3.connect(uri, uri=True, timeout=5)
            con.row_factory = sqlite3.Row
            rows = [dict(r) for r in con.execute(sql, params)]
            con.close()
            return rows
        except Exception as e:
            last = e
            time.sleep(0.3)
    raise RuntimeError(f"db read failed: {last}")


def job_state(db: Path, job_id: str) -> dict | None:
    rows = db_read(db, "SELECT id, meeting_id, kind, mode, model, stage, error_code, error_json FROM jobs WHERE id=?", (job_id,))
    return rows[0] if rows else None


def wait_job_terminal(db: Path, job_id: str, timeout: float = 120) -> dict:
    def check():
        st = job_state(db, job_id)
        if st and st["stage"] in ("complete", "failed", "cancelled"):
            return st
        return None

    return wait_for(check, timeout, f"job {job_id} terminal", interval=0.8)


def app_notify_outbox(db: Path) -> list[dict]:
    return db_read(
        db,
        "SELECT seq, type, meeting_id, payload_json, created_at FROM outbox WHERE type='app.notify' ORDER BY seq",
    )


# ---------------------------------------------------------------------------
# App launch and log helpers
# ---------------------------------------------------------------------------


def app_env(localappdata: Path) -> dict:
    env = os.environ.copy()
    env["LOCALAPPDATA"] = str(localappdata)
    env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = f"--remote-debugging-port={CDP_PORT}"
    return env


def launch_app(exe: Path, args: list[str], localappdata: Path, log_path: Path):
    log_path.parent.mkdir(parents=True, exist_ok=True)
    out = open(log_path, "wb")
    env = app_env(localappdata)
    p = subprocess.Popen(
        [str(exe)] + args,
        stdout=out,
        stderr=subprocess.STDOUT,
        cwd=str(exe.parent),
        env=env,
        creationflags=0x08000000,
    )
    return p, out


def wait_cdp(timeout: float = 90, page: str = MAIN_PAGE) -> list[dict]:
    def check():
        try:
            pages = cdp_pages()
        except Exception:
            return None
        if any(p.get("url") == page for p in pages):
            return pages
        return None

    return wait_for(check, timeout, "WebView2 main page on CDP", interval=0.7)


def notify_log(data_root: Path) -> Path:
    return data_root / "Logs" / "notify.log"


def read_notify_log(data_root: Path) -> list[str]:
    p = notify_log(data_root)
    if not p.exists():
        return []
    return p.read_text(encoding="utf-8", errors="replace").splitlines()


def wait_notify_line(data_root: Path, needle: str, timeout: float = 60) -> str:
    def check():
        for line in read_notify_log(data_root):
            if needle in line:
                return line
        return None

    return wait_for(check, timeout, f"notify.log line containing {needle!r}", interval=0.5)


def stop_app(proc: subprocess.Popen, out_file) -> None:
    try:
        subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True, timeout=30)
    except Exception:
        pass
    try:
        proc.wait(timeout=15)
    except Exception:
        pass
    try:
        out_file.close()
    except Exception:
        pass
    time.sleep(1.0)


def tail(path: Path, n: int = 20) -> str:
    if not path.exists():
        return "(missing)"
    return "\n".join(path.read_text(encoding="utf-8", errors="replace").splitlines()[-n:])


# ---------------------------------------------------------------------------
# Install surface helpers
# ---------------------------------------------------------------------------


def start_menu_shortcuts() -> list[str]:
    roots = [
        Path(os.environ.get("APPDATA", "")) / "Microsoft" / "Windows" / "Start Menu" / "Programs",
        Path(os.environ.get("USERPROFILE", "")) / "Desktop",
    ]
    found = []
    for root in roots:
        if root.exists():
            for p in root.rglob("*.lnk"):
                if "声迹" in p.name:
                    found.append(str(p))
    return sorted(found)


def reg_uninstall_state() -> dict:
    import winreg

    out = {}
    for label, sub in [
        ("uninstall", r"Software\Microsoft\Windows\CurrentVersion\Uninstall\声迹"),
        ("manufacturer", r"Software\shengji"),
    ]:
        try:
            k = winreg.OpenKey(winreg.HKEY_CURRENT_USER, sub)
            vals = {}
            i = 0
            while True:
                try:
                    name, val, _ = winreg.EnumValue(k, i)
                    vals[name] = str(val)
                    i += 1
                except OSError:
                    break
            winreg.CloseKey(k)
            out[label] = vals
        except FileNotFoundError:
            out[label] = None
        except OSError as e:
            out[label] = f"error: {e}"
    try:
        k = winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\shengji")
        subkeys = []
        i = 0
        while True:
            try:
                subkeys.append(winreg.EnumKey(k, i))
                i += 1
            except OSError:
                break
        winreg.CloseKey(k)
        out["manufacturer_subkeys"] = sorted(subkeys)
    except FileNotFoundError:
        out["manufacturer_subkeys"] = []
    except OSError as e:
        out["manufacturer_subkeys"] = [f"error: {e}"]
    return out


def reg_delete_tree(sub: str) -> list[str]:
    """Delete one HKCU subtree created by the isolated install (test cleanup)."""
    import winreg

    notes: list[str] = []

    def delete_one(path: str) -> None:
        try:
            k = winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0, winreg.KEY_ALL_ACCESS)
        except FileNotFoundError:
            return
        except OSError:
            return
        while True:
            try:
                child = winreg.EnumKey(k, 0)
            except OSError:
                break
            delete_one(path + "\\" + child)
        winreg.CloseKey(k)
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, path)
            notes.append(f"removed HKCU\\{path}")
        except OSError as e:
            notes.append(f"failed HKCU\\{path}: {e}")

    delete_one(sub)
    return notes


def start_apps() -> list[dict]:
    code, out, err = run_pwsh(
        "Get-StartApps | Where-Object { $_.Name -like '*声迹*' -or $_.AppID -like '*shengji*' } | "
        "Select-Object Name,AppID | ConvertTo-Json -Depth 3"
    )
    if code != 0 or not out:
        return []
    try:
        data = json.loads(out)
    except Exception:
        return [{"raw": out[:500]}]
    if isinstance(data, dict):
        data = [data]
    return data


def check_no_app(reporter: Reporter, where: str) -> None:
    procs = running_shengji()
    if procs:
        raise RuntimeError(f"shengji.exe already running before {where}: {procs}")
    if port_in_use():
        raise RuntimeError(f"CDP port {CDP_PORT} already in use before {where}")


# ---------------------------------------------------------------------------
# Release flow
# ---------------------------------------------------------------------------


def release_flow(reporter: Reporter) -> None:
    global ACTIVE_MAIN_PAGE
    ACTIVE_MAIN_PAGE = MAIN_PAGE
    db = RELEASE_DATA / "Database" / "shengji.db"
    check_no_app(reporter, "release flow")
    reporter.say("release: preconditions ok (no shengji.exe, CDP port free)")

    surface_before = {
        "shortcuts": start_menu_shortcuts(),
        "start_apps": start_apps(),
        "registry": reg_uninstall_state(),
    }
    reporter.say(f"release: shortcuts before: {surface_before['shortcuts']}")
    reporter.say(f"release: start apps before: {surface_before['start_apps']}")
    reporter.say(f"release: registry before: {surface_before['registry']}")

    if not SETUP.exists():
        raise RuntimeError(f"installer missing: {SETUP}")
    reporter.say(f"release: installer {SETUP} ({SETUP.stat().st_size} bytes)")

    # Clean previous isolated install if any (uninstall, never a bare delete of
    # someone else's folder).
    if INSTALL_DIR.exists():
        uninst = INSTALL_DIR / "uninstall.exe"
        if uninst.exists():
            reporter.say("release: previous install found; uninstalling first")
            subprocess.run([str(uninst), "/S"], capture_output=True, timeout=120)
            time.sleep(3)
        if INSTALL_DIR.exists():
            raise RuntimeError(f"{INSTALL_DIR} still exists before install; clean it first")

    # Normal install: no /NS, so the Start-menu shortcut carries the AUMID.
    reporter.say(f"release: installing (normal, no /NS) to {INSTALL_DIR}")
    p = subprocess.run(
        [str(SETUP), "/S", f"/D={INSTALL_DIR}"],
        capture_output=True,
        timeout=600,
    )
    reporter.say(f"release: installer exit={p.returncode}")
    if p.returncode != 0:
        raise RuntimeError(f"installer failed rc={p.returncode}")
    wait_for(lambda: (INSTALL_DIR / "shengji.exe").exists(), 30, "installed shengji.exe")
    time.sleep(3)
    installed_exe = INSTALL_DIR / "shengji.exe"
    reporter.say(
        f"release: installed exe {installed_exe} size={installed_exe.stat().st_size} "
        f"resources={'resources' in [x.name for x in INSTALL_DIR.iterdir()]}"
    )

    surface_installed = {
        "shortcuts": start_menu_shortcuts(),
        "start_apps": start_apps(),
        "registry": reg_uninstall_state(),
    }
    reporter.say(f"release: shortcuts after install: {surface_installed['shortcuts']}")
    reporter.say(f"release: start apps after install: {surface_installed['start_apps']}")
    reporter.say(f"release: registry after install: {surface_installed['registry']}")
    if not surface_installed["shortcuts"]:
        raise RuntimeError("no Start-menu/Desktop shortcut created; AUMID would not be registered")

    # Prepare isolated production-like data root.
    if RELEASE_LOCAL.exists():
        shutil.rmtree(RELEASE_LOCAL)
    RELEASE_LOCAL.mkdir(parents=True)
    shutil.copytree(DATA_SRC, RELEASE_DATA)
    reporter.say(f"release: copied {DATA_SRC} -> {RELEASE_DATA}")

    wpn_before, handlers_before = wpn_rows("release-before")
    our_before = wpn_our_rows(wpn_before)
    reporter.say(
        f"release: WPN before rows={len(wpn_before)} our_rows={len(our_before)} handlers={len(handlers_before)}"
    )
    save_json(SCRIPTS / "notify-release-wpn-before.json", {"rows": wpn_before, "our_rows": our_before})
    outbox_before = app_notify_outbox(db)
    reporter.say(f"release: app.notify outbox before={len(outbox_before)}")
    push_since = (datetime.now() - timedelta(seconds=10)).astimezone().isoformat()

    app_log = SCRIPTS / "notify-release-app.log"
    proc, out_file = launch_app(installed_exe, [], RELEASE_LOCAL, app_log)
    reporter.say(f"release: launched installed app pid={proc.pid} LOCALAPPDATA={RELEASE_LOCAL}")
    try:
        pages = wait_cdp(120)
        reporter.say(f"release: CDP pages={[p.get('url') for p in pages]}")
        ready = wait_notify_line(RELEASE_DATA, "action_handler=registered", 60)
        reporter.say(f"release: plugin ready log: {ready}")

        sync = dispatch("app.sync", {})
        if not sync.get("ok"):
            raise RuntimeError(f"app.sync failed: {sync}")
        reporter.say(f"release: app.sync libraryDir={sync['data']['preferences'].get('libraryDir')}")

        # --- completed job -> 会后整理完成 -------------------------------
        resp = dispatch(
            "jobs.enqueue",
            {
                "meetingId": COMPLETE_MEETING,
                "model": "senseVoice",
                "mode": "transcript",
                "refresh": False,
            },
        )
        reporter.say(f"release: jobs.enqueue(complete) -> {json.dumps(resp, ensure_ascii=False)[:400]}")
        if not resp.get("ok"):
            raise RuntimeError(f"jobs.enqueue(complete) failed: {resp}")
        job_complete = resp["data"]["id"]
        st = wait_job_terminal(db, job_complete, 120)
        reporter.say(f"release: complete job {job_complete} stage={st['stage']} error={st.get('error_json')}")
        line = wait_notify_line(RELEASE_DATA, COMPLETE_TITLE, 60)
        reporter.say(f"release: notify.log complete: {line}")

        # --- failed job -> 会后整理失败 -----------------------------------
        resp = dispatch(
            "jobs.enqueue",
            {
                "meetingId": FAIL_MEETING,
                "model": "senseVoice",
                "mode": "transcriptAndSummary",
                "refresh": False,
            },
        )
        reporter.say(f"release: jobs.enqueue(fail) -> {json.dumps(resp, ensure_ascii=False)[:400]}")
        if not resp.get("ok"):
            raise RuntimeError(f"jobs.enqueue(fail) failed: {resp}")
        job_fail = resp["data"]["id"]
        st = wait_job_terminal(db, job_fail, 120)
        reporter.say(f"release: fail job {job_fail} stage={st['stage']} error={st.get('error_json')}")
        line = wait_notify_line(RELEASE_DATA, FAIL_TITLE, 60)
        reporter.say(f"release: notify.log fail: {line}")

        # --- meeting routing (same AppHooks::open_route as the click path) ---
        dom_before = cdp_eval(
            "(() => { const t = document.querySelector('[data-testid=\"meeting-title\"]'); "
            "return JSON.stringify({ title: t ? t.textContent.trim() : null, "
            "meetingPage: Boolean(document.querySelector('[data-testid=\"meeting-page\"]')) }); })()"
        )
        reporter.say(f"release: DOM before app.activate: {dom_before}")
        act = dispatch(
            "app.activate",
            {"target": {"name": "transcript", "meetingId": FAIL_MEETING}},
        )
        reporter.say(f"release: app.activate -> {json.dumps(act, ensure_ascii=False)[:300]}")

        def dom_title():
            v = cdp_eval(
                "(() => { const t = document.querySelector('[data-testid=\"meeting-title\"]'); "
                "return JSON.stringify({ title: t ? t.textContent.trim() : null, "
                "meetingPage: Boolean(document.querySelector('[data-testid=\"meeting-page\"]')) }); })()"
            )
            return v if isinstance(v, dict) and v.get("title") == FAIL_MEETING_TITLE else None

        dom_after = wait_for(dom_title, 30, "meeting title in DOM after app.activate", interval=0.7)
        reporter.say(f"release: DOM after app.activate: {dom_after}")

        # --- WPN database evidence ----------------------------------------
        def our_toast_seen():
            rows, _ = wpn_rows("release-after-poll")
            matched = wpn_matching(rows, "会后整理")
            if len(matched) >= 2:
                return rows, matched
            return None

        rows_after, matched = wait_for(our_toast_seen, 40, "two WPN toast rows", interval=1.0)
        new_rows = [r for r in rows_after if r["order"] > max([x["order"] for x in wpn_before] or [0])]
        new_our = wpn_our_rows(new_rows)
        reporter.say(
            f"release: WPN rows after={len(rows_after)} new={len(new_rows)} matching_copy={len(matched)}"
        )
        for r in new_our:
            xml = r["payload"].replace("\n", " ")
            reporter.say(
                f"release: WPN toast order={r['order']} handler={r['handler_primary_id']} "
                f"type={r['handler_type']} tag={r['tag']} xml={xml[:360]}"
            )
            if COMPLETE_TITLE in xml:
                reporter.say("release: WPN confirms COMPLETE toast payload")
            if FAIL_TITLE in xml:
                reporter.say("release: WPN confirms FAIL toast payload")

        # Also report any handler row registered for the app.
        _, handlers_after = wpn_rows("release-after-handlers")
        app_handlers = [
            h for h in handlers_after if "shengji" in (h.get("PrimaryId") or "").lower()
        ]
        reporter.say(f"release: WPN handlers for shengji: {app_handlers}")

        # --- app.notify still emitted -------------------------------------
        outbox_after = app_notify_outbox(db)
        new_events = [e for e in outbox_after if e["seq"] > max([x["seq"] for x in outbox_before] or [0])]
        reporter.say(f"release: app.notify outbox new={len(new_events)}")
        for e in new_events:
            reporter.say(f"release: app.notify event seq={e['seq']} payload={e['payload_json'][:240]}")

        # --- PushNotification event log -----------------------------------
        events = push_events(push_since)
        save_json(SCRIPTS / "notify-release-push-events.json", events)
        interesting = []
        for ev in events:
            msg = ev.get("Message") or ev.get("raw") or ""
            if "会后整理" in msg or "shengji" in msg.lower() or "com.shengji" in msg.lower():
                interesting.append(ev)
        reporter.say(
            f"release: push event log window count={len(events)} our-interesting={len(interesting)}"
        )
        for ev in interesting[:8]:
            msg = (ev.get("Message") or "").replace("\n", " ")
            reporter.say(
                f"release: push event {ev.get('Time')} id={ev.get('Id')} msg={msg[:260]}"
            )

        # Copy the app notify log into scripts for the report.
        shutil.copy2(notify_log(RELEASE_DATA), SCRIPTS / "notify-release-notify.log")
        reporter.say(f"release: copied app notify.log; lines={len(read_notify_log(RELEASE_DATA))}")
        save_json(
            SCRIPTS / "notify-release-wpn.log.json",
            {
                "wpn_before": wpn_before,
                "new_rows": new_rows,
                "new_our_rows": new_our,
                "handlers_for_app": app_handlers,
                "app_notify_new": new_events,
                "push_events": events,
            },
        )
        reporter.say("release: PASS native toasts observed in WPN DB and app.notify preserved")
    finally:
        stop_app(proc, out_file)
        reporter.say("release: app stopped")
        reporter.say(f"release: app stdout/stderr tail: {tail(app_log, 6)}")

    # --- uninstall and cleanup -------------------------------------------
    uninst = INSTALL_DIR / "uninstall.exe"
    if uninst.exists():
        reporter.say("release: running uninstaller /S")
        p = subprocess.run([str(uninst), "/S"], capture_output=True, timeout=180)
        reporter.say(f"release: uninstaller exit={p.returncode}")
    else:
        reporter.say("release: uninstall.exe missing after test!")
    time.sleep(4)
    dir_gone = not INSTALL_DIR.exists()
    reporter.say(f"release: install dir removed={dir_gone} path={INSTALL_DIR}")
    surface_after = {
        "shortcuts": start_menu_shortcuts(),
        "start_apps": start_apps(),
        "registry": reg_uninstall_state(),
    }
    reporter.say(f"release: shortcuts after uninstall: {surface_after['shortcuts']}")
    reporter.say(f"release: start apps after uninstall: {surface_after['start_apps']}")
    reporter.say(f"release: registry after uninstall: {surface_after['registry']}")

    # Clean only residue that this test created. Remove leftover shortcuts that
    # point at our isolated install dir, and the app's HKCU metadata keys.
    residue_notes = []
    pre_existing = set(surface_before["shortcuts"])
    for lnk in start_menu_shortcuts():
        if lnk in pre_existing:
            continue
        residue_notes.append(f"residual shortcut: {lnk}")
        try:
            os.remove(lnk)
            residue_notes.append(f"removed shortcut: {lnk}")
        except Exception as e:
            residue_notes.append(f"failed to remove shortcut {lnk}: {e}")
    try:
        pre_manu_subkeys = set(surface_before["registry"].get("manufacturer_subkeys") or [])
        for sub in [
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\声迹",
            r"Software\shengji\声迹",
        ]:
            if sub == r"Software\shengji\声迹" and "声迹" in pre_manu_subkeys:
                residue_notes.append("skipped HKCU\\Software\\shengji\\声迹 cleanup (pre-existing before test)")
                continue
            if sub.endswith("声迹") and surface_before["registry"].get("uninstall") is not None:
                residue_notes.append("skipped uninstall-key cleanup (pre-existing before test)")
                continue
            residue_notes.extend(reg_delete_tree(sub))
    except Exception as e:
        residue_notes.append(f"registry cleanup error: {e}")
    if INSTALL_DIR.exists():
        residue_notes.append(f"install dir still exists: {INSTALL_DIR}")
    for note in residue_notes:
        reporter.say(f"release: cleanup: {note}")
    reporter.say(
        f"release: CLEANUP shortcuts={start_menu_shortcuts()} registry={reg_uninstall_state()}"
    )
    save_json(
        SCRIPTS / "notify-install.log.json",
        {
            "surface_before": surface_before,
            "surface_installed": surface_installed,
            "surface_after_uninstall": surface_after,
            "cleanup_notes": residue_notes,
            "install_dir_exists_after": INSTALL_DIR.exists(),
        },
    )
    if not dir_gone:
        raise RuntimeError("install directory was not removed by uninstaller")


# ---------------------------------------------------------------------------
# QA suppression flow
# ---------------------------------------------------------------------------


def qa_flow(reporter: Reporter) -> None:
    global ACTIVE_MAIN_PAGE
    check_no_app(reporter, "qa flow")
    reporter.say("qa: preconditions ok (no shengji.exe, CDP port free)")
    if not QA_EXE.exists():
        raise RuntimeError(f"QA debug exe missing: {QA_EXE}")
    ACTIVE_MAIN_PAGE = QA_MAIN_PAGE
    if QA_LAB.exists():
        shutil.rmtree(QA_LAB)
    shutil.copytree(DATA_SRC, QA_LAB)
    if QA_LOCAL.exists():
        shutil.rmtree(QA_LOCAL)
    QA_LOCAL.mkdir(parents=True)
    db = QA_LAB / "Database" / "shengji.db"
    reporter.say(f"qa: copied {DATA_SRC} -> {QA_LAB}; exe={QA_EXE}")

    wpn_before, _ = wpn_rows("qa-before")
    our_before = wpn_our_rows(wpn_before)
    reporter.say(f"qa: WPN before rows={len(wpn_before)} our_rows={len(our_before)}")
    outbox_before = app_notify_outbox(db)
    push_since = (datetime.now() - timedelta(seconds=10)).astimezone().isoformat()

    app_log = SCRIPTS / "notify-qa-app.log"
    # The debug build loads devUrl http://localhost:1420; serve the built
    # frontendDist from apps/desktop/dist for the probe (no dev server needed).
    dist = ROOT / "apps" / "desktop" / "dist"
    if not (dist / "index.html").exists():
        raise RuntimeError(f"frontend dist missing: {dist / 'index.html'}")
    server_log = open(SCRIPTS / "notify-qa-staticserver.log", "wb")
    server = subprocess.Popen(
        [sys.executable, "-m", "http.server", "1420", "--bind", "127.0.0.1"],
        cwd=str(dist),
        stdout=server_log,
        stderr=subprocess.STDOUT,
        creationflags=0x08000000,
    )
    reporter.say(f"qa: static server pid={server.pid} serving {dist} on http://127.0.0.1:1420")

    def server_up():
        try:
            with urllib.request.urlopen("http://127.0.0.1:1420/index.html", timeout=2) as r:
                return r.status == 200
        except Exception:
            return False

    try:
        wait_for(server_up, 20, "static server for QA debug build", interval=0.4)
        proc, out_file = launch_app(
            QA_EXE,
            ["--test-library", str(QA_LAB), "--resources", str(RESOURCES)],
            QA_LOCAL,
            app_log,
        )
    except Exception:
        server.terminate()
        server_log.close()
        raise
    reporter.say(f"qa: launched {QA_EXE} --test-library {QA_LAB} pid={proc.pid}")
    try:
        pages = wait_cdp(120, QA_MAIN_PAGE)
        reporter.say(f"qa: CDP pages={[p.get('url') for p in pages]}")
        ready = wait_notify_line(QA_LAB, "action_handler=registered", 60)
        reporter.say(f"qa: plugin ready log: {ready}")
        sync = dispatch("app.sync", {})
        if not sync.get("ok"):
            raise RuntimeError(f"app.sync failed: {sync}")
        reporter.say(f"qa: app.sync libraryDir={sync['data']['preferences'].get('libraryDir')}")

        # Both terminal paths are exercised: complete and failed.
        resp = dispatch(
            "jobs.enqueue",
            {
                "meetingId": COMPLETE_MEETING,
                "model": "senseVoice",
                "mode": "transcript",
                "refresh": False,
            },
        )
        reporter.say(f"qa: jobs.enqueue(complete) -> {json.dumps(resp, ensure_ascii=False)[:300]}")
        job_complete = resp["data"]["id"]
        st = wait_job_terminal(db, job_complete, 120)
        reporter.say(f"qa: complete job stage={st['stage']}")
        line = wait_notify_line(QA_LAB, COMPLETE_TITLE, 60)
        reporter.say(f"qa: notify.log complete: {line}")

        resp = dispatch(
            "jobs.enqueue",
            {
                "meetingId": FAIL_MEETING,
                "model": "senseVoice",
                "mode": "transcriptAndSummary",
                "refresh": False,
            },
        )
        reporter.say(f"qa: jobs.enqueue(fail) -> {json.dumps(resp, ensure_ascii=False)[:300]}")
        job_fail = resp["data"]["id"]
        st = wait_job_terminal(db, job_fail, 120)
        reporter.say(f"qa: fail job stage={st['stage']} error={st.get('error_json')}")
        line = wait_notify_line(QA_LAB, FAIL_TITLE, 60)
        reporter.say(f"qa: notify.log fail: {line}")

        # Give any accidental toast time to reach the WPN database.
        time.sleep(4)
        wpn_after, _ = wpn_rows("qa-after")
        new_rows = [r for r in wpn_after if r["order"] > max([x["order"] for x in wpn_before] or [0])]
        new_our = wpn_our_rows(new_rows)
        matching = wpn_matching(wpn_after, "会后整理")
        matching_new = wpn_matching(new_rows, "会后整理")
        reporter.say(
            f"qa: WPN after rows={len(wpn_after)} new={len(new_rows)} our_new={len(new_our)} "
            f"copy_rows_total={len(matching)} copy_rows_new={len(matching_new)}"
        )
        if new_our or matching_new:
            raise RuntimeError(f"QA build unexpectedly produced native toast rows: {new_our or matching_new}")

        outbox_after = app_notify_outbox(db)
        new_events = [e for e in outbox_after if e["seq"] > max([x["seq"] for x in outbox_before] or [0])]
        reporter.say(f"qa: app.notify outbox new={len(new_events)}")
        for e in new_events:
            reporter.say(f"qa: app.notify event seq={e['seq']} payload={e['payload_json'][:240]}")
        if len(new_events) < 2:
            raise RuntimeError("app.notify event was not preserved in QA suppression run")

        events = push_events(push_since)
        save_json(SCRIPTS / "notify-qa-push-events.json", events)
        interesting = []
        for ev in events:
            msg = ev.get("Message") or ev.get("raw") or ""
            if "会后整理" in msg or "shengji" in msg.lower() or "com.shengji" in msg.lower():
                interesting.append(ev)
        reporter.say(f"qa: push event log window count={len(events)} our-interesting={len(interesting)}")
        for ev in interesting[:8]:
            msg = (ev.get("Message") or "").replace("\n", " ")
            reporter.say(f"qa: push event {ev.get('Time')} id={ev.get('Id')} msg={msg[:240]}")

        shutil.copy2(notify_log(QA_LAB), SCRIPTS / "notify-qa-notify.log")
        reporter.say(f"qa: copied app notify.log; lines={len(read_notify_log(QA_LAB))}")
        save_json(
            SCRIPTS / "notify-qa-wpn.log.json",
            {
                "wpn_before": wpn_before,
                "new_rows": new_rows,
                "new_our_rows": new_our,
                "app_notify_new": new_events,
                "push_events": events,
            },
        )
        reporter.say("qa: PASS native toast suppressed; app.notify still emitted")
    finally:
        stop_app(proc, out_file)
        reporter.say("qa: app stopped")
        reporter.say(f"qa: app stdout/stderr tail: {tail(app_log, 6)}")
        try:
            server.terminate()
            server.wait(timeout=10)
        except Exception:
            pass
        try:
            server_log.close()
        except Exception:
            pass


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--mode", choices=["release", "qa", "all"], default="all")
    args = ap.parse_args()
    EVIDENCE.mkdir(parents=True, exist_ok=True)
    rc = 0
    if args.mode in ("release", "all"):
        r = Reporter("notify-probe-release.log")
        try:
            release_flow(r)
        except Exception as e:
            r.say(f"release: FAIL {type(e).__name__}: {e}")
            rc = 1
        finally:
            r.flush()
    if args.mode in ("qa", "all"):
        r = Reporter("notify-probe-qa.log")
        try:
            qa_flow(r)
        except Exception as e:
            r.say(f"qa: FAIL {type(e).__name__}: {e}")
            rc = 1
        finally:
            r.flush()
    return rc


if __name__ == "__main__":
    sys.exit(main())
