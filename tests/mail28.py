from studio_workflows import check
import sys,tempfile,sqlite3
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(12000)
 def api(op,**args):
  r=request("comfort28",dict(op=op,**args));assert 'error' not in r,r;return r.get('value')
 db=sqlite3.connect(root/'mail.sqlite3')
 def add(n):
  mid=10000+n
  sender="test@example.test"
  subject="Recall" if n==1 else "Example"
  target="wrong@example.test" if n%2 else sender
  db.execute("INSERT INTO messages(id,account_id,folder_id,sender,message_id,subject,source_key,unread,created) VALUES(?,1,10,?,?,?,?,?,datetime('now'))",(mid,sender,f'<{n}@example.test>',subject,str(mid),n%2))
  db.execute("INSERT INTO original_message_headers VALUES(?,?)",(mid,f'From: {sender}\r\nMessage-ID: <{n}@example.test>\r\nDisposition-Notification-To: {target}\r\nList-ID: <list{n%2}.example.test>\r\n\r\n'.encode()))
 with db:
  for n in range(20):add(n)
  db.execute("INSERT INTO reply_links VALUES(10001,1,'<0@example.test>')")
 api('scan',after=0)
 rows=api('notices');assert len(rows)==20 and len([m for m in rows if m['info']['blocked']])==10
 p.evaluate('MailReceipts.arrivals(Array.from({length:20},()=>({})))')
 p.wait_for_function('document.querySelector("#toast").innerText.includes("20 Leseanfragen")')
 p.click('#toast button')
 for i in [1,2]:
  p.select_option('#dialog select',index=i)
  assert len(p.locator('#dialog button').filter(has_text='test@example.test').all())==10
 assert db.execute('select count(*) from scheduled_mail').fetchone()==(0,)
 assert db.execute('select sum(unread) from messages where id>=10000').fetchone()==(10,)
 print('20 notices, 10 blocked, no read changes, no queued mail')
 assert api('reports',id=10000)[0]['linked']
 assert not api('reports',id=10002)[0]['linked']
 print('recall links OK')
 print(api('news',id=10000,days=0))
 with db:add(20);add(21)
 v=api('news',id=10000);print(v);assert v['value']['amount']==1
 print('list identity OK')
 db.close()
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
