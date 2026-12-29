"use strict";
const DesktopOptions = (() => {
  const defaults = {remember_window:true, remember_composer:true, remember_reader:true, empty_trash_on_exit:false, spam_cleanup:"off", spam_folder_ids:[], remember_view:true, close_mode:"ask", start_mode:"normal", notify:true,
    quiet_until:0, quiet_daily:false, quiet_start:22*60, quiet_end:7*60,
    detail:"subject", corner:"bottom_right", seconds:10, background_only:false, sound:false};
  let ready = false;
  let reported = "";
  let promptOpen = false;
  const tr = (text, args) => I18n.translate(text,args);

  function restore() {
    const page = modules.some(([id])=>id===seed.page) ? seed.page : "mail";
    if (page==="settings" && typeof seed.tab==="string") state.settingsTab=seed.tab;
    ready=true;
    return page;
  }
  function currentView() {
    return ready ? {page:state.page,tab:state.page==="settings"?state.settingsTab:null} : null;
  }
  function viewChanged() {
    if(mode!=="main" || !ready || AppLock.locked)return;
    const view=currentView(), key=JSON.stringify(view);
    if(key===reported)return;
    reported=key;
    call("desktopViewChanged",view).catch(()=>{if(reported===key)reported="";});
  }
  let saving=false, pauseTimer;
  function refreshPauses() {
    clearTimeout(pauseTimer);
    const options={...defaults,...state.prefs.desktop_options};
    const until=options.quiet_until*1000;
    const remaining=until-Date.now();
    const groups=document.querySelectorAll(".desktop-mail-pause");
    for (const group of groups) {
      group.hidden=!options.notify;
      const status=group.querySelector("small");
      status.textContent=remaining>0 ? tr("Pausiert bis {time}",{
        time:new Date(until).toLocaleString(I18n.locale,{weekday:"short",hour:"2-digit",minute:"2-digit"})
      }) : "";
      group.querySelector(".pause-end").hidden=remaining<=0;
      for(const b of group.querySelectorAll("button")) b.disabled=saving;
    }
    if (groups.length && remaining>0) pauseTimer=setTimeout(refreshPauses,Math.min(remaining+10,60000));
  }
  function pauseControls(parent) {
    const group=document.createElement("section");
    group.className="desktop-mail-pause provider-detail";
    const heading=document.createElement("h4");
    heading.className="settings-subheading";
    heading.innerHTML=icon("clock");
    const caption=document.createElement("span");
    caption.textContent=tr("E-Mail-Hinweise pausieren");
    heading.append(caption);
    const status=document.createElement("small");
    status.setAttribute("role","status");
    const actions=document.createElement("div");
    actions.className="provider-line";
    async function pause(until) {
      if(saving)return;
      const value={...defaults,...state.prefs.desktop_options,quiet_until:Math.floor(until/1000)};
      saving=true;refreshPauses();
      try {
        await call("setting",{key:"desktop_options",value});
        state.prefs.desktop_options=value;
      } finally {saving=false;refreshPauses();}
    }
    actions.append(
      button(tr("1 Stunde"),"clock",()=>pause(Date.now()+3600000)),
      button(tr("Bis morgen, 08:00"),"calendar",()=>{
        const tomorrow=new Date();
        tomorrow.setDate(tomorrow.getDate()+1);
        return pause(tomorrow.setHours(8,0,0,0));
      }),
      button(tr("Pause beenden"),"bell",()=>pause(0),"pause-end")
    );
    const note=document.createElement("small");
    note.className="muted";
    note.textContent=tr("Der Mailabruf und die Terminerinnerungen laufen weiter.");
    group.append(heading,status,actions,note);
    parent.append(group);
    refreshPauses();
  }
  function settings(parent,group,save) {
    const options = {...defaults,...state.prefs.desktop_options};
    const windowGroup = group(parent,tr("Fenster und Start"),"","layout");
    const mailGroup = group(parent,tr("Desktop-Hinweise für neue E-Mails"),tr("Ein Klick auf den Hinweis öffnet die neue E-Mail. Bei mehreren Nachrichten zeigt Sioni die zugehörige Liste."),"bell");
    const inputs = new Map();
    function add(group,key,label,choices) {
      const row=document.createElement("label");
      const input=document.createElement(choices?"select":"input");
      input.id="desktop-"+key;
      row.className=choices?"field":"check";
      if(choices){
        row.append(tr(label));
        for(const [value,text] of choices) input.add(new Option(typeof text==="number"?tr("{seconds} Sekunden",{seconds:text}):tr(text),value));
        input.value=String(options[key]);row.append(input);
      } else {
        input.type="checkbox";input.checked=options[key];row.append(input,tr(label));
      }
      inputs.set(key,input);group.append(row);
    }
    add(windowGroup,"remember_window","Monitor, Fenstergröße und Fensterzustand merken");
    add(windowGroup,"start_mode","Startzustand ohne Wiederherstellung",[["normal","Normales Fenster"],["maximized","Maximiert"],["minimized","Minimiert"]]);
    add(windowGroup,"remember_reader","Monitor, Position und Größe des Lesefensters merken");
    add(windowGroup,"remember_composer","Monitor, Position und Größe des Schreibfensters merken");
    add(windowGroup,"remember_view","Zuletzt geöffneten Bereich wieder anzeigen");
    add(windowGroup,"close_mode","Beim Schließen des Hauptfensters",[
      ["ask","Jedes Mal nachfragen"],["minimize","In der Taskleiste weiterlaufen"],["quit","App beenden"]
    ]);
    add(windowGroup,"empty_trash_on_exit","Beim Beenden alle Papierkörbe endgültig leeren");
    const trashNote=document.createElement("small");
    trashNote.className="muted";
    trashNote.textContent=tr("Gilt für alle Postfächer und lokale Ordner. IMAP-Löschungen werden beim nächsten Abgleich an den Server übertragen.");
    windowGroup.append(trashNote);
    add(windowGroup,"spam_cleanup","Spamordner beim Beenden leeren",[
      ["off","Ausgeschaltet"],["selected","Ausgewählte Spamordner"],["all","Alle Spamordner"]
    ]);
    const folderList=document.createElement("div");
    folderList.id="desktop-spam-folders";
    folderList.setAttribute("role","group");
    folderList.setAttribute("aria-label",tr("Ausgewählte Spamordner"));
    inputs.get("spam_cleanup").setAttribute("aria-controls",folderList.id);
    const folders=state.folders.filter(f=>f.kind==="junk" && !f.trash_root).map(f=>{
      const owner=state.accounts.find(a=>a.id===f.account_id)?.email || tr("Lokale Ordner");
      return {id:f.id, label:owner+" · "+(f.path || f.name)};
    }).sort((a,b)=>a.label.localeCompare(b.label,I18n.code));
    const folderChecks=[];
    for(const folder of folders){
      const row=document.createElement("label"), check=document.createElement("input");
      row.className="check";
      check.type="checkbox";check.value=String(folder.id);
      check.checked=options.spam_folder_ids.includes(folder.id);
      folderChecks.push(check);
      row.append(check,folder.label);folderList.append(row);
    }
    if(!folders.length)folderList.textContent=tr("Keine Spamordner vorhanden.");
    const spamNote=document.createElement("small");
    spamNote.className="muted";
    spamNote.textContent=tr("Die Nachrichten werden beim vollständigen Beenden endgültig gelöscht. Bei IMAP überträgt der nächste Abgleich die Löschung an den Server.");
    windowGroup.append(folderList,spamNote);
    windowGroup.append(button(tr("App jetzt beenden"),"close",()=>requestClose({close_mode:"quit",explicit:true})));
    add(mailGroup,"notify","Neue E-Mails auf dem Desktop anzeigen");
    add(mailGroup,"detail","Inhalt des Hinweises",[["count","Nur Anzahl"],["sender","Anzahl und Absender"],["subject","Anzahl, Absender und Betreff"]]);
    add(mailGroup,"corner","Position auf dem Hauptmonitor",[["bottom_right","Unten rechts"],["bottom_left","Unten links"],["top_right","Oben rechts"],["top_left","Oben links"]]);
    add(mailGroup,"seconds","Anzeigedauer",[4,7,10,15,30].map(n=>[n,n]));
    add(mailGroup,"background_only","Nur anzeigen, wenn Sioni im Hintergrund läuft");
    add(mailGroup,"sound","Hinweiston für neue E-Mails");
    const preview=button(tr("Beispielhinweis anzeigen"),"mail",()=>call("desktopMailPreview"));
    mailGroup.append(preview);
    pauseControls(mailGroup);
    add(mailGroup,"quiet_daily","Tägliche Ruhezeit");
    const times=document.createElement("div");
    times.className="fields2";
    mailGroup.append(times);
    for(const [key,text] of [["quiet_start","Beginn"],["quiet_end","Ende"]]) {
      const field=document.createElement("label"), input=document.createElement("input");
      field.className="field";
      input.type="time";input.required=true;input.id="desktop-"+key;
      input.valueAsNumber=options[key]*60000;
      inputs.set(key,input);
      field.append(tr(text),input);times.append(field);
    }
    const toggles=["detail","corner","seconds","background_only","sound","quiet_daily","quiet_start","quiet_end"];
    function availability(busy=false) {
      for(const [key,input] of inputs) input.disabled=(busy && input.type!=="time") || (key==="start_mode" && inputs.get("remember_window").checked) || (toggles.includes(key)&&!inputs.get("notify").checked);
      const spamMode=inputs.get("spam_cleanup").value;
      folderList.hidden=spamMode!=="selected";
      spamNote.hidden=spamMode==="off";
      for(const check of folderChecks)check.disabled=busy;
      preview.disabled=busy || !inputs.get("notify").checked;
      times.hidden=!inputs.get("quiet_daily").checked;
      refreshPauses();
    }
    availability();
    async function update(key,value,restore){
      const next={...options,...state.prefs.desktop_options,[key]:value};
      if(saving){restore();return;}
      saving=true;availability(true);
      try {await save("desktop_options",next);Object.assign(options,next);}
      catch(error){restore();throw error;}
      finally {saving=false;availability();}
    }
    for(const [key,input] of inputs)input.onchange=wrap(()=>update(key,
      input.type==="checkbox"?input.checked:key==="seconds"?Number(input.value):input.value,
      ()=>{if(input.type==="checkbox")input.checked=options[key];else input.value=String(options[key]);}
    ));
    for(const key of ["quiet_start","quiet_end"]) {
      const input=inputs.get(key);
      // Chromium fires change for every segment of a time. Wait for the user to
      // finish typing the whole time before saving and validating the pair.
      input.onchange=null;
      input.onblur=wrap(()=>{
        const value=input.valueAsNumber/60000;
        if(value===options[key])return;
        const restore=()=>{input.valueAsNumber=options[key]*60000;};
        if(!Number.isInteger(value) || value===options[key==="quiet_start"?"quiet_end":"quiet_start"]){
          restore();
          throw new Error(tr("Wähle für die Ruhezeit zwei unterschiedliche Uhrzeiten."));
        }
        return update(key,value,restore);
      });
    }
    for(const check of folderChecks)check.onchange=wrap(()=>update("spam_folder_ids",
      folderChecks.filter(c=>c.checked).map(c=>Number(c.value)),
      ()=>{for(const c of folderChecks)c.checked=options.spam_folder_ids.includes(Number(c.value));}
    ));
  }
  async function finish(choice,remember) {
    const view = currentView();
    if(choice==="quit") return call("close",{remember,view});
    if(choice==="minimize") {
      await call("desktopMinimize",{remember,view});
      if(remember) {
        state.prefs.desktop_options={...defaults,...state.prefs.desktop_options,close_mode:"minimize"};
        const field=document.getElementById("desktop-close_mode");if(field)field.value="minimize";
      }
      return;
    }
    return call("desktopCancel");
  }
  async function requestClose(request={}) {
    if(state.page==="notes"&&!AppLock.locked)await Notes15.save();
    if(promptOpen)return;
    const action=request.close_mode || "ask";
    if(action==="minimize" || (action==="quit" && !state.busy))return finish(action,false);
    promptOpen=true;
    const dlg=document.createElement("dialog");
    dlg.className="desktop-exit";dlg.setAttribute("aria-labelledby","desktop-exit-title");
    const header=document.createElement("header");
    const title=document.createElement("h2");title.id="desktop-exit-title";title.textContent=tr("Sioni Mail Studio schließen");header.append(title);
    const body=document.createElement("div");body.className="desktop-exit-body";
    const desc=document.createElement("p");desc.textContent=tr(state.busy?"Beim Beenden wird die laufende Hintergrundaufgabe angehalten.":"In der Taskleiste kann Sioni weiter E-Mails abrufen und an Termine erinnern.");
    const label=document.createElement("label");label.className="check";
    const remember=document.createElement("input");remember.type="checkbox";label.append(remember,tr("Auswahl merken"));
    label.hidden=AppLock.locked || !!request.explicit;
    body.append(desc,label);
    const footer=document.createElement("footer");
    let decided=false;
    function choose(value) {
      if(decided)return;
      decided=true;dlg.close();dlg.remove();promptOpen=false;
      return finish(value,remember.checked && !label.hidden);
    }
    footer.append(button(tr("Abbrechen"),"",()=>choose("cancel")),
      button(tr("In der Taskleiste weiterlaufen"),"clock",()=>choose("minimize"),"primary"),
      button(tr("App beenden"),"close",()=>choose("quit")));
    dlg.append(header,body,footer);
    dlg.addEventListener("cancel",e=>{e.preventDefault();Promise.resolve(choose("cancel")).catch(showError);});
    try {
      await call("desktopClosePrompt");
      document.body.append(dlg);dlg.showModal();
      footer.querySelector(".primary").focus();
    } catch(err){promptOpen=false;dlg.remove();throw err;}
  }
  return {settings,restore,requestClose,viewChanged,pauseControls};
})();
