from bridge291 import check
from pathlib import Path
import tempfile,sys
def scenario(p,window,request,windows,root):
 p.set_default_timeout(12000)
 p.wait_for_selector('.mailrow')
 p.evaluate('navigate("settings")')
 p.get_by_role('button',name='Updates',exact=True).first.click()
 text='Nach der Prüfung sofort installieren und Sioni beenden'
 option=p.get_by_text(text,exact=True).first
 option.wait_for()
 option.click()
 p.wait_for_function('!document.querySelector("[aria-busy=true]")')
 assert request('appUpdateStatus',{})['value']['install25']
 print('PASS auto install preference stored')
 p.evaluate("""()=>{
 state.prefs.demo_mode=false; window.stack291=[];window.realCall=call;
 window.sim291={auto:true,key:'test',popup:true,test:true,install25:true,download25:false,release:{channel:'stable',version:'9.0',notes:'Beispiel',length:1000}};
 call=async(cmd,args)=>{
  if(!cmd.startsWith('appUpdate'))return realCall(cmd,args);
  stack291.push(cmd);
  if(cmd==='appUpdateDownload'){if(!args.confirmed)throw Error('Missing consent');sim291.downloaded=true}
  if(cmd==='appUpdateInstall'&&(!args.automatic||args.key!=='test'))throw Error('wrong args');
  return structuredClone(sim291)
 };
 DesktopOptions.requestClose=async()=>stack291.push('exit');
 }""")
 p.get_by_role('button',name='Jetzt prüfen',exact=True).first.click()
 p.get_by_role('button',name='Update herunterladen',exact=True).first.click()
 p.wait_for_function("stack291.includes('exit')")
 print(p.evaluate("stack291"))
 assert p.evaluate("stack291.slice(-3)")==['appUpdateDownload','appUpdateInstall','exit']
 print('PASS settings manual download directly triggers automatic install and quit')
with tempfile.TemporaryDirectory() as t:check(sys.argv[1],sys.argv[2],Path(t),scenario,locale='de-DE')
