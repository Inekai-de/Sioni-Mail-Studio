"""Measure the user-facing storage query, including the JSON bridge and cold first page."""
from pathlib import Path
import tempfile,sys,sqlite3,statistics,time
from studio_workflows import check
def run(p,window,request,windows,root):
 p.wait_for_selector(".mailrow",timeout=30000)
 with sqlite3.connect(root/"mail.sqlite3") as db:
  db.execute("INSERT INTO folders(id,account_id,name) VALUES(808,1,'Performance')")
  db.executemany("INSERT INTO messages(id,account_id,folder_id,sender,subject,source_key,date,size) VALUES(?,1,808,'a@example.test','Messung',?,'2026-03-05',?)",((10000+n,str(n)+'-27',n%1000) for n in range(56000)))
 for offset in [0,100,55900]:
  timings=[]
  for iteration in range(5):
   t=time.perf_counter()
   response=request("studio16",dict(op="top",page27=True,id=1,folder=808,offset=offset))
   timings.append(round(1000*(time.perf_counter()-t),2))
   items=response["value"]["items"]
   assert len(items)==100 and response['value']['more']==(offset<55900)
   assert [m["id"] for m in items]==[x[0] for x in db.execute("SELECT id FROM messages WHERE folder_id=808 ORDER BY size DESC,id LIMIT 100 OFFSET ?",[offset])]
  print("Offset",offset,"ms",timings,"median",statistics.median(timings))
 print("PASS 56000")
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),run)
