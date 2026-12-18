"""MCP main-instance bridge acceptance (MCP-04).

Starts a disposable QA desktop instance with `--test-library <lab>` and drives
L/M tools through the MCP stdio entry. The MCP process itself has no desktop
window, so every L/M call here must travel over the main-instance bridge.

Requirements:
  * Windows QA build (`cargo build -p shengji --features qa`).
  * No other Shengji instance running (single-instance plugin + global
    recording hotkeys).
  * Run from any directory; the script resolves the repository root itself.

Usage:
  python scripts/mcp_bridge_smoke.py [--exe PATH] [--keep]

The script prints PASS lines and exits 0 only when every step succeeds. It
never sends transcript text, arguments or tokens in its own output.
"""
import argparse
import csv
import io
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

P = Path(__file__).resolve().parents[1]
APP_REQUIRED = "没有可用的声迹窗口。请打开使用这个录音库的声迹。"


def must(cond, msg):
    if not cond:
        raise AssertionError(msg)


def mcp(exe, lab, mode, calls, timeout=90):
    reqs = [
        dict(id=1, method="initialize", params={"protocolVersion": "2025-11-25"}),
        dict(method="notifications/initialized"),
    ]
    for index, (name, args) in enumerate(calls, 2):
        reqs.append(
            dict(id=index, method="tools/call", params=dict(name=name, arguments=args))
        )
    raw = "".join(json.dumps(dict(r, jsonrpc="2.0")) + "\n" for r in reqs).encode("utf-8")
    result = subprocess.run(
        [str(exe)] + mode + ["--test-library", str(lab)],
        input=raw,
        capture_output=True,
        timeout=timeout,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"MCP exit {result.returncode}: {result.stderr.decode('utf-8', 'replace')[:600]}"
        )
    records = [
        json.loads(line)
        for line in result.stdout.decode("utf-8").splitlines()
        if line.strip()
    ]
    by_id = {record.get("id"): record for record in records}
    must(
        len(records) == len(reqs) - 1 and len(by_id) == len(records),
        "unexpected JSON-RPC replies",
    )
    out = []
    for index in range(2, len(reqs)):
        response = by_id[index]
        if "result" not in response:
            raise RuntimeError(f"JSON-RPC error: {response.get('error')}")
        out.append(response["result"])
    return out


def structured(result):
    must(
        not result.get("isError"),
        f"unexpected tool error: {result.get('content')}",
    )
    content = result.get("structuredContent")
    must(isinstance(content, dict), "missing structuredContent")
    text = result["content"][0]["text"]
    must(json.loads(text) == content, "content text != structuredContent")
    return content


def error_text(result):
    must(
        result.get("isError") is True and "structuredContent" not in result,
        f"expected isError result: {result}",
    )
    return result["content"][0]["text"]


def call_ok(exe, lab, name, args=None, mode=None):
    return structured(
        mcp(exe, lab, mode or ["--meeting-mcp"], [(name, args or {})])[0]
    )


def call_err(exe, lab, name, args=None, mode=None):
    return error_text(
        mcp(exe, lab, mode or ["--meeting-mcp"], [(name, args or {})])[0]
    )


def shengji_pids():
    out = subprocess.run(
        ["tasklist", "/FI", "IMAGENAME eq shengji.exe", "/FO", "CSV", "/NH"],
        capture_output=True,
        text=True,
        errors="replace",
    )
    pids = []
    for row in csv.reader(io.StringIO(out.stdout)):
        if len(row) >= 2 and row[0].lower() == "shengji.exe":
            try:
                pids.append(int(row[1]))
            except ValueError:
                pass
    return pids


def fixture_dir():
    for candidate in (P / "15-fixtures" / "Mac-Example", P / "fixtures" / "Mac-Example"):
        if candidate.is_dir():
            return candidate
    raise RuntimeError("Mac-Example fixture not found")


def wav_path():
    for candidate in (P / "15-fixtures" / "echo-mic.wav", P / "fixtures" / "echo-mic.wav"):
        if candidate.is_file():
            return candidate
    raise RuntimeError("echo-mic.wav fixture not found")


def acl_summary(bridge):
    out = subprocess.run(
        ["icacls", str(bridge)], capture_output=True, text=True, errors="replace"
    )
    aces = [line.strip() for line in out.stdout.splitlines() if ":(" in line]
    return aces


def wait_until(predicate, timeout, interval=0.25, label="condition"):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        try:
            value = predicate()
            if value:
                return value
            last = value
        except Exception as exc:  # noqa: BLE001 - polling helper
            last = exc
        time.sleep(interval)
    raise RuntimeError(f"timeout waiting for {label}; last={last!r}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", type=Path, default=P / "target" / "debug" / "shengji.exe")
    parser.add_argument("--resources", type=Path, default=P / "resources")
    parser.add_argument("--keep", action="store_true", help="keep the disposable lab")
    parser.add_argument("--lab", type=Path, help="use a specific empty lab directory")
    args = parser.parse_args()
    exe = args.exe.resolve()
    resources = args.resources.resolve()
    must(exe.is_file(), f"QA executable not found: {exe}")
    must(resources.is_dir(), f"resources not found: {resources}")

    existing = shengji_pids()
    if existing:
        raise SystemExit(
            "请先关闭正在运行的声迹实例再运行本脚本（当前 PID: "
            + ", ".join(map(str, existing))
            + "）。"
        )

    if args.lab:
        lab = args.lab.resolve()
        must(not lab.exists() or not any(lab.iterdir()), "lab must be an empty directory")
        lab.mkdir(parents=True, exist_ok=True)
        cleanup = False
    else:
        lab = Path(tempfile.mkdtemp(prefix="Shengji-QA-bridge-"))
        cleanup = not args.keep

    proc = None
    app_log = lab / "app.log"
    success = False
    try:
        shutil.copytree(fixture_dir(), lab, dirs_exist_ok=True)
        print(f"LAB {lab}")

        # --- 1. No main instance: L/M must be APP_REQUIRED ------------------
        for name in (
            "get_live_recording",
            "get_recording_preflight",
            "get_self_voice_enrollment",
        ):
            text = call_err(exe, lab, name, mode=["--meeting-mcp", "--read-only"])
            must(text == APP_REQUIRED, f"{name} without main: {text}")
        # Trigger the QA Mac import with a write-mode call.
        listed = structured(
            mcp(
                exe,
                lab,
                ["--meeting-mcp"],
                [("list_meetings", {"query": "新品设计评审"})],
            )[0]
        )
        must(len(listed["meetings"]) == 1, "fixture meeting not imported")
        fixture_id = listed["meetings"][0]["id"]
        audio = call_ok(
            exe,
            lab,
            "import_meeting_audio",
            {"path": str(wav_path())},
        )
        audio_id = audio["id"]
        must(
            call_err(exe, lab, "start_recording", {}) == APP_REQUIRED,
            "write tool without main must be APP_REQUIRED",
        )
        print("PASS no-main APP_REQUIRED (3 L tools + start_recording)")

        # --- 2. Prepare voice consent + failed post job for retry -----------
        now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        db = sqlite3.connect(str(lab / "Database" / "shengji.db"), timeout=10)
        # MCP exposes canonical uppercase UUIDs; rows store the original
        # case-insensitive id, so resolve it before writing the test job.
        row = db.execute(
            "SELECT id FROM meetings WHERE upper(id)=?", (audio_id,)
        ).fetchone()
        must(row is not None, "imported audio meeting row missing")
        audio_stored_id = row[0]
        db.execute(
            "INSERT OR REPLACE INTO consents(id,purpose,target,scope,at,expires_at,revoked_at) "
            "VALUES('mcp-bridge-consent','voice','voiceprint','mcp-bridge-smoke',?,NULL,NULL)",
            (now,),
        )
        db.execute(
            "INSERT OR REPLACE INTO jobs(id,meeting_id,kind,mode,model,stage,attempt,base_rev,params_json,updated_at,created_at,can_cancel) "
            "VALUES('mcp-bridge-retry',?,'post_meeting','transcript','senseVoice','failed',1,1,'{}',?,'2099-01-01T00:00:00Z',0)",
            (audio_stored_id, now),
        )
        db.commit()
        db.close()

        # --- 3. Launch the real desktop main instance -----------------------
        with open(app_log, "wb") as log_file:
            proc = subprocess.Popen(
                [
                    str(exe),
                    "--test-library",
                    str(lab),
                    "--resources",
                    str(resources),
                ],
                stdout=log_file,
                stderr=subprocess.STDOUT,
                cwd=str(P),
                creationflags=0x08000000,
            )
        bridge = lab / "Temp" / "mcp-bridge.json"

        def bridge_ready():
            if proc.poll() is not None:
                raise RuntimeError(
                    f"desktop exited early with code {proc.returncode}; see {app_log}"
                )
            if not bridge.exists():
                return False
            result = mcp(
                exe,
                lab,
                ["--meeting-mcp", "--read-only"],
                [("get_live_recording", {})],
                timeout=20,
            )[0]
            if result.get("isError"):
                return False
            info = json.loads(bridge.read_text(encoding="utf-8"))
            return info

        info = wait_until(bridge_ready, timeout=90, label="main bridge")
        must(info.get("version") == 1 and info.get("transport") == "pipe", "bridge descriptor")
        must(len(info.get("token", "")) >= 32, "short bridge token")
        must(str(info.get("pid")) == str(proc.pid), "bridge pid mismatch")
        raw_info = bridge.read_text(encoding="utf-8")
        must(str(P).lower() not in raw_info.lower(), "bridge descriptor leaks a path")
        aces = acl_summary(bridge)
        must(len(aces) == 1, f"bridge file ACL should be current user only: {aces}")
        print(
            f"PASS bridge ready (pid={proc.pid}, pipe={info.get('pipe')}, token len={len(info['token'])}, ace={aces[0].split(':(')[0]})"
        )
        print("PASS bridge descriptor has no path/secret data and current-user-only ACL")

        # --- 4. L tools through the bridge ----------------------------------
        live = call_ok(exe, lab, "get_live_recording")
        must(live["phase"] == "idle" and live["meeting_id"] is None, "idle live state")
        must(live["annotations"] == [] and live["feedback"] is None, "idle annotations")
        must(live["is_playing"] is False and live["playing_track"] == "microphone", "idle playback")
        preflight = call_ok(exe, lab, "get_recording_preflight")
        must(preflight["microphone"].strip(), "microphone preflight message")
        must(preflight["meeting_audio"].strip(), "meeting audio preflight message")
        must(preflight["checking"] is False, "preflight checking")
        enrollment = call_ok(exe, lab, "get_self_voice_enrollment")
        must(enrollment["active"] is False, "enrollment idle")
        print("PASS L tools via bridge: get_live_recording / get_recording_preflight / get_self_voice_enrollment")

        # Read-only MCP can call L tools but never M tools.
        ro_live = call_ok(
            exe, lab, "get_live_recording", mode=["--meeting-mcp", "--read-only"]
        )
        must(ro_live["phase"] == "idle", "readonly live state")
        ro_denied = call_err(
            exe, lab, "start_recording", {}, mode=["--meeting-mcp", "--read-only"]
        )
        must(ro_denied == "未知的声迹工具。", f"readonly M tool: {ro_denied}")
        still_idle = call_ok(exe, lab, "get_live_recording")
        must(still_idle["phase"] == "idle", "readonly M call must not start recording")
        print("PASS readonly entry: L allowed, M rejected without side effects")

        # --- 5. Voice enrollment start/cancel/message -----------------------
        started = call_ok(
            exe,
            lab,
            "start_self_voice_enrollment",
            {"name": "桥接冒烟", "confirm": True},
        )
        if started["accepted"]:
            time.sleep(0.35)
            st = call_ok(exe, lab, "get_self_voice_enrollment")
            must(st["active"] is True, f"enrollment should be active: {st}")
            must(call_ok(exe, lab, "cancel_self_voice_enrollment", {})["accepted"] is True, "cancel")
            wait_until(
                lambda: call_ok(exe, lab, "get_self_voice_enrollment")["active"] is False,
                timeout=10,
                label="enrollment stop",
            )
            st = call_ok(exe, lab, "get_self_voice_enrollment")
            must(st["message"] == "已取消声纹录制。", f"cancel message: {st}")
            print("PASS voice enrollment: start -> cancel -> message 已取消声纹录制。")
        else:
            print("SKIP voice enrollment (desktop reported accepted=false)")
        time.sleep(0.4)

        # --- 6. Trial recording inputs (about 3 seconds) --------------------
        must(
            call_ok(exe, lab, "test_recording_inputs", {})["accepted"] is True,
            "test_recording_inputs accepted",
        )
        print("PASS test_recording_inputs accepted")

        # --- 7. Real recording + live annotations ---------------------------
        must(
            call_ok(exe, lab, "start_recording", {"title": "桥接冒烟录音"})["accepted"]
            is True,
            "start_recording accepted",
        )
        live = wait_until(
            lambda: (lambda v: v if v["phase"] == "recording" else None)(
                call_ok(exe, lab, "get_live_recording")
            ),
            timeout=8,
            label="phase=recording",
        )
        recording_id = live["meeting_id"]
        must(recording_id, "recording meeting id")
        must(call_ok(exe, lab, "add_live_note", {"text": "桥接测试笔记"})["accepted"] is True, "note")
        must(call_ok(exe, lab, "mark_live_highlight", {})["accepted"] is True, "mark")
        must(call_ok(exe, lab, "capture_live_screenshot", {})["accepted"] is True, "capture")
        must(call_ok(exe, lab, "reconnect_recording", {})["accepted"] is True, "reconnect")
        err = call_err(exe, lab, "add_live_note", {"text": "   "})
        must(err == "缺少有效的 text。", f"empty live note: {err}")
        live = call_ok(exe, lab, "get_live_recording")
        kinds = [(item["kind"], item.get("text")) for item in live["annotations"]]
        must(("note", "桥接测试笔记") in kinds, f"live note missing: {kinds}")
        must(any(kind == "highlight" for kind, _ in kinds), f"live highlight missing: {kinds}")
        shots = [item for item in live["annotations"] if item["kind"] == "screenshot"]
        must(len(shots) == 1, f"expected one live screenshot: {kinds}")
        must(Path(shots[0]["image_path"]).is_file(), "live screenshot file missing")
        print(f"PASS recording live annotations: {kinds}")
        must(call_ok(exe, lab, "stop_recording", {})["accepted"] is True, "stop_recording")
        wait_until(
            lambda: call_ok(exe, lab, "get_live_recording")["phase"] == "idle",
            timeout=10,
            label="phase=idle after stop",
        )
        saved = call_ok(
            exe,
            lab,
            "list_meetings",
            {"query": "桥接冒烟录音"},
        )
        must(saved["total"] == 1, f"saved meeting missing: {saved}")
        must(saved["meetings"][0]["id"] == recording_id, "saved meeting id")
        timeline = call_ok(exe, lab, "get_meeting_timeline", {"meeting_id": recording_id})
        must(timeline["total"] >= 3, f"saved timeline entries: {timeline['total']}")
        audio_info = call_ok(exe, lab, "get_meeting_audio", {"meeting_id": recording_id})
        must(
            any(track["track"] == "microphone" and track["seconds"] > 0 for track in audio_info["tracks"]),
            f"saved audio: {audio_info}",
        )
        print(
            f"PASS real recording saved: id={recording_id}, timeline={timeline['total']}, tracks={len(audio_info['tracks'])}"
        )

        # --- 8. Real playback on the imported fixture -----------------------
        play = call_ok(
            exe,
            lab,
            "play_meeting_audio",
            {"meeting_id": fixture_id, "track": "microphone"},
        )
        must(play["accepted"] is True, "play accepted")
        live = call_ok(exe, lab, "get_live_recording")
        must(live["is_playing"] is True, f"play did not start: {live}")
        must(live["playing_track"] == "microphone", "playing track")
        must(live["selected_id"] == fixture_id, "selected id")
        must(call_ok(exe, lab, "pause_meeting_audio", {})["accepted"] is True, "pause")
        live = call_ok(exe, lab, "get_live_recording")
        must(live["is_playing"] is False, "pause did not stop")
        must(call_ok(exe, lab, "seek_meeting_playback", {"seconds": 5})["accepted"] is True, "seek")
        live = call_ok(exe, lab, "get_live_recording")
        must(abs(live["playback_position"] - 5.0) < 0.6, f"position after seek: {live['playback_position']}")
        must(live["is_playing"] is False, "seek must not start a paused player")
        must(
            call_ok(
                exe,
                lab,
                "play_meeting_audio",
                {"meeting_id": fixture_id, "track": "microphone"},
            )["accepted"]
            is True,
            "toggle play",
        )
        must(call_ok(exe, lab, "get_live_recording")["is_playing"] is True, "toggle play state")
        must(
            call_ok(
                exe,
                lab,
                "play_meeting_audio",
                {"meeting_id": fixture_id, "track": "meeting", "seconds": 3},
            )["accepted"]
            is True,
            "play meeting track",
        )
        live = call_ok(exe, lab, "get_live_recording")
        must(live["playing_track"] == "meeting", f"track switch: {live}")
        must(abs(live["playback_position"] - 3.0) < 0.8, f"position after play(seconds): {live['playback_position']}")
        must(call_ok(exe, lab, "pause_meeting_audio", {})["accepted"] is True, "pause 2")
        must(
            call_err(exe, lab, "play_meeting_audio", {"meeting_id": fixture_id, "track": "bad"})
            == "当前音轨不可播放。",
            "invalid track error",
        )
        must(
            call_err(exe, lab, "play_meeting_audio", {"meeting_id": fixture_id, "track": "microphone", "seconds": -1})
            == "回听时间无效。",
            "negative seconds error",
        )
        must(
            call_err(exe, lab, "seek_meeting_playback", {"seconds": -1}) == "回听时间无效。",
            "invalid seek error",
        )
        print("PASS real playback: play / status / pause / seek / toggle / track switch / errors")

        # --- 9. Speaker add / merge / review-negative -----------------------
        added = call_ok(
            exe, lab, "add_meeting_speaker", {"meeting_id": fixture_id, "model": "senseVoice"}
        )
        must(added["updated"] is True, "add speaker")
        speakers = call_ok(
            exe, lab, "get_meeting_speakers", {"meeting_id": fixture_id, "model": "senseVoice"}
        )
        rows = speakers["speakers"]
        new_row = next((row for row in rows if row["name"] == "说话人 1"), None)
        must(new_row is not None and len(rows) == 3, f"added speaker missing: {rows}")
        must("confirmedByUser" not in new_row, "new speaker must not be confirmed")
        new_id = new_row["id"]
        merged = call_ok(
            exe,
            lab,
            "merge_meeting_speakers",
            {"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": new_id, "target_id": "b"},
        )
        must(merged["updated"] is True, "merge speakers")
        speakers = call_ok(
            exe, lab, "get_meeting_speakers", {"meeting_id": fixture_id, "model": "senseVoice"}
        )
        must(len(speakers["speakers"]) == 2, f"speakers after merge: {speakers['speakers']}")
        err = call_err(
            exe,
            lab,
            "review_speaker_voice_match",
            {"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "a", "accept": False},
        )
        must(err == "这个说话人没有可审核的声纹匹配。", f"review without match: {err}")
        print("PASS speaker add / merge / review-negative")

        # --- 10. Shortcut round-trip ----------------------------------------
        set_label = None
        chosen = None
        for key_code, modifiers, label in (
            (15, 0x1A00, "⌃⌥⇧R"),
            (1, 0x1A00, "⌃⌥⇧S"),
            (2, 0x1A00, "⌃⌥⇧D"),
            (3, 0x1A00, "⌃⌥⇧F"),
        ):
            result = mcp(
                exe,
                lab,
                ["--meeting-mcp"],
                [("set_recording_shortcut", {"key_code": key_code, "modifiers": modifiers})],
            )[0]
            if not result.get("isError"):
                set_label = structured(result)["label"]
                chosen = (key_code, modifiers, label)
                break
        must(chosen is not None, f"could not register a free shortcut: {set_label}")
        must(set_label == chosen[2], f"shortcut label: {set_label}")
        current = call_ok(exe, lab, "get_recording_shortcut")
        must(
            current["key_code"] == chosen[0]
            and current["modifiers"] == chosen[1]
            and current["label"] == chosen[2],
            f"shortcut roundtrip: {current}",
        )
        err = call_err(exe, lab, "set_recording_shortcut", {"key_code": 999, "modifiers": 0x1200})
        must(err == "录音快捷键无效。", f"invalid shortcut key: {err}")
        err = call_err(exe, lab, "set_recording_shortcut", {"key_code": 14, "modifiers": 0x0200})
        must(err == "录音快捷键无效。", f"shift-only shortcut: {err}")
        print(f"PASS set/get_recording_shortcut round-trip + validation")

        # --- 11. remember_speaker_voice (async learn) -----------------------
        remembered = call_ok(
            exe,
            lab,
            "remember_speaker_voice",
            {"meeting_id": fixture_id, "model": "senseVoice", "speaker_id": "b", "confirm": True},
        )
        must(remembered["accepted"] is True, f"remember speaker voice: {remembered}")
        print("PASS remember_speaker_voice accepted (async learning)")

        # --- 12. retry_post_meeting -----------------------------------------
        err = call_err(exe, lab, "retry_post_meeting", {"meeting_id": fixture_id})
        must(err == "该会议没有可重试的会后任务。", f"retry complete job: {err}")
        retried = call_ok(exe, lab, "retry_post_meeting", {"meeting_id": audio_id})
        must(retried["accepted"] is True, "retry failed job accepted")
        job = wait_until(
            lambda: (lambda v: v if v["job"] and v["job"]["id"] == "mcp-bridge-retry" else None)(
                call_ok(exe, lab, "get_post_meeting_job", {"meeting_id": audio_id})
            ),
            timeout=10,
            label="retried job visible",
        )
        print(f"PASS retry_post_meeting: negative complete job, positive failed job -> stage={job['job']['stage']}")

        # --- 13. Stop the desktop and confirm APP_REQUIRED returns ----------
        subprocess.run(
            ["taskkill", "/PID", str(proc.pid), "/T", "/F"],
            capture_output=True,
            timeout=20,
        )
        try:
            proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            pass
        time.sleep(0.8)
        for name in (
            "get_live_recording",
            "get_recording_preflight",
            "get_self_voice_enrollment",
        ):
            text = call_err(exe, lab, name, mode=["--meeting-mcp", "--read-only"])
            must(text == APP_REQUIRED, f"{name} after stop: {text}")
        must(
            call_err(exe, lab, "start_recording", {}) == APP_REQUIRED,
            "M tool after stop must be APP_REQUIRED",
        )
        print("PASS main stopped: L/M return APP_REQUIRED again")
        print("ALL PASS")
        success = True
        return 0
    finally:
        if proc is not None and proc.poll() is None:
            subprocess.run(
                ["taskkill", "/PID", str(proc.pid), "/T", "/F"],
                capture_output=True,
                timeout=20,
            )
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                pass
        if cleanup and success:
            shutil.rmtree(lab, ignore_errors=True)
        elif cleanup and not success:
            print(f"LAB kept for diagnosis: {lab}", file=sys.stderr)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as exc:  # noqa: BLE001 - CLI report
        import traceback

        traceback.print_exc()
        print(f"FAIL: {exc}", file=sys.stderr)
        sys.exit(1)
