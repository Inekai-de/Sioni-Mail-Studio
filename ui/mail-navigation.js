"use strict";
const MailNavigation = (() => {
  // A folder jump belongs to this window only. Keep the return position and
  // paging limits, never copies of message bodies or stale rows.
  let jump = null, restore = null;
  const focusing = () => jump && state.folder === jump.folder && !state.searchActive && !state.tab ? jump.id : 0;
  function reset() { jump = restore = null; }
  function searchBox() {
    clearTimeout(searchTimer);
    const scope = $(".search select");
    if (scope.value !== "mail") {
      scope.value = "mail";
      scope.onchange();
    }
    $("#search").value = state.query;
  }
  function reveal(m) {
    const folder = state.folders.find(f => f.id === m.folder_id);
    if (!folder) return notify(tr("Dieser Ordner ist nicht mehr verfügbar."));
    const {account,localScope,kind,folder:fid,category,tab,query,filters,title,selected,
      searchActive,searchFolderScope,quickSearchOrigin} = state;
    jump = {
      id:m.id, folder:folder.id, sidebar:$(".folders .scroll")?.scrollTop || 0,
      expanded:new Set(["a"+(folder.account_id || 0)]),
      origin:{account,localScope,kind,folder:fid,category,tab,query,filters:{...filters},title,selected,
        searchActive,searchFolderScope,quickSearchOrigin},
      scroll:$(".rows").scrollTop, count:state.list.length, limits:MailList.limits(),
    };
    // Reveal collapsed parents for this visit only, without modifying prefs.
    const path = folder.path || folder.name;
    for (const candidate of state.folders) {
      if (candidate.account_id !== folder.account_id || candidate.id === folder.id) continue;
      if ((folder.kind === "custom" && path.startsWith((candidate.path || candidate.name)+(folder.delimiter ?? "/"))) ||
          (folder.trash_root && candidate.kind === "trash")) jump.expanded.add("f"+candidate.id);
    }
    restore = null;
    Deletion.reset();
    Object.assign(state, {
      account:folder.account_id || 0,localScope:!folder.account_id,folder:folder.id,
      kind:folder.kind === "custom" ? "all" : folder.kind, title:FolderNav.label(folder,true),
      category:"",tab:"",query:"",filters:{},selected:m.id,quickSearchOrigin:null,searchActive:false,searchFolderScope:false,
    });
    searchBox();
    mail();
    const row = $('.folders .folder-line[data-folder-line="'+folder.id+'"]');
    if (row?.getClientRects().length) row.scrollIntoView({block:"nearest"});
  }
  function back() {
    if (!jump) return;
    restore = jump;
    jump = null;
    Deletion.reset();
    Object.assign(state, restore.origin);
    searchBox();
    mail();
    const scroller = $(".folders .scroll");
    if (scroller) scroller.scrollTop = restore.sidebar;
  }
  function setup() {
    if (jump && (state.folder !== jump.folder || state.searchActive)) reset();
    if (restore || focusing()) {
      if (state.selected) state.checked.add(state.selected);
    }
    return restore?.limits;
  }
  function decorate(head, scope) {
    if (!jump) return;
    const go = button(tr("Zurück"),"chevron_left",back,"navigation-back");
    go.title = tr("Zurück zu {ansicht}", {ansicht:jump.origin.title});
    head.insertBefore(go,head.querySelector("h2"));
    if (focusing()) {
      scope.textContent += " · " + tr("Gewählte E-Mail oben");
      scope.title = scope.textContent;
    }
  }
  function finish(rows) {
    if (!restore) return;
    rows.scrollTop = restore.scroll;
    restore = null;
  }
  function folderActions(m,ids) {
    if (mode !== "main" || ids.length !== 1 || !(state.searchActive || state.kind === "fav")) return [];
    return [[tr("Zum Ablageordner"),"folder",() => reveal(m)]];
  }

  function domainActions(m,ids) {
    const raw = (m.sender || "").trim();
    const address = raw.match(/<([^<>]+)>$/)?.[1].trim() || raw;
    const match = /^[^@\s<>]+@([^@\s<>]+)$/.exec(address);
    if (mode !== "main" || ids.length !== 1 || !match) return [];
    const domain = match[1].replace(/[A-Z]/g, c => c.toLowerCase());
    return [[tr("Weitere Mails dieser Domain"),"search",() =>
      applySearch({scope:"mail",filters:{sender_domain:domain}})]];
  }

  // Commit only explicit searches and interactions with actual results.
  // Ordinary debounced input and automatic preview never create history.
  function rememberSearch(scope = "mail", value = state.query, pdfSelection = {}) {
    if (AppLock.locked || (scope === "mail" && !state.searchActive)) return;
    const entry = {scope,query:value.trim()};
    if(["files","pdf"].includes(scope) && Object.keys(pdfSelection).length)entry.filters=pdfSelection;
    if (scope === "mail") {
      const {account,localScope,folder,kind,tab,category,searchFolderScope} = state;
      const filters = Object.fromEntries(Object.entries(state.filters || {}).filter(([,v]) => !!v));
      Object.assign(entry,{account,localScope,folder,kind,tab,category,searchFolderScope,filters});
    }
    if (!entry.query && !Object.keys(entry.filters || {}).length) return;
    if (JSON.stringify(entry).length > 4000) return;
    call("rememberSearch",{criteria:entry}).catch(showError);
  }
  function rememberMail(id) {
    if (!AppLock.locked && id) call("rememberMail",{id}).catch(showError);
  }
  function applySearch(item) {
    const scope = $(".search select");
    if (item.scope !== "mail") {
      scope.value = item.scope;
      if(item.scope==="pdf")scope.pdfSelection=item.filters||{};
      if(item.scope==="files")scope.fileSelection=item.filters||{};
      const input = $("#search");
      input.value = item.query;
      scope.onchange();
      rememberSearch(item.scope,item.query,item.filters||{});
      return;
    }
    if ((item.account && !state.accounts.some(a => a.id === item.account)) ||
        (item.folder && !state.folders.some(f => f.id === item.folder)))
      return notify(tr("Dieser Ordner ist nicht mehr verfügbar."));
    MailComfort.rememberSearchOrigin();
    Object.assign(state, {
      kind:item.kind || "all",account:item.account || 0,localScope:!!item.localScope,folder:item.folder || 0,
      category:item.category || "",tab:item.tab || "",query:item.query || "",filters:{...item.filters},
      selected:0,title:tr("Suchergebnisse"),searchActive:true,searchFolderScope:!!item.searchFolderScope,
    });
    Deletion.reset();
    searchBox();
    rememberSearch();
    return navigate("mail");
  }
  function searchLabel(item) {
    const f = item.filters || {}, details = [item.query];
    if (item.scope !== "mail") details.push(item.scope === "files" ? tr("Dateinamen") : item.scope === "pdf" ? tr("PDF-Anhänge") : tr("Überall"));
    if (item.localScope) details.push(tr("Lokale Ordner"));
    if (item.account) details.push(state.accounts.find(a => a.id === item.account)?.email);
    if (item.folder) details.push(state.folders.find(folder => folder.id === item.folder)?.name);
    if (f.sender_domain) details.push("@"+f.sender_domain);
    for (const [k,name] of [["from",tr("Von")],["to",tr("An")],["subject",tr("Betreff")],["body",tr("Nachrichtentext")]])
      if (f[k]) details.push(name+" "+f[k]);
    if (item.scope==="pdf" && f.archive_folders) details.push(...f.archive_folders.map(id=>{
      const folder=state.folders.find(f=>f.id===id);
      return folder?ArchiveTools.path(folder,state.accounts.find(a=>a.id===folder.account_id)?.email):tr("Dieser Ordner ist nicht mehr verfügbar.");
    }));
    if (f.search_profile) details.push(SearchProfiles.label(f.search_profile));
    if (f.full_only) details.push(tr("Nur vollständig lokal verfügbare E-Mails"));
    if (f.archive_scope) details.push(ArchiveTools.scopeName(f.archive_scope));
    if (f.archive_group) details.push(tr("Identische E-Mails")+" · "+tr("Zusammenfassen"));
    if (f.attachment_type) details.push(MailComfort.attachmentTypes().find(([key]) => key === f.attachment_type)?.[1]);
    else if (f.attachments) details.push(tr("Mit Anhang"));
    if (f.larger_than_bytes) details.push("> "+MailComfort.searchSize(f.larger_than_bytes)+" MB");
    if (f.period_days) details.push(tr("Letzte ")+f.period_days+tr(" Tage"));
    if (f.unread || item.tab === "unread") details.push(tr("Ungelesen"));
    if (f.starred || item.tab === "starred") details.push(tr("Markiert"));
    if (f.favorite_label) details.push(state.favoriteLabels?.find(x => x.id === f.favorite_label)?.name);
    details.push(f.since,f.until,f.category || item.category);
    return details.filter(Boolean).join(" · ") || tr("Suchfilter");
  }
  async function history() {
    const result = await call("navigationHistory");
    if (AppLock.locked) return;
    const panel = document.createElement("div");
    panel.className = "mail-history message-actions";
    function section(kind,title,clearTitle,iconName,label,open) {
      const area = document.createElement("section");
      area.dataset.history = kind;
      const heading = document.createElement("h3");
      heading.textContent = title;
      area.append(heading);
      panel.append(area);
      const empty = () => {
        const text = document.createElement("p");
        text.textContent = tr("Noch keine Einträge.");
        area.replaceChildren(heading,text);
      };
      if (!result[kind].length) return empty();
      for (const item of result[kind]) {
        const go = menuItem([label(item),iconName,() => open(item)]);
        go.querySelector(".txt").classList.add("cut");
        area.append(go);
      }
      area.append(button(clearTitle,"trash",async () => {
        await call("clearHistory",{kind});
        empty();
      },"menu-item"));
    }
    section("mail",tr("Zuletzt geöffnet"),tr("Mailverlauf leeren"),"mail",m =>
      [m.subject || tr("(Ohne Betreff)"),m.sender_name || m.sender,
        state.accounts.find(a => a.id === m.account_id)?.email].filter(Boolean).join(" · "),openMessage);
    section("searches",tr("Zuletzt gesucht"),tr("Suchverlauf leeren"),"search",searchLabel,applySearch);
    modal(tr("Zuletzt geöffnet und gesucht"),panel);
  }
  function install(search) {
    const control = ib(tr("Zuletzt geöffnet und gesucht"),"clock",history);
    control.setAttribute("aria-haspopup","dialog");
    search.parentElement.append(control);
    search.addEventListener("keydown",event => {
      if (event.key !== "Enter" || event.isComposing) return;
      const control = $(".search select"),scope=control.value;
      if (scope !== "mail") rememberSearch(scope,search.value,scope==="files"?control.fileSelection:control.pdfSelection);
      else if (search.value === state.query) rememberSearch();
      else if (search.value.trim()) {
        // Enter may precede the live-search timer. Run the same transition
        // synchronously so account and favourite filters are already in place.
        clearTimeout(searchTimer);
        search.commitSearch().then(() => rememberSearch()).catch(showError);
      }
    });
  }
  return {install,reveal,folderActions,domainActions,applySearch,rememberSearch,rememberMail,setup,decorate,finish,reset,
    expand(collapsed) { for (const key of jump?.expanded || []) collapsed.delete(key); },
    toggle(key) { jump?.expanded.delete(key); },
    focusId:focusing, restoreCount:() => restore?.count || 0};
})();
