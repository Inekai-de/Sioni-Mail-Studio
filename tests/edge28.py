from studio_workflows import check
import sys,tempfile
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(12000)
 i=request('saveItem',dict(table='events',data=dict(title='Nacht',start='2027-03-15T21:15',end='2027-03-16T01:15',all_day=False)))['value']
 def get():
  return sorted([(x['start'],x['end']) for x in request("organizer",{"table":"events"})['value'] if x['title']=='Nacht'])
 p.evaluate('snap()')
 p.evaluate('i=>Forms.item("events",i)',i)
 p.fill('#i-end','2027-03-15T20:30')
 p.click('#dialog .submit')
 assert p.is_visible('#i-end') and p.input_value('#i-end')=='2027-03-15T20:30'
 assert get()==[('2027-03-15T21:15','2027-03-16T01:15')]
 p.fill('#i-end','2027-03-16T01:15')
 p.check('#i-all_day');p.uncheck('#i-all_day')
 assert p.input_value('#i-start')=='2027-03-15T21:15' and p.input_value('#i-end')=='2027-03-16T01:15'
 p.select_option('#i-recurrence','follow221')
 for d in ['2027-04-04','2027-04-20','2027-04-30']:p.click('.repeat221 [data-date="'+d+'"]')
 p.locator('.repeat221 input[type=time]').nth(1).fill('18:15')
 p.locator('.repeat221 input[type=time]').nth(1).blur()
 p.click('#dialog .submit');p.wait_for_selector('#dialog',state='hidden')
 print(get())
 assert get()[1:]==[('2027-04-04T21:15','2027-04-05T01:15'),('2027-04-20T18:15','2027-04-20T22:15'),('2027-04-30T21:15','2027-05-01T01:15')]
 print('PASS invalid, overnight, individual override, month boundary')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
