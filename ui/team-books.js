"use strict";
// A group changes only the current profile's display, including read-only sources.
const TeamBooks=(()=>{
  function element(tag,cls="",text=""){
    const node=document.createElement(tag);
    if(cls)node.className=cls;
    node.textContent=text;
    return node;
  }
  let busy=false;
  async function change(teams,op,args={}) {
    if(busy || AppLock.locked)return false;
    busy=true;
    const side=$(".calendar-side"),mobile=side?.classList.contains("mobile-open");
    const page=side?.closest(".calendar-page"),top=page?.scrollTop;
    try {
      await call("teamBooks",{op,revision:teams.revision,...args});
      if(AppLock.locked || state.page!=="events")return;
      // A team may span multiple incoming share categories. Reset the separate
      // category selector through its existing handler to keep both views in sync.
      const filter=$(".calendar-group-filter");
      if(filter && filter.value!=="Alle" && !["save","delete"].includes(op)){
        filter.value="Alle";
        await filter.onchange();
      }else await Forms.section("events");
      if(mobile && !$(".calendar-side")?.classList.contains("mobile-open"))$(".calendar-page .mini-toggle")?.click();
      if(top && $(".calendar-page"))$(".calendar-page").scrollTop=top;
    }finally{busy=false;}
  }
  function edit(teams,sources,team) {
    const panel=element("div","team-editor");
    const label=element("label","field",tr("Gruppenname"));
    const name=element("input");
    name.required=true;name.maxLength=100;name.value=team?.name||"";
    label.append(name);
    const tools=element("div","toolrow");
    const list=element("div","team-source-list");
    const checked=new Set(team?team.keys:sources.filter(s=>s.visible).map(s=>s.key));
    const boxes=[];
    for(const source of sources) {
      const row=element("label","team-source");
      const check=element("input");check.type="checkbox";check.checked=checked.has(source.key);
      check.value=source.key;check.ariaLabel=source.name;
      row.style.setProperty("--book-color",source.color);
      const text=element("span","",source.name);
      const origin=source.share?source.share.peer:source.dav?
        (state.davSources.find(d=>d.id===source.dav)?.ms_calendar?tr("Microsoft 365 / Outlook.com"):"CalDAV"):tr("Lokal");
      text.append(element("small","",origin+(source.readOnly?" · "+tr("Schreibgeschützt"):"")));
      row.append(check,text);list.append(row);boxes.push(check);
    }
    function select(test){boxes.forEach((b,index)=>{b.checked=test(sources[index]);});}
    tools.append(button(tr("Sichtbare übernehmen"),"eye",()=>select(s=>s.visible)),
      button(tr("Alle auswählen"),"check",()=>select(()=>true)),
      button(tr("Auswahl aufheben"),"close",()=>select(()=>false)));
    panel.append(label,element("p","dialog-detail",tr("Die Gruppe steuert nur die Anzeige. Zugriffsrechte bleiben unverändert.")),tools,list);
    if(team?.missing)panel.append(element("p","dialog-detail",tr("Nicht mehr verfügbare Kalender werden beim Speichern entfernt.")));
    if(team)panel.append(button(tr("Kalendergruppe löschen"),"trash",()=>
      confirmBox(tr("Kalendergruppe löschen"),tr("„{name}“ entfernen? Alle Kalender und Termine bleiben erhalten.",{name:team.name}),
        ()=>change(teams,"delete",{id:team.id,confirmed:true}),tr("Löschen")),"book-retire"));
    modal(team?tr("Kalendergruppe bearbeiten"):tr("Neue Kalendergruppe"),panel,()=>{
      const keys=boxes.filter(b=>b.checked).map(b=>b.value);
      if(!keys.length)throw Error(tr("Wähle mindestens einen verfügbaren Kalender."));
      return change(teams,"save",{id:team?.id||0,name:name.value.trim(),keys});
    });
    name.focus();
  }
  function mount(view,teams,books){
    if(!teams)return;
    const available=new Set(teams.keys),sources=books.filter(s=>available.has(s.key));
    const bar=element("div","team-books");
    bar.setAttribute("role","group");bar.ariaLabel=tr("Kalendergruppen");
    const head=element("div","book-heading");
    head.append(element("h3","",tr("Kalendergruppen")),ib(tr("Neue Kalendergruppe"),"plus",()=>edit(teams,sources)));
    bar.append(head);
    const shown=new Set(sources.filter(s=>s.visible).map(s=>s.key));
    for(const team of teams.groups) {
      const row=element("div","team-row");
      row.dataset.team=team.id;
      const label=element("label","book-visible");
      const check=element("input");check.type="checkbox";
      check.ariaLabel=tr("Gruppe „{name}“ anzeigen",{name:team.name});
      const count=team.keys.filter(key=>shown.has(key)).length;
      check.disabled=!team.keys.length;
      check.checked=count>0 && count===team.keys.length;
      check.indeterminate=count>0 && !check.checked;
      const previous=[check.checked,check.indeterminate];
      check.onchange=wrap(async()=>{
        check.disabled=true;
        try{await change(teams,check.checked?"show":"hide",{id:team.id});}
        finally{if(row.isConnected){check.disabled=false;[check.checked,check.indeterminate]=previous;}}
      });
      label.title=team.name+" · "+count+"/"+team.keys.length;
      label.append(check,element("span","cut",team.name));
      const only=ib(tr("Nur „{name}“ anzeigen",{name:team.name}),"filter",()=>change(teams,"only",{id:team.id}));
      only.disabled=check.disabled;
      row.append(label,only,ib(tr("Gruppe „{name}“ bearbeiten",{name:team.name}),"edit",()=>edit(teams,sources,team)));
      bar.append(row);
      if(team.missing)bar.append(element("small","team-missing",tr("Kalender nicht mehr verfügbar: {count}",{count:I18n.number(team.missing)})));
    }
    const actions=element("div","team-actions");
    const all=ib(tr("Alle Kalender einblenden"),"eye",()=>change(teams,"showAll"));
    const none=ib(tr("Alle Kalender ausblenden"),"eye_off",()=>change(teams,"hideAll"));
    const restore=ib(tr("Vorherige Kalenderauswahl wiederherstellen"),"undo",()=>change(teams,"restore"));
    all.disabled=shown.size===sources.length && !$(".calendar-group-filter");
    none.disabled=!shown.size;
    restore.disabled=!teams.restore;
    actions.append(all,none,restore);bar.append(actions);view.append(bar);
  }
  return {mount};
})();
