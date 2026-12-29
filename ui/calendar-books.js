"use strict";
const CalendarBooks = (() => {
  const tones=["#68a8f6","#58bda4","#c58edf","#e7ac65","#75bddb","#df8f9f","#a3bd72","#999aeb"];
  let catalog={local:[],appearance:[],layout:"auto"};
  const el=(tag,cls,text)=>{const e=document.createElement(tag);if(cls)e.className=cls;if(text!==undefined)e.textContent=text;return e;};
  const load=async()=>{catalog=await call("calendarBooks");rank=new Map(catalog.order.map((key,i)=>[key,i]));catalog.local.sort((a,b)=>position("local:"+a.id)-position("local:"+b.id));};
  let rank=new Map();
  const local=()=>catalog.local;
  function position(key){return rank.get(key) ?? Number.MAX_SAFE_INTEGER;}
  function all(allShares=false) {
    const appearance=new Map(catalog.appearance.map(p=>[p.key,p]));
    const sources=[{key:"main",name:I18n.translate("Mein Kalender"),color:tones[0]},
      ...catalog.local.map(c=>({key:"local:"+c.id,name:c.name,color:tones[c.id%tones.length],local:c.id})),
      ...(state.davSources||[]).filter(c=>c.kind==="events").map(c=>({key:"dav:"+c.id,name:c.name,color:tones[(c.id+2)%tones.length],dav:c.id,group:c.ms_calendar?.startsWith("group:"),readOnly:c.ms_editable===0})),
      ...(allShares?CalendarShare.allIncoming():CalendarShare.incoming()).map(s=>({key:"share:"+s.id,name:CalendarShare.label(s),color:CalendarShare.color(-s.id),share:s}))];
    return sources.sort((a,b)=>position(a.key)-position(b.key)).map(s=>{
      const a=appearance.get(s.key);
      return {...s,color:a?.color||s.color,readOnly:!!s.share || s.readOnly===true,visible:s.share?!!s.share.visible:a?.visible!==0};
    });
  }
  const keyFor=row=>row.shared?"share:"+(-row.sourceId):row.sourceId?"dav:"+row.sourceId:row.localCalendar?"local:"+row.localCalendar:"main";
  function target(book) {
    if(!book||book.readOnly){
      const editable=all().filter(s=>!s.readOnly),visible=editable.filter(s=>s.visible);
      book=visible.length===1?visible[0]:editable.find(s=>s.key===catalog.default);
    }
    return {local_calendar:book?.local||null,dav_source:book?.dav||0};
  }
  async function changed(args) {
    await call("changeCalendar",args);
    if(state.page==="events")await Forms.section("events");
  }
  function edit(source=null) {
    const panel=el("div","book-editor"),color=el("input"),swatches=el("div","book-swatches");
    const canName=!source||!!source.local;
    let name;
    if(canName){const label=el("label","field",I18n.translate("Kalendername"));name=el("input");name.required=true;name.maxLength=100;name.value=source?.name||"";name.placeholder=I18n.translate("z. B. Familie");label.append(name);panel.append(label);}
    else panel.append(el("p","book-editor-name",source.name));
    const label=el("label","field",I18n.translate("Kalenderfarbe"));color.type="color";color.value=source?.color||tones[(catalog.local.length+1)%tones.length];label.append(color);
    const group=el("div","book-color-field");group.append(label,swatches);panel.append(group);
    const names=[I18n.translate("Blau"),I18n.translate("Jade"),I18n.translate("Flieder"),I18n.translate("Bernstein"),I18n.translate("Türkis"),I18n.translate("Rose"),I18n.translate("Grün"),I18n.translate("Violett")];
    function selectColor(value){color.value=value;for(const b of swatches.children)b.setAttribute("aria-pressed",String(b.dataset.tone===value));}
    tones.forEach((value,i)=>{
      const b=button(names[i],"",()=>selectColor(value),"book-swatch");
      b.title=names[i];b.textContent="";b.dataset.tone=value;b.style.setProperty("--book-color",value);swatches.append(b);
    });
    selectColor(color.value);color.oninput=()=>selectColor(color.value);
    const preferred=el("input");preferred.type="checkbox";preferred.checked=catalog.default===(source?.key||"");
    if(!source?.readOnly){
      const row=el("label","book-default");row.append(preferred,el("span","",tr("Als Standard für neue Termine verwenden")));
      if(preferred.checked)preferred.disabled=true;
      panel.append(row);
    }
    if(source?.local){
      panel.append(button(tr("Kalender auflösen"),"trash",()=>removeBook(source),"book-retire"));
    }
    const saveTeams=MsMeet.settings(panel,source);
    modal(source?I18n.translate("Kalender anpassen"):I18n.translate("Neuer lokaler Kalender"),panel,async()=>{if(saveTeams)await saveTeams();await changed({key:source?.key||"",color:color.value,default:preferred.checked,...(name?{name:name.value.trim()}:{})});},source?I18n.translate("Speichern"):I18n.translate("Kalender anlegen"));
    (name||color).focus();
  }
  function layout(sources) {
    return catalog.layout==="auto" ? (sources.some(s=>s.share&&s.visible)?"comparison":"together") : catalog.layout;
  }
  function controls(view,sources) {
    const bar=el("div","calendar-books");bar.setAttribute("role","group");bar.ariaLabel=I18n.translate("Meine Kalender");
    const head=el("div","book-heading"),add=button(I18n.translate("Kalender"),"plus",()=>edit(),"book-add");
    add.title=add.ariaLabel=tr("Lokalen Kalender hinzufügen");
    head.append(el("h3","",I18n.translate("Meine Kalender")),add);
    const list=el("div","book-list");
    for(const s of sources){
      const entry=el("div","book-chip");entry.dataset.bookKey=s.key;entry.style.setProperty("--book-color",s.color);
      const label=el("label","book-visible"),check=el("input");check.type="checkbox";check.checked=s.visible;check.ariaLabel=tr("{calendar} anzeigen",{calendar:s.name});
      label.title=tr("{calendar} ein- oder ausblenden",{calendar:s.name});if(s.group)label.title+=" · "+tr(s.readOnly?"Microsoft-365-Gruppenkalender (nur lesen)":"Microsoft-365-Gruppenkalender");label.append(check,el("span","cut",s.name));
      check.onchange=wrap(async()=>{check.disabled=true;try{
        if(s.share)await CalendarShare.act(s.share.id,"visibility",check.checked);
        else await changed({key:s.key,visible:check.checked});
      }catch(e){check.checked=s.visible;throw e;}finally{check.disabled=false;}});
      if(s.key===(catalog.default||"main")){
        const mark=el("span","book-default-mark");mark.innerHTML=icon("check");mark.title=tr("Standardkalender");mark.setAttribute("aria-label",mark.title);label.append(mark);
      }
      const tune=button(tr("Kalender anpassen")+" · "+s.name,"",()=>edit(s),"book-tint");tune.textContent="";tune.title=tr("Kalender anpassen")+" · "+s.name;tune.style.setProperty("--book-color",s.color);
      const grip=ib(tr("Position von „{calendar}“ ändern",{calendar:s.name}),"grip",()=>positionDialog(s,sources));
      grip.classList.add("book-grip");grip.draggable=true;
      grip.title+=tr(" · Zum Sortieren ziehen (Alt+↑ / Alt+↓)");
      grip.setAttribute("aria-keyshortcuts","Alt+ArrowUp Alt+ArrowDown");
      entry.append(grip,label,tune);list.append(entry);
    }

    bindOrder(list,sources);
    const mode=el("select","book-mode");mode.ariaLabel=I18n.translate("Kalenderdarstellung");
    for(const [v,n] of [["together",I18n.translate("Überlagert")],["beside",I18n.translate("Nebeneinander")],["comparison",I18n.translate("Vergleichsliste")],["timeline",tr("Zeitplan")]])mode.add(new Option(n,v));
    mode.value=layout(sources);mode.onchange=wrap(()=>changed({layout:mode.value}));
    bar.append(head,list,button(tr("Kalender verbinden"),"link",connect,"book-connect"),mode);view.append(bar);
    if(catalog.teams)TeamBooks.mount(view,catalog.teams,all(true));
  }
  async function reorder(book,anchor,side){
    if(!anchor || anchor.key===book.key)return;
    await call("reorderCalendar",{key:book.key,anchor:anchor.key,side});
    if(state.page!=="events")return;
    await Forms.section("events");
    const refocus=()=>document.querySelector('[data-book-key="'+CSS.escape(book.key)+'"] .book-grip')?.focus({preventScroll:true});
    const dialog=document.querySelector("#dialog");
    if(dialog.open)dialog.addEventListener("close",refocus,{once:true});else refocus();
  }

  function positionDialog(book,sources){
    const others=sources.filter(s=>s.key!==book.key);
    if(!others.length)return;
    const field=el("label","field",tr("Position")),select=el("select");
    select.ariaLabel=tr("Position");
    for(const other of others)select.add(new Option(tr("Vor „{calendar}“",{calendar:other.name}),other.key));
    select.add(new Option(tr("Am Ende"),""));
    select.value=sources[sources.indexOf(book)+1]?.key||"";
    field.append(select);
    modal(tr("Position von „{calendar}“ ändern",{calendar:book.name}),field,async()=>{
      const anchor=others.find(other=>other.key===select.value)||others.at(-1);
      await reorder(book,anchor,select.value?"before":"after");
    });
    select.focus();
  }

  function bindOrder(list,sources){
    if(sources.length<2){list.querySelector(".book-grip")?.setAttribute("disabled","");return;}
    let dragged=null,marker=null;
    function clear(){
      marker?.classList.remove("book-drop-before","book-drop-after");marker=null;
    }
    function hit(event){
      const row=event.target.closest(".book-chip");
      if(!dragged || !row || row===dragged)return null;
      const box=row.getBoundingClientRect();
      return {row,side:event.clientY<box.top+box.height/2?"before":"after"};
    }
    const sourceFor=row=>sources.find(s=>s.key===row.dataset.bookKey);
    list.addEventListener("keydown",event=>{
      if(!event.altKey || !["ArrowUp","ArrowDown"].includes(event.key) || !event.target.closest(".book-grip"))return;
      event.preventDefault();
      if(event.repeat)return;
      const book=sourceFor(event.target.closest(".book-chip")),up=event.key==="ArrowUp";
      const neighbor=sources[sources.indexOf(book)+(up?-1:1)];
      if(neighbor)reorder(book,neighbor,up?"before":"after").catch(showError);
    });
    list.addEventListener("dragstart",event=>{
      if(!event.target.closest(".book-grip") || !event.dataTransfer)return;
      dragged=event.target.closest(".book-chip");event.dataTransfer.effectAllowed="move";
      event.dataTransfer.setData("application/x-sioni-calendar",dragged.dataset.bookKey);
      event.dataTransfer.setDragImage(dragged,12,12);dragged.classList.add("book-dragging");
    });
    list.addEventListener("dragover",event=>{
      if(!dragged)return;
      event.preventDefault();const target=hit(event);clear();
      if(target){marker=target.row;marker.classList.add("book-drop-"+target.side);}
      event.dataTransfer.dropEffect=target?"move":"none";
    });
    list.addEventListener("dragleave",event=>{if(!list.contains(event.relatedTarget))clear();});
    list.addEventListener("dragend",()=>{clear();dragged?.classList.remove("book-dragging");dragged=null;});
    list.addEventListener("drop",event=>{
      if(!dragged)return;
      event.preventDefault();const target=hit(event),book=sourceFor(dragged);
      clear();dragged.classList.remove("book-dragging");dragged=null;
      if(target)reorder(book,sourceFor(target.row),target.side).catch(showError);
    });
  }

  function audience(key){
    const code=key==="main"?0:-Number(key.split(":")[1]);
    return (catalog.outgoing||[]).filter(s=>s.source===code).map(s=>s.id);
  }

  function moveHint(hint,key,changing,series=false){
    const notes=[];
    if(changing){
      if(series)notes.push(tr("Alle Vorkommen und Ausnahmen dieser Serie wechseln gemeinsam den Kalender."));
      if(audience(key).length)notes.push(tr("Der Zielkalender ist freigegeben. Seine Empfänger können die übernommenen Termine sehen."));
      if(all().find(b=>b.key===key)?.visible===false)notes.push(tr("Der Zielkalender ist in deiner Ansicht ausgeblendet."));
    }
    hint.textContent=notes.join(" ");hint.hidden=!notes.length;
  }

  function targetPicker(panel,source,show,series=false){
    const localBooks=all().filter(b=>(b.key==="main" || b.local) && b.key!==source);
    if(!localBooks.length)throw Error(tr("Bitte einen anderen Kalender wählen."));
    const field=el("label","field",tr("Zielkalender")),select=el("select"),hint=el("p","dialog-detail book-move-hint");
    select.ariaLabel=tr("Zielkalender");
    for(const book of localBooks)select.add(new Option(book.name,book.key));
    select.value=(localBooks.find(b=>b.key===catalog.default)||localBooks.find(b=>b.key==="main")||localBooks[0]).key;
    field.append(select);panel.append(field,hint);field.hidden=!show;
    let expected;
    const update=()=>{expected=audience(select.value);moveHint(hint,select.value,show,series);};
    select.addEventListener("change",update);update();
    return {select,audience:()=>expected};
  }

  async function moveEvent(row){
    await load();
    const source=keyFor(row),panel=el("div","book-editor");
    panel.append(el("strong","book-editor-name",row.title));
    const target=targetPicker(panel,source,true,row.series),select=target.select;
    modal(tr("Termin verschieben"),panel,async()=>{
      const original=row.series?null:await call("eventById",{id:row.id});
      await call("moveCalendarEvent",{id:row.id,from:source,target:select.value,audience:target.audience()});
      if(original)await CalendarActions.saved(original,row.id);
      await snap();if(state.page==="events")await Forms.section("events");
      notify(tr("Verschoben nach „{calendar}“.",{calendar:select.selectedOptions[0].text}));
    },tr("Verschieben"));
    select.focus();
  }

  async function removeBook(source){
    const [preview]=await Promise.all([call("calendarRemovalInfo",{key:source.key}),load()]);
    const panel=el("div","book-editor");
    panel.append(el("p","book-editor-name",tr("Gespeicherte Termineinträge in „{calendar}“",{calendar:preview.name})+" · "+preview.events));
    if(preview.events)panel.append(el("p","dialog-detail",tr("Alle Termine werden vor dem Auflösen in den gewählten Kalender verschoben.")));
    if(preview.shares.length)panel.append(el("p","dialog-detail",tr("Die bisherigen Freigaben dieses Kalenders werden beendet.")));
    const target=targetPicker(panel,source.key,preview.events>0 || preview.default),select=target.select;
    if(preview.default)panel.append(el("p","dialog-detail",tr("Der Zielkalender wird dein neuer Standardkalender.")));
    modal(tr("„{calendar}“ auflösen",{calendar:preview.name}),panel,async()=>{
      await call("removeLocalCalendar",{key:source.key,target:select.value,preview,audience:target.audience()});
      await snap();
      if(state.page==="events")await Forms.section("events");
      if(preview.shares.length)CalendarShare.tick(true,false).catch(showError);
      notify(tr("„{calendar}“ wurde aufgelöst.",{calendar:preview.name}));
    },preview.events?tr("Termine übernehmen und Kalender auflösen"):tr("Kalender auflösen"));
  }

  function connect() {
    const box=el("div","calendar-connections");
    function choice(label,description,ico,action){
      const b=button(tr(label),ico,action,"calendar-connection");
      const text=el("span","");text.append(el("strong","",tr(label)),el("small","",tr(description)));
      b.replaceChildren(b.querySelector("svg"),text);box.append(b);
    }
    choice("Lokaler Kalender","Eigene Termine auf diesem Gerät verwalten.","calendar",()=>edit());
    choice("Teamkalender über CalDAV","Gemeinsame Termine auf dem Kalenderserver eurer Organisation bearbeiten.","link",()=>Forms.editCollection({kind:"events"}));
    choice("Microsoft 365 / Outlook.com","Mit Microsoft anmelden und eigene oder freigegebene Kalender auswählen.","calendar",()=>MicrosoftCalendar.connect());
    if(WorkGraph.hasAccounts())choice("Microsoft-Kalenderrechte","Freigaben und Stellvertretungen für den Hauptkalender verwalten.","share_calendar",()=>CalendarDelegates.open());
    choice("Per E-Mail freigeben","Einen eigenen Kalender für eine Person in Sioni zum Lesen freigeben.","share_calendar",()=>CalendarShare.invite());
    modal(tr("Kalender verbinden"),box);
  }
  return {load,all,local,keyFor,target,layout,controls,edit,connect,moveEvent,moveHint,audience};
})();
