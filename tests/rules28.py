from studio_workflows import check
import sys,tempfile,sqlite3
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(12000)
 ans=p.evaluate("""()=>{
 const hit=(m,any28)=>{state.prefs.row_styles=[{name:"Regel",enabled:true,sender:"Domain",subject:"Termin",color:"#2982ce",any28}];const row=document.createElement("div");Organize.paint(row,m);return !!row.dataset.styleRule}
 const a={sender:"x@domain.de",subject:"Beleg"},b={sender:"x@home.de",subject:"Termin"};
 return [hit(a,false),hit(a,true),hit(b,true),hit(b,false),hit({...a,subject:"Termin"},false)]}""")
 print(ans);assert ans==[False,True,True,False,True]
 p.evaluate("""()=>{state.prefs.saved_searches=['Eins','Zwei','Drei'].map((name,i)=>({name,id:i+1,query:"Schulprojekt",filters:{}}));Work19.groups()}""")
 d=p.locator('#dialog')
 for t in ['Eins','Zwei','Drei','Nur im ersten passenden Bereich zeigen']:d.get_by_text(t,exact=True).click()
 d.get_by_text('Gruppen laden',exact=True).click()
 p.wait_for_function('document.querySelectorAll("#dialog .item21").length===3')
 print(d.locator('summary').all_text_contents())
 assert d.locator('.item21:not([hidden])').count()==1
 print('PASS 3 matching groups, one visible result')
 d.locator('.cancel').click()
 p.evaluate('Comfort28.trace("Prüfung")')
 p.reload();p.wait_for_selector('.mailrow')
 p.evaluate('Comfort28.history()')
 assert 'Prüfung' in d.inner_text()
 print('PASS update log reload')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
