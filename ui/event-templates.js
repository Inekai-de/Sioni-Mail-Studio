"use strict";
const EventTemplates=(()=>{
  const fields=["travel_before","preparation","travel_after","followup_minutes"];
  const civil=value=>Date.parse(value.length===10 ? value+"T00:00:00Z" : value+"Z");
  const add=(start,minutes,date)=>new Date(civil(start)+minutes*60000).toISOString().slice(0,date?10:16);
  function node(tag,text="",cls=""){
    const e=document.createElement(tag);e.className=cls;e.textContent=text;return e;
  }
  function bind(body,x) {
    if(x.invitation_organizer || x.ms_readonly || x.dav_source || x.meeting_organizer)return;
    const field=key=>body.querySelector("#i-"+key);
    const anchor=field("title")?.closest(".event-edit-title") || field("title")?.closest("label");
    if(!anchor || !field("start") || !field("end"))return;
    const panel=node("details","","event-presets"),box=node("div","","toolrow");
    panel.append(node("summary",tr("Terminvorlagen")),box);
    const choices=node("select"),name=node("input"),note=node("small","","dialog-detail");
    name.type="text";name.placeholder=tr("Name der Vorlage");
    name.setAttribute("aria-label",name.placeholder);
    choices.setAttribute("aria-label",tr("Terminvorlagen"));
    name.className="event-preset-name";choices.className="event-preset-select";
    note.setAttribute("role","status");
    let list=[],busy=false,armed=false;
    const selected=()=>list.find(row=>row.key===choices.value);
    const remove=button(tr("Löschen"),"trash",async()=>{
      if(!armed){armed=true;note.textContent=tr("Zum Entfernen der Vorlage erneut auf Löschen klicken.");return;}
      await refresh({op:"remove",key:choices.value});
    },"event-preset-remove");
    const save=button(tr("Als Vorlage speichern"),"save",async()=>{
      if(!name.value.trim()){name.focus();return;}
      const start=field("start").value,end=field("end").value,whole=field("all_day").checked;
      const duration=end?(civil(end)-civil(start))/60000+(whole?1440:0):whole?1440:30;
      if(!Number.isSafeInteger(duration)||duration<1){note.textContent=tr("Bitte die Vorlagendaten prüfen.");return;}
      const p={name:name.value.trim(),whole,duration,private:field("calendar_private")?.checked||false};
      for(const k of ["title","location","category","color","priority","reminder_minutes","second_minutes"]){
        const value=field(k)?.value??"";
        p[k]=["priority","reminder_minutes","second_minutes"].includes(k)&&value!=="original"?Number(value):value;
      }
      for(const k of fields)p[k]=Number(body.querySelector("#time-"+k)?.value||0);
      if(await refresh({op:"create",template:p})){
        name.value="";note.textContent=tr("Terminvorlage gespeichert.");
      }
    },"event-preset-save");
    function change(target,value) {
      if(!target)return;
      if(target.tagName==="SELECT" && !Array.from(target.options).some(o=>o.value===String(value))){
        const label=target.id.endsWith("_minutes")?value+tr(" Minuten vorher"):String(value);
        target.add(new Option(label,String(value)));
      }
      if(target.type==="checkbox"){
        if(target.checked===value)return;
        target.checked=value;
      }else target.value=value;
      target.dispatchEvent(new Event("input",{bubbles:true}));
      target.dispatchEvent(new Event("change",{bubbles:true}));
    }
    const use=button(tr("Übernehmen"),"check",()=>{
      const v=selected();if(!v || x.id)return;
      const start=field("start"),all=field("all_day");
      if(!start.value){start.focus();return;}
      change(all,v.whole);
      const end=add(start.value,v.duration-(v.whole?1440:0),v.whole);
      if(!v.whole){
        const local=new Date(end);
        if(Number.isNaN(+local)||local.getHours()!==Number(end.slice(11,13))){
          note.textContent=tr("Diese Uhrzeit entfällt durch die Zeitumstellung. Bitte wähle eine andere Uhrzeit.");return;
        }
      }
      change(field("end"),end);
      if(!field("title").value.trim())change(field("title"),v.title);
      for(const key of ["location","priority","color","category","reminder_minutes","second_minutes"])change(field(key),v[key]);
      if(v.private)change(field("calendar_private"),true);
      for(const k of fields)change(body.querySelector("#time-"+k),v[k]);
      panel.open=false;field("title").focus();
    },"event-preset-apply");
    function display(){
      armed=false;
      const v=selected();
      save.disabled=busy;choices.disabled=busy;
      use.disabled=busy||!v;remove.disabled=busy||!v;
      note.textContent=v?[v.title,EventEditor.spanText(v.duration),v.location,v.private?tr("Privat"):""].filter(Boolean).join(" · "):
        tr("Dauer, Ort, Farbe und Erinnerungen werden gespeichert. Gäste und Notizen werden nicht übernommen.");
    }
    async function refresh(args){
      if(busy)return false;
      busy=true;display();
      try{
        const result=await call("eventTemplates",args);
        if(!panel.isConnected||AppLock.locked)return false;
        list=result;
        choices.replaceChildren(new Option(tr("Vorlage auswählen"),""));
        for(const v of list)choices.add(new Option(v.name,v.key));
        if(args.op==="create")choices.value=list.at(-1).key;
        return true;
      }finally{busy=false;display();}
    }
    choices.onchange=display;name.oninput=()=>{if(armed)display();};
    name.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();e.stopPropagation();save.click();}};
    box.append(choices);if(!x.id)box.append(use);
    box.append(remove);
    const create=node("div","","toolrow");create.append(name,save);
    panel.append(create,note);
    panel.ontoggle=()=>{if(panel.open)refresh({op:"list"}).catch(showError);};
    anchor.after(panel);display();
  }
  return {bind};
})();
