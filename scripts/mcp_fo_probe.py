import json
import shutil
import sqlite3
import subprocess
from pathlib import Path

EXE = r"D:\shengji-win\target\debug\shengji.exe"
LAB = Path(r"D:\shengji-win\_qa_labs\mcp-fo-writes")
FIX = Path(r"D:\shengji-win\15-fixtures\Mac-Example")
LOG = []


def say(*parts):
    line = " ".join(str(p) for p in parts)
    print(line)
    LOG.append(line)


def run(calls):
    reqs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
    ]
    for i, (name, args) in enumerate(calls, 2):
        reqs.append({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}})
    raw = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in reqs).encode("utf-8")
    p = subprocess.run([EXE, "--meeting-mcp", "--test-library", str(LAB)], input=raw, capture_output=True, timeout=90)
    if p.returncode != 0:
        raise RuntimeError(p.stderr.decode("utf-8", "replace")[:600])
    out = {}
    for line in p.stdout.decode("utf-8").splitlines():
        if not line.strip():
            continue
        r = json.loads(line)
        if r.get("id", 0) >= 2:
            res = r.get("result", {})
            if res.get("isError"):
                raise RuntimeError(f"id {r['id']} error: {res.get('content')}")
            out[r["id"]] = res.get("structuredContent") or res.get("content", [{}])[0].get("text")
    return out


if LAB.exists():
    shutil.rmtree(LAB)
LAB.mkdir(parents=True)
shutil.copytree(FIX, LAB, dirs_exist_ok=True)

res = run([("list_meetings", {})])
mid = res[2]["meetings"][0]["id"]
say("meeting", mid)

res = run([("rename_meeting", {"meeting_id": mid, "title": "MCP F/O 改写标题"})])
say("rename", json.dumps(res[2], ensure_ascii=False)[:200])

res = run([("create_glossary_category", {"name": "MCP测试分类"})])
say("category", json.dumps(res[2], ensure_ascii=False)[:160])

res = run([
    (
        "save_glossary_entry",
        {
            "standard": "声迹",
            "variants": ["声际"],
            "aliases": ["声迹软件"],
            "category": "MCP测试分类",
            "policy": "review",
            "note": "MCP 写入",
        },
    )
])
say("glossary", json.dumps(res[2], ensure_ascii=False)[:200])

res = run([("get_meeting_glossary", {})])
g = res[2]
terms = [t for t in g.get("terms", []) if t.get("standard") == "声迹"]
say("glossary_terms", json.dumps(terms, ensure_ascii=False)[:240])

db = sqlite3.connect(LAB / "Database" / "shengji.db")
try:
    title = db.execute("select title from meetings where id=?", (mid,)).fetchone()
    term = db.execute("select standard,note from terms where standard=?", ("声迹",)).fetchone()
    say("db_title", title)
    say("db_term", term)
    assert title and title[0] == "MCP F/O 改写标题"
    assert term
finally:
    db.close()
say("F/O WRITE PASS")
Path(r"D:\shengji-win\scripts\mcp-fo-writes.log").write_text("\n".join(LOG) + "\n", encoding="utf-8")
