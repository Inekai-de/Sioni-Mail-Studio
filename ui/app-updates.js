"use strict";
const AppUpdates = {
  busy:false,
  ready(root){
    return root===state.root && !AppLock.locked && !state.prefs.demo_mode && navigator.onLine!==false && !MailFocus.offline();
  },
  retry(root,fn,delay=5000){
    clearTimeout(this.timer);
    this.timer=setTimeout(()=>{if(root===state.root&&!state.prefs.demo_mode)fn()},delay);
  },
  async resume(root,key,automatic){
    if(root!==state.root||state.prefs.demo_mode)return;
    const later=()=>this.retry(root,()=>this.resume(root,key,automatic));
    if(this.busy||!this.ready(root)||state.busy||document.querySelector("dialog[open],.compose-editor:focus"))return later();
    try{await this.process("appUpdateStatus",{},{key,automatic})}
    catch(e){notify("Update konnte nicht fortgesetzt werden · "+e.message)}
  },
  progress(p){
    const percent=Math.max(0,Math.min(100,p.current>=p.total?100:Math.min(99,Math.round(100*p.current/p.total))));
    const mb=n=>(n/1e6).toLocaleString(I18n.locale,{maximumFractionDigits:1});
    const text=p.checking?"Paket prüfen …":percent+" % · "+mb(p.current)+" von "+mb(p.total)+" MB";
    const bar=document.getElementById("update25"),status=document.getElementById("update25status");
    if(bar){bar.hidden=false;bar.value=percent;document.getElementById("pause25").hidden=!!p.checking;document.getElementById("pause25").disabled=false}
    if(status)status.textContent=text;
    if(!state.busy){state.info="Update · "+text;const s=document.querySelector("#status .status-detail");if(s)s.textContent=state.info}
  },
  async process(cmd,args,pending=null){
    if(this.busy)throw Error("Updateprüfung läuft bereits.");
    const root=state.root;
    const valid=()=>this.ready(root);
    try{
      this.busy=true;
      if(cmd==="appUpdateCheck")Comfort28.trace("GitHub-Prüfung gestartet");
      let next;try{next=await call(cmd,args)}catch(e){if(cmd==="appUpdateInstall")Comfort28.pending29("");throw e}
      if(cmd==="appUpdateCheck")Comfort28.trace(next.error?"Prüfung fehlgeschlagen":next.skipped?"Version übersprungen":next.release?"Update verfügbar":"Aktuell",next.release?.version);
      const startup=pending?.automatic ?? (cmd==="appUpdateCheck"&&args?.automatic===true);
      if(root!==state.root||next.error||next.skipped||!next.release||next.test||
         (startup&&!next.auto)||(pending&&next.key!==pending.key))return next;
      if(cmd==="appUpdateCheck"&&next.download25&&!next.downloaded&&valid()){
        Comfort28.trace("Automatischer Download gestartet");
        next=await call("appUpdateDownload",{automatic:true,key:next.key});
        Comfort28.trace(next.downloaded?"Paket geprüft":"Download nicht abgeschlossen");
      }
      if(next.downloaded&&next.install25&&!next.error&&!next.test&&!next.skipped&&
         (pending||cmd==="appUpdateCheck"||cmd==="appUpdateDownload")&&root===state.root){
        const defer=()=>this.retry(root,()=>this.resume(root,next.key,startup));
        if(!valid()||state.busy||document.querySelector("dialog[open],.compose-editor:focus")){
          next.deferred="Sioni wartet, bis die laufende Arbeit beendet ist.";
          Comfort28.trace("Installation wartet auf Dialog oder laufende Arbeit");defer();
        }else{
          try{
            Comfort28.pending29(next.release.version);await call("appUpdateInstall",{automatic:true,key:next.key});
          }catch(e){
            Comfort28.pending29("");next.deferred=e.message;Comfort28.trace(/Entwürfe/.test(e.message)?"Wartet auf offene Entwürfe":/Versand/.test(e.message)?"Wartet auf Versand":"Installation zurückgestellt");
            if(/Schließe offene Entwürfe|Ein Versand läuft|UPDATE_BUSY/.test(e.message))defer();
            if(!pending)notify("Installation zurückgestellt · "+e.message);
            return next;
          }
          clearTimeout(this.timer);
          Comfort28.trace("An Installer übergeben");next.installing=true;
          await DesktopOptions.requestClose({close_mode:"quit",explicit:true});
        }
      }
      return next
    }finally{
      this.busy=false;
      if(root===state.root&&String(state.info||"").startsWith("Update · ")){state.info=tr("Bereit");status()}
      document.dispatchEvent(new Event("sioni-update-idle"))
    }
  },
  async startup(profile=state.root,attempt=0) {
    if(profile!==state.root||state.prefs.demo_mode||this.checked)return;
    if(!AppLock.locked)Comfort28.verify29();
    const retry=()=>this.retry(profile,()=>this.startup(profile,attempt));
    if(this.busy||!this.ready(profile)){if(!this.wait28){this.wait28=true;Comfort28.trace(AppLock.locked?"Gesperrt":"Wartet auf Verbindung oder laufende Prüfung")}return retry()}
    this.wait28=false;
    this.checked=true;
    try {
      const current=await call("appUpdateStatus",{});
      if(!current.auto||profile!==state.root){if(profile===state.root)Comfort28.trace("Startprüfung ausgeschaltet");return}
      if(this.busy||!this.ready(profile)){this.checked=false;return retry()}
      const next=await this.process("appUpdateCheck",{automatic:true});
      if(profile===state.root && !AppLock.locked && next.popup && next.release && !next.skipped && !next.error && !next.installing)
        notify((next.downloaded?"Update bereit":tr("Update verfügbar"))+" · "+next.release.version+" · "+tr("Einstellungen")+" → "+tr("Updates"));
    } catch(e) {
      if(profile!==state.root)return;
      Comfort28.trace("Startprüfung fehlgeschlagen");
      if(attempt<2 && !/pausiert|abgebrochen/i.test(e.message)){
        this.checked=false;
        this.retry(profile,()=>this.startup(profile,attempt+1),[30000,120000][attempt]);
      }else if(!AppLock.locked)notify("Updates · "+e.message);
    }
  },
  settings(parent,group) {
    const t=I18n.translate;
    const heading=group(parent,t("Programmversion"),"","download");
    const line=document.createElement("p");
    line.textContent="Sioni Mail Studio "+state.version+(state.portableLocation?" · Portable":" · Setup")+" · Windows x64";
    heading.append(line);
    const area=group(parent,t("Updates"),t("Sioni prüft den signierten Katalog auf GitHub. Download und Installation lassen sich getrennt einstellen. Testversionen benötigen immer eine manuelle Freigabe."),"refresh");
    const actions=document.createElement("div"),status=document.createElement("p");
    actions.className="toolrow";
    status.setAttribute("role","status");
    const bar=document.createElement("progress");bar.id="update25";bar.max=100;bar.hidden=true;bar.style.width="100%";bar.ariaLabel="Update herunterladen";status.id="update25status";
    const pause=button("Download pausieren","clock",()=>call("appUpdatePause",{}));pause.hidden=true;pause.id="pause25";
    area.append(status,bar,pause,actions);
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
      actions.append(button("Updateverlauf","history",Comfort28.history));
      const last=data.last ? t("Zuletzt geprüft")+" · "+new Date(data.last).toLocaleString(I18n.locale) : t("Noch nicht geprüft");
      status.textContent=data.error ? data.errorDetail || t("Die Prüfung ist fehlgeschlagen.") : last;
      actions.append(button(t("Jetzt prüfen"),"refresh",()=>run("appUpdateCheck")));
      option("Bei jedem Programmstart nach Updates suchen","auto",data.auto);
      if(data.auto)option("Auf neue Versionen hinweisen","popup",data.popup);
      option("Verfügbare Updates automatisch herunterladen","download25",data.download25);
      option("Nach der Prüfung sofort installieren und Sioni beenden","install25",data.install25);
      const note=document.createElement("small");
      note.textContent=(data.download25?"Automatisch laden":"Manuell herunterladen")+" · "+(data.install25?"Sofort installieren, sofern keine Entwürfe oder Arbeiten offen sind":"Später manuell installieren");
      controls.append(note);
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
      if(data.downloaded)status.textContent=data.deferred?"Installation zurückgestellt · "+data.deferred:"Update bereit · "+release.version;
      if(data.downloaded)actions.append(button(data.deferred?"Jetzt fortsetzen":t("Jetzt installieren"),"download",async()=>{
        if(!await Planning133.confirmText(t("Update installieren"),t("Erstelle vor dem Update eine vollständige Sicherung und schließe alle Entwürfe. Sioni wird für die Installation beendet."),t("Installieren")))return;
        await run("appUpdateInstall",{key,confirmed:true},release.version);
      }));
      else actions.append(button(data.partial25?"Download fortsetzen · "+Math.floor(100*data.partial25/release.length)+" %":t("Update herunterladen"),"download",()=>run("appUpdateDownload",{key,confirmed:true})));
      actions.append(button(t("Diese Version überspringen"),"",()=>run("appUpdateSkip",{key})));
    }
    async function run(cmd,args={},target29=""){
      if(running || AppLock.locked)return;
      running=true;area.setAttribute("aria-busy","true");
      for(const field of area.querySelectorAll("input,button"))field.disabled=true;
      status.textContent=t(cmd==="appUpdateDownload"?"Update wird geladen …":cmd==="appUpdateInstall"?"Installation wird vorbereitet …":"Bitte warten …");
      try{
        if(AppUpdates.busy)await new Promise(r=>document.addEventListener("sioni-update-idle",r,{once:true}));
        if(!area.isConnected&&cmd!=="appUpdateStatus")return;
        if(cmd==="appUpdateInstall")Comfort28.pending29(target29);
        const data=await AppUpdates.process(cmd,args||{});
        if(cmd==="appUpdateInstall"){await DesktopOptions.requestClose({close_mode:"quit",explicit:true});return;}
        render(data);
      }catch(e){
        try{render(await call("appUpdateStatus",{}))}catch{actions.replaceChildren(button(t("Erneut versuchen"),"refresh",()=>run("appUpdateStatus")))}
        status.textContent=e.message||String(e);
      }finally{
        pause.hidden=bar.hidden=true;running=false;area.removeAttribute("aria-busy");
        for(const field of area.querySelectorAll("input,button"))field.disabled=false;
      }
    }
    return Promise.resolve().then(()=>run("appUpdateStatus"));
  }
};
