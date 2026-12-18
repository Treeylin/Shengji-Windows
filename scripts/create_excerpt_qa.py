import os
import shutil
import sqlite3

src = r"D:\shengji-win\_qa_labs\r41-ui"
dst = r"D:\shengji-win\_qa_labs\r42-ui"
if os.path.exists(dst):
    shutil.rmtree(dst)
shutil.copytree(src, dst)

db = os.path.join(dst, "Database", "shengji.db")
c = sqlite3.connect(db)
mid = "11111111-2222-4333-8444-555555555555"
did = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
prefix = "这批样机由许宁负责寄出"
context = "接着大家开始讨论"
full = prefix + context
c.execute("UPDATE meetings SET title=? WHERE id=?", ("局部重合 QA 演示", mid))
c.execute(
    "UPDATE documents SET revision=revision+1 WHERE id=?", (did,)
) if False else None
c.execute(
    "UPDATE docs SET revision=revision+1 WHERE id=?", (did,)
)
c.execute(
    "UPDATE segments SET raw=?, start_ms=12000, end_ms=14900, possible_echo=0, duplicate=0, restored=0, "
    "echo_reviewed=NULL, paired_segment_id=NULL, shared_edge=NULL, echo_excerpt_original_id='seg-2', "
    "echo_excerpt_start=0, echo_excerpt_end=?, echo_excerpt_source_ms=12240 WHERE doc_id=? AND id='seg-1'",
    (full, len(prefix.encode("utf-16-le")) // 2, did),
)
c.execute(
    "UPDATE segments SET raw=?, start_ms=12240, end_ms=15140, possible_echo=0, duplicate=0, restored=0, "
    "echo_reviewed=NULL, paired_segment_id=NULL, shared_edge=NULL, echo_excerpt_original_id=NULL, "
    "echo_excerpt_start=NULL, echo_excerpt_end=NULL, echo_excerpt_source_ms=NULL WHERE doc_id=? AND id='seg-2'",
    (prefix, did),
)
c.commit()
c.close()
print("created r42 excerpt lab", mid, "prefix utf16", len(prefix.encode("utf-16-le")) // 2)
