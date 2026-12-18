import json
import shutil
import subprocess
from pathlib import Path

EXE = r"D:\shengji-win\target\debug\shengji.exe"
LAB = Path(r"D:\shengji-win\_qa_labs\mcp-protocol")
FIX = Path(r"D:\shengji-win\15-fixtures\Mac-Example")


def send(lines, mode=("--meeting-mcp", "--read-only")):
    raw = "\n".join(lines) + "\n"
    p = subprocess.run(
        [EXE, *mode, "--test-library", str(LAB)],
        input=raw.encode("utf-8"),
        capture_output=True,
        timeout=60,
    )
    records = []
    for line in p.stdout.decode("utf-8", "replace").splitlines():
        if line.strip():
            try:
                records.append(json.loads(line))
            except json.JSONDecodeError:
                records.append({"raw": line})
    return p, records


def init_lines():
    return [
        json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}}),
        json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ]


def show(label, value):
    print(f"{label}: {json.dumps(value, ensure_ascii=False)}")


if LAB.exists():
    shutil.rmtree(LAB)
LAB.mkdir(parents=True)
shutil.copytree(FIX, LAB, dirs_exist_ok=True)

# 1. tools/list before initialized -> -32002
p, recs = send([
    json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}}),
    json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
])
show("pre-init tools/list", {r.get("id"): {k: r.get(k) for k in ("error", "result")} for r in recs})

# 2. ping at any time, then initialized list
p, recs = send([
    json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}}),
    json.dumps({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
    json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
])
tools = next((r.get("result", {}).get("tools", []) for r in recs if r.get("id") == 3), None)
show("ping", next((r for r in recs if r.get("id") == 2), None))
show("tool_count", len(tools or []))

# 3. unknown method -> -32601
p, recs = send(init_lines() + [json.dumps({"jsonrpc": "2.0", "id": 4, "method": "unknown/method"})])
show("unknown method", recs[-1])

# 4. malformed JSON -> -32700
p, recs = send(["{not-json", json.dumps({"jsonrpc": "2.0", "id": 5, "method": "ping"})])
show("malformed json", recs)

# 5. missing jsonrpc / method -> -32600
p, recs = send(init_lines() + [json.dumps({"id": 6, "method": "ping"}), json.dumps({"jsonrpc": "2.0", "id": 7})])
show("invalid request", recs[-2:])

# 6. id types: null is silently ignored; 0/string echo
lines = init_lines() + [
    json.dumps({"jsonrpc": "2.0", "id": None, "method": "ping"}),
    json.dumps({"jsonrpc": "2.0", "id": 0, "method": "ping"}),
    json.dumps({"jsonrpc": "2.0", "id": "str-id", "method": "ping"}),
]
p, recs = send(lines)
show("id types", [(r.get("id"), r.get("error", {}).get("code") if r.get("error") else "ok") for r in recs])

# 7. initialize unknown version -> fallback 2025-11-25
p, recs = send([json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}})])
show("unknown version", recs[0].get("result", {}).get("protocolVersion"))

# 8. tools/call unknown tool in readonly
p, recs = send(init_lines() + [json.dumps({"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "nope", "arguments": {}}})])
show("unknown tool", recs[-1].get("result", {}).get("isError"))

print("MCP PROTOCOL PROBE DONE")
