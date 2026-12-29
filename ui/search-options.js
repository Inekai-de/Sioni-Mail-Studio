"use strict";
const SearchOptions = (()=>{
  const preferences=()=>{
    const p=state.prefs.mail_search || {};
    return {scope:p.scope || "account",trash:p.trash===true,top:p.top!==false,files:p.files!==false};
  };
  const flags=()=>{
    const p=preferences();
    return {include_trash:p.trash,top:p.top,files:p.files};
  };
  function settings(view,group,setPref,check,select) {
    const p=preferences();
    const g=group(view,tr("Suche"),tr("Die Schnellsuche verwendet den gewählten Bereich. Vorschläge stammen aus lokal gespeicherten E-Mails und Anhängen."),"search");
    g.insertAdjacentHTML("beforeend",
      select(tr("Standardbereich der E-Mail-Suche"),"search-default",[
        ["folder",tr("Aktueller Ordner")],["account",tr("Aktuelles Postfach")],["all",tr("Alle Postfächer")]
      ],p.scope)+
      check(tr("Papierkorb bei der E-Mail-Suche einbeziehen"),"search-trash",p.trash)+
      check(tr("Top-Treffer über der Ergebnisliste anzeigen"),"search-top",p.top)+
      check(tr("Passende Anhänge beim Tippen vorschlagen"),"search-files",p.files));
    const note=document.createElement("p");
    note.textContent=tr("Bei Top-Treffern zählen Betreff und Absender stärker als der Nachrichtentext. Die normale Sortierung bleibt erhalten.");
    g.append(note,button(tr("Sucheinstellungen speichern"),"check",async()=>{
      const option=id=>g.querySelector("#search-"+id);
      await setPref("mail_search",{scope:option("default").value,trash:option("trash").checked,
        top:option("top").checked,files:option("files").checked});
      notify(tr("Sucheinstellungen gespeichert."));
    }));
  }
  function canUseFolder() {
    return !!state.folder || ["inbox","archive","sent","drafts","trash","junk"].includes(state.kind);
  }
  function suggestion() {
    const preferred=preferences().scope;
    if(canUseFolder() && (state.searchActive ? state.searchFolderScope : preferred==="folder"))return "here";
    if(!state.searchActive && preferred==="all")return 0;
    return state.localScope?-1:state.account || 0;
  }
  function scope(value) {
    const folder=value==="here" && canUseFolder();
    return {account:folder?state.account:Math.max(0,+value||0),localScope:folder?!!state.localScope:+value<0,
      folder:folder?state.folder:0,kind:folder?state.kind:"all",searchFolderScope:folder};
  }
  function begin() {
    const next=scope(suggestion());
    if(state.quickSearchOrigin)Object.defineProperty(state.quickSearchOrigin,"automaticFolder",{value:next.searchFolderScope,configurable:true});
    Object.assign(state,next);
  }
  function emphasize(buttonEl,term) {
    const node=buttonEl.querySelector(".txt"),text=node.textContent;
    const folded=text.toLocaleLowerCase(I18n.locale);
    for(const word of [term,...term.split(/\s+/)]){
      const offset=folded.indexOf(word.toLocaleLowerCase(I18n.locale));
      if(offset<0 || !word)continue;
      const mark=document.createElement("mark");
      mark.textContent=text.slice(offset,offset+word.length);
      node.replaceChildren(text.slice(0,offset),mark,text.slice(offset+word.length));
      break;
    }
  }
  function preview(row) {
    return AttachmentPreview.open({...row,id:row.attachment_id});
  }
  // The attachment preview has a separate button so opening the source message
  // from a filename search continues to work, including with the keyboard.
  function fileChoice(element,row,open) {
    const group=document.createElement("div");
    group.className="search-file-choice";
    group.setAttribute("role","group");
    group.setAttribute("aria-label",row.filename);
    const view=ib(tr("Dateivorschau"),"eye",open);
    view.title=tr("Dateivorschau öffnen · {name}",{name:row.filename});
    group.append(element,view);
    return group;
  }
  function coverage(count,full=false,selection=null,refresh=null){
    const note=document.createElement("small");
    note.className="search-incomplete";
    note.setAttribute("role","status");
    note.textContent=tr(full?"Nur Kopfzeilen verfügbar · {count} E-Mails ausgeschlossen.":
      "Nur Kopfzeilen verfügbar · {count} E-Mails. Die Suche kann Treffer übersehen.",{count:I18n.number(count)});
    OfflinePolicy.searchAction(note,selection,refresh);
    return note;
  }
  let generation=0;
  async function load(list,scope) {
    const id=++generation, query=scope.query?.trim()||"", prefs=flags();
    const prior=list.parentElement?.querySelector(".search-highlights");
    const valid=()=>list.isConnected && !AppLock.locked && state.searchActive &&
      query===state.query.trim() && document.getElementById("search")?.value.trim()===query;
    if(!scope.search_active){prior?.remove();return;}
    const hints=query.length>=2 && query.length<=256 && (prefs.top||prefs.files);
    const result=await call("workspaceSearch",{query,group:hints?"highlights":"coverage",scope,...prefs,coverage:true})
      .catch(error=>{console.debug(error.message);return null;});
    if(id!==generation || !valid())return;
    const panel=document.createElement("div");
    panel.className="search-highlights";
    if(result?.incomplete>0)panel.append(coverage(result.incomplete,scope.full_only,scope,async()=>{
      if(valid() && id===generation)await loadList(false);
    }));
    for(const key of ["top","files"]) {
      if(!result?.[key]?.length)continue;
      const isFile=key==="files";
      const section=document.createElement("section"),title=document.createElement("h3");
      title.textContent=isFile?tr("Passende Anhänge"):tr("Top-Treffer");
      section.append(title);
      for(const row of result[key]){
        const text=row.title || tr("(ohne Betreff)");
        const extra=[row.folder_kind==="trash"?tr("Papierkorb"):"",row.hint].filter(Boolean).join(" · ");
        const item=button(text,isFile?"attachment":"mail",async()=>{
          if(!item.isConnected || !valid())return;
          MailNavigation.rememberSearch();
          if(isFile)return preview(row);
          return openMessage(row);
        });
        item.dataset.searchId=row.id;
        item.title=[text,extra].filter(Boolean).join(" · ");
        item.setAttribute("aria-label",isFile?tr("Dateivorschau öffnen · {name}",{name:text}):item.title);
        if(extra){
          const hint=document.createElement("small");
          hint.textContent=extra;
          item.append(hint);
        }
        emphasize(item,query);
        section.append(item);
      }
      panel.append(section);
    }
    prior?.remove();
    if(panel.childElementCount)list.before(panel);
  }
  function discard(ids){
    ++generation;
    const panel=document.querySelector(".messages .search-highlights");
    if(!panel)return;
    const removed=new Set(ids);
    for(const row of panel.querySelectorAll("button"))if(removed.has(Number(row.dataset.searchId)))row.remove();
    for(const section of panel.querySelectorAll("section"))if(!section.querySelector("button"))section.hidden=true;
    if(!panel.querySelector("button,.search-incomplete"))panel.remove();
  }
  return {coverage,settings,scope,suggestion,canUseFolder,begin,flags,load,emphasize,fileChoice,preview,discard};
})();
