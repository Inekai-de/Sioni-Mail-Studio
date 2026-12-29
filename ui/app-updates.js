"use strict";
const AppUpdates = {
  async startup() {
    if (AppLock.locked || state.prefs.demo_mode || navigator.onLine===false) return;
    const profile=state.root;
    try {
      const current=await call("appUpdateStatus",{});
      if(!current.auto || AppLock.locked || profile!==state.root) return;
      const next=await call("appUpdateCheck",{automatic:true});
      if(profile===state.root && !AppLock.locked && next.popup && next.release && !next.skipped && !next.error)
        notify(tr("Update verfügbar")+" · "+next.release.version+" · "+tr("Einstellungen")+" → "+tr("Updates"));
    } catch { /* The settings page shows the last error. */ }
  },
  settings(parent,group) {
    const t=I18n.translate;
    const heading=group(parent,t("Programmversion"),"","download");
    const line=document.createElement("p");
    line.textContent="Sioni Mail Studio "+state.version+(state.portableLocation?" · Portable":" · Setup")+" · Windows x64";
    heading.append(line);
    const area=group(parent,t("Updates"),t("Sioni prüft den signierten Katalog auf updates.sioni.de. Download und Installation bestätigst du einzeln."),"refresh");
    const actions=document.createElement("div"),status=document.createElement("p");
    actions.className="toolrow";
    status.setAttribute("role","status");
    area.append(status,actions);
    let running=false;
    const controls=document.createElement("div");
    area.append(controls);
    function option(label,key,value){
      const row=document.createElement("label"),box=document.createElement("input");
      row.className="check";box.type="checkbox";box.checked=value;
      box.addEventListener("change",()=>run("appUpdateOptions",{[key]:box.checked}));
      row.append(box,t(label));controls.append(row);
    }
    function render(data){
      controls.replaceChildren();actions.replaceChildren();
      const last=data.last ? t("Zuletzt geprüft")+" · "+new Date(data.last).toLocaleString(I18n.locale) : t("Noch nicht geprüft");
      status.textContent=data.error ? data.errorDetail || t("Die Prüfung ist fehlgeschlagen.") : last;
      actions.append(button(t("Jetzt prüfen"),"refresh",()=>run("appUpdateCheck")));
      option("Beim Start höchstens einmal täglich prüfen","auto",data.auto);
      if(data.auto)option("Auf neue Versionen hinweisen","popup",data.popup);
      option("Auch Testversionen anbieten","test",data.test);
      if(!data.release || data.error){
        if(data.last && !data.error)status.textContent+=" · "+t("Kein neueres Paket im Katalog");
        return;
      }
      const {release,key}=data;
      const info=document.createElement("p");
      info.textContent=t("Verfügbare Version")+" "+release.version+" · "+Math.ceil(release.length/1048576)+" MiB · "+release.notes;
      controls.append(info);
      if(data.invalidDownload)status.textContent=t("Das gespeicherte Update ist beschädigt. Lade es erneut herunter.");
      if(data.skipped){
        actions.append(button(t("Wieder anbieten"),"",()=>run("appUpdateSkip",{restore:true})));return;
      }
      if(data.downloaded)actions.append(button(t("Jetzt installieren"),"download",async()=>{
        if(!await Planning133.confirmText(t("Update installieren"),t("Erstelle vor dem Update eine vollständige Sicherung und schließe alle Entwürfe. Sioni wird für die Installation beendet."),t("Installieren")))return;
        await run("appUpdateInstall",{key,confirmed:true});
      }));
      else actions.append(button(t("Update herunterladen"),"download",()=>run("appUpdateDownload",{key,confirmed:true})));
      actions.append(button(t("Diese Version überspringen"),"",()=>run("appUpdateSkip",{key})));
    }
    async function run(cmd,args={}){
      if(running || AppLock.locked)return;
      running=true;area.setAttribute("aria-busy","true");
      for(const field of area.querySelectorAll("input,button"))field.disabled=true;
      status.textContent=t(cmd==="appUpdateDownload"?"Update wird geladen …":cmd==="appUpdateInstall"?"Installation wird vorbereitet …":"Bitte warten …");
      try{
        const data=await call(cmd,args);
        if(cmd==="appUpdateInstall"){await DesktopOptions.requestClose({close_mode:"quit",explicit:true});return;}
        render(data);
      }catch(e){
        try{render(await call("appUpdateStatus",{}))}catch{actions.replaceChildren(button(t("Erneut versuchen"),"refresh",()=>run("appUpdateStatus")))}
        status.textContent=e.message||String(e);
      }finally{
        running=false;area.removeAttribute("aria-busy");
        for(const field of area.querySelectorAll("input,button"))field.disabled=false;
      }
    }
    return run("appUpdateStatus");
  }
};
