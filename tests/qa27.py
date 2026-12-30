from studio_workflows import check
import sys,tempfile,sqlite3,json
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(18000)
 def api(cmd,**args):
  result=request(cmd,args)
  assert "error" not in result,(cmd,str(result)[:220])
  return result['value']
 def sql(text):return sqlite3.connect(root/"mail.sqlite3").execute(text).fetchall()
 with sqlite3.connect(root/'mail.sqlite3') as db:
  db.execute("INSERT INTO folders(id,account_id,name,kind) VALUES(310,1,'Abc','custom'),(311,1,'Abc/Kind','custom'),(312,2,'Abc','custom'),(313,1,'Bin27','trash'),(314,1,'Sent27','sent')")
  db.executemany("INSERT INTO messages(id,account_id,folder_id,sender,subject,source_key,body_state,date,unread,size,body_text) VALUES(?,?,?,'a@test.de',?,?,'full','2026-10-10',1,765432,'TEXT27')",[(1000+i,2 if i==236 else 1,310+max(0,i-234),'Probe'+str(i),'key27'+str(i)) for i in range(239)])
  db.execute("INSERT OR REPLACE INTO original_message_headers VALUES(1001,?)",(b"Message-ID: <a-b@test.de>\r\nDelivered-To: Alias@test.de\r\n\r\n",))
  for i in range(6):db.execute("INSERT INTO contacts(id,name,email,phone,notes) VALUES(?,?,?,?,?)",(100+i,"Test"+str(i),str(i)+"@test.de","012345678","Notiz"+str(i)))
 def ids(**kw):return set(api("selectionIds",kind="all",search_active=True,**kw))&set(range(1000,1239))
 assert ids(msgid27="<a-b@test.de>")==ids(delivery27="alias@test.de")=={1001}
 def profile(**kw):return ids(search_profile=dict(accounts=[],archives=[],**kw))
 assert len(profile(trees=[310]))==236
 assert profile(folders=[312],sent=[1])=={1236,1238}
 assert profile(folders=[313],trash="yes")=={1237} and not profile(folders=[313],trash="no")
 print("Scope, trash, sent, headers OK")
 results=[]
 for offset in (0,100,200):
  page=api("studio16",op="top",page27=True,id=1,folder=310,offset=offset)
  assert len(page['items'])==min(100,235-offset) and page['more']==(offset<200)
  results.extend([m['id'] for m in page['items']])
 assert len(set(results))==235
 assert len(api("studio16",op="top",page27=True,id=1,folder=310,offset=200,children=True)['items'])==36
 assert [x['days'] for x in api("studio16",op="compare26",folder=310,days27=[30,60,120])]==[30,60,120]
 print("100+100+35, folder and periods OK")
 def merge(op,**kw):return api('contactListTools',merge26=op,**kw)
 merge("ignore",left=100,right=101)
 assert len(merge("preview")["exceptions"])==1
 merge("restore",left=101,right=100)
 for i in [100,102,104]:
  cards={x["id"]:x for x in merge("preview")["people"]}
  merge("apply",left=i,right=i+1,a=cards[i],b=cards[i+1],choose={},both27=True)
  notes=sql('select notes from contacts where id='+str(i))[0][0]
  assert notes=="Notiz"+str(i-100)+"\n\nNotiz"+str(i-99),repr(notes)
 for i in (3,2,1):
  assert merge("preview")["count"]==i
  merge("undo")
 assert len(sql('select id from contacts where id between 100 and 105'))==6
 print("contacts exceptions, notes, 3 x undo OK")
 p.reload();p.wait_for_selector('.mailrow')
 p.locator('[aria-label="Ordneransicht"]').select_option("unread")
 p.wait_for_function('document.querySelector(".mailbox-sections").innerText.includes("Abc")')
 p.locator('[aria-label="Ordneransicht"]').select_option("all")
 p.evaluate("Forms.search()")
 p.locator('#s-scope').select_option("profile")
 p.locator('#search-profile').wait_for()
 print("profile UI",p.locator('#search-profile').inner_text()[:100])
 p.keyboard.press('Escape')
 p.evaluate("Forms.mailboxStats(1)")
 d=p.locator('#dialog')
 d.locator('th button').nth(2).click()
 d.locator('[aria-label="Größte Mails hier"]').first.click()
 d.get_by_text("Weitere 100",exact=True).click()
 p.wait_for_function('document.querySelector(".entries16").children.length===200')
 d.get_by_text("Zurück zur Speicherübersicht").click()
 d.locator('th[aria-sort]').first.wait_for()
 p.keyboard.press('Escape')
 print("storage actions OK")
 p.evaluate('Forms.item("tasks",0,{title:"Test",due:"2032-01-31"})')
 d.locator('#i-repeat').select_option("custom27")
 d.locator('[data-interval27] select').first.select_option('months')
 print(d.locator('[data-interval27]').inner_text())
 d.locator('.submit').click()
 p.wait_for_function('!document.querySelector("#dialog").open')
 assert sql("select repeat from task_details where repeat='months:2:due'")
 print("task editor OK")
 p.evaluate("async()=>{state.prefs.month_kw27=true;state.prefs.week_start27=0;await Forms.section('events')}")
 p.locator('.calendar button.weekday').first.wait_for()
 assert p.locator('.calendar .weekday').nth(1).inner_text().lower().startswith('so')
 p.locator('.calendar button.weekday').first.click()
 p.locator('.schedule-day').first.wait_for()
 print("week OK")
 print("PASS 27")
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
