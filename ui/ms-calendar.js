"use strict";
const MicrosoftCalendar=(()=>{
  const node=(tag,cls,text)=>{
    const e=document.createElement(tag);
    if(cls)e.className=cls;
    if(text!==undefined)e.textContent=text;
    return e;
  };
  const kind=id=>(state.davSources||[]).find(s=>s.id===Number(id)&&s.ms_calendar);
  function field(box,label,control){
    const row=node("label","field",tr(label));
    row.append(control); box.append(row); return control;
  }
  function accessLabel(book){return tr(book.editable?"Lesen und bearbeiten":"Nur lesen");}
  function connect(){
    const box=node("div","share-form");
    box.append(node("p","dialog-detail",tr("Wähle Kalender aus deinem Microsoft-Konto. Die Anmeldung öffnet sich im Browser.")));
    const tenant=field(box,"Kontotyp",node("select"));
    tenant.add(new Option(tr("Geschäfts- oder Schulkonto"),"organizations"));
    tenant.add(new Option(tr("Privates Microsoft-Konto"),"consumers"));
    const directory=field(box,"Mandanten-ID (optional)",node("input"));
    directory.autocomplete="off";directory.spellcheck=false;
    directory.pattern="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}";
    directory.placeholder=tr("Für Apps mit nur einem Mandanten");
    tenant.addEventListener("change",()=>{
      directory.disabled=tenant.value==="consumers";
      directory.closest("label").hidden=directory.disabled;
    });
    const access=field(box,"Zugriff",node("select"));
    access.add(new Option(tr("Lesen und bearbeiten"),"write"));
    access.add(new Option(tr("Nur lesen"),"read"));
    const groupId=MsMeet.group(box,tenant,directory,access);
    const app=field(box,"Anwendungs-ID (Client-ID)",node("input"));app.autocomplete="off";app.spellcheck=false;
    const groupAccess=MsGroupEdit.connect(box,tenant,directory,access,app);
    box.append(node("small","dialog-detail",tr("Beim ersten Verbinden die Client-ID deiner registrierten Desktop-App eingeben. Eine gespeicherte ID wird wiederverwendet.")));
    modal(tr("Microsoft 365 / Outlook.com"),box,async()=>{
      const result=await job("msCalendarLogin",{group_id:groupId(),tenant:tenant.value==="organizations"?(directory.value.trim()||tenant.value):tenant.value,write:access.value==="write",client_id:app.value.trim(),...groupAccess()},tr("Mit Microsoft anmelden"));
      if(box.isConnected && document.querySelector("#dialog").open)choose(result);
      return false;
    },tr("Mit Microsoft anmelden"));
  }
  function choose(result){
    const box=node("div","ms-pick-list");
    box.append(node("p","dialog-detail",result.account));
    if(!result.calendars.length){box.append(node("p","",tr("In diesem Konto sind keine Kalender verfügbar.")));modal(tr("Kalender auswählen"),box);return;}
    const inputs=[];
    for(const book of result.calendars){
      const label=node("label","ms-pick"),input=node("input"),details=node("span");
      input.type="checkbox";input.value=book.id;
      input.checked=result.calendars.length===1;
      details.append(node("strong","",book.name),node("small","",[book.owner,accessLabel(book)].filter(Boolean).join(" · ")));
      inputs.push(input);label.append(input,details);box.append(label);
    }
    modal(tr("Kalender auswählen"),box,async()=>{
      const ids=inputs.filter(e=>e.checked).map(e=>e.value);
      if(!ids.length)throw Error(tr("Bitte mindestens einen Kalender auswählen."));
      const sources=await call("msCalendarInstall",{session:result.session,ids});
      formDone();await snap();
      for(const id of sources)await Forms.syncCollections(id);
      if(state.page==="events"||state.page==="settings")await Forms.section(state.page);
    },tr("Verbinden"));
  }
  const pending=new Map(),recent=new Map();
  async function fetchWindow(id,from,until){
    const key=[id,from,until].join("|");
    if(pending.has(key))return pending.get(key);
    const last=recent.get(key);
    if(last && Date.now()-last.at < (last.error?30000:180000)){
      if(last.error)throw Error(last.error);
      return 0;
    }
    const promise=call("msCalendarRange",{id,from,until}).then(async count=>{
      recent.set(key,{at:Date.now()});
      if(count)await snap();
      return count;
    }).catch(e=>{recent.set(key,{at:Date.now(),error:e.message});throw e;}).finally(()=>pending.delete(key));
    if(recent.size>128)recent.delete(recent.keys().next().value);
    pending.set(key,promise);return promise;
  }
  async function refreshWindow(view,sources,from,until,onChange,showIssue){
    const updates=sources.filter(book=>book.visible&&kind(book.dav));
    if(!updates.length)return;
    let changed=false;
    for(const book of updates){
      if(!view.isConnected)return;
      try{changed=!!(await fetchWindow(book.dav,from,until))||changed;}
      catch(e){if(view.isConnected)showIssue(book.name+" · "+e.message);}
    }
    if(changed&&view.isConnected)await onChange();
  }
  function prepare(data){
    if(!kind(data.dav_source))return;
    data.ms_zone=Intl.DateTimeFormat().resolvedOptions().timeZone||"UTC";
    if(!data.all_day)for(const k of ["start","end"]){
      if(!data[k]&&k==="end")data.end=data.start;
      data[k]=new Date(data[k]).toISOString().replace(/\.000Z$/,"Z");
    }
  }
  function editor(body,x){
    const source=kind(x.dav_source),pick=body.querySelector("#i-book"),repeat=body.querySelector("#i-recurrence");
    if (!source && !pick)return false;
    let meta={};try{meta=JSON.parse(x.metadata||"{}");}catch{}
    MsGroupEdit.editor(body,x,pick);
    MsMeet.editor(body,x,meta);
    const readOnly=source&&(source.ms_editable===0||meta.ms_readonly);
    if(readOnly){
      for(const e of body.querySelectorAll("input:not(.ms-join),textarea,select"))e.disabled=true;
      document.querySelector("#dialog .submit").hidden=true;
      document.querySelector("#dialog h2").textContent=tr("Termin");
      body.prepend(node("p","dialog-detail",tr(source.ms_editable===0?"Dieser Kalender ist schreibgeschützt.":"Serien und Besprechungen bitte in Outlook bearbeiten.")));
      return true;
    }
    if(repeat){
      const update=()=>{
        const id=pick?.value.startsWith("dav:")?Number(pick.value.slice(4)):x.dav_source;
        if(x.review_followup || kind(id)){repeat.disabled=true;repeat.value="";}else repeat.disabled=false;
      };
      pick?.addEventListener("change",update);update();
    }
    if(source && x.id){
      body.append(button(tr("Termin löschen"),"trash",()=>confirmBox(tr("Termin löschen"),
        tr("„{title}“ aus diesem Kalender löschen?",{title:x.title}),async()=>{
          await call("deleteItem",{table:"events",id:x.id,dav_etag:x.dav_etag});
          await snap();if(state.page==="events")await Forms.section("events");
        },tr("Löschen")),"event-delete"));
    }
    return !!source;
  }
  function scheduleFields(previous, refresh) {
    const box=node("details","availability-exchange");
    const summary=node("summary");
    summary.insertAdjacentHTML("beforeend",icon("contacts"));
    summary.append(node("span","",tr("Microsoft 365 · Personen und Räume")));
    box.append(summary);
    const body=node("div","exchange-body"), message=node("p","dialog-detail");
    message.setAttribute("role","status");
    const account=field(body,"Geschäfts- oder Schulkonto",node("select"));
    const entries=field(body,"E-Mail-Adressen von Personen oder Räumen",node("textarea"));
    entries.rows=2; entries.spellcheck=false; entries.autocomplete="off";
    const hint=node("small","dialog-detail",tr("Mehrere Adressen mit Komma oder Zeilenumbruch trennen."));
    const check=button(tr("Verfügbarkeit prüfen"),"clock",()=>{
      if(!entries.value.trim()) {entries.focus();return;}
      const addresses=[...new Set(entries.value.split(/[,;\n]+/).map(v=>v.trim().toLowerCase()).filter(Boolean))];
      if(!addresses.length || addresses.length>20) {
        approved=null; refresh();
        message.textContent=tr("Bitte 1 bis 20 gültige E-Mail-Adressen für Personen oder Räume eingeben.");
        return;
      }
      approved={id:Number(account.value),account:account.selectedOptions[0].text,addresses};
      message.textContent="";refresh(true);
    },"exchange-check");
    body.append(hint,check);
    body.hidden=true;
    const clear=button(tr("Ohne diese Adressen fortfahren"),"close",()=>{
      entries.value="";approved=null;clear.hidden=true;refresh();
    });
    clear.hidden=true;box.append(body,message,clear);
    let approved=null,loading=null,loaded=false;
    const dirty=()=>!!entries.value.trim() && !approved;
    async function loadAccounts() {
      if(loaded || loading)return loading;
      message.textContent=tr("Microsoft-Konten werden geladen …");
      loading=(async()=>{
        try {
          const result=await call("msScheduleAccounts");
          for(const item of result.accounts) account.add(new Option(item.address,item.id));
          loaded=true;body.hidden=!account.length;
          if(previous) {
            const choice=[...account.options].find(o=>Number(o.value)===previous.id && o.text===previous.account);
            entries.value=previous.addresses.join(", ");
            if(choice) { account.value=choice.value;approved=previous; }
          }
          clear.hidden=!!account.length || !entries.value.trim();
          message.textContent=account.length?"":result.reconnect?tr("Bitte erneut mit Microsoft anmelden."):tr("Verbinde unter „Kalender verbinden“ ein Microsoft-365-Geschäfts- oder Schulkonto.");
        } catch(e) {message.textContent=e.message;clear.hidden=!entries.value.trim();}
        finally {loading=null;}
      })();
      return loading;
    }
    function edited(){approved=null;message.textContent="";refresh();}
    entries.oninput=edited;account.onchange=edited;
    box.addEventListener("toggle",()=>{if(box.open)void loadAccounts();});
    if(previous){box.open=true;entries.value=previous.addresses.join(", ");}
    return {box,init:()=>previous?loadAccounts():null, selection:()=>approved,dirty};
  }
  return {connect,kind,prepare,editor,refreshWindow,scheduleFields};
})();
