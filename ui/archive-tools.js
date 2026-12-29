"use strict";
const ArchiveTools = (()=>{
  const scopeName=value=>value==="only"?tr("Nur Archive"):value==="exclude"?tr("Ohne Archive"):tr("Einschließlich Archive");
  function fields(f,select){
    return '<div class="fields2">'+select(tr("Archive"),"s-archive",["all","only","exclude"].map(v=>[v,scopeName(v)]),f.archive_scope||"all")+
      select(tr("Identische E-Mails"),"s-copies",[["all",tr("Einzeln anzeigen")],["group",tr("Zusammenfassen")]],f.archive_group?"group":"all")+
      '</div><small id="archive-group-note" class="dialog-detail" hidden>'+esc(tr("Gleiche Originale erscheinen einmal. Die Zahl öffnet die Fundorte. Aktionen betreffen nur die gezeigte Kopie."))+'</small>';
  }
  function bind(body){
    const select=body.querySelector("#s-copies");
    select.onchange=()=>{body.querySelector("#archive-group-note").hidden=select.value!=="group";};
    select.onchange();
  }
  function filters(data){
    const value=document.getElementById("s-archive").value;
    if(value==="all") delete data.archive_scope;
    else data.archive_scope=value;
    if(document.getElementById("s-copies").value==="group")data.archive_group=true;
    else delete data.archive_group;
  }
  function choose(f,refresh){
    if(f.account_id || f.kind!=="custom" || f.trash_root || f.pending_op)return [];
    const root=f.archive_lock?state.folders.find(r=>r.id===f.archive_lock):f;
    if(!root || !f.archive_lock && root.name.includes("/"))return [];
    const locked=!!f.archive_lock;
    const label=locked?tr("Archivschutz aufheben"):tr("Archiv schreibschützen");
    return [[label,locked?"unlock":"lock",()=>{
      const note=locked?tr("Das Archiv einschließlich seiner Unterordner lässt sich wieder ändern."):
        tr("Schützt Nachrichten, Anhänge und Unterordner vor Änderungen, Verschieben und Löschen. Lesestatus und persönliche Notizen bleiben verfügbar.");
      confirmBox(label,root.name+" · "+note,async()=>{
        await call("archiveTools",{id:root.id,name:root.name,op:locked?"unlock":"lock",confirmed:true});
        await refresh(0);
        notify(locked?tr("Archivschutz aufgehoben."):tr("Archiv schreibgeschützt."));
      },label);
    },"archive-protect"]];
  }
  function path(folder,email) {
    return [email||tr("Lokale Ordner"),folder?.path || folder?.name,folder?.archive_lock?tr("Schreibgeschützt"):""].filter(Boolean).join(" · ");
  }
  function badge(m){
    if(!(m.archive_copies>1))return "";
    const text=tr("Fundorte")+" · "+m.archive_copies;
    return '<button type="button" class="archive-copies" title="'+esc(text)+'" aria-label="'+esc(text)+'">'+icon("copy")+" "+Number(m.archive_copies)+'</button> ';
  }
  async function locations(m) {
    const panel=document.createElement("div"),options={...args(),archive_group:false,archive_copy_of:m.id,threads:false};
    panel.className="archive-locations";
    const folders=new Map(state.folders.map(f=>[f.id,f]));
    const owners=new Map(state.accounts.map(a=>[a.id,a.email]));
    const next=button(tr("Weitere anzeigen"),"chevron_down",load);
    let offset=0;
    async function load(){
      next.disabled=true;
      try{
        const items=await call("list",{...options,limit:51,offset});
        if(AppLock.locked || offset&&!panel.isConnected)return;
        next.remove();
        if(!items.length&&!offset)panel.textContent=tr("Keine passenden E-Mails gefunden.");
        for(const row of items.slice(0,50)){
          const f=folders.get(row.folder_id);
          const label=path(f,owners.get(f?.account_id||row.account_id));
          panel.append(menuItem([label,f?.archive_lock?"lock":"folder",()=>MailNavigation.reveal(row)]));
          offset++;
        }
        if(items.length>50)panel.append(next);
      }finally{next.disabled=false;}
    }
    await load();
    if(!AppLock.locked)modal(tr("Fundorte")+" · "+(m.subject||tr("(Ohne Betreff)")),panel);
  }
  return {fields,bind,filters,choose,path,badge,locations,scopeName};
})();
