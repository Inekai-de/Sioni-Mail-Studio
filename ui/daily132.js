"use strict";
const Daily132=(()=>{
  const request=(op,data={})=>call("daily132",{op,...data});
  const prefs=()=>state.prefs.daily132||{};
  const optionsValue=()=>({spam:true,...state.prefs.options134});
  function options(){
    const el=(tag,t)=>Object.assign(document.createElement(tag),{textContent:t});
    const pref=optionsValue(),box=document.createElement("div");
    box.append(el("h3",tr("Anzahl der Nachrichten anzeigen")));
    const fields={};
    for(const [k,name] of Object.entries({all:"Alle",unread:"Ungelesen",starred:"Markiert",spam:"Spam",flagTask:"Markierte E-Mails als Aufgaben übernehmen"})){
      const l=document.createElement("label"),i=fields[k]=document.createElement("input");
      i.type="checkbox";i.id="show134-"+k;i.checked=!!pref[k];l.append(i," "+tr(name));box.append(l);
    }
    const rules=document.createElement("textarea");rules.rows=5;rules.value=pref.rules||"";
    rules.placeholder="udn = und\nmfg = Mit freundlichen Grüßen";
    box.append(el("p",tr("Autokorrektur · eine Ersetzung pro Zeile, jeweils mit =")),rules);
    modal(tr("Zähler und Autokorrektur"),box,async()=>{
      const value={...optionsValue(),rules:rules.value};
      for(const [k,input] of Object.entries(fields))value[k]=input.checked;
      await call("setting",{key:"options134",value});state.prefs.options134=value;
      if(state.page==="mail")mail();
    });
  }
  async function counts(serial){
    const pref=optionsValue(),scopes={};
    const scope=state.tab==="spam"?(spamOrigin||{account:0,localScope:false,kind:"inbox",folder:0,filters:{},query:"",category:"",searchActive:false}):state;
    for(const key of ["all","unread","starred"]){
      if(pref[key])scopes[key]=args(0,{...state,...scope,tab:key==="all"?"":key});
    }
    if(!Object.keys(scopes).length)return;
    const values=await request("counters",{scopes});
    if(serial!==ticket)return;
    for(const [key,n] of Object.entries(values)){
      const b=$('.tabs [data-counter134="'+key+'"]');
      if(b)b.dataset.count=" "+n;
    }
  }
  function settings(){
    const p=prefs();
    const body=modal(tr("Nachrichtenliste und Offline-Speicher"),
      '<label>'+esc(tr("Zeilenabstand"))+'<select id="density132">'+["Kompakt","Normal","Großzügig"].map((x,i)=>'<option value="'+["compact","normal","roomy"][i]+'">'+esc(tr(x))+'</option>').join("")+'</select></label>'+
      '<label>'+esc(tr("Schriftgröße der Liste (px)"))+'<input type="number" min="10" max="20" required id="font132"></label>'+
      '<label><input id="alert132" type="checkbox"> '+esc(tr("Auf ungelesene Mails von Kontakten im Spam hinweisen"))+'</label>'+
      '<label>'+esc(tr("Persönliches Wörterbuch · eine Ausnahme pro Zeile"))+'<textarea id="dict132" rows="5"></textarea></label>',
      async()=>{
        const value={density:$("#density132").value,font:+$("#font132").value,dict:$("#dict132").value,alerts:$("#alert132").checked};
        await request("prefs",{prefs:value});state.prefs.daily132=value;mail();
      });
    $("#density132").value=p.density||"normal";$("#font132").value=p.font||13;
    $("#dict132").value=p.dict||"";$("#alert132").checked=!!p.alerts;
    body.append(button(tr("Offline-Verfügbarkeit je Postfach"),"download",coverage));
  }
  async function coverage(){
    const data=await request("coverage");
    const box=modal(tr("Offline-Verfügbarkeit je Postfach"),"");
    for(const a of data){
      const row=document.createElement("p");
      row.textContent=a.email+" · "+tr("{total} Mails · {missing} nur Kopfzeilen · {blocked} unvollständig · {kept} dauerhaft gespeichert",a);
      if(a.missing+a.blocked)row.append(button(tr("Unvollständige anzeigen"),"search",()=>{
        formDone();state.account=a.id;state.localScope=false;
        return openFolder("all",a.email+" · "+tr("Unvollständig"),0,"","",0,false,true);
      }));
      box.append(row);
    }
    if(!data.length)box.textContent=tr("Keine Postfächer");
  }
  function change(key,value){
    Deletion.reset();MailNavigation.reset();state.checked.clear();state.selected=0;
    state.filters={...state.filters};if(value)state.filters[key]=value;else delete state.filters[key];
    mail();
  }
  let ticket=0, contacts=new Set(),last="",timer;
  function refresh(force=false){
    const target=$(".tabs .spam132");
    if(!target)return;
    const key=JSON.stringify(state.folders.filter(x=>x.kind==="junk").map(x=>[x.id,x.unread,x.total,x.count]));
    if(!force&&key===last)return;
    last=key;clearTimeout(timer);const serial=++ticket;
    timer=setTimeout(()=>Promise.all([info(target,serial),counts(serial)]).catch(showError),force?0:150);
  }
  async function info(target,serial){
    const data=await request("spam");
    if(!target.isConnected||serial!==ticket)return;
    const total=data.counts.reduce((n,x)=>n+x.unread,0);
    target.dataset.count=optionsValue().spam&&total?" "+total:"";
    target.setAttribute("aria-description",tr("{count} ungelesen",{count:total}));
    const alerts=data.contacts.some(id=>!contacts.has(id));
    contacts=new Set(data.contacts);
    target.classList.toggle("warn132",!!contacts.size);
    target.title=contacts.size?tr("{count} ungelesene Kontaktmails im Spam",{count:contacts.size}):target.getAttribute("aria-description");
    if(alerts)notify(target.title);
    target.title=tr("Spam aus allen Postfächern anzeigen")+" · "+target.title;
    const tools=$(".tab-tools");
    tools.querySelector(".undo132")?.remove();
    if(data.undo){const undo=ib(tr("Letzte Spam-Entscheidung rückgängig machen"),"undo",async()=>{
      const result=await request("undo",{token:data.undo});await spamResult({...result,restored132:true},false);
    });undo.classList.add("undo132");tools.prepend(undo);}
    const select=$("#spam132");
    if(select){
      const names=new Map(state.accounts.map(x=>[x.id,x.email]));
      select.replaceChildren(new Option(tr("Alle Postfächer"),""));
      for(const row of data.counts)select.add(new Option((names.get(row.account)||tr("Lokale Ordner"))+" ("+row.unread+"/"+row.total+")",row.account||"local"));
      if(state.filters.spamAccount&&!data.counts.some(r=>String(r.account||"local")===state.filters.spamAccount))
        select.add(new Option((names.get(+state.filters.spamAccount)||tr("Lokale Ordner"))+" (0)",state.filters.spamAccount));
      select.value=state.filters.spamAccount||"";
    }
  }
  function install(){
    const rows=$(".messages .rows"),p=prefs(),tools=$(".tab-tools");
    rows.dataset.density=p.density||"normal";
    if(p.font)rows.style.setProperty("--font132",p.font+"px");else rows.style.removeProperty("--font132");
    if(state.tab==="spam"){
      const select=document.createElement("select");select.id="spam132";select.setAttribute("aria-label",tr("Spam nach Postfach"));
      select.onchange=()=>change("spamAccount",select.value);tools.before(select);
    }else if(state.searchActive){
      const group=document.createElement("div");group.className="scope132";
      for(const [key,name] of [["","Beide"],["exclude","Postfach"],["only","Archiv"]]){
        const b=button(tr(name),"",()=>change("archive_scope",key));b.setAttribute("aria-pressed",String((state.filters.archive_scope||"")===key));group.append(b);
      }
      const merge=button(tr("Zusammenfassen"),"",()=>change("archive_group",!state.filters.archive_group));
      merge.setAttribute("aria-pressed",String(!!state.filters.archive_group));group.append(merge);tools.before(group);
    }
    refresh(true);
  }
  function badge(m,folder){
    const label=m.kept132?"Dauerhaft offline gespeichert":m.body_state==="full"?"Offline verfügbar":"Unvollständig";
    const source=state.searchActive?(folder?.is_archive132?"Archiv":"Postfach"):({server:"Anbieter",manual:"Manuell",sioni:"Sioni"}[m.origin132]);
    return '<span class="offline132" role="img" aria-label="'+esc(tr(label))+'" title="'+esc(tr(label))+'">'+(m.kept132?"◆":m.body_state==="full"?"•":"○")+'</span> '+(source?'<small class="source132">'+esc(tr(source))+'</small> ':"");
  }
  async function publish(kind,id,account=0,rich=false){
    const note=["mail","event"].includes(kind);
    const auth=await WorkGraph.args(note?"notes132":"report132",account);if(!auth)return;
    const spec={...auth,kind,id,rich},v=await call("graph132",{...spec,preview:true});
    const message=rich?tr("Formatierten Inhalt mit eingebetteten Bildern übertragen?")+" ("+v.pictureCount+")":note?tr("Nur den angezeigten Text an OneNote übertragen?"):tr("Microsoft erhält die Originalnachricht zur Prüfung. Die Mail bleibt im aktuellen Ordner.");
    modal(note?"OneNote":tr(kind==="junk"?"Spam an Microsoft melden":"Phishing an Microsoft melden"),
      '<p>'+esc(v.destination)+'</p><p>'+esc(message)+'</p><strong>'+esc(v.title)+'</strong><pre style="white-space:pre-wrap;overflow-wrap:anywhere;max-height:38vh;overflow:auto">'+esc(v.text)+'</pre>',async()=>{
        await call("graph132",{...spec,revision:v.revision,confirmed:true});notify(tr("Übertragung bestätigt."));
      },tr("Übertragen"));
  }
  function actions(m,items){
    items.push([tr(m.kept132?"Offline-Vormerkung entfernen":"Dauerhaft offline speichern"),"download",async()=>{
      await request("keep",{id:m.id,keep:!m.kept132});m.kept132=!m.kept132;
      if(mode==="main"&&state.page==="mail")await loadList(false);
      notify(tr(m.kept132?"Dauerhaft offline gespeichert":"Offline-Vormerkung entfernt"));
    }]);
    if(WorkGraph.hasAccounts())items.push([tr("OneNote als Entwurf"),"notes",Planning133.note],[tr("Teams-Anwesenheit"),"contacts",()=>Planning133.presence(m)],[tr("In Teams teilen"),"send",()=>Planning133.share(m)]);
    if(WorkGraph.hasAccounts())items.push([tr("An OneNote senden"),"notes",()=>publish("mail",m.id)],[tr("Formatiert an OneNote senden"),"notes",()=>publish("mail",m.id,0,true)]);
    if(WorkGraph.available(m.account_id)&&!["sent","drafts","outbox"].includes(m.folder_kind))
      for(const kind of ["junk","phish"])items.push([tr(kind==="junk"?"Spam an Microsoft melden":"Phishing an Microsoft melden"),"shield",()=>publish(kind,m.id,m.account_id)]);
  }
  return {options,settings,install,refresh,badge,actions,publish};
})();
