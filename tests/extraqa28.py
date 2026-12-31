from studio_workflows import check
import sys,tempfile,os
from pathlib import Path
def scenario(p,window,request,windows,root):
 p.set_default_timeout(20000)
 p.on('pageerror',lambda e: print('error',e))
 p.on('console',lambda e:print(e.text[:140]) if e.type=='error' else None)
 p.evaluate('ComposeTools.businessCard(()=>{},v=>window.testCard=v)')
 d=p.locator('#dialog')
 d.locator("select").last.select_option(index=1)
 d.locator('.submit').click()
 card=p.evaluate('window.testCard.vcard28')
 assert card.startswith('BEGIN:VCARD') and 'PHOTO' not in card and 'TYPE=HOME' not in card and 'NOTE:' not in card
 print('VCF OK')
 p.evaluate('Work19.groups()')
 d.wait_for();print('groups OK');d.locator('.cancel').click()
 p.evaluate('Comfort28.board()')
 f=d.locator('select').first;f.select_option('1')
 p.wait_for_function('document.querySelector("#dialog select")?.value==="1"')
 print('board status OK');d.locator('.cancel').click()
 p.evaluate('Availability.open("2027-03-19",null,v=>window.testTimes=v)')
 slots=d.locator('.free-slots button')
 slots.first.wait_for();print('slots',slots.count())
 slots.first.click();slots.nth(2).click();d.locator('.submit').click()
 p.wait_for_function('!!window.testTimes');assert p.evaluate('testTimes').count('•')==2
 p.evaluate('Availability.recheck28()')
 print('availability OK')
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
