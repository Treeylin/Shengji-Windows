import json, subprocess, sqlite3, sys, io
from pathlib import Path
exe = r"D:\shengji-win\target\debug\shengji.exe"
lab = Path(r"D:\shengji-win\_qa_labs\glossary-mcp-test2")
import shutil
if lab.exists(): shutil.rmtree(lab)
lab.mkdir(parents=True)
reqs = [
    {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}},
    {"jsonrpc":"2.0","method":"notifications/initialized"},
    {"jsonrpc":"2.0","id":2,"method":"tools/list"},
    {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"import_meeting_glossary","arguments":{"entries":[{"standard":"声迹","variants":["声际"],"category":"行业专业术语","policy":"review"}]}}},
    {"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"list_meetings","arguments":{}}},
    {"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"import_meeting_glossary","arguments":{"entries":[]}}},
]
raw = "".join(json.dumps(r, ensure_ascii=False)+"\n" for r in reqs).encode("utf-8")
p = subprocess.run([exe, "--glossary-mcp", "--test-library", str(lab)], input=raw, capture_output=True, timeout=60)
out=[]
out.append(f"exit={p.returncode}")
replies = [json.loads(l) for l in p.stdout.decode("utf-8").splitlines() if l.strip()]
for r in replies:
    if r.get("id") == 2:
        tools = [t["name"] for t in r["result"]["tools"]]
        out.append("tools="+json.dumps(tools, ensure_ascii=False))
        assert tools == ["import_meeting_glossary"]
    elif "result" in r:
        res = r["result"]
        txt = res["content"][0]["text"] if res.get("content") else ""
        out.append(f"id={r.get('id')} isError={res.get('isError')} text={txt}")
    else:
        out.append("error="+json.dumps(r.get("error"), ensure_ascii=False))
db = sqlite3.connect(lab / "Database" / "shengji.db")
try:
    batches = db.execute("select id,state,payload_json from term_batches").fetchall()
    terms = db.execute("select standard from terms").fetchall()
    out.append("batch_count="+str(len(batches))+" states="+json.dumps([b[1] for b in batches]))
    out.append("terms_after_import="+json.dumps([t[0] for t in terms], ensure_ascii=False))
    assert len(batches)==1 and batches[0][1]=="pending"
    assert terms == [], "unapproved MCP batch must not create terms"
finally:
    db.close()
Path(r"D:\shengji-win\scripts\glossary-mcp.log").write_text("\n".join(out)+"\n", encoding="utf-8")
print("written scripts/glossary-mcp.log", len(out), "lines")
