from studio_workflows import check
import sys,tempfile,sqlite3
from pathlib import Path
from playwright.sync_api import expect
def scenario(p,window,request,windows,root):
 p.set_default_timeout(12000)
 p.wait_for_selector('.mailrow')
 p.evaluate('''async()=>{
   state.prefs.reading_pane_enabled=false;
   state.prefs.saved_searches=[{id:101,name:"Eins",filters:{}}];
   localStorage.setItem("work19:"+state.root+":home24","[101]");
   await mail()
 }''')
 p.set_viewport_size(dict(width=2200,height=1000))
 p.get_by_text("Rechts daneben anzeigen",exact=True).click()
 area=p.locator('.messages.right26>.area26')
 expect(area).to_be_visible()
 area.locator('summary').click()
 expect(area.locator('details button').first).to_be_visible()
 p.set_viewport_size(dict(width=1180,height=768))
 expect(p.locator('.listhead .area26 details[open]')).to_be_visible()
 print("wide/narrow OK")
 p.evaluate('''()=>{state.prefs.planner_grid={plan133:{zone:'America/New_York',third:'Asia/Tokyo'}}}''')
 print(p.evaluate('''()=>{
 const ruler=document.createElement("div"),head=document.createElement("div"),body=document.createElement("div");
 ruler.innerHTML="<div></div>";head.innerHTML="<div></div>";
 Planning133.zone([new Date(2026,2,20)],ruler,head,body,body,1);
 const first=ruler.textContent;head.firstChild.click();
 if(first===ruler.textContent||!first.includes("⁻¹"))throw Error("zone "+first+" "+ruler.textContent);
 return [first,ruler.textContent]
 }'''))
 p.evaluate("navigate('tasks')")
 p.get_by_text("Heute einplanen",exact=True).first.click()
 expect(p.get_by_text("Aus Tagesplan nehmen",exact=True).first).to_be_visible()
 print("day OK")
 p.evaluate("navigate('contacts')")
 expect(p.get_by_text("Doppelte Kontakte",exact=True).first).to_be_visible()
 p.get_by_text('Vorschläge verwalten',exact=True).first.click()
 p.keyboard.press("Escape")
 print("contacts OK")
 p.evaluate("navigate('events')")
 p.evaluate("Forms.item('events',0,{start:'2027-01-18T19:00',end:'2027-01-18T21:00'})")
 d=p.locator('#dialog')
 d.locator('#i-title').fill('Reise26')
 d.get_by_role('button',name='Weitere Optionen').click()
 p.evaluate('''()=>{
    document.querySelectorAll('#dialog details').forEach(x=>x.open=true);
    const all=document.getElementById("i-all_day");if(all?.checked)all.click()
 }''')
 print(d.inner_text()[-450:])
 d.locator('#time-travel_before').fill('25')
 d.locator('#time-preparation').fill('10')
 d.get_by_text('Ans Losfahren',exact=False).click()
 d.locator('.submit').click()
 expect(d).not_to_be_visible()
 row=request('eventById',{'id':sqlite3.connect(root/'mail.sqlite3').execute("SELECT id FROM events WHERE title='Reise26'").fetchone()[0]})['value']
 print(row.get('second_minutes'),row.get('travel_before'),row.get('preparation'))
 assert row['second_minutes']==35
 print('travel OK')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
