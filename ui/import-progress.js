"use strict";
const ImportProgress=(()=>{
  const native=Boolean(window.SIONI?.nativeImportProgress);
  let job=null, sequence=0, report=null, requested=false, showingReport=false, pendingAccount=null;
  let latest=null, elements=null;
  const fileName=value=>String(value||"").split(/[\\/]/).filter(Boolean).pop()||"";
  const count=(v)=>Math.max(0,Number(v)||0);
  const clock=ms=>{
    const sec=Math.floor(Math.max(0,ms)/1000);
    return sec>=3600 ? Math.floor(sec/3600)+":"+String(Math.floor(sec/60)%60).padStart(2,"0")+":"+String(sec%60).padStart(2,"0") :
      Math.floor(sec/60)+":"+String(sec%60).padStart(2,"0");
  };
  function publish(){if(native && job)call("importProgressPublish",job).catch(showError);}
  function open(){return call("window",{mode:"import-progress"}).catch(showError);}
  const isProfile=kind=>kind==="backupInfo" || kind==="restore";
  function position(v){
    if(v.bytesTotal>0 && Number.isFinite(v.bytesCurrent))return v.total*Math.min(1,Math.max(0,v.bytesCurrent/v.bytesTotal));
    const part=v.fileTotal>0 && ["files","entries"].includes(v.unit)?Math.min(0.999,Math.max(0,v.fileCurrent/v.fileTotal)):0;
    return Math.min(v.total,count(v.current)+part);
  }
  function bytes(value){
    const unit=value>=1073741824?1073741824:value>=1048576?1048576:value>=1024?1024:1;
    return I18n.number(Math.round(value/unit*10)/10)+" "+(unit===1073741824?"GiB":unit===1048576?"MiB":unit===1024?"KiB":"B");
  }
  function start(args,kind="mail"){
    pendingAccount=null;report=null;requested=false;
    const now=Date.now();
    job={job:++sequence,kind,active:true,phase:"prepare",label:kind==="backupInfo"?"Sicherung prüfen":kind==="restore"?"Sicherung importieren":kind==="pst-export"?"Postfachkopien erstellen":"Datenübernahme",started:now,stepStarted:now,changed:now,
      sourceName:fileName(args.path),current:isProfile(kind)?null:0,total:null,sourceIndex:0,sourceCount:0};
    publish();if(native)open();
    return job.job;
  }
  function begin(cmd,args){
    if(cmd==="account" && args.initialImport){pendingAccount=args.initialImport;return;}
    if(cmd==="exportMailboxes" && args.perMailbox)start(args,"pst-export");
    else if(isProfile(cmd))start(args,cmd);
    else if(cmd==="import" || cmd==="copyPopArchive")start(args);
  }
  function progress(p){
    if(native && !p.importOperation)return;
    if(p.accountSaved && pendingAccount){
      start(pendingAccount);
      window.dispatchEvent(new Event("sioni-account-import-saved"));
    }
    if(!job?.active || p.activity && p.activity!=="import" || p.desktopMail || p.importUploadAccount)return;
    const now=Date.now(),phase=p.phase || "transfer";
    const stepChanged=phase!==job.phase || Boolean(p.sourceIndex&&p.sourceIndex!==job.sourceIndex);
    const current=Number.isFinite(p.current)?p.current:Number.isFinite(p.importedCount)?p.importedCount:null;
    Object.assign(job,{
      phase,entry:p.entry||"",unit:p.unit,bytesCurrent:p.bytesCurrent,bytesTotal:p.bytesTotal,fileCurrent:p.fileCurrent,fileTotal:p.fileTotal,label:p.label||"Datenübernahme",folder:p.folder||p.importFolder||"",importFolder:p.importFolder,importedCount:p.importedCount,literalLabel:p.literalLabel,current,total:p.total??null,folders:p.folders||0,
      changed:now,stepStarted:stepChanged?now:job.stepStarted,sourceName:p.sourceName||job.sourceName,
      sourceIndex:p.sourceIndex||job.sourceIndex,sourceCount:p.sourceCount||job.sourceCount
    });
    if(Number.isFinite(p.added))Object.assign(job,{added:p.added,duplicates:p.duplicates||0,replaced:p.replaced||0,blocked:p.blocked||0,readErrors:p.readErrors||0});
    if(Number.isFinite(p.stored))job.stored=p.stored;
    publish();
  }
  function finish(cmd,value,error){
    if(cmd==="exportMailboxes" && job?.active && job.kind==="pst-export"){
      const fail=error?.message||"";
      Object.assign(job,{active:false,finished:Date.now(),changed:Date.now(),error:fail,cancelled:!!value?.cancelled,
        files:value?.files?.length||0,messages:value?.count||0,issues:value?.issues?.length||0,
        label:fail?"Export fehlgeschlagen":value?.issues?.length?"Postfachkopien mit Hinweisen":value?.cancelled?"Export angehalten":"Postfachkopien gespeichert"});
      publish();return;
    }
    if(isProfile(cmd)){
      if(job?.active && job.kind===cmd){
        const fail=error?.message||"", cancelled=fail===tr("Abgebrochen.");
        Object.assign(job,{active:false,finished:Date.now(),changed:Date.now(),error:fail,cancelled,
          messages:value?.messages,folders:value?.folders,
          label:fail?(cancelled?"Import angehalten":cmd==="backupInfo"?"Sicherungsprüfung fehlgeschlagen":"Import nicht abgeschlossen"):
            cmd==="backupInfo"?"Sicherung geprüft":"Import vorbereitet"});
        publish();
      }
      return;
    }
    if(cmd==="account")pendingAccount=null;
    if(!job?.active || !["account","import","copyPopArchive"].includes(cmd))return;
    const details=value?.initialImportResult??value??{},fail=error?.message||value?.initialImportError||"";
    Object.assign(job,{active:false,changed:Date.now(),finished:Date.now(),cancelled:!!details.cancelled,issues:count(details.issueCount),
      blocked:count(details.blocked),readErrors:count(details.readErrors),added:count(details.count),duplicates:count(details.duplicates),replaced:count(details.replaced),error:fail,
      label:fail?"Import nicht abgeschlossen":importResultTitle(details)});
    publish();
  }
  function deliver(fn){
    if(!native || !job || job.active || showingReport){return fn();}
    report=fn;publish();status();
    if(requested)return showReport();
  }
  function showReport(){
    if(!report){requested=true;return;}
    if($("#dialog")?.open) {
      requested=true;
      $("#dialog").addEventListener("close",()=>setTimeout(()=>{if(requested)showReport();},0),{once:true});
      return;
    }
    requested=false;showingReport=true;
    try{return report();}finally{showingReport=false;}
  }
  window.sioniImportAction=({job:id,action})=>{
    if(!job || id!==job.job)return;
    if(action==="report" && !job.active){if(job.kind==="pst-export" && job.error)return showError(Error(job.error));if(job.kind==="restore"&&!job.error)openRestored();else showReport();return;}
    if(action==="cancel" && job.active && state.busy && !job.stopping){
      job.stopping=true;publish();call("cancel").catch(e=>{job.stopping=false;publish();showError(e);});
    }
  };
  function restartFailed(){
    if(job?.kind==="restore" && job.opening){job.opening=false;job.changed=Date.now();publish();status();}
  }
  async function openRestored(){
    if(job?.kind!=="restore" || job.active || job.error || job.opening)return;
    job.opening=true;job.changed=Date.now();publish();status();
    try {
      await InlineReply.flushAll();
      await call("close",{restartRestore:true});
    } catch(error){restartFailed();showError(error);}
  }
  function statusButton(){
    if(!native || !job)return null;
    if(job.kind==="pst-export")return button(tr(job.active?"Exportfortschritt":"Exportergebnis"),job.active?"clock":"tray_out",job.active?open:job.error?()=>showError(Error(job.error)):showReport,"status-import");
    const profile=isProfile(job.kind);
    const result=profile && !job.active;
    const success=result && job.kind==="restore" && !job.error;
    const label=success?(job.opening?"Importierte Mails werden geöffnet …":"Importierte Mails öffnen"):result?(job.error?job.label:"Übersicht anzeigen"):job.active?"Importfortschritt":"Importergebnis";
    return button(tr(label),job.active?"clock":"tray_in",success?openRestored:result?showReport:open,"status-import");
  }
  function mount(){
    const host=document.createElement("main");host.className="import-progress-window";
    function line(tag,cls){const el=document.createElement(tag);el.className=cls;host.append(el);return el;}
    const name=line("div","import-source-name"),stage=line("h2","import-stage"),folder=line("div","import-current-folder");
    const bar=line("progress","import-bar"),counts=line("div","import-counts"),time=line("small","import-time");
    const note=line("p","import-note"),actions=line("footer","import-actions");
    const hide=button(tr("Im Hintergrund"),"",()=>call("close"));
    const action=button(tr("Abbrechen"),"",()=>{if(latest)call("importProgressAction",{job:latest.job,action:latest.active?"cancel":"report"}).catch(showError);});
    actions.append(hide,action);bar.setAttribute("aria-label",tr("Importfortschritt"));stage.setAttribute("aria-live","polite");
    elements={name,stage,folder,bar,counts,time,note,actions,hide,action};
    $("#app").replaceChildren(host);
    render(window.SIONI.seed);
    // Replay native snapshot after the WebView has finished loading.
    call("importProgressState").then(v=>{if(v && (!latest || v.job>latest.job || v.job===latest.job && v.changed>=latest.changed))render(v);}).catch(showError);
    setInterval(timing,1000);
  }
  function timing(){
    if(!latest || !elements)return;
    const v=latest;
    elements.time.textContent=tr("Laufzeit {time}",{time:clock((v.finished||Date.now())-v.started)});
    if(!v.active)return;
    const idle=Date.now()-v.changed;
    if(idle>=60000 && ["outlook-open","outlook-read","outlook-scan","outlook-stream","pst-plan","pst-write","pst-verify"].includes(v.phase)){
      elements.note.textContent=tr("Seit einer Minute keine neue Rückmeldung. Prüfe mit Alt + Tab, ob Outlook auf eine Antwort wartet.");
    } else if(idle<15000 && v.changed-v.stepStarted>=10000){
      const mixedFiles=["files","entries"].includes(v.unit);
      const current=v.bytesTotal>0?v.bytesCurrent:mixedFiles?0:v.current;
      const total=v.bytesTotal>0?v.bytesTotal:v.total;
      if(!(current>0 && total>current))return;
      const left=(v.changed-v.stepStarted)*(total-current)/current;
      if(left<86400000)elements.time.textContent+=" · "+tr("Restzeit für diesen Schritt etwa {time}",{time:clock(left)});
    }
  }
  function render(v){
    if(!v?.job)return;
    latest=v;
    if(!elements)return;
    const e=elements,num=I18n.number;
    e.bar.setAttribute("aria-label",tr(v.kind==="pst-export"?"Exportfortschritt":"Importfortschritt"));
    e.name.textContent=(v.sourceCount>1?tr(v.kind==="pst-export"?"Postfach {current} von {total}":"Quelle {current} von {total}",{current:num(v.sourceIndex),total:num(v.sourceCount)})+" · ":"")+(v.sourceName||tr("Datenübernahme"));
    e.stage.textContent=v.opening ? tr("Importierte Mails werden geöffnet …") : v.stopping && v.active ? tr(v.kind==="pst-export"?"Export wird angehalten …":"Import wird angehalten …") : I18n.progress(v.label||"Datenübernahme",v);
    e.folder.textContent=v.active?v.entry||v.folder||"":"";e.folder.title=e.folder.textContent;
    const known=v.active && v.total>0 && Number.isFinite(v.current),n=count(v.current);
    if(known){e.bar.max=v.total;e.bar.value=position(v);}else e.bar.removeAttribute("value");
    e.bar.hidden=!v.active;
    let detail="";
    if(v.active){
      if(known){
        const amount=x=>v.unit==="bytes"?bytes(x):v.phase==="pst-copy"?num(Math.round(x/1048576*10)/10)+" MiB":num(x);
        const template=v.kind==="pst-export"?"{current} von {total} Nachrichten":v.unit==="files"?"{current} von {total} Dateien":v.unit==="entries"?"{current} von {total} Einträgen":v.phase==="outlook-stream"?"Outlook gelesen: {current} von {total}":"{current} von {total}";
        detail=tr(template,{current:amount(n),total:amount(v.total)})+" · "+num(Math.floor(100*position(v)/v.total))+" %";
        if(v.bytesTotal>0)detail+=" · "+bytes(v.bytesCurrent)+" / "+bytes(v.bytesTotal);
        else if(v.fileTotal>=1048576 && v.fileCurrent<v.fileTotal) detail+=" · "+bytes(v.fileCurrent)+" / "+bytes(v.fileTotal);
      } else if(v.phase==="outlook-scan")detail=tr("Erfasste Ordner: {count}",{count:num(v.folders)});
      else if(Number.isFinite(v.current))detail=tr("Bearbeitete Einträge: {count}",{count:num(n)});
      if(v.phase==="outlook-stream" && Number.isFinite(v.stored)) detail+=" · "+tr("In Sioni bearbeitet: {count}",{count:num(v.stored)});
      if(Number.isFinite(v.added))detail+=" · "+tr("{added} neu · {skipped} bereits vorhanden · {replaced} ersetzt",{added:num(v.added),skipped:num(v.duplicates),replaced:num(v.replaced)});
    } else if(v.kind==="pst-export"){
      detail=tr("{files} Postfachdateien · {count} Nachrichten",{files:num(v.files||0),count:num(v.messages||0)});
    } else if(isProfile(v.kind)){
      if(Number.isFinite(v.messages))detail=I18n.counted(v.messages,"{count} Nachricht","{count} Nachrichten")+" · "+tr("Ordner gesamt {count}",{count:num(v.folders)});
    } else if(!v.error){
      detail=tr("{added} neu · {skipped} bereits vorhanden · {replaced} ersetzt",{added:num(v.added),skipped:num(v.duplicates),replaced:num(v.replaced)});
    }
    if(Number.isFinite(v.added)) detail+=" · "+tr("Vom Virenschutz gesperrt")+" "+num(v.blocked||0)+" · "+tr("Lesefehler")+" "+num(v.readErrors||0);
    e.counts.textContent=detail;
    if(known)e.bar.setAttribute("aria-valuetext",detail);else e.bar.removeAttribute("aria-valuetext");
    e.note.textContent=v.active?tr(["outlook-read","outlook-stream"].includes(v.phase)?"Outlook liest die Quelle. Sioni speichert fertige Nachrichten bereits im Hintergrund.":"Du kannst in Sioni weiterarbeiten. Über die Statuszeile öffnest du dieses Fenster wieder."):
      v.error?I18n.error(v.error):v.kind==="pst-export"?tr("Im Ergebnis siehst du jede fertiggestellte Datei und ihren Speicherort."):isProfile(v.kind)?
        tr(v.kind==="backupInfo"?"Prüfe die Übersicht und bestätige die Übernahme.":"Sioni startet neu und öffnet dein wiederhergestelltes Profil."):tr(v.issues||v.cancelled?"Bereits gespeicherte Einträge bleiben erhalten. Im Ergebnis findest du die nächsten Schritte.":"Die Datenübernahme ist beendet. Im Ergebnis kannst du das Ziel öffnen.");
    for(const [button,label] of [[e.hide,v.active?"Im Hintergrund":"Schließen"],[e.action,v.active?"Abbrechen":v.kind==="restore" && !v.error?"Importierte Mails öffnen":v.kind==="backupInfo" && !v.error?"Übersicht anzeigen":"Ergebnis anzeigen"]]) {
      const caption=tr(label);
      button.querySelector(".txt").textContent=caption;button.title=caption;button.setAttribute("aria-label",caption);
    }
    e.action.disabled=Boolean(v.opening || v.active&&v.stopping);
    timing();
  }
  window.sioniImportProgress=render;
  return {begin,progress,finish,deliver,statusButton,mount,position,bytes,openRestored,restartFailed};
})();
