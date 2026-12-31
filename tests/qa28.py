from studio_workflows import check
import sys,tempfile,os
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(18000)
 p.on('pageerror',lambda e: print('error',e))
 p.on('console',lambda e: print(e.text[:180]) if e.type=='error' else None)
 p.evaluate('''()=>{const old=call; call=async(c,a)=>{try{return await old(c,a)}catch(e){console.error(c+e);throw e}}}''')
 i=request('saveItem',dict(table='events',data=dict(title='Stammtisch',start='2027-03-15',end='2027-03-16',all_day=True,location='Gasthaus')))['value']
 def get():return request('eventById',dict(id=i))['value']
 def edit():
  p.evaluate('i=>Forms.item("events",i)',i)
  p.wait_for_selector('#i-start')
 def save():
  p.click('#dialog .submit');p.wait_for_timeout(500)
  print('dialog',p.evaluate('[document.querySelector("#dialog").open,document.querySelector("#toast")?.innerText]'))
  print({k:v for k,v in get().items() if k in ['all_day','start','end']})
  p.wait_for_selector('#dialog',state='hidden')
 edit()
 p.uncheck('#i-all_day')
 p.fill('#i-start','2027-03-15T19:00')
 p.fill('#i-end','2027-03-15T23:00')
 save()
 edit()
 print(p.input_value('#i-start'),p.input_value('#i-end'),p.is_checked('#i-all_day'))
 assert p.input_value('#i-start').endswith('19:00') and p.input_value('#i-end').endswith('23:00')
 p.select_option('#i-recurrence','follow221')
 print(p.locator('.repeat221 [data-date]').first.get_attribute('data-date'))
 p.click('.repeat221 [data-date="2027-04-19"]')
 save()
 def appointments():
  return [x for x in request("organizer",{"table":"events"})['value'] if x['title']=='Stammtisch']
 print([(x['start'],x['end']) for x in appointments()])
 i=next(x['id'] for x in appointments() if x['start']=='2027-04-19T19:00')
 p.evaluate("snap()")
 edit();p.select_option('#i-recurrence','follow221')
 for d in ['2027-05-10','2027-05-26']:p.click('.repeat221 [data-date="'+d+'"]')
 save()
 assert len(appointments())==4 and all(x['start'].endswith('T19:00') and x['end'].endswith('T23:00') and not x['all_day'] for x in appointments())
 i=request('saveItem',dict(table='events',data=dict(title='Stammtisch',start='2027-02-15',end='2027-02-16',all_day=True)))['value']
 p.evaluate("snap()")
 edit();p.select_option('#i-recurrence','follow221')
 p.click('.repeat221 [data-date="2027-03-08"]')
 p.uncheck('#i-all_day');p.fill('#i-start','2027-02-15T19:00');p.fill('#i-end','2027-02-15T23:00')
 p.locator('#i-end').blur()
 assert p.input_value('.repeat221 input[type=time]')=='19:00'
 save()
 assert get()['all_day'] and any(x['start']=='2027-03-08T19:00' and x['end']=='2027-03-08T23:00' for x in appointments())
 p.evaluate('Planner.openDay("2027-03-15")')
 p.get_by_role('button',name='Monat',exact=True).first.click()
 c=p.locator('.calday[data-date="2027-03-15"]').first
 c.locator('.month-event').dblclick()
 assert p.input_value('#i-title')=='Stammtisch' and p.input_value('#i-start').endswith('19:00')
 p.click('#dialog .cancel')
 c.dblclick(position={'x':10,'y':10})
 assert p.input_value('#i-title')=='Stammtisch'
 p.click('#dialog .cancel')
 p.locator('.calday[data-date="2027-03-16"]').first.dblclick()
 assert p.input_value('#i-title')==''
 p.click('#dialog .cancel')
 print('calendar OK')
 for action in ['board()','notices()','alerts({id:1,subject:"Demo"})','plans()','history()','holidays()']:
  print(action)
  p.evaluate('Comfort28.'+action)
  p.wait_for_selector('#dialog[open]')
  p.click('#dialog .cancel')
 print('dialogs OK')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
