import sqlite3

db = r"D:\shengji-win\_qa_labs\r41-ui\Database\shengji.db"
c = sqlite3.connect(db)
c.execute(
    "UPDATE segments SET possible_echo=0, duplicate=0, restored=0, echo_reviewed=NULL, "
    "echo_excerpt_original_id=NULL, echo_excerpt_start=NULL, echo_excerpt_end=NULL, "
    "echo_excerpt_source_ms=NULL, paired_segment_id=NULL WHERE doc_id=?",
    ("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",),
)
c.commit()
c.close()
print("reset echo pair")
