from bridge291 import check
from pathlib import Path
import tempfile,sys
def scenario(p,window,request,windows,root):
 p.wait_for_selector('.mailrow')
 count=p.evaluate("""async()=>{
 state.prefs.demo_mode=false;state.prefs.sync_enabled=false;const old=call;
 let n=0,steps,data;
 call=async(cmd,args)=>{
  if(!cmd.startsWith('appUpdate'))return old(cmd,args);
  steps.push(cmd);
  if(cmd==='appUpdateDownload')data.downloaded=true;
  if(cmd==='appUpdateInstall'&&(!args.automatic||args.key!=='K'))throw Error('wrong args');
  return structuredClone(data)
 };
 DesktopOptions.requestClose=async()=>steps.push('exit');
 for(let i=0;i<256;i++){
  const [auto,popup,download25,install25,downloaded,test,skipped,preview]=Array.from({length:8},(_,b)=>Boolean(i&(1<<b)));
  steps=[];data={auto,popup,download25,install25,downloaded,test,skipped,key:'K',release:{channel:preview?'test':'stable',version:'9.0',notes:'Test',length:1024}};
  AppUpdates.closeNotice();AppUpdates.checked=false;await AppUpdates.startup();
  const offer=auto&&!skipped,fetch=offer&&!preview&&download25&&!downloaded,install=offer&&!preview&&install25&&(downloaded||fetch);
  const desired=['appUpdateStatus',...(auto?['appUpdateCheck']:[]),...(fetch?['appUpdateDownload']:[]),...(install?['appUpdateInstall','exit']:[])];
  if(JSON.stringify(steps)!==JSON.stringify(desired)||Boolean(document.querySelector('#update291[open]'))!==(offer&&popup&&!install))throw Error(JSON.stringify({i,steps,desired}));
  n++;
 }
 return n
 }""")
 assert count==256
 print('PASS 256 combinations of startup, popup, download, install, cache, test preference, skip, channel')
with tempfile.TemporaryDirectory() as t:check(sys.argv[1],sys.argv[2],Path(t),scenario,locale='de-DE')
