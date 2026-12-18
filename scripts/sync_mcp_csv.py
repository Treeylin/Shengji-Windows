"""Update progress/mcp.csv with verified scope from the bridge/protocol/CLI evidence."""
import csv
from pathlib import Path

ROOT = Path(r"D:\shengji-win")
L_TOOLS = {
    "get_live_recording",
    "get_recording_preflight",
    "get_self_voice_enrollment",
}
M_TOOLS = {
    "start_recording",
    "stop_recording",
    "reconnect_recording",
    "mark_live_highlight",
    "capture_live_screenshot",
    "add_live_note",
    "play_meeting_audio",
    "pause_meeting_audio",
    "retry_post_meeting",
    "test_recording_inputs",
    "remember_speaker_voice",
    "start_self_voice_enrollment",
    "cancel_self_voice_enrollment",
    "add_meeting_speaker",
    "merge_meeting_speakers",
    "review_speaker_voice_match",
    "seek_meeting_playback",
    "set_recording_shortcut",
}
F_O_SAMPLED = {"rename_meeting", "create_glossary_category", "save_glossary_entry"}
MULTI_VERIFIED = {"get_multi_meeting_context", "generate_multi_meeting_summary"}

path = ROOT / "progress" / "mcp.csv"
with path.open("r", encoding="utf-8-sig", newline="") as f:
    reader = csv.DictReader(f)
    fields = reader.fieldnames
    rows = list(reader)

for row in rows:
    tool = row["tool"]
    mode = row["mode"]
    if tool in L_TOOLS:
        row["status"] = "已验证（主实例桥接）"
        row["implementation"] = "crates/engine/src/mcp_bridge.rs; mcp_tools.rs"
        row["proof"] = "scripts/mcp_bridge_smoke.log"
    elif tool in M_TOOLS:
        row["status"] = "已验证（主实例桥接）"
        row["implementation"] = "crates/engine/src/mcp_bridge.rs; mcp_tools.rs"
        row["proof"] = "scripts/mcp_bridge_smoke.log"
    elif tool in MULTI_VERIFIED:
        row["status"] = "行为已验证（mock/真实本机）"
        row["implementation"] = "crates/engine/src/mcp_tools.rs"
        row["proof"] = "scripts/multi-read-qa.log"
    elif mode == "read":
        row["status"] = "清单已验证；行为抽查"
        row["implementation"] = "crates/engine/src/mcp_tools.rs"
        row["proof"] = "scripts/mcp-smoke.log; scripts/mcp-protocol.log"
    elif tool in F_O_SAMPLED:
        row["status"] = "已验证（CLI 抽样）"
        row["implementation"] = "crates/engine/src/mcp_tools.rs"
        row["proof"] = "scripts/mcp-fo-writes.log"
    else:
        row["status"] = "清单已验证；行为未逐项"
        row["implementation"] = "crates/engine/src/mcp_tools.rs"
        row["proof"] = "scripts/mcp-smoke.log (tools/list)"

with path.open("w", encoding="utf-8-sig", newline="") as f:
    writer = csv.DictWriter(f, fieldnames=fields)
    writer.writeheader()
    writer.writerows(rows)

from collections import Counter

print("mcp.csv updated:", len(rows), Counter(r["status"] for r in rows))
