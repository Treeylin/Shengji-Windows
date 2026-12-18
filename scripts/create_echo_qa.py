import os
import shutil
import sqlite3
import uuid
import wave

src = r"D:\shengji-win\_qa_labs\r40-ui"
dst = r"D:\shengji-win\_qa_labs\r41-ui"
if os.path.exists(dst):
    shutil.rmtree(dst)
shutil.copytree(src, dst)

db = os.path.join(dst, "Database", "shengji.db")
c = sqlite3.connect(db)
mid = "11111111-2222-4333-8444-555555555555"
did = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
c.execute("DELETE FROM meetings WHERE id=?", (mid,))
c.execute("DELETE FROM docs WHERE id=?", (did,))
c.execute(
    "INSERT INTO meetings(id,title,manual_title,source,started_at,duration_ms,status,revision,trash_handle,extra_json) VALUES(?,?,?,?,?,?,?,?,?,?)",
    (mid, "双轨复核 QA 演示", 1, "room", "2026-12-17T12:00:00Z", 28000, "complete", 1, None, "{}"),
)
c.execute(
    "INSERT INTO docs(id,meeting_id,model,revision,created_at,parent_id,active,input_hash) VALUES(?,?,?,?,?,?,?,?)",
    (did, mid, "senseVoice", 1, "2026-12-17T12:00:05Z", None, 1, "input-" + did),
)
c.execute(
    "INSERT INTO speakers(doc_id,id,name,confirmed,match_state,profile_id) VALUES(?,?,?,?,?,?)",
    (did, "sp-a", "说话人 1", 0, None, None),
)
c.execute("DELETE FROM segments WHERE doc_id=?", (did,))
text = "这批样机由许宁负责周五之前寄出下周一确认收货时间"
rows = [
    ("seg-1", 1, "meeting", 12000, 14900, text, "sp-a"),
    ("seg-2", 2, "microphone", 12240, 15140, text, "sp-a"),
]
for sid, ordinal, track, start, end, text, sp in rows:
    c.execute(
        "INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,speaker_id,glossary_text,amount_text,manual_text,speaker_override,needs_review,possible_echo,duplicate,restored,details_json) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        (did, sid, ordinal, track, start, end, text, sp, None, None, None, 0, 0, 0, 0, 0, "{}"),
    )
c.commit()
c.close()

mdir = os.path.join(dst, "Meetings", mid)
os.makedirs(mdir, exist_ok=True)
for src_name, out_name in [("echo-mic.wav", "microphone.pcm"), ("echo-remote.wav", "meeting.pcm")]:
    w = wave.open(r"D:\shengji-win\fixtures" + "\\" + src_name, "rb")
    data = w.readframes(w.getnframes())
    w.close()
    with open(os.path.join(mdir, out_name), "wb") as f:
        f.write(data)
print("created", mid, "pcm", os.path.getsize(os.path.join(mdir, "microphone.pcm")), os.path.getsize(os.path.join(mdir, "meeting.pcm")))
