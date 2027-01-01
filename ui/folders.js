"use strict";
const FolderNav = (() => {
  const collator = I18n.formatter(Intl.Collator, { numeric: true });
  const roles = I18n.table(() => ({
    inbox: [I18n.translate("Posteingang"), "inbox", 0],
    drafts: [I18n.translate("Entwürfe"), "drafts", 1],
    sent: [I18n.translate("Gesendet"), "send", 2],
    trash: [I18n.translate("Papierkorb"), "trash", 3],
    archive: [I18n.translate("Archiv"), "archive", 4],
    junk: [I18n.translate("Spam"), "spam", 5],
    outbox: [I18n.translate("Postausgang"),"clock",6],
  }));
  const ownerName = (id) =>
    state.accounts.find((a) => a.id === id)?.email || I18n.translate("Lokale Ordner");
  const pathOf = (f) => f.path || f.name;
  const isFavorite = (f) => (state.favoriteFolders || []).includes(f.id);
  const folderIndexes = new WeakMap();
  function folderIndex() {
    const folders = state.folders;
    let index = folderIndexes.get(folders);
    if (index) return index;
    index = {byId:new Map(),byOwner:new Map(),primary:new Map()};
    for (const f of folders) {
      const owner = f.account_id || 0;
      index.byId.set(f.id,f);
      if (!index.byOwner.has(owner)) index.byOwner.set(owner,[]);
      index.byOwner.get(owner).push(f);
      if (!roles[f.kind]) continue;
      const key = owner + "/" + f.kind, previous = index.primary.get(key);
      if (!previous || Number(!f.remote_name) < Number(!previous.remote_name) ||
          (Boolean(f.remote_name) === Boolean(previous.remote_name) && f.id < previous.id))
        index.primary.set(key,f);
    }
    folderIndexes.set(folders,index);
    return index;
  }
  const primary = (kind, owner) => folderIndex().primary.get(owner + "/" + kind)?.id;
  function label(f, parent) {
    if (roles[f.kind] && primary(f.kind, f.account_id || 0) === f.id)
      return roles[f.kind][0];
    const path = pathOf(f),
      sep = f.delimiter ?? "/";
    return sep && (parent || roles[f.kind]) ? path.split(sep).pop() : path;
  }
  function scope(owner) {
    state.account = owner || 0;
    state.localScope = owner === 0;
  }
  function open(f) {
    scope(f.account_id || 0);
    if(f.kind==="outbox")return openFolder("outbox",I18n.translate("Postausgang"));
    const aggregateTrash =
      f.kind === "trash" && primary("trash", f.account_id || 0) === f.id;
    return openFolder(
      f.trash_root ? "trash" : f.kind === "custom" ? "all" : f.kind,
      label(f, true),
      aggregateTrash ? 0 : f.id,
    );
  }
  function openOwner(id) {
    const inbox=folderIndex().primary.get(id + "/inbox");
    if(inbox)return open(inbox);
    scope(id);return openFolder("inbox",I18n.translate("Posteingang"));
  }
  function selected(f) {
    return (
      state.folder === f.id || (f.kind==="outbox" && !state.folder && state.kind==="outbox" && state.account===f.account_id) ||
      (f.kind === "trash" &&
        !state.folder &&
        state.kind === "trash" &&
        state.account === (f.account_id || 0) &&
        state.localScope === !f.account_id &&
        primary("trash", f.account_id || 0) === f.id)
    );
  }
  async function favorite(f, op) {
    await call("favoriteFolder", { id: f.id, op });
    await snap();
    folders();
  }
  function favoriteChoice(f) {
    return [
      isFavorite(f)
        ? I18n.translate("Aus Ordnerfavoriten entfernen")
        : I18n.translate("Zu Ordnerfavoriten hinzufügen"),
      "marker",
      () => favorite(f, isFavorite(f) ? "remove" : "add"),
    ];
  }
  function favoriteMenu(f) {
    menu(I18n.translate("Ordnerfavorit"), [
      [I18n.translate("Ordner öffnen"), "folder", () => open(f)],
      favoriteChoice(f),
      Organize.folderAction(f),
      [I18n.translate("Favorit nach oben"), "upload", () => favorite(f, "up")],
      [I18n.translate("Favorit nach unten"), "download", () => favorite(f, "down")],
      [I18n.translate("Ordneraktionen"), "more", () => Forms.folderMenu(f)],
    ]);
    const detail = document.createElement("p");
    detail.className = "dialog-detail";
    detail.textContent = ownerName(f.account_id || 0) + " / " + pathOf(f);
    $("#dialog-body").prepend(detail);
  }
  let scrollTop = 0;
  function rememberScroll() {
    const sc = document.querySelector(".folders .scroll");
    if (sc?.clientHeight) scrollTop = sc.scrollTop;
  }
  function restoreScroll() {
    const sc = document.querySelector(".folders .scroll");
    if (sc?.clientHeight) sc.scrollTop = scrollTop;
  }
  const countsCache = new WeakMap();
  function mailboxCounts() {
    const all = state.folders;
    if (countsCache.has(all)) return countsCache.get(all);
    const owners = new Map();
    let total = 0, profileTotal = 0;
    for (const f of all) {
      const n = Number(f.unread) || 0;
      profileTotal += n;
      if (!f.configured_inbox) continue;
      owners.set(f.account_id,n);
      total += n;
    }
    const result = {owners,total,profileTotal};
    countsCache.set(all,result);
    return result;
  }
  function mailboxInbox(scope=state) {
    return scope.kind === "inbox" && !scope.searchActive && (!scope.folder || scope.folder===primary("inbox",scope.account||0));
  }
  function inboxCount(f) {
    return f.configured_inbox ? f.unread : f.available_unread ?? f.unread;
  }
  function unreadBreakdown(owner = null, allFolders = false) {
    const panel = document.createElement("div");
    const controls = document.createElement("div");
    controls.className = "toolrow";
    const counts = mailboxCounts();
    const account = owner || null;
    const options = [
      [tr("Alle Ordner"),counts.profileTotal,true],
      [account === null ? tr("Alle Posteingänge") : tr("Posteingang"),account === null ? counts.total : counts.owners.get(account) || 0,false],
    ];
    const summary = document.createElement("p");
    const list = document.createElement("div");
    list.className = "unread-breakdown";
    for (const [label,count,all] of options) {
      controls.append(button(label+" · "+I18n.number(count),"",() => paint(all)));
    }
    let global = allFolders;
    const show = button(tr("Ungelesene Mails anzeigen"),"mail",async () => {
      formDone();
      if (!global && account !== null) {
        const inbox = state.folders.find(f => f.account_id === account && f.configured_inbox);
        if (inbox) { scope(account);return openFolder("all",label(inbox,true),inbox.id,"","unread",0,true); }
      }
      state.account=0;state.localScope=false;
      return openFolder(global ? "profile_unread" : "inbox",global ? tr("Ungelesene Nachrichten") : tr("Alle Posteingänge"),0,"","unread");
    });
    panel.append(controls,summary,show,list);
    function paint(all) {
      global=all;
      [...controls.children].forEach((item,i) => item.setAttribute("aria-pressed",String(options[i][2] === all)));
      summary.textContent = all ? tr("Ungelesene Nachrichten in allen Postfächern und lokalen Ordnern.")
        : tr("Ungelesene Mails direkt in den Posteingängen der eingerichteten Konten.");
      const groups = new Map();
      for (const f of state.folders) {
        const account = f.account_id || 0;
        if (!all && (!f.configured_inbox || (owner && account !== owner))) continue;
        const count = Number(f.unread);
        if (!count) continue;
        if (!groups.has(account)) groups.set(account,{account,total:0,items:[]});
        const group = groups.get(account);
        group.items.push({f,count});group.total += count;
      }
      list.replaceChildren();
      for (const group of [...groups.values()].sort((a,b) => b.total-a.total || collator.compare(ownerName(a.account),ownerName(b.account)))) {
        const heading = document.createElement("h3");
        heading.textContent = ownerName(group.account)+" · "+I18n.number(group.total);
        list.append(heading);
        group.items.sort((a,b) => b.count-a.count || collator.compare(pathOf(a.f),pathOf(b.f)));
        for (const {f,count} of group.items) {
          const link = button(pathOf(f),"folder",async () => {
            formDone();scope(group.account);
            const kind = f.trash_root ? "trash" : f.kind === "inbox" || f.kind === "custom" ? "all" : f.kind;
            await openFolder(kind,label(f,true),f.id,"","unread",0,true);
          },"unread-source");
          const value = document.createElement("span");
          value.textContent = I18n.number(count);
          link.append(value);list.append(link);
        }
      }
      if (!groups.size) list.textContent = tr("Keine ungelesenen Nachrichten.");
      list.scrollTop = 0;
    }
    paint(allFolders);
    modal(tr("Ungelesene Nachrichten"),panel);
  }
  function updatePane() {
    const grid=$(".mail-grid"), reveal=grid?.querySelector(".folder-reveal");
    if(!reveal)return;
    const narrow=folderDrawer.matches, hidden=SidebarOrder.hidden("hidePane");
    grid.classList.toggle("folder-pane-hidden",!narrow && hidden);
    const expanded=narrow ? grid.closest(".workspace")?.dataset.layer==="folders" : !hidden;
    const title=!narrow && expanded ? tr("Ordnerbereich ausblenden") : tr("Ordner anzeigen");
    reveal.title=title;
    reveal.setAttribute("aria-label",title);
    reveal.setAttribute("aria-expanded",String(expanded));
    reveal.setAttribute("aria-controls","mail-folder-pane");
    grid.querySelector(".folders").id="mail-folder-pane";
  }
  async function togglePane() {
    if(folderDrawer.matches)return openMailLayer("folders");
    const hide=!SidebarOrder.hidden("hidePane");
    if(hide)rememberScroll();
    await SidebarOrder.configure({op:"hidePane", value:hide});
    if(!hide)restoreScroll();
  }
  async function manageLists() {
    const lists=await call("contactLists");
    if(AppLock.locked)return;
    const pinned=new Set((state.favoriteContactLists||[]).map(l=>l.id));
    menu(tr("Kontaktlisten anheften"),[
      ...lists.map(list=>[
        list.name+" · "+(pinned.has(list.id)?tr("Aus Favoriten entfernen"):tr("Anheften")),
        pinned.has(list.id)?"check":"contacts",
        ()=>SidebarOrder.configure({op:"contactList",id:list.id,value:!pinned.has(list.id)})
      ]),
      [tr("Neue Kontaktliste"),"plus",()=>MailTools.editList({favorite:true})]
    ]);
  }
  function contactShortcut(group) {
    const compose=visibility=>call("window",{mode:"compose",seed:{
      type:"new",account:state.account || 0,favoriteList:group.id,listName:group.name,listVisibility:visibility
    }});
    menu(group.name,[
      [tr("Bcc · Adressen verbergen"),"compose",()=>compose("bcc")],
      [tr("Cc · Adressen für alle sichtbar"),"compose",()=>compose("cc")],
      [tr("Kontaktliste bearbeiten"),"edit",async()=>{
        const list=(await call("contactLists")).find(item=>item.id===group.id && item.name===group.name);
        if(!list)throw Error(tr("Kontaktliste fehlt."));
        return MailTools.editList(list);
      }],
      [tr("Aus Favoriten entfernen"),"close",()=>SidebarOrder.configure({op:"contactList",id:group.id,value:false})],
    ]);
  }
  function render(f) {
    rememberScroll();
    updatePane();
    const commands=document.createElement("div");
    commands.className="folder-commands";
    const hideFavorites=SidebarOrder.hidden("hideFavorites");
    const showFavorites=ib(hideFavorites?tr("Favoriten einblenden"):tr("Favoriten ausblenden"),"star",async()=>{
      await SidebarOrder.configure({op:"hideFavorites",value:!hideFavorites});
      $(".folder-commands .favorites-toggle")?.focus({preventScroll:true});
    });
    showFavorites.classList.add("favorites-toggle");
    showFavorites.setAttribute("aria-pressed",String(!hideFavorites));
    commands.append(button(I18n.translate("Neue E-Mail"), "compose", () => openComposer("new"), "primary"),showFavorites);
    if(typeof MailPolls!=="undefined") commands.insertBefore(ib(tr("Umfragen"),"tasks",()=>MailPolls.open()),showFavorites);
    f.replaceChildren(commands);
    const sc = document.createElement("div");
    sc.className = "scroll";
    f.append(sc);
    SidebarOrder.listen(sc);
    const collapsed = new Set(state.prefs.collapsed_folders || []);
    MailNavigation.expand(collapsed);
    const closed = (key, initial = false) =>
      collapsed.has(key) ||
      (initial &&
        !collapsed.has("open:" + key));
    function toggle(key, text, initial = false) {
      const shut = closed(key, initial);
      const b = button(
        text,
        shut ? "chevron_right" : "chevron_down",
        async () => {
          const set = new Set(state.prefs.collapsed_folders || []);
          if (shut) {
            set.delete(key);
            set.add("open:" + key);
          } else {
            set.add(key);
            set.delete("open:" + key);
          }
          const value = [...set];
          await call("setting", { key: "collapsed_folders", value });
          state.prefs.collapsed_folders = value;
          MailNavigation.toggle(key);
          folders();
        },
        "account-fold",
      );
      b.ariaLabel = text + (shut ? I18n.translate(" ausklappen") : I18n.translate(" einklappen"));
      b.setAttribute("aria-expanded", String(!shut));
      b.title = text;
      b.querySelector(".txt").className = "cut";
      return b;
    }
    function section(parent, text, key, initial = false, action) {
      const group = document.createElement("section");
      group.className = "folder-group";
      group.setAttribute("aria-label", text);
      group.dataset.folderSection = key;
      const head = document.createElement("div");
      head.className = "subhead mailbox-head";
      head.append(toggle(key, text, initial));
      if (action) head.append(action);
      const body = document.createElement("div");
      body.hidden = closed(key, initial);
      group.append(head, body);
      parent.append(group);
      return { group, body };
    }
    function row(parent, text, ic, callback, active, count = 0) {
      const b = button(text, ic, callback, "navrow");
      b.dataset.icon = ic;
      b.querySelector(".txt").className = "cut";
      b.classList.toggle("active", !!active);
      if (active) b.setAttribute("aria-current", "page");
      if (count || ic === "inbox") {
        const n = document.createElement("span");
        n.className = "number";
        n.textContent = I18n.number(count);
        if (ic === "inbox") b.setAttribute("aria-description", tr("{count} ungelesen", {count: n.textContent}));
        b.append(n);
      }
      parent.append(b);
      return b;
    }
    const pinnedCategories=new Set(Organize.pins());
    if(!hideFavorites) {
      const favoriteSection = section(sc, I18n.translate("Favoriten"), "favorites",false,
        ib(tr("Kontaktlisten anheften"),"contacts",manageLists));
      const allInboxes = row(
        favoriteSection.body,
        I18n.translate("Alle Posteingänge"),
        "inbox",
        () => {
          state.account = 0;
          state.localScope = false;
          return openFolder("inbox", I18n.translate("Alle Posteingänge"));
        },
        !state.account &&
          !state.localScope &&
          !state.folder &&
          state.kind === "inbox",
        mailboxCounts().total,
      );
      allInboxes.title = tr("Ungelesene Mails direkt in den Posteingängen der eingerichteten Konten.");
      SidebarOrder.tag(allInboxes, allInboxes, "folders", 0);
      for (const id of state.favoriteFolders || []) {
        const folder = folderIndex().byId.get(id);
        if (!folder || folder.trash_root) continue;
        const b = row(
          favoriteSection.body,
          label(folder, true),
          roles[folder.kind]?.[1] || "folder",
          () => open(folder),
          selected(folder),
          folder.kind === "drafts" ? folder.visible_total : folder.kind === "inbox" ? inboxCount(folder) : folder.available_unread ?? folder.unread,
        );
        Organize.folderMark(b,folder);
        b.classList.add("folder-favorite");
        b.dataset.favoriteId = id;
        const caption = b.querySelector(".cut");
        const address = document.createElement("small");
        address.innerHTML=MailComfort.envelope(folder.account_id)+esc(ownerName(folder.account_id || 0));
        caption.append(address);
        if (folder.kind === "inbox") b.setAttribute("aria-description", address.textContent + " · " + b.getAttribute("aria-description"));
        b.title = address.textContent + " / " + pathOf(folder);
        b.oncontextmenu = (e) => {
          e.preventDefault();
          favoriteMenu(folder);
        };
        SidebarOrder.tag(b, b, "folders", id);
      }
      SidebarOrder.arrange(favoriteSection.body, "folders");
      if(localStorage.getItem("work19:"+state.root+":pin")==="true"){
        const b=row(favoriteSection.body,"Für später","clock",()=>Work19.aside(),false);
        call("studio16",{op:"asideCount21"}).then(n=>{if(b?.isConnected)b.append(" · "+n)}).catch(showError)
      }
      for(const saved of state.prefs.saved_searches||[])if(saved.pin139)savedSearch(favoriteSection.body,saved);
      for (const cat of pinnedCategories) Organize.categoryRow(row,favoriteSection.body,cat,true,true);
      const pinnedOwners = new Set((state.favoriteFolders || []).map(id => folderIndex().byId.get(id))
        .filter(f => f?.kind === "inbox" && f.id === primary("inbox",f.account_id || 0)).map(f => f.account_id || 0));
      const others = [...mailboxCounts().owners].reduce((sum,[id,n]) => sum + (pinnedOwners.has(id) ? 0 : n),0);
      if (others) row(favoriteSection.body,tr("Weitere Postfächer"),"folder",() => unreadBreakdown(null,false),false,others);
      for(const group of state.favoriteContactLists||[]) {
        const shortcut=row(favoriteSection.body,group.name,"contacts",()=>contactShortcut(group),false);
        shortcut.dataset.favoriteContactList=group.id;
        shortcut.title=tr("Kontaktliste · ")+group.name+" · "+I18n.number(group.members);
        shortcut.oncontextmenu=e=>{e.preventDefault();contactShortcut(group);};
      }
      MailFavorites.nav(sc,section,row);
    }
    function savedSearch(parent, search) {
      const b = row(
        parent,
        search.name,
        "search",
        () => {
          if(["files","pdf"].includes(search.profile_target) && search.filters?.search_profile)
            return MailNavigation.applySearch({...search,scope:search.profile_target});
          const scope=$(".search select");
          if(scope && scope.value!=="mail"){scope.value="mail";scope.onchange();}
          MailComfort.rememberSearchOrigin();state.searchActive=true;state.searchFolderScope=!!search.folder_only;
          state.kind = search.folder_only ? search.kind || "all" : "all";
          state.folder = search.folder_only ? search.folder_id || 0 : 0;
          state.category = search.folder_only ? search.category || "" : "";
          state.filters = { ...(search.filters || {}) };
          if (state.filters.sender) state.filters.from = state.filters.sender;
          if (state.filters.recipient)
            state.filters.to = state.filters.recipient;
          state.query =
            search.query || search.text || state.filters.query || "";
          $("#search").value = state.query;
          state.tab = ["starred", "unread"].includes(search.tab)
            ? search.tab
            : "";
          state.account = search.account_id || 0;
          state.localScope = !!search.local_only;
          state.title = search.name;
          state.selected = 0;
          state.checked.clear();
          mail();
        },
        state.title === search.name &&
          !state.folder &&
          state.account === (search.account_id || 0) &&
          !!state.localScope === !!search.local_only,
      );
      Search139.bind(b,search,()=>{
        const used=Work19.usage24(search.id),panel=document.createElement("div"),select=document.createElement("select"),others=state.prefs.saved_searches.filter(s=>s.id!==search.id);
        panel.textContent=search.name;
        if(used.length){
          panel.append(document.createElement("br"),"Verwendet in "+used.join(", "));
          select.add(new Option("Ersatz auswählen …",""));select.ariaLabel="Ersatzsuche";
          others.forEach((s,i)=>select.add(new Option(s.name,i)));
          panel.append(select)
        }
        modal("Suchordner entfernen",panel,async()=>{
            if(used.length&&!select.value)throw Error("Bitte eine Ersatzsuche wählen oder die Verknüpfungen zuerst entfernen.");
            await call("setting", {
              key: "saved_searches",
              value: (state.prefs.saved_searches || []).filter(
                (x) => x.id !== search.id,
              ),
            });
            if(used.length)Work19.replace24(search.id,others[+select.value]);
            await snap();
            folders();
          },
          I18n.translate("Entfernen"),
        );
      });
    }
    const searches = state.prefs.saved_searches || [];
    const mailboxes = document.createElement("div");
    mailboxes.className = "mailbox-sections";
    const mode27=document.createElement("select");
    mode27.ariaLabel="Ordneransicht";mode27.style.cssText="width:100%;margin:4px 0;border-color:transparent";
    for(const [key,text] of [["all","Alle Ordner"],["unread","Mit ungelesenen Mails"],["recent","Zuletzt aktiv"]])mode27.add(new Option(text,key));
    const showMode=state.prefs.options134?.folderPicker291===true;
    mode27.value=showMode?(sessionStorage.folderMode27||"all"):"all";
    mode27.onchange=()=>{sessionStorage.folderMode27=mode27.value;folders()};
    if(showMode)sc.append(mode27);
    sc.append(mailboxes);
    if(mode27.value!=="all"){
      const draw27=items=>{
        const owners=new Map(state.accounts.map(x=>[x.id,x.email]));
        for(const f of items){
          const title=(f.path||f.name)+" · "+(owners.get(f.account_id)||tr("Lokale Ordner"));
          const b=row(mailboxes,title,"folder",()=>open(f),state.folder===f.id,f.available_unread??f.unread);
          b.title=title;
        }
        if(!items.length)mailboxes.textContent="Keine passenden Ordner";
      };
      if(mode27.value==="unread")draw27(state.folders.filter(f=>(f.available_unread??f.unread)>0||state.folder===f.id));
      else call("studio16",{op:"recent27"}).then(rows=>{
        if(!mailboxes.isConnected||AppLock.locked)return;
        const map=new Map(state.folders.map(f=>[f.id,f]));
        draw27(rows.filter(r=>r.latest).map(r=>map.get(r.id)).filter(Boolean).slice(0,10));
      }).catch(e=>{mailboxes.textContent=e.message});
    }else{
    for (const owner of [
      ...state.accounts,
      { id: 0, email: I18n.translate("Lokale Ordner") },
    ]) {
      const { group, body } = section(
        mailboxes,
        owner.email,
        "a" + owner.id,
        false,
        ib(I18n.translate("Ordner erstellen für ") + owner.email, "plus", () =>
          Forms.folder(owner.id),
        ),
      );
      group.dataset.mailboxId = owner.id;
      if(!owner.id)Pst134.entries(body).catch(showError);
      MailComfort.accountHeading(group,owner.id);
      SidebarOrder.tag(group, group.querySelector(".account-fold"), "mailboxes", owner.id);
      group.querySelector(".account-fold").oncontextmenu=(event)=>{
        event.preventDefault();menu(owner.email,[
          [I18n.translate("Ordner erstellen"),"plus",()=>Forms.folder(owner.id)],
          ...(!owner.id?[[tr("PST öffnen"),"folder",()=>Pst134.add()]]:[]),
          ...(owner.id?[[I18n.translate("Postfachfarbe"),"marker",()=>MailComfort.chooseColor(owner.id)]]:[]),
          [I18n.translate("Speicherübersicht"),"data",()=>Forms.mailboxStats(owner.id)],
          ...(owner.shared_parent?[]:SharedMail.accountActions(owner)),
          ...SharedAccounts.actions(owner),
          ...(SidebarOrder.customOrder(owner.id)?[[tr("Ordnerreihenfolge zurücksetzen"),"restore",
            ()=>SidebarOrder.configure({op:"resetOrder",account:owner.id})]]:[]),
          ...(owner.id && SharedAccounts.canSwitch(owner) && ["imap","pop3"].includes(owner.protocol)?[[I18n.translate(owner.protocol==="imap"?"Auf POP3 umstellen":"Auf IMAP umstellen"),"refresh",()=>ProtocolWizard.open(owner)]]:[]),
          ...(owner.protocol==="pop3" && owner.pop_secret_key?[[I18n.translate("POP3-Zugang bearbeiten"),"edit",()=>PopSwitch.open(owner)]]:[]),
          ...(owner.id?[[I18n.translate("Importordner zusammenführen"),"folder",()=>ImportRouting.mergeFolders(owner.id)]]:[]),
          ...(state.accounts.some(a=>a.id===owner.id&&a.protocol==="pop3")?[[I18n.translate("POP3-Duplikate prüfen"),"mail",()=>ImportRouting.popDuplicates(owner.id)]]:[]),
        ]);
      };
      if (closed("a" + owner.id)) continue;
      const all = folderIndex().byOwner.get(owner.id) || [];
      const byPath = new Map(all.map((x) => [pathOf(x), x])),
        children = new Map(),
        parents = new Map();
      for (const folder of all) {
        let parent = null;
        const path = pathOf(folder),
          sep = folder.delimiter ?? "/";
        if (folder.kind === "custom" && sep) {
          let at = path.lastIndexOf(sep);
          while (at > 0) {
            const candidate = byPath.get(path.slice(0, at));
            if (candidate && candidate.id !== folder.id) {
              parent = candidate.id;
              break;
            }
            at = path.lastIndexOf(sep, at - 1);
          }
        }
        if (folder.trash_root && (!parent || folder.trash_root === folder.id))
          parent = primary("trash", owner.id) || null;
        parents.set(folder.id, parent);
        if (!children.has(parent)) children.set(parent, []);
        children.get(parent).push(folder);
      }
      for (const list of children.values())
        list.sort(
          (a, b) =>
            (roles[a.kind]?.[2] ?? 20) - (roles[b.kind]?.[2] ?? 20) ||
            collator.compare(pathOf(a), pathOf(b)) ||
            a.id - b.id,
        );
      const branch=parent=>"siblings/"+owner.id+"/"+(parent||0);
      if(owner.id && !all.some(f=>f.kind==="outbox")) {
        const roots=children.get(null)||[];
        const split=roots.findIndex(folder=>!roles[folder.kind]);
        roots.splice(split<0?roots.length:split,0,{id:0,virtual:true});
        children.set(null,roots);
      }
      for(const [parent,list] of children) SidebarOrder.branch(branch(parent),list);
      function folderRow(folder, level) {
        const line = document.createElement("div");
        line.className = "folder-line";
        line.dataset.folderLine = folder.id;
        line.style.paddingLeft = Math.min(level, 5) * 9 + "px";
        body.append(line);
        const descendants = children.get(folder.id) || [],
          key = "f" + folder.id;
        if (descendants.length) {
          const t = toggle(key, pathOf(folder));
          t.classList.add("branch-fold");
          t.querySelector(".cut").hidden = true;
          line.append(t);
        } else {
          const spacer = document.createElement("span");
          spacer.className = "branch-space";
          line.append(spacer);
        }
        const text = label(folder, parents.get(folder.id));
        const b = row(
          line,
          text,
          folder.trash_root ? "trash" : folder.archive_lock ? "lock" : roles[folder.kind]?.[1] || "folder",
          () => open(folder),
          selected(folder),
          folder.kind === "outbox" ? folder.total+state.specialCounts.filter(x=>x.kind==="outbox"&&x.owner===owner.id).reduce((a,x)=>a+x.total,0) : folder.kind === "drafts" ? folder.visible_total : folder.kind === "inbox" ? inboxCount(folder) : folder.available_unread ?? folder.unread,
        );
        if(folder.kind==="outbox")b.dataset.virtualKind="outbox";
        Organize.folderMark(b,folder);
        b.dataset.folderId = folder.id;
        b.dataset.folderKind = folder.kind;
        b.title =
          owner.email +
          " / " +
          pathOf(folder) +
          " · " +
          folder.visible_total +
          I18n.translate(" Nachrichten");
        if(folder.archive_lock)b.title+=" · "+tr("Schreibgeschützt");
        if (folder.pending_op) {
          const pending = document.createElement("span");
          pending.className = "pending-folder";
          pending.title = folder.folder_error || I18n.translate("Abgleich ausstehend");
          pending.innerHTML = icon(folder.folder_error ? "info" : "clock");
          b.append(pending);
        }
        if (!folder.trash_root) SidebarOrder.tag(line,b,branch(parents.get(folder.id)),folder.id);
        if (!folder.trash_root || folder.trash_root === folder.id) {
          const action = ib(
            I18n.translate("Ordneraktionen für ") + text + " · " + owner.email,
            "more",
            () => Forms.folderMenu(folder),
          );
          action.classList.add("folder-actions");
          line.append(action);
          b.oncontextmenu = (e) => {
            e.preventDefault();
            Forms.folderMenu(folder);
          };
        }
        if (!closed(key))
          for (const child of descendants) folderRow(child, level + 1);
      }
      for(const root of children.get(null)||[]) {
        if(!root.virtual){folderRow(root,0);continue;}
        const line=document.createElement("div");
        line.className="folder-line";
        const spacer=document.createElement("span");spacer.className="branch-space";
        line.append(spacer);body.append(line);
        row(
          line,
          I18n.translate("Postausgang"),
          "clock",
          () => {
            scope(owner.id);
            return openFolder("outbox", I18n.translate("Postausgang"));
          },
          state.account === owner.id &&
            !state.folder &&
            state.kind === "outbox",
          state.specialCounts
            .filter((x) => x.kind === "outbox" && x.owner === owner.id)
            .reduce((s, x) => s + x.total, 0),
        ).dataset.virtualKind = "outbox";
        const end=document.createElement("span");end.className="folder-action-space";line.append(end);
        SidebarOrder.tag(line,line.querySelector(".navrow"),branch(null),0);
      }
      const searchSection = section(
        body,
        I18n.translate("Suchordner"),
        "search:" + owner.id,
        true,
      );
      for (const [text, kind, ic] of [
        [I18n.translate("Markierte E-Mails"), "fav", "marker"],
        [I18n.translate("Nachverfolgung"), "followup", "flag"],
        [I18n.translate("Zurückgestellt"), "snoozed", "bell"],
      ])
        row(
          searchSection.body,
          text,
          ic,
          () => {
            scope(owner.id);
            return openFolder(kind, text);
          },
          state.account === owner.id &&
            state.localScope === !owner.id &&
            !state.folder &&
            state.kind === kind,
        );
      for (const search of searches.filter((x) =>
        owner.id ? x.account_id === owner.id : x.local_only,
      ))
        savedSearch(searchSection.body, search);
    }
    SidebarOrder.arrange(mailboxes, "mailboxes");
    }
    const common = section(sc, I18n.translate("Gemeinsame Ansichten"), "shared", true);
    for (const [name, kind, ic] of builtins)
      row(
        common.body,
        name,
        ic,
        () => {
          state.account = 0;
          state.localScope = false;
          return openFolder(kind, name);
        },
        !state.account &&
          !state.localScope &&
          !state.folder &&
          !state.category &&
          state.kind === kind,
      );
    if (state.feedIds.length)
      row(common.body, I18n.translate("Newsfeeds"), "rss", () => navigate("feeds"));
    for (const search of searches.filter((x) => !x.account_id && !x.local_only))
      savedSearch(common.body, search);
    const categories = section(sc, I18n.translate("Kategorien"), "categories", true,
      ib(tr("Kategorien anheften"),"pin",Organize.managePins));
    for (const cat of cats()) Organize.categoryRow(row,categories.body,cat,false,pinnedCategories.has(cat));
    if (!state.accounts.length) f.append(button(I18n.translate("Sicherung importieren"), "restore", () => Forms.archive(true)));
    f.append(button(I18n.translate("Konto hinzufügen"), "plus", () => Forms.account()));
    restoreScroll();
    MailDrag.listen(sc);
  }
  return { updatePane, togglePane, rememberScroll, restoreScroll, mailboxInbox, mailboxCounts, unreadBreakdown, render, open, openOwner, label, primary, favoriteChoice, isFavorite, favoriteMenu };
})();

const MailDrag = (() => {
  const type = "application/x-sioni-mail";
  let drag = null, marked = null, hover = null, timer = 0;
  function highlight(row) {
    if (marked === row) return;
    marked?.classList.remove("mail-drop-target");
    marked = row;
    marked?.classList.add("mail-drop-target");
  }
  function expandLater(trigger) {
    if (trigger === hover) return;
    clearTimeout(timer);
    hover = trigger;
    if (trigger) timer = setTimeout(() => {
      if (drag && trigger.isConnected && trigger.getAttribute("aria-expanded") === "false") trigger.click();
    },650);
  }
  function clear() {
    highlight(null);expandLater(null);drag = null;
  }
  function start(e,m) {
    if (!e.dataTransfer || AppLock.locked || m.folder_kind === "outbox" ||
        e.target.closest("button,input,a")) {e.preventDefault();return;}
    clear();
    const ids = state.checked.has(m.id) ? [...state.checked] : [m.id];
    drag = {ids,owner:m.account_id || 0,source:ids.length === 1 ? m.folder_id : 0};
    e.dataTransfer.clearData();
    e.dataTransfer.setData(type,String(m.id));
    e.dataTransfer.effectAllowed = "move";
  }
  function candidate(e) {
    if (!drag || AppLock.locked || !e.dataTransfer?.types.includes(type)) return null;
    const line = e.target.closest("[data-folder-line]");
    const row = line?.querySelector("[data-folder-id]") || e.target.closest("[data-favorite-id]");
    const id = Number(row?.dataset.folderId || row?.dataset.favoriteId);
    const f = id && state.folders.find(f => f.id === id);
    return f && !f.trash_root && f.kind !== "outbox" && (f.account_id || 0) === drag.owner &&
      id !== drag.source ? {row,id} : null;
  }
  function listen(sc) {
    sc.addEventListener("dragover",e => {
      if (!drag || !e.dataTransfer?.types.includes(type)) return;
      const dest = candidate(e);
      e.preventDefault();
      e.dataTransfer.dropEffect = dest ? "move" : "none";
      highlight(dest?.row || null);
      const line = e.target.closest("[data-folder-line]");
      const trigger = line?.querySelector('.branch-fold[aria-expanded="false"]') ||
        e.target.closest('.account-fold[aria-expanded="false"]');
      expandLater(trigger || null);
      const box = sc.getBoundingClientRect();
      if (e.clientY < box.top+28) sc.scrollTop -= 18;
      else if (e.clientY > box.bottom-28) sc.scrollTop += 18;
    });
    sc.addEventListener("dragleave",e => {
      if (!sc.contains(e.relatedTarget)) {highlight(null);expandLater(null);}
    });
    sc.addEventListener("drop",e => {
      if (!drag || !e.dataTransfer?.types.includes(type)) return;
      e.preventDefault();
      const dest = candidate(e), ids = drag.ids;
      clear();
      if (dest) MailComfort.moveTo(ids,dest.id).catch(showError);
    });
  }
  window.addEventListener("dragend",clear);
  window.addEventListener("blur",clear);
  return {start,clear,listen};
})();

// Saved searches reference the existing mail query. Only explicitly enabled
// badges submit a count, shared by a pinned shortcut and its original row.
const Search139=(()=>{
  const items=()=>state.prefs.saved_searches||[];
  const presets={"":"Keine zusätzliche Einschränkung",old:"Ungelesen und älter als 7 Tage",empty:"Ohne Kategorie",day:"Letzte 24 Stunden",high:"Hohe Priorität (gespeicherte Kopfzeilen)",late:"Markiert und überfällig"};
  function conditions(body,f){
    const {select,checked,node,uid}=Views139;
    const block=node("details"),rows=node("div");
    block.open=!!(f.clauses139?.length||f.preset139);
    block.append(node("summary",tr("Weitere Bedingungen und Ausnahmen")));
    const preset=select(block,"Zusatzfilter",presets,f.preset139||"","preset139");
    const mode=select(block,"Weitere Bedingungen",{and:"Alle erfüllen (UND)",or:"Mindestens eine erfüllen (ODER)"},f.logic139||"and","logic139");
    block.append(node("small",tr("Die Verknüpfung gilt für die folgenden Zeilen. Ausschlüsse gelten immer.")),rows);
    function add(rule={}){
      if(rows.children.length>=32)return;
      const row=node("div");row.className="v139-grid condition139";rows.append(row);
      const field=select(row,"Feld",{from:"Absender",domain:"Absenderdomain",to:"Empfänger",subject:"Betreff",body:"Nachrichtentext",category:"Kategorie"},rule.field||"from",uid());
      const input=node("input");input.placeholder=tr("Suchbegriff");input.value=rule.value||"";input.maxLength=512;row.append(input);
      const exclude=checked(row,"Ausschließen",!!rule.exclude,uid());
      const remove=node("button",tr("Entfernen"));remove.type="button";remove.onclick=()=>row.remove();row.append(remove);
      row.rule=()=>({field:field.value,value:input.value.trim(),exclude:exclude.checked});
    }
    for(const c of f.clauses139||[])add(c);
    const plus=node("button",tr("Bedingung hinzufügen"));plus.type="button";plus.id="add139";plus.onclick=()=>add();block.append(plus);
    const name=body.querySelector("#s-name");(name.closest("label")||name).before(block);
    const advanced=Mail14.search(block,f);
    return filter=>{
      advanced(filter);
      const rules=Array.from(rows.children,x=>x.rule()).filter(r=>r.value);
      if(rules.length){filter.clauses139=rules;filter.logic139=mode.value;}
      else {delete filter.clauses139;delete filter.logic139;}
      if(preset.value)filter.preset139=preset.value;else delete filter.preset139;
    };
  }
  function templates(){
    menu(tr("Suchordner erstellen"),[
      ["Eigene Suche",{}],[presets.old,{preset139:"old"}],["Größer als 10 MB",{larger_than_bytes:10485760}],
      ["PDF-Anhänge",{attachment_type:"pdf"}],[presets.empty,{preset139:"empty"}],["Bestimmter Absender",{from:""},true],
      ...["day","high","late"].map(k=>[presets[k],{preset139:k}])
    ].map(([name,filters,sender139],i)=>[tr(name),"search",()=>Forms.search({name:i?tr(name):"",filters,sender139})]));
  }
  async function save(value){
    await call("setting",{key:"saved_searches",value});state.prefs.saved_searches=value;folders();
  }
  function change(s,patch){return save(items().map(x=>x.id===s.id?{...x,...patch}:x));}
  function rename(s,copy){
    const {node,uid}=Views139;
    const input=node("input");input.value=s.name+(copy?" · "+tr("Kopie"):"");input.id="name139";
    modal(tr(copy?"Duplizieren":"Umbenennen"),input,async()=>{
      const name=input.value.trim();if(!name)throw Error(tr("Bitte einen Namen eingeben."));
      if(copy)return save([...items(),{...s,id:uid(),name,pin139:false}]);
      if(state.searchActive&&state.title===s.name)state.title=name;
      const key="work19:"+state.root+":sets";
      const sets=JSON.parse(localStorage.getItem(key)||"[]");
      for(const set of sets)set.items=set.items.map(x=>x===s.name||x.id===s.id&&s.id?{id:s.id,name}:x);
      await change(s,{name});localStorage.setItem(key,JSON.stringify(sets));
    });
  }
  const cache=new Map(),parts14=new Map();
  async function totals14(id,args){
    if(args.account||args.local_only||args.folder||args.archive_group||args.answer14||args.preset139||args.search_profile||args.period_days||args.when14||args.favorites_only||state.accounts.length>8||!state.accounts.length)return call("counts139",args);
    const signature=JSON.stringify(args),previous=parts14.get(id);
    const parts=previous?.signature===signature?previous.parts:new Map();
    parts14.set(id,{signature,parts});
    const result=[0,0];
    for(const owner of [0,...state.accounts.map(a=>a.id)]){
      const folders=state.folders.filter(f=>(f.account_id||0)===owner);
      if(!folders.length)continue;
      const stamp=JSON.stringify(folders.map(f=>[f.id,f.rev14,f.total,f.unread]));
      let part=parts.get(owner);
      if(part?.stamp!==stamp){
       const value=await call("counts139",{...args,account:owner,local_only:!owner});
       part={stamp,value};parts.set(owner,part);
      }
      result[0]+=part.value[0];result[1]+=part.value[1];
    }
    return result;
  }
  let dragged,chain=Promise.resolve();
  function count(b,s){
    const {node}=Views139;
    if(!s.count139)return;
    const label=node("small");label.className="badge139";b.append(label);
    const f=s.filters||{},args={...f,...Mail14.scopes(f),query:s.query||s.text||f.query||"",from:f.from||f.sender,to:f.to||f.recipient,
      kind:s.folder_only?s.kind||"all":"all",folder:s.folder_only?s.folder_id||0:0,account:s.account_id||0,
      category:s.category||f.category||"",local_only:!!s.local_only,search_active:true,include_trash:SearchOptions.flags().include_trash,
      starred:s.tab==="starred"||f.starred,unread:s.tab==="unread"||f.unread};
    const stamp=JSON.stringify([args,state.folders.filter(x=>!args.folder||x.id===args.folder).filter(x=>!args.account||x.account_id===args.account).map(x=>[x.id,x.total,x.unread,x.rev14]),(f.preset139==="day"||f.preset139==="old"||f.preset139==="late"||f.period_days||f.when14)?Math.floor(Date.now()/60000):0]);
    let entry=cache.get(s.id);
    if(entry?.stamp!==stamp){
      const task=chain.then(()=>cache.get(s.id)?.stamp===stamp?totals14(s.id,args):null);
      chain=task.catch(()=>{});cache.set(s.id,entry={stamp,task,args});
    }
    entry.task.then(v=>{
      if(!v||!b.isConnected)return;
      label.title=tr("Gesamt")+" "+v[0]+" · "+tr("Ungelesen")+" "+v[1];
      label.textContent=s.count139==="both"?v.join(" / "):v[+(s.count139==="unread")];
    }).catch(()=>{cache.delete(s.id);});
  }
  function bind(b,s,remove){
    const mail=!["files","pdf"].includes(s.profile_target);
    b.dataset.search139=s.id;b.draggable=true;
    b.ondragstart=e=>{dragged=s.id;e.stopPropagation();e.dataTransfer.setData("application/x-sioni-search",s.id);};
    b.ondragend=()=>dragged=null;
    b.ondragover=e=>{if(dragged){e.stopPropagation();e.preventDefault();}};
    b.ondrop=e=>{
      if(!dragged)return;e.stopPropagation();e.preventDefault();
      const src=items().find(x=>x.id===dragged);dragged=null;
      if(!src||src.id===s.id||!!src.local_only!==!!s.local_only||(src.account_id||0)!==(s.account_id||0))return;
      const list=[...items()],at=list.indexOf(s);list.splice(list.indexOf(src),1);list.splice(at,0,src);save(list).catch(showError);
    };
    if(mail)count(b,s);
    b.oncontextmenu=e=>{
      e.preventDefault();e.stopPropagation();
      menu(s.name,[
        ...(mail?[[tr("Bearbeiten"),"edit",()=>Forms.search(s)]]:[]),
        [tr("Umbenennen"),"edit",()=>rename(s,false)],[tr("Duplizieren"),"copy",()=>rename(s,true)],
        [tr(s.pin139?"Aus Favoriten lösen":"An Favoriten anheften"),"star",()=>change(s,{pin139:!s.pin139})],
        ...(mail?[[tr("Zähler"),"settings",()=>menu(tr("Zähler"),Object.entries({"":"Aus",total:"Gesamt",unread:"Ungelesen",both:"Gesamt / Ungelesen"}).map(([k,name])=>[(k===(s.count139||"")?"✓ ":"")+tr(name),"check",()=>change(s,{count139:k})]))]]:[]),
        [tr("Suchordner entfernen"),"trash",remove]
      ]);
    };
  }
  return {bind,conditions,templates,invalidate:(cmd,change)=>{
    const ids=new Set(change?.ids||[]),affected=state.list?.filter(m=>ids.has(m.id))||[];
    for(const [id,{args:a}] of cache){
      if(cmd==="action"&&affected.length===ids.size&&ids.size&&["read","unread","star","unstar","category"].includes(change.op)){
        if(a.account&&!affected.some(m=>m.account_id===a.account))continue;
        if(a.folder&&!affected.some(m=>m.folder_id===a.folder))continue;
        if(change.op==="category"&&!a.category&&!a.search_profile&&!a.clauses139?.length&&a.preset139!=="empty")continue;
      }
      if(cmd!=="action"||!["read","category","star"].includes(change.op))parts14.delete(id);
      cache.delete(id);
    }
  }};
})();
