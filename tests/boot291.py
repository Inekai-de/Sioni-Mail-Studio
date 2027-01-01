from bootbridge291 import check
from pathlib import Path
import tempfile,sys
def scenario(p,window,request,windows,root):
 d=p.locator('#update291')
 p.wait_for_timeout(5500)
 print(p.evaluate('[state.prefs.demo_mode,AppUpdates.checked,Array.from(document.querySelectorAll("dialog[open]")).map(d=>d.innerText.slice(0,100))]'))
 print(str(request('appUpdateStatus',{}))[:550])
 d.wait_for(timeout=9000)
 assert "9.0" in d.inner_text()
 d.get_by_text('Später',exact=True).click()
 print('PASS startup popup')
 for auto,popup in [(False,True),(True,False),(True,True)]:
  request('appUpdateOptions',{'auto':auto,'popup':popup})
  p.reload();p.wait_for_timeout(5400)
  assert d.is_visible()==(auto and popup)
  print('PASS',auto,popup)
with tempfile.TemporaryDirectory() as t:check(sys.argv[1],sys.argv[2],Path(t),scenario,locale='de-DE')
