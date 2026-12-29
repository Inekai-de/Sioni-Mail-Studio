"use strict";
const OfflinePolicy=(()=>{
  function controls(panel,select,check,params,download,refresh){
    const choices=[["",tr("Vorgabe übernehmen")],[-1,tr("Nur bei Bedarf")],
      ...[30,90,365].map(days=>[days,tr("Letzte {days} Tage",{days})]),[0,tr("Alle Nachrichten")]];
    panel.insertAdjacentHTML("beforeend",select(tr("Automatisch offline verfügbar halten"),"g-off-days",choices,"")+
      check(tr("Unterordner einbeziehen"),"g-off-children",false));
    const days=panel.querySelector("#g-off-days"),children=panel.querySelector("#g-off-children"),
      note=document.createElement("small");
    const save=button(tr("Offline-Regel speichern"),"check",async()=>{
      const selection=params(),value=days.value===""?null:Number(days.value);
      const subtree=!children.disabled && children.checked;
      busy(true);
      try {
        await call("offlinePolicy",{...selection,days:value,children:subtree});
        notify(tr("Offline-Regel gespeichert. Bereits geladene Nachrichten bleiben erhalten."));
        if(value!==null && value>=0 && !MailFocus.offline() && !state.busy){
          await download({...selection,automatic:true});
        } else await refresh(selection.folder);
      }finally{busy(false);}
    });
    save.id="g-off-save";
    panel.append(note,save);
    function busy(value){
      days.disabled=save.disabled=value;
      children.disabled=value || !params().folder || !days.value;
    }
    function render(policy){
      days.value=String(policy.days??"");
      children.checked=policy.children;
      children.closest("label").hidden=!params().folder;
      busy(false);
      note.textContent=tr("Aktuell wirksam · {rule}",{rule:choices.find(r=>r[0]===policy.effective)?.[1]||" "})+
        " · "+tr("Ordnerregeln gehen vor. Bei der nächsten Verbindung werden fehlende Inhalte nachgeladen.");
    }
    days.onchange=()=>busy(false);
    return {busy,render};
  }
  function searchAction(note,scope,refresh){
    if(state.prefs.demo_mode || !scope)return;
    const search=JSON.parse(JSON.stringify({...scope,search_active:true}));
    const label=tr("Suchlücken schließen");
    const start=button(label,"download",async()=>{
      if(MailFocus.offline())throw Error(tr("Du arbeitest offline. Wechsle für diese Aktion wieder in den Onlinemodus."));
      start.disabled=true;
      try{
        const stats=await call("offlineStatus",{search});
        if(!start.isConnected || AppLock.locked)return;
        if(!stats.pending){
          notify(tr("Keine weiteren Nachrichten im Suchbereich abrufbar."));
          await refresh();
          return;
        }
        const text=I18n.counted(stats.pending,"{count} abrufbare Nachricht","{count} abrufbare Nachrichten")+
          " · "+I18n.counted(stats.accounts,"{count} Postfach","{count} Postfächer")+
          (stats.bytes?" · "+I18n.number(Math.ceil(stats.bytes/1048576))+" MiB":"")+
          ". "+tr("Erst nach dem Laden ist klar, welche Nachrichten im Suchbereich zum Suchbegriff passen.");
        confirmBox(label,text,async()=>{
          const result=await job("offlineFetch",{search,ticket:stats.ticket,confirmed:true},tr("Offlineabruf"));
          if(result?.issues?.length)notify(result.issues[0]);
          await snap();
          if(!AppLock.locked)await refresh();
        },tr("Fehlende Inhalte herunterladen"));
      }finally{start.disabled=false;}
    },"offline-search-download");
    note.append(" ",start);
  }
  return {controls,searchAction};
})();
