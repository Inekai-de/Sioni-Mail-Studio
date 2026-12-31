"use strict";
const MailFocus = (() => {
  let lost = navigator.onLine === false, previous, timer = 0, pending = false;
  let bucket = "focused";
  const offline = () => !!state.diagnostic28 || lost || navigator.onLine === false || state.prefs.work_offline === true;
  const explanation = () => state.prefs.work_offline
    ? tr("Du arbeitest offline. Wechsle für diese Aktion wieder in den Onlinemodus.")
    : tr("Keine Verbindung. Die Synchronisierung startet wieder, sobald du online bist.");

  // The queues already exist on disk. A disconnection only pauses their pumps.
  // Never synthesize a retry for an uncertain or rejected SMTP delivery.
  function defer(cmd) {
    if (!offline()) return null;
    if (["syncMarked","syncFolders","shareTick"].includes(cmd))
      return Promise.resolve({deferred:true,issues:[]});
    if (["dispatchMail","sync","resumeCalendar","offlineFetch","resumeOffline","syncFeed","syncDav","send","body",
      "sharedFolders","sharedRights","changeSharedRights","openSharedFolder","msGetSchedule",
      "msTeamsGuests","meetingChat","calendarDelegates","msCalendarLogin","msCalendarInstall","msCalendarRange","discover","account","saveDav",
      "imapSwitchPreview","imapSwitch","popSwitch"].includes(cmd)) {
      return Promise.reject(Error(explanation()));
    }
    return null;
  }
  function update() {
    const current=offline();
    if (mode==="main") {
      if (current) {clearTimeout(timer);pending=false;}
      else if (previous===true || (previous===undefined && queueSize()>0)) {
        pending=true;
        clearTimeout(timer);
        timer=setTimeout(wrap(resume),350);
      }
    }
    previous=current;
    const manual=document.getElementById("g-work-offline");
    if (manual) manual.checked=!!state.prefs.work_offline;
    const download=document.getElementById("offline-download");
    if (download && download.dataset.waiting && !state.busy)
      download.disabled=current || download.dataset.waiting==="0";
  }
  async function resume() {
    if (!pending || offline() || mode!=="main") return;
    if (state.busy || mailCheckRunning || AppLock.locked || !$("#shell")) {
      timer=setTimeout(wrap(resume),1000);
      return;
    }
    pending=false;
    await snap();
    if (state.prefs.demo_mode || offline()) return;
    if(queueSize()){
      await call("resumeCalendar");
      await updateCalendar();
      if(queueSize())notify(tr("Bitte zuerst die vorgemerkten Kalenderänderungen klären."));
    }
    lastSync=Date.now();
    // snap() has re-armed MailTools: ready outbox messages keep their original due time.
    if (state.prefs.sync_enabled !== false) {
      await syncMail(true);
    } else {
      if(state.dispatch?.pending_changes) {
        await job("resumeOffline",{},tr("Ausstehende Änderungen abgleichen"));
        await snap();
      }
      if(state.prefs.has_offline_policies && !offline()) {
        const result=await job("offlineFetch",{id:0,automatic:true},tr("Offlineabruf"));
        if(result?.issues?.length)notify(result.issues[0]);
        await snap();
        if(state.page==="mail")await loadList(false);
      }
    }
    status();
  }
  function start() {
    const changed = value => {
      lost=value;
      update();
      if (mode==="main" && !AppLock.locked) {MailTools.arm();status();}
    };
    window.addEventListener("offline",()=>changed(true));
    window.addEventListener("online",()=>changed(false));
  }
  function settings(parent,check,setPref) {
    parent.insertAdjacentHTML("beforeend",check(tr("Offline arbeiten"),"g-work-offline",!!state.prefs.work_offline));
    const note=document.createElement("small");
    note.textContent=tr("Neue Übertragungen pausieren. Sobald du wieder online bist, sendet Sioni fällige Nachrichten und gleicht vorgemerkte Änderungen ab.");
    parent.append(note);
    const toggle=parent.querySelector("#g-work-offline");
    toggle.onchange=wrap(async()=>{
      toggle.disabled=true;
      try {
        await setPref("work_offline",toggle.checked);
        update();
        MailTools.arm();
        status();
      } finally {
        toggle.disabled=false;
        toggle.checked=!!state.prefs.work_offline;
      }
    });
    parent.insertAdjacentHTML("beforeend",check(tr("Posteingang in „Relevant“ und „Sonstige“ aufteilen"),
      "g-focused-inbox",!!state.prefs.focused_inbox));
    const hint=document.createElement("small");
    hint.textContent=tr("Sioni sortiert Newsletter und Werbung lokal ein. Über das Kontextmenü kannst du die Zuordnung für einzelne Nachrichten oder Absender ändern.");
    parent.append(hint);
    const focus=parent.querySelector("#g-focused-inbox");
    focus.onchange=wrap(async()=>{
      focus.disabled=true;
      try {await setPref("focused_inbox",focus.checked);bucket="focused";}
      finally {focus.disabled=false;focus.checked=!!state.prefs.focused_inbox;}
    });
  }

  function queueSize() {
    return (state.davSources||[]).reduce((n,s)=>n+(s.calendar_pending||0),0);
  }
  function calendarLink(parent){
    const count=queueSize();
    if(!count)return;
    const warning=state.davSources.some(s=>s.calendar_blocked);
    const link=button(tr(warning?"Kalenderänderungen prüfen":"Kalenderänderungen")+" · "+count,
      warning?"flag":"sync",queuePanel);
    link.classList.add("calendar-queue");
    parent.append(link);
  }
  async function updateCalendar(){
    await snap();
    if(mode==="main" && (state.page==="events" || state.page==="settings"))await Forms.section(state.page);
    status();
  }
  async function queuePanel(){
    const items=await call("calendarQueue");
    if(!items.length){await updateCalendar();notify(tr("Keine ausstehenden Kalenderänderungen."));return;}
    const list=document.createElement("div");
    const text=(box,tag,value,cls="dialog-detail")=>{
      const el=document.createElement(tag);el.className=cls;el.textContent=value;
      el.style.overflowWrap="anywhere";box.append(el);
    };
    text(list,"p",tr("Sioni prüft den letzten bestätigten Stand beim Abgleich. Bei Konflikten bleibt deine Änderung auf diesem Gerät. Die betroffene Kalenderquelle wartet auf deine Entscheidung."));
    for(const entry of items){
      const section=document.createElement("section");
      section.className="poll-panel";
      const task={create:tr("Neuer Termin"),edit:tr("Termin bearbeiten"),delete:tr("Termin löschen")}[entry.op];
      text(section,"strong",task+" · "+entry.title,"");
      text(section,"div",[entry.name,dateTime(entry.start),entry.end?dateTime(entry.end):"",entry.location].filter(Boolean).join(" · "));
      if(entry.description){
        const detail=document.createElement("details");
        text(detail,"summary",tr("Beschreibung"));text(detail,"p",entry.description);section.append(detail);
      }
      if(entry.attempted){
        text(section,"p",tr(entry.error||"Der Server hat die Änderung nicht bestätigt."));
        text(section,"small",tr("Bitte prüfe vor einem erneuten Versuch den Serverkalender. Eine bereits übertragene Änderung wird durch das Verwerfen nicht rückgängig gemacht."));
      }
      const line=document.createElement("div");line.className="toolrow";line.style.flexWrap="wrap";
      const apply=async(action)=>{
        const args={object:entry.object,etag:entry.etag};
        if(action==="retry"){
          if(offline())throw Error(explanation());
          await call("resumeCalendar",args);
        }else await call("cancelCalendarChange",{...args,copy:action==="copy"});
        await updateCalendar();
        if(queueSize())await queuePanel();
        else notify(tr("Keine ausstehenden Kalenderänderungen."));
      };
      const confirm=(label,action,warning)=>confirmBox(label,entry.title+" · "+warning,()=>apply(action),label);
      const send=button(tr("Abgleichen"),"sync",()=>confirm(tr("Abgleichen"),"retry",
        tr("Diesen Eintrag jetzt mit dem Server abgleichen?")));
      send.disabled=offline();
      line.append(send);
      if(entry.op!=="delete"){
        line.append(button(tr("Lokale Kopie behalten"),"copy",()=>confirm(tr("Lokale Kopie behalten"),"copy",
          tr("Termin als Kopie in „Mein Kalender“ sichern und die vorgemerkte Übertragung verwerfen? Prüfe die Freigabe des Zielkalenders."))));
      }
      line.append(button(tr("Vormerkung verwerfen"),"undo",()=>confirm(tr("Vormerkung verwerfen"),"cancel",
        tr("Vorgemerkte Änderung verwerfen? Der zuletzt bestätigte Stand wird bis zum nächsten Abgleich angezeigt."))));
      section.append(line);list.append(section);
    }
    modal(tr("Kalenderänderungen"),list);
  }

  function active() {
    return state.prefs.focused_inbox===true && FolderNav.mailboxInbox()
      && !MailNavigation.focusId() && !state.query && !state.searchActive && !state.category;
  }
  function options() {return active() && bucket ? {inbox_bucket:bucket} : {};}
  function tabs(parent) {
    if (!active()) return;
    const row=document.createElement("div");
    row.className="tabs focus-tabs";
    row.setAttribute("role","group");
    row.setAttribute("aria-label",tr("Posteingang"));
    for (const [value,name] of [["focused",tr("Relevant")],["other",tr("Sonstige")],["",tr("Beide")]]) {
      const item=button(name,"",()=>{
        if (value===bucket) return;
        bucket=value;
        state.selected=0;
        state.checked.clear();
        mail();
      });
      item.setAttribute("aria-pressed",String(value===bucket));
      item.classList.toggle("active",value===bucket);
      row.append(item);
    }
    parent.after(row);
  }
  function classification(m) {
    const apply = async (scope,choice)=>{
      await call("setInboxFocus",{id:m.id,scope,bucket:choice});
      state.selected=0;
      state.checked.clear();
      mail();
    };
    const items=[
      [tr("Diese Nachricht als relevant einstufen"),"flag",()=>apply("message","focused")],
      [tr("Diese Nachricht unter „Sonstige“ anzeigen"),"mail",()=>apply("message","other")],
      [tr("Einzelausnahme aufheben"),"undo",()=>apply("message","auto")],
    ];
    if(m.sender?.includes("@")) items.push(
      [tr("Diesen Absender hier immer als relevant einstufen"),"user",()=>apply("sender","focused")],
      [tr("Diesen Absender hier immer unter „Sonstige“ anzeigen"),"user",()=>apply("sender","other")],
      [tr("Absender in diesem Postfach wieder automatisch einordnen"),"undo",()=>apply("sender","auto")],
    );
    menu(tr("Posteingang zuordnen"),items);
  }
  return {offline,explanation,defer,update,start,settings,options,tabs,active,classification,calendarLink,
    resuming:()=>pending};
})();
