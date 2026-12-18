"""Sync progress/features.csv status/evidence from the canonical acceptance matrix."""
import csv
import re
from pathlib import Path

ROOT = Path(r"D:\shengji-win")
matrix = (ROOT / "progress" / "ACCEPTANCE-MATRIX.md").read_text(encoding="utf-8")
rows = {}
for line in matrix.splitlines():
    if not line.startswith("| "):
        continue
    cells = [c.strip() for c in line.strip().strip("|").split("|")]
    if len(cells) >= 6 and re.match(r"^[A-Z]{2,5}-\d{2}$", cells[0]):
        rows[cells[0]] = (cells[4], cells[5])

csv_path = ROOT / "progress" / "features.csv"
with csv_path.open("r", encoding="utf-8-sig", newline="") as f:
    reader = csv.DictReader(f)
    fields = reader.fieldnames
    data = list(reader)

updated = 0
for row in data:
    fid = row["id"]
    if fid in rows:
        status, evidence = rows[fid]
        row["状态"] = status
        row["证据"] = evidence
        updated += 1
    else:
        print("missing in matrix:", fid)

with csv_path.open("w", encoding="utf-8-sig", newline="") as f:
    writer = csv.DictWriter(f, fieldnames=fields)
    writer.writeheader()
    writer.writerows(data)

print(f"features.csv synced: {updated}/{len(data)} rows; matrix rows: {len(rows)}")
