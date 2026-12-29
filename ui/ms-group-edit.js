"use strict";

// Discovery is read-only. Only a separate, explicit choice for the selected
// group can start the broader Microsoft permission flow.
const MsGroupEdit=(()=>{
  function el(tag,cls="",label=""){
    const node=document.createElement(tag);node.className=cls;node.textContent=label;return node;
  }
  function connect(box,tenant,directory,access,app){
    const group=box.querySelector("#ms-group"),id=box.querySelector("#ms-group-id");
    const panel=el("div","ms-meet-box");
    const field=el("label","field",tr("Gruppenname oder E-Mail-Adresse"));
    const term=el("input");
    term.id="ms-group-term";term.maxLength=100;term.autocomplete="off";term.spellcheck=false;
    field.append(term);
    const results=el("select");
    results.id="ms-group-results";
    const choices=el("label","field ms-group-id",tr("Gruppe auswählen"));
    choices.append(results);choices.hidden=true;
    const message=el("small","dialog-detail");message.setAttribute("role","status");
    const write=el("input");
    write.type="checkbox";write.id="ms-group-write";
    const option=el("label","book-default ms-meet-option");
    option.append(write,el("span","",tr("Termine dieser Gruppe anlegen, bearbeiten, verschieben und löschen")));
    const details=el("small","dialog-detail",tr("Zum Bearbeiten fordert Microsoft Group.ReadWrite.All an. Diese Berechtigung gilt auch für weitere Gruppen. Sioni nutzt sie nur für den gewählten Gruppenkalender."));
    const edit=el("div","ms-meet-box");edit.append(option,details);
    const submit=button(tr("Gruppen bei Microsoft suchen"),"search",search);
    submit.id="ms-group-search";
    panel.append(field,submit,message,choices);
    id.closest("label").before(panel);
    id.closest("label").after(edit);

    let readSession="",revision=0,busy=false;
    const selected=()=>group.checked && tenant.value==="organizations";
    function allowEdit(){
      write.disabled=!selected() || !id.value.trim() || !id.validity.valid || busy;
      if(write.disabled)write.checked=false;
      if(selected())access.value=write.checked?"write":"read";
    }
    function reset(event){
      revision++;
      readSession="";
      choices.hidden=true;
      results.replaceChildren();
      write.checked=false;
      message.textContent="";
      edit.hidden=panel.hidden=!selected();
      if(selected() && event?.target!==app)id.value="";
      allowEdit();
    }
    async function search(){
      if(busy || !selected())return;
      if(!term.value.trim()){
        message.textContent=tr("Bitte einen Gruppennamen oder eine E-Mail-Adresse eingeben.");
        term.focus();return;
      }
      if(!directory.reportValidity())return;
      const snapshot=++revision;
      const args={group_search:true,term:term.value.trim(),tenant:directory.value.trim()||tenant.value,
        client_id:app.value.trim(),...(readSession?{group_read_session:readSession}:{})};
      readSession="";
      busy=true;submit.disabled=true;
      choices.hidden=true;
      id.value="";id.readOnly=true;
      allowEdit();
      message.textContent=tr("Gruppen werden gesucht …");
      try{
        const result=await job("msCalendarLogin",args,tr("Gruppen bei Microsoft suchen"));
        if(!box.isConnected || snapshot!==revision || AppLock.locked)return;
        readSession=result.session||"";
        const found=result.groups||[];
        results.replaceChildren(new Option(tr("Gruppe auswählen"),""));
        for(const row of found)
          results.add(new Option([row.name,row.email].filter(Boolean).join(" · "),row.id));
        choices.hidden=!found.length;
        message.textContent=result.more?tr("Es gibt weitere Treffer. Bitte die Suche eingrenzen."):
          found.length?"":tr("Keine passende Microsoft-365-Gruppe gefunden.");
        if(found.length)results.focus();
      }catch(e){
        if(snapshot===revision && box.isConnected)message.textContent=e.message;
      }finally{
        busy=false;submit.disabled=false;id.readOnly=false;
        allowEdit();
      }
    }
    term.addEventListener("keydown",ev=>{
      if(ev.key==="Enter"&&!ev.isComposing){ev.preventDefault();submit.click();}
    });
    term.addEventListener("input",()=>{
      revision++;choices.hidden=true;id.value="";allowEdit();message.textContent="";
    });
    results.addEventListener("change",()=>{
      id.value=results.value;
      write.checked=false;allowEdit();
    });
    id.addEventListener("input",()=>{
      results.value="";write.checked=false;allowEdit();
    });
    write.addEventListener("change",allowEdit);
    directory.addEventListener("input",reset);
    app.addEventListener("input",reset);
    tenant.addEventListener("change",reset);
    group.addEventListener("change",()=>{reset();if(selected())term.focus();});
    reset();
    return ()=>{
      if(!selected())return {};
      if(busy || !id.value.trim() || !id.validity.valid)throw Error(tr("Bitte die Gruppen-ID prüfen."));
      const options=write.checked && !write.disabled ?
        {write:true,group_write_confirmed:true} :
        {write:false,...(readSession?{group_read_session:readSession}:{})};
      // Read authorizations are single-use, and never upgrade to edit access.
      readSession="";
      return options;
    };
  }
  function editor(body,x,pick){
    const note=el("p","dialog-detail ms-group-editor",
      tr("Dieser Termin ist für die Gruppe sichtbar. Gruppenkalender unterstützen Einzeltermine ohne Gäste und ohne Microsoft-Erinnerung."));
    const target=pick?.closest("label")||body.querySelector("#i-title")?.closest("label");
    if(!target)return;
    target.after(note);
    function update(){
      const key=pick?.value||"dav:"+x.dav_source;
      note.hidden=!(state.davSources||[]).some(s=>key==="dav:"+s.id &&
        s.ms_editable===1 && s.ms_calendar?.startsWith("group:"));
    }
    pick?.addEventListener("change",update);update();
  }
  function writable(row){
    return (state.davSources||[]).some(s=>s.id===row.sourceId && s.ms_editable===1 &&
      s.ms_calendar?.startsWith("group:"));
  }
  async function move(row,where){
    if(!writable(row)||where.duplicate||AppLock.locked)return;
    const source=await call("eventById",{id:row.id});
    if(!source || source.dav_source!==row.sourceId || !source.dav_etag ||
        Date.parse(source.start)!==row.begin || Date.parse(source.end)!==row.end)
      throw Error(tr("Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut."));
    if(JSON.parse(source.metadata||"{}").ms_readonly)
      throw Error(tr("Serien und Besprechungen bitte in Outlook bearbeiten."));
    if(AppLock.locked||state.page!=="events"||document.querySelector("dialog[open]"))return;
    await Forms.item("events",row.id);
    const dialog=document.querySelector("#dialog[open]");
    if(!dialog?.querySelector(".ms-group-editor:not([hidden])"))return;
    const clock=instant=>{
      const date=new Date(instant);
      return Planner.iso(date)+"T"+[date.getHours(),date.getMinutes()].map(n=>String(n).padStart(2,"0")).join(":");
    };
    for(const [name,value] of [["start",where.begin],["end",where.end]]){
      const field=dialog.querySelector("#i-"+name);
      if(!field||field.disabled)return;
      field.value=clock(value);
      for(const type of ["input","change"])field.dispatchEvent(new Event(type,{bubbles:true}));
    }
  }
  return {connect,editor,writable,move};
})();
