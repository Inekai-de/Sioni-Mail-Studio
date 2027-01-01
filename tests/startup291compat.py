from pathlib import Path
from playwright.sync_api import sync_playwright
import sys
with sync_playwright() as pw:
 b=pw.chromium.launch(executable_path=sys.argv[1],args=["--no-zygote","--single-process"])
 p=b.new_page()
 p.set_content('<dialog></dialog>')
 p.add_script_tag(content="""const state={root:'A',prefs:{},busy:false},AppLock={locked:false},MailFocus={offline:()=>offline},DesktopOptions={requestClose:()=>steps.push('quit')},tr=x=>x,notify=x=>{},status=()=>{};
 let offline=false,steps=[],reply,fail='',delays=[];
 function call(cmd,args){steps.push(cmd);if(fail===cmd){fail='';throw Error('offline')}if(cmd==='appUpdateDownload'){if(!args.automatic||args.key!=='K')throw Error('key');reply.downloaded=true}if(cmd==='appUpdateInstall'&&(!args.automatic||args.key!=='K'))throw Error('wrong key');return {...reply}}
 """+(Path(__file__).resolve().parents[1]/'ui/comfort28.js').read_text()+(Path(__file__).resolve().parents[1]/'ui/app-updates.js').read_text()+"""
 AppUpdates.retry=(root,cb,delay)=>delays.push(cb);
 async function init(v={},opt={}){
 steps=[];state.root='A';delays=[];offline=!!opt.offline;AppLock.locked=!!opt.locked;state.busy=!!opt.busy;state.prefs.demo_mode=!!opt.demo;
 AppUpdates.checked=false;fail=opt.fail||'';reply={auto:true,key:'K',download25:true,install25:true,release:{version:'9.0'},...v};await AppUpdates.startup();return steps}
 """)
 normal=['appUpdateStatus','appUpdateCheck','appUpdateDownload','appUpdateInstall','quit']
 for k,v,count in [('auto',False,1),('test',True,2),('skipped',True,2),('download25',False,2),('install25',False,3),('error',True,2),('release',None,2)]:
  assert p.evaluate('v=>init(v)',{k:v})==normal[:count],k
 for k in ['offline','locked','busy','demo']:
  a=p.evaluate('v=>init({},v)',{k:True})
  assert a==(normal[:3] if k=='busy' else []),k
  if k!='demo':assert p.evaluate('async()=>{offline=AppLock.locked=state.busy=false;await delays.shift()();return steps}')==(normal[:3]+[normal[0]]+normal[3:] if k=='busy' else normal),k
 assert p.evaluate('async()=>{document.querySelector("dialog").showModal();return init()}')==normal[:3]
 assert p.evaluate('async()=>{document.querySelector("dialog").close();reply.install25=false;await delays.shift()();return steps}')==normal[:3]+[normal[0]]
 assert p.evaluate('async()=>{await init({},{busy:true});state.root="B";state.busy=false;await delays.shift()();return steps}')==normal[:3]
 assert p.evaluate('async()=>{await init({},{fail:"appUpdateCheck"});await delays.shift()();return steps}')==normal[:2]+normal
 assert p.evaluate('async()=>{await init({downloaded:true});await AppUpdates.startup();return steps}')==normal[:2]+normal[3:]
 print('PASS startup, preferences, skip, test, errors, locked, offline, busy, deferred, consent revoked, profile, retry, cached file, no duplicate')
