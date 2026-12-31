"""Keyboard regression. Requires Chromium with German locale resources and LANG=de_DE.UTF-8 LANGUAGE=de_DE TZ=Europe/Berlin."""
from studio_workflows import check
import sys,tempfile
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(12000)
 i=request('saveItem',dict(table='events',data=dict(title='Stammtisch',start='2027-03-15',end='2027-03-16',all_day=True)))['value']
 p.evaluate('i=>Forms.item("events",i)',i)
 p.uncheck('#i-all_day')
 p.evaluate('''()=>{window.events=[];for(const f of [document.querySelector("#i-start"),document.querySelector("#i-end")])for(const event of ["input","change","blur"])f.addEventListener(event,e=>events.push([event,f.id,f.value]))}''')
 print(p.evaluate('navigator.language'))
 for field,clock in [('start','1900'),('end','2300')]:
  loc=p.locator('#i-'+field)
  loc.focus()
  for k in ['ArrowRight']*3+list(clock)+['Tab']:p.keyboard.press(k)
  print(field,loc.input_value(),p.evaluate("events.splice(0)"))
 print(p.input_value('#i-start'),p.input_value('#i-end'))
 assert p.input_value('#i-start')=='2027-03-15T19:00' and p.input_value('#i-end')=='2027-03-15T23:00'
 p.click('#dialog .submit');p.wait_for_selector('#dialog',state='hidden')
 saved=request('eventById',dict(id=i))['value']
 assert saved['start']=='2027-03-15T19:00' and saved['end']=='2027-03-15T23:00'
 print('PASS keyboard entry')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario,locale='de-DE')
