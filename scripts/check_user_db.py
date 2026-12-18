import sqlite3
import sys

sys.stdout.reconfigure(encoding="utf-8")
db = r"C:\Users\Lin Jia\AppData\Local\Shengji\Database\shengji.db"
c = sqlite3.connect(db)
print("active:", c.execute("select id,title,status from meetings where status in ('active','saving')").fetchall())
print("latest:", c.execute("select title,status,started_at from meetings order by started_at desc limit 5").fetchall())
c.close()
