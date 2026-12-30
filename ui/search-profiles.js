"use strict";
// A named search stays in the existing virtual search folders. Reusing its
// profile copies only the chosen locations, never unrelated content filters.
const SearchProfiles=(()=>{
  const title=()=>tr("Postfächer und Archive auswählen");
  const profiles=()=> (state.prefs.saved_searches||[]).filter(s=>s.filters?.search_profile);
  const keys27=["accounts","archives","dynamic","folders","trees","sent"];
  const same=(left,right)=>!!left&&!!right&&(left.trash||"")===(right.trash||"")&&keys27.every(k=>(left[k]||[]).length===(right[k]||[]).length&&(left[k]||[]).every(id=>right[k]?.includes(id)));
  function label(p){
    const name=profiles().find(s=>same(s.filters.search_profile,p))?.name;
    if(!name&&p&&(p.folders?.length||p.dynamic?.length||p.sent?.length||p.trees?.length))return "Suchbereiche · "+keys27.reduce((sum,k)=>sum+(p[k]?.length||0),0);
    return name?tr("Suchprofil · {name}",{name}):
      tr("Postfächer {accounts} · Archivordner {archives}",{accounts:p?.accounts?.length||0,archives:p?.archives?.length||0});
  }
  function editor(initial,archives) {
    const body=document.createElement("div"), choices=[], saved=profiles();
    body.className="recipient-book";body.id="search-profile";
    const source=document.createElement("select"),sourceLabel=document.createElement("label");
    sourceLabel.className="field";source.id="profile-source";
    source.add(new Option(tr("Eigene Auswahl"),""));
    for(const entry of saved)source.add(new Option(entry.name,entry.id));
    if(saved.length){sourceLabel.append(tr("Suchbereich aus Profil übernehmen"),source);body.append(sourceLabel);}
    const hint=document.createElement("small");
    hint.textContent=tr("Postfächer ohne Archive. Einzelordner und weitere Bereiche werden hinzugefügt.");
    const area=document.createElement("div");
    area.className="recipient-book-options";
    body.append(hint,area);
    function add(key,id,text) {
      const row=document.createElement("label"),box=document.createElement("input"),caption=document.createElement("span");
      row.className="check";caption.textContent=text;
      box.type="checkbox";box.value=String(id);box.dataset.area=key;
      row.append(box,caption);area.append(row);choices.push({key,id,box});
    }
    const header=text=>{
      const heading=document.createElement("strong");heading.textContent=text;area.append(heading);
    };
    if(state.accounts.length)header(tr("Postfächer"));
    for(const account of state.accounts)add("accounts",account.id,account.email);
    if(archives.length)header(tr("Archive"));
    for(const f of archives)add("archives",f.id,[f.account||tr("Lokale Ordner"),f.folder_path].join(" · "));
    header("Alle Archive einschließlich neuer Monate");
    for(const a of state.accounts)add("dynamic",a.id,a.email);
    header("Gesendete zusätzlich einschließen");
    for(const a of state.accounts)add("sent",a.id,a.email);
    const trash=document.createElement("select");
    trash.ariaLabel="Papierkorb im Suchprofil";
    for(const [key,text] of [["","Papierkorb · Standard"],["yes","Papierkorb einbeziehen"],["no","Papierkorb ausschließen"]])trash.add(new Option(text,key));
    body.insertBefore(trash,area);
    header("Einzelordner");
    const owners=new Map(state.accounts.map(a=>[a.id,a.email]));
    for(const f of state.folders||[]){
      if(f.pending_op)continue;
      add("folders",f.id,(f.path||f.name)+" · "+(owners.get(f.account_id)||"Lokal"));
      const item=choices.at(-1),sub=document.createElement("input"),label=document.createElement("label");
      sub.type="checkbox";label.className="check";label.append(sub,"Mit Unterordnern");
      area.append(label);item.sub=sub;label.hidden=true;item.box.onchange=()=>{label.hidden=!item.box.checked;if(!item.box.checked)sub.checked=false};
    }
    const unavailable=document.createElement("small");unavailable.setAttribute("role","status");body.append(unavailable);
    function load(p){
      trash.value=p?.trash||"";
      for(const {box,key,id,sub} of choices){
        box.checked=!!p?.[key]?.includes(id);
        if(sub){sub.checked=!!p?.trees?.includes(id);box.checked||=sub.checked;box.onchange()}
      }
      const changed=p&&!same(p,value());
      unavailable.hidden=!changed;
      unavailable.textContent=changed?tr("Ein Suchbereich fehlt. Bitte die Auswahl prüfen."):"";
    }
    function value(){
      const p={accounts:[],archives:[]};
      for(const {box,key,id,sub} of choices)if(box.checked)(p[sub?.checked?"trees":key]??=[]).push(id);
      if(trash.value)p.trash=trash.value;
      return p;
    }
    source.onchange=()=>load(saved.find(x=>x.id===source.value)?.filters.search_profile);
    area.onchange=()=>{source.value="";unavailable.hidden=true;};
    source.value=saved.find(x=>same(x.filters.search_profile,initial))?.id||"";
    load(initial);
    function read(){
      const p=value();
      if(!(keys27.some(k=>p[k]?.length)))throw Error(tr("Wähle mindestens einen Bereich."));
      return p;
    }
    return {body,read};
  }
  function mail(panel,filter){
    const select=panel.querySelector("#s-scope"),archive=panel.querySelector("#s-archive").closest("label");
    const holder=document.createElement("div");
    select.closest("label").after(holder);
    select.add(new Option(title(),"profile"));
    if(filter.search_profile)select.value="profile";
    let view,busy=false;
    const change=async()=>{
      const active=select.value==="profile";
      holder.hidden=!active;archive.style.display=active?"none":"";
      if(!active||view||busy)return;
      busy=true;
      holder.textContent=tr("Laden …");
      try{
        const rows=await call("workspaceSearch",{group:"archiveFolders"});
        if(!select.isConnected||AppLock.locked)return;
        view=editor(filter.search_profile,rows);holder.replaceChildren(view.body);
      } catch(e){holder.textContent=e.message;} finally{busy=false;}
    };
    select.addEventListener("change",change);change();
    return next=>{
      delete next.search_profile;
      if(select.value!=="profile")return;
      if(!view)throw Error(holder.textContent);
      delete next.archive_scope;
      next.search_profile=view.read();
    };
  }
  async function saveFiles(scope,query,name,filter) {
    if(!name)return;
    const saved=[...(state.prefs.saved_searches||[]),{id:crypto.randomUUID?.()||String(Date.now()),
      name,query,filters:filter,account_id:0,local_only:false,profile_target:scope}];
    await call("setting",{key:"saved_searches",value:saved});
    if(AppLock.locked)return;
    state.prefs.saved_searches=saved;
    if(state.page==="mail")folders();
  }
  return {mail,editor,label,saveFiles,title};
})();
