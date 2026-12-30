from studio_workflows import check
import sys,tempfile,sqlite3
from pathlib import Path
from playwright.sync_api import expect
def scenario(p,window,request,windows,root):
 p.set_default_timeout(30000)
 def api(cmd,**args):
  r=request(cmd,args)
  assert 'error' not in r,r
  return r['value']
 def merge(op,**kw):return api("contactListTools",merge26=op,**kw)
 def sql(q):
  with sqlite3.connect(root/"mail.sqlite3") as db:return db.execute(q).fetchall()
 sql("INSERT INTO contacts(id,name,email,phone,notes,photo_key) VALUES(777,'ChrisA','a27@example.org','0123123','Gleich',''),(778,'ChrisB','b27@example.org','0123123','Gleich','fotoB')")
 cards={x["id"]:x for x in merge("preview")["people"]}
 merge("apply",left=777,right=778,a=cards[777],b=cards[778],choose={},photo27='right',both27=True)
 assert sql('SELECT notes,photo_key FROM contacts WHERE id=777')==[('Gleich','fotoB')]
 sql("UPDATE contacts SET notes='Modifiziert' WHERE id=777")
 assert "error" in request("contactListTools",{"merge26":"undo"})
 assert sql('SELECT notes FROM contacts WHERE id=777')==[('Modifiziert',)]
 merge('clear');assert merge("preview")['count']==0
 print("Photo selection, duplicate note and conflict OK")
 sql("INSERT INTO messages(id,folder_id,account_id,sender,message_id,body_state,subject,source_key,body_text,date) VALUES(8700,10,1,'test@example.org','<probe@local>','full','Test','msg27','Vorher NUR_AUSWAHL Nachher','2030-01-01')")
 assert 8700 in api("selectionIds",kind="all",msgid27="probe@local")
 for k,v in [('week_start27',0),('month_kw27',True)]:api("setting",key=k,value=v)
 p.reload();p.wait_for_selector(".mailrow")
 assert p.evaluate("state.prefs.week_start27===0 && state.prefs.month_kw27===true")
 p.locator('[aria-label="Ordneransicht"]').select_option("recent")
 p.locator(".mailbox-sections button").first.wait_for()
 print("Recent",p.locator(".mailbox-sections").inner_text()[:100])
 p.locator('.mailrow[data-mid="8700"]').dblclick()
 r=window("reader",{'id':8700})
 r.set_default_timeout(30000)
 r.locator(".mailtext").wait_for()
 r.evaluate("""()=>{const t=document.querySelector('.mailtext').firstChild;const s=window.getSelection();s.setBaseAndExtent(t,7,t,18);t.parentElement.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true}))}""")
 r.get_by_text("Auswahl drucken …",exact=True).click()
 r.wait_for_function('!document.querySelector("#dialog").open')
 assert windows[-1]['seed'].get('selection27')=='NUR_AUSWAHL',windows[-1]
 preview=window("print",windows[-1]["seed"]);preview.set_default_timeout(30000)
 preview.wait_for_function("document.querySelector('.print-frame')?.contentDocument.body.innerText.includes('NUR_AUSWAHL')")
 text=preview.evaluate("document.querySelector('.print-frame').contentDocument.body.innerText")
 assert "Nachher" not in text and "Vorher" not in text,text
 print("Selection print OK")
 print("PASS DETAILS27")
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
