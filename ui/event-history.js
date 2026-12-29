"use strict";
const EventHistory=(()=>{
  const text=(tag,content,cls="")=>{
    const node=document.createElement(tag);
    node.textContent=content;
    node.className=cls;
    return node;
  };
  const time=value=>/^\d{4}-\d{2}-\d{2}$/.test(value)
    ? new Date(value+"T12:00:00").toLocaleDateString(I18n.locale)
    : dateTime(value);
  async function open(event,done,offset=0){
    const trash=!event;
    const data=await call("eventHistory",{op:"list",event,offset});
    if(AppLock.locked)return;
    const headline=trash?tr("Kalenderpapierkorb"):tr("Änderungsverlauf");
    const panel=text("div","","event-history");
    const back=()=>open(event,done,offset);
    const page=change=>open(event,done,Math.max(0,offset+change));
    const props=id=>({id,revision:data.revision});
    if(!data.rows.length)panel.append(text("p",trash?tr("Der Kalenderpapierkorb ist leer."):tr("Keine früheren Fassungen vorhanden."),"dialog-detail"));
    else panel.append(text("p",trash?tr("Gelöschte eigene Termine bleiben hier bis zum endgültigen Löschen erhalten."):tr("Wähle eine frühere Fassung aus, um sie zu prüfen."),"dialog-detail"));
    async function preview(id){
      const entry=await call("eventHistory",{...props(id),op:"preview"});
      if(!panel.isConnected||AppLock.locked)return;
      const body=text("div","","event-history");
      body.append(text("strong",entry.title),text("div",[time(entry.start),entry.end?time(entry.end):""].filter(Boolean).join(" – ")));
      if(entry.count>1)body.append(text("div",tr("Terminserie")+" · "+entry.count));
      if(entry.location)body.append(text("div",tr("Ort")+" · "+entry.location));
      if(entry.category)body.append(text("div",tr("Kategorie")+" · "+entry.category));
      body.append(text("div",tr("Priorität")+" · "+EventEditor.level(entry.priority).label));
      if(entry.private)body.append(text("div",tr("Privat")));
      if(entry.reminder_minutes!=null || entry.second_minutes!=null){
        const durations=[entry.reminder_minutes,entry.second_minutes].filter(t=>t!=null)
          .map(t=>t===-1?tr("Aus"):t===0?tr("Bei Beginn"):EventEditor.spanText(t));
        body.append(text("div",tr("Erinnerung")+" · "+durations.join(" / ")));
      }
      if(entry.description)body.append(text("div",entry.description,"history-description"));
      const target=text("select",""),label=text("label",tr("Kalender"),"field");
      target.className="history-target";
      target.ariaLabel=tr("Kalender");
      const original=entry.local_calendar?"local:"+entry.local_calendar:"main";
      for(const book of CalendarBooks.all().filter(b=>!b.dav&&!b.share&&!b.readOnly))
        target.add(new Option(book.name,book.key));
      target.value=original;
      if(!target.value){
        target.add(new Option(tr("Bitte einen lokalen Kalender wählen."),""),0);
        target.value="";
      }
      target.required=true;
      label.append(target);
      const note=text("p","","dialog-detail");
      let audience=[];
      target.onchange=()=>{
        audience=target.value?CalendarBooks.audience(target.value):[];
        if(target.value)CalendarBooks.moveHint(note,target.value,true,entry.count>1);
        else note.textContent=tr("Der Kalender ist nicht mehr vorhanden.");
      };
      target.onchange();
      body.append(label,note);
      const tools=text("div","","toolrow");
      tools.append(button(tr("Zurück"),"chevron_left",back));
      if(trash)tools.append(button(tr("Endgültig löschen"),"trash",()=>{
        const message=text("div","","event-history");
        message.append(text("strong",entry.title),text("p",tr("Den Termin und alle früheren Fassungen endgültig löschen?")));
        modal(tr("Endgültig löschen"),message,async()=>{
          await call("eventHistory",{op:"discard",...props(id),confirmed:true});
          await done(entry.id);
          await open(0,done,data.rows.length===1?Math.max(0,offset-25):offset);
          return false;
        },tr("Endgültig löschen"));
      },"history-discard"));
      body.append(tools);
      modal(headline,body,async()=>{
        const key=target.value;
        if(!key)throw Error(tr("Bitte einen lokalen Kalender wählen."));
        await call("eventHistory",{op:"restore",...props(id),target:key,audiences:{[key]:audience},confirmed:true});
        await done(entry.id);
        notify(tr("Termin wiederhergestellt."));
      },tr("Wiederherstellen"));
    }
    for(const entry of data.rows){
      const row=button(entry.title+" · "+time(entry.starts),"",()=>preview(entry.id),"history-row");
      row.replaceChildren(text("strong",entry.title),
        text("span",time(entry.starts),"history-date"),
        text("small",(trash?tr("Gelöscht"):tr("Gesichert"))+" · "+dateTime(new Date(entry.stamp*1000).toISOString())));
      panel.append(row);
    }
    if(offset||data.more){
      const nav=text("div","","toolrow");
      if(offset)nav.append(button(tr("Zurück"),"chevron_left",()=>page(-25)));
      if(data.more)nav.append(button(tr("Weiter"),"chevron_right",()=>page(25)));
      panel.append(nav);
    }
    modal(headline,panel);
  }
  return {open};
})();
