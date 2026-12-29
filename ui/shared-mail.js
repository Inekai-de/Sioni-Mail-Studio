"use strict";
const SharedMail = (() => {
  function element(tag, text = "", cls = "") {
    const node = document.createElement(tag);
    node.textContent = text;
    if (cls) node.className = cls;
    return node;
  }
  function field(panel, label, type) {
    const wrapper = element("label", label, "field");
    const control = element(type);
    wrapper.append(control);
    panel.append(wrapper);
    return control;
  }
  const enabled = owner => owner?.enabled && owner.protocol === "imap" && !state.prefs.demo_mode;
  const account = owner => ({account:owner.id, email:owner.email, host:owner.imap_host});
  const visible = node => node.isConnected && $("#dialog").open;

  async function load(title, command, args) {
    const message = element("p", tr("IMAP-Server wird abgefragt …"), "dialog-detail");
    modal(title, message);
    try {
      const result = await call(command,args);
      return visible(message) ? result : null;
    } catch (error) {
      if (visible(message)) message.textContent = error.message;
      return null;
    }
  }

  async function browse(owner) {
    const title = tr("Freigegebenes Postfach öffnen");
    const args = account(owner);
    const rows = await load(title,"sharedFolders",args);
    if (!rows) return;
    const panel = element("div","","import-routing");
    panel.append(element("strong",owner.email),
      element("p",tr("Alle erreichbaren IMAP-Ordner einschließlich freigegebener Postfächer. Suche nach Name oder Adresse."),"dialog-detail"));
    const search = field(panel,tr("Name oder Adresse"),"input");
    search.type = "search";
    const list = field(panel,tr("Ordner"),"select");
    list.required = true;
    list.size = 8;
    const favorite=element("input");
    favorite.type="checkbox";
    const note=element("label","", "check");
    note.append(favorite,document.createTextNode(tr("In den Ordnerfavoriten anzeigen")));
    panel.append(note);
    const lookup=wire=>state.folders.find(f=>f.account_id===owner.id &&
      f.remote_name===wire && !f.trash_root && !f.pending_op);
    function selection() {
      const current=lookup(list.value);
      favorite.disabled=!list.value;
      favorite.checked=favorite.defaultChecked=!!current && FolderNav.isFavorite(current);
    }
    list.onchange=selection;
    const shared = name => /^(?:shared|users?|other users|public|freigegeben|öffentlich|andere benutzer|gemeinsam)(?:\b|[./])/i.test(name);
    rows.sort((a,b) => Number(shared(b.name))-Number(shared(a.name)) || a.name.localeCompare(b.name));
    function filter() {
      const query = search.value.trim().toLocaleLowerCase();
      const options = rows.filter(r => r.name.toLocaleLowerCase().includes(query))
        .map(row => new Option(row.name,row.wire));
      list.replaceChildren(...options);
      if (options.length) list.selectedIndex = 0;
      selection();
    }
    search.oninput = filter;
    filter();
    modal(title,panel,async () => {
      const wire = list.value;
      if (!wire) return false;
      const changed=favorite.checked!==favorite.defaultChecked;
      const add=favorite.checked;
      const result = await call("openSharedFolder",{...args,wire});
      if (!visible(panel)) return false;
      formDone();
      if (lookup(wire)?.total !== result.messages) await syncMail(false, owner.id);
      if (AppLock.locked) return false;
      const folder = lookup(wire);
      if (!folder) throw Error(tr("Ordner noch nicht synchronisiert. Bitte das Postfach erneut abrufen."));
      if(changed) {
        await call("favoriteFolder",{id:folder.id,op:add?"add":"remove",account:owner.id,sharedWire:wire});
        await snap();
      }
      if(!AppLock.locked)await FolderNav.open(folder);
    },tr("Öffnen"));
    search.focus();
  }

  async function manage(owner, folder) {
    const title = tr("Ordnerfreigabe");
    const args = {...account(owner),id:folder.id,wire:folder.remote_name};
    const rows = await load(title,"sharedRights",args);
    if (!rows) return;
    const panel = element("div","","import-routing");
    const path = owner.email + " / " + (folder.path || folder.name);
    const read = tr("Lesen");
    const edit = tr("Lesen, markieren und Nachrichten hinzufügen");
    const remove = tr("Direkte Freigabe aufheben");
    const grant = tr("Freigabe speichern");
    panel.append(element("strong",path),element("p",
      tr("Die Freigabe gilt nur für diesen Ordner. Gruppenrechte und Sonderrechte bleiben erhalten."),"dialog-detail"));
    const entries = field(panel,tr("Berechtigungen auf dem Server"),"select");
    entries.add(new Option(tr("Neue Freigabe"),""));
    for (const row of rows) {
      const label = row.preset ? (row.preset === "lr" ? read : edit) : row.rights;
      const opt = new Option(row.user + " · " + label,row.user);
      opt.disabled = !row.preset;
      entries.add(opt);
    }
    const user = field(panel,tr("Benutzerkennung auf dem IMAP-Server"),"input");
    user.required = true;
    user.autocomplete = "off";
    user.maxLength = 254;
    const right = field(panel,tr("Berechtigung"),"select");
    function configure() {
      const row = rows.find(row => row.user === entries.value);
      user.value = entries.value;
      user.readOnly = !!row;
      right.replaceChildren(new Option(read,"lr"),new Option(edit,"lrswi"));
      if (row) {
        right.add(new Option(remove,""));
        right.value = row.preset;
      }
    }
    entries.onchange = configure;
    configure();
    modal(title,panel,async () => {
      const id = user.value.trim();
      const before = rows.find(row => row.user === entries.value);
      if (!before && rows.some(row => row.user.toLowerCase() === id.toLowerCase()))
        throw Error(tr("Diese Kennung ist bereits eingetragen."));
      if (before && before.preset === right.value) return;
      const request = {...args,user:id,previous:before?.rights ?? null,rights:right.value};
      const action = right.value ? grant : remove;
      const summary = [path,id,right.selectedOptions[0].textContent].join(" · ");
      confirmBox(title,summary,async () => {
        await call("changeSharedRights",{...request,confirmed:true});
        notify(tr("Der Server hat die Änderung bestätigt."));
      },action);
      return false;
    },tr("Weiter"));
  }

  function accountActions(owner) {
    return enabled(owner) ? [[tr("Freigegebenes Postfach öffnen"),"folder",() => browse(owner)]] : [];
  }
  function folderActions(folder) {
    const owner = state.accounts.find(a => a.id === folder.account_id);
    return enabled(owner) && folder.remote_name && !folder.trash_root && !folder.pending_op ?
      [[tr("Ordnerfreigabe"),"folder",() => manage(owner,folder)]] : [];
  }
  return {accountActions,folderActions};
})();
