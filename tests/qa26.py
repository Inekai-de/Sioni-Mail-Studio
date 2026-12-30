from studio_workflows import check
import sys,tempfile,sqlite3,json
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(18000)
 def api(cmd,**args):
  result=request(cmd,args)
  assert "error" not in result,(cmd,str(result)[:220])
  return result['value']
 def sql(text):return sqlite3.connect(root/'mail.sqlite3').execute(text).fetchall()
 with sqlite3.connect(root/'mail.sqlite3') as db:
  db.execute("UPDATE messages SET date=datetime('now','-6 day')")
  db.execute("INSERT OR REPLACE INTO prefs19 VALUES(1,?)",(json.dumps({'aliases':['alias@test.de']}),))
  db.executemany("""INSERT INTO messages(id,account_id,folder_id,sender,subject,source_key,body_state,date,unread,recipient,cc,body_text)
  VALUES(?,1,10,'other@test.de',?,?,'full',datetime('now','start of day',?, '+12 hours',?),?,?,?,'TEXT26')""",
  [(100+i,str(i),'key'+str(i),'0 days' if i<=5 else '-1 days',f'-{i} minutes',i%2,'alias@test.de' if i==1 else 'a@test.de,alias@test.de' if i==2 else 'b@test.de','alias@test.de' if i==3 else '') for i in range(1,151)])
  db.execute("INSERT INTO contacts(name,email,phone,contact_details) VALUES('Anna','a@test.de','01234444',?)",(json.dumps({'home_email':'a@test.de','other_emails':['other@test.de']}),))
  db.execute("INSERT INTO contacts(name,email,phone) VALUES('Berta','b@test.de','01234444')")
 def ids(**kw): return set(api("selectionIds",kind='inbox',**kw))&set(range(101,251))
 print("address",ids(address26='to'),ids(address26='only'),ids(address26='cc'))
 assert ids(address26='to')=={101,102} and ids(address26='only')=={101} and ids(address26='cc')=={103}
 print('contacts',len(ids(contacts26=True)))
 assert len(ids(contacts26=True))==150
 assert len(ids(pick26='read'))==len(ids(pick26='unread'))==75 and not ids(pick26='marked')
 print('groups',[(x['label139'],x['total']) for x in api('listPeriods',kind='inbox',group139='read26')])
 def merge(op,**kw):return api('contactListTools',merge26=op,**kw)
 a,b=sorted([x for x in merge('preview')['people'] if x['name'] in ['Anna','Berta']],key=lambda x:x['name'])
 merge('apply',left=a['id'],right=b['id'],a=a,b=b,choose={'name':True})
 c=next(x for x in merge('preview')['people'] if x['id']==a['id'])
 print('merge',c['name'],c['other_emails'])
 assert c['name']=='Berta' and 'b@test.de' in c['other_emails'] and 'other@test.de' in c['other_emails']
 merge('undo')
 assert a in merge('preview')['people'] and b in merge('preview')['people']
 print(api('pdfIndexNext',status26=True))
 print(api('studio16',op='compare26',folder=10))
 p.reload();p.locator('.mailrow[data-mid="101"]').wait_for()
 p.locator('.select-mode').click()
 box=p.locator('.period-choice26:visible').first
 box.click();p.wait_for_function('state.checked.size===5');box.click();p.wait_for_function('state.checked.size===0')
 p.locator('.selection26').select_option('unread');p.wait_for_function('state.checked.size>=75')
 print('group selection',p.evaluate('state.checked.size'))
 assert p.evaluate('''() => {
   let p={total:5,optional:[]},o={people:['A','B','C','D']};
   if(MailPolls.consensus26(p,o))return false;
   p.optional=['X'];return MailPolls.consensus26(p,o)
 }''')
 p.evaluate('MailTools.bundle26(101,"thread")');p.locator('#dialog[open]').wait_for()
 print(p.locator('#dialog').inner_text()[:100]);p.keyboard.press("Escape")
 editor=window('compose',{'type':'reply','id':101});editor.get_by_text('Senden und archivieren',exact=True).first.wait_for()
 print('reply ok')
 print('PASS 26')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
