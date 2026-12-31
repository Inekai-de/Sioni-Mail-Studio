from studio_workflows import check
import sys,tempfile,sqlite3
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(12000)
 def run(c,**k):
  r=request(c,k);assert 'error' not in r,r;return r.get('value')
 mid=run('saveItem',table='tasks',data=dict(title='Monatsanfang',due='2027-07-01',repeat='monthly',priority=1))
 dates=run('comfort28',op='future',id=mid,shift=1,save=True)
 print(dates)
 assert dates[:2]==['2027-08-02','2027-09-01']
 run('saveItem',table='tasks',data=dict(id=mid,done=True))
 tasks=run('organizer',table='tasks')
 follow=next(t for t in tasks if t['title']=='Monatsanfang' and not t['done'])
 assert follow['due']==dates[0]
 assert run('comfort28',op='future',id=follow['id'],shift=1)[0]==dates[1]
 print('Monthly day OK')
 def event(h):
  run('saveItem',table='events',data=dict(title='Besprechung',start=f'2027-03-19T{h:02d}:00',end=f'2027-03-19T{h:02d}:30',all_day=False))
 for h in [13,14,15]:event(h)
 p.evaluate('snap()')
 p.evaluate('Availability.open("2027-03-19",null,v=>window.testTimes=v)')
 d=p.locator('#dialog')
 slots=d.locator('.free-slots button')
 slots.first.wait_for()
 sel=d.locator('.availability-matches select')
 print(sel.input_value())
 limit=d.locator("select").filter(has=p.locator('option',has_text='Kein Limit'))
 limit.select_option(index=1)
 p.wait_for_function('!document.querySelector(\'.availability-matches option[value="2027-03-19"]\')')
 sel.wait_for()
 assert sel.input_value()!='2027-03-19'
 print('daily limit OK')
 limit.select_option(index=0);sel.select_option(value='2027-03-19')
 print(slots.first.inner_text())
 slots.first.click();slots.nth(2).click();d.locator('.submit').click()
 p.wait_for_function('!!window.testTimes')
 event(9)
 r=p.evaluate('async()=>{try{await Availability.recheck28();return ""}catch(e){return e.message}}')
 print(r);assert 'belegt' in r
 print('conflict recheck OK')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
