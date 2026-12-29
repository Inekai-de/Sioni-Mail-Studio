"use strict";
const SenderDirectory = (() => {
  let active = null;
  let initialSearch = "";
  let initialList = "safe";

  function open(search = "", list = "safe") {
    formDone();
    if (mode !== "main") return call("openSenderDirectory", {search,list});
    initialSearch = search;
    initialList = list === "blocked" ? list : "safe";
    state.settingsTab = "Absender und Domains";
    return navigate("settings");
  }

  function receipt(message, source, list = "safe") {
    notify(message);
    if (!source || AppLock.locked) return;
    $("#toast").append(button(tr("Eintrag anzeigen"),"chevron_right",() => {
      $("#toast").hidden = true;
      return open(source,list);
    }));
  }

  function field(caption, control) {
    const label = document.createElement("label");
    label.className = "field";
    label.append(document.createTextNode(caption), control);
    return label;
  }

  function mailboxes(selected, filter) {
    const select = document.createElement("select");
    const first = filter ? tr("Alle Postfächer") : tr("Postfach wählen");
    select.add(new Option(first, ""));
    select.add(new Option(tr("Lokale Ordner"), "0"));
    for (const account of state.accounts) select.add(new Option(account.email, String(account.id)));
    select.value = String(selected ?? "");
    return select;
  }

  function sourceLabel(row) {
    return row.kind === "domain" ? "@" + row.source : row.source;
  }
  function mailboxLabel(row) {
    return row.owner === null || row.owner === -1 ? tr("Alle Postfächer") : row.mailbox || tr("Lokale Ordner");
  }
  function scopeLabel(row) {
    if (row.scope === "always") return tr("Immer zugelassener Absender");
    if (row.scope === "images") return tr("Nur externe Bilder");
    if (row.scope === "filter") return tr("Nur Spamfilter");
    if (row.scope === "blocked") return tr(row.kind === "domain" ? "Gesperrte Domain" : "Gesperrter Absender");
    return tr(row.kind === "domain" ? "Sichere Domain" : "Sicherer Absender");
  }

  async function render(view) {
    let list = initialList, page = 1, serial = 0, timer, previousResult = "";
    initialList = "safe";
    const box = document.createElement("section");
    box.className = "settingsrow sender-directory";
    const actions = document.createElement("div");
    actions.className = "sender-directory-actions";
    const tabs = document.createElement("div");
    tabs.className = "sender-tabs";
    tabs.setAttribute("role", "group");
    tabs.ariaLabel = tr("Absenderliste");
    const filters = document.createElement("div");
    filters.className = "sender-filters";
    const query = document.createElement("input");
    query.id = "sender-search";
    query.type = "search";
    query.placeholder = tr("Adresse oder Domain suchen …");
    query.value = initialSearch;
    initialSearch = "";
    const owner = mailboxes(null,true);
    owner.id = "sender-filter-owner";
    filters.append(field(tr("Suche"),query),field(tr("Postfach"),owner));

    const entries = document.createElement("div");
    entries.className = "sender-entries";
    entries.setAttribute("role","list");
    const footer = document.createElement("div");
    footer.className = "sender-pages";
    const count = document.createElement("small");
    count.setAttribute("role","status");
    const position = document.createElement("span");
    const prev = ib(tr("Vorherige Seite"), "chevron_left", () => load(page - 1));
    const next = ib(tr("Nächste Seite"), "chevron_right", () => load(page + 1));
    footer.append(count,spacer(),prev,position,next);
    const tabButtons = [
      ["safe",tr("Sicher",null,"Absenderliste"),"shield"],
      ["blocked",tr("Gesperrt",null,"Absenderliste"),"spam"],
    ].map(([key,label,glyph]) => {
      const tab = button(label,glyph,async () => {
        if (list === key) return;
        list = key;
        await load(1);
      });
      tab.dataset.list = key;
      tabs.append(tab);
      return tab;
    });
    const add = button(tr("Eintrag hinzufügen"),"plus",edit,"primary");
    actions.append(tabs,spacer(),add);
    box.append(actions,filters,entries,footer);
    view.append(box);

    function edit() {
      const blocking = list === "blocked";
      const body = document.createElement("div");
      const target = mailboxes(owner.value || state.prefs.default_sender ||
        (state.accounts.length === 1 ? state.accounts[0].id : state.accounts.length ? "" : 0), false);
      target.id = "sender-target";
      target.required = !blocking;
      const kind = document.createElement("select");
      kind.id = "sender-kind";
      kind.add(new Option(tr("Absenderadresse"),"address"));
      kind.add(new Option(tr("Domain"),"domain"));
      const input = document.createElement("input");
      input.id = "sender-source";
      input.required = true;
      input.autocomplete = "off";
      const valueField = field(tr("Absenderadresse"),input);
      function kindChanged() {
        valueField.firstChild.textContent = tr(kind.value === "address" ? "Absenderadresse" : "Domain");
        input.type = !blocking && kind.value === "address" ? "email" : "text";
        input.placeholder = kind.value === "address" ? "post@example.org" : "example.org";
      }
      kind.onchange = kindChanged;
      kindChanged();
      if(blocking) {
        const note=document.createElement("p");
        note.textContent=tr("Sperren gelten für alle aktuellen und künftigen Postfächer.");
        body.append(note);
      } else body.append(field(tr("Postfach"),target));
      body.append(field(tr("Eintragstyp"),kind),valueField);
      if(blocking){
        const hint=document.createElement("small");hint.className="muted";
        hint.textContent=tr("Für eine ganze Domain gilt example.com, @example.com oder *@example.com. Subdomains kannst du separat sperren.");
        body.append(hint);
        input.onchange=()=>{
          const text=input.value.trim();
          if(kind.value==="address" && (text.startsWith("*@") || text.startsWith("@") || (!text.includes("@") && text.includes(".")))){
            kind.value="domain";kindChanged();
          }
        };
      }
      modal(tr(blocking ? "Absender oder Domain sperren" : "Absender oder Domain freigeben"),body,async () => {
        if (!blocking && !target.value) throw Error(tr("Postfach wählen"));
        const saved = await call("setSafeSource",{scope:blocking ? "blocked" : "full",kind:kind.value,
          owner:blocking ? -1 : Number(target.value),source:input.value.trim(),enabled:true});
        if (!box.isConnected) return;
        if (!blocking && owner.value && Number(owner.value) !== saved.owner) owner.value = String(saved.owner);
        query.value = sourceLabel(saved);
        notify(tr("Eintrag gespeichert für {mailbox}.",{mailbox:mailboxLabel(saved)}));
        await load(1);
      },tr(blocking ? "Sperren" : "Freigeben"));
    }

    function entry(row) {
      const el = document.createElement("div");
      el.className = "entry sender-entry";
      el.setAttribute("role","listitem");
      const symbol = document.createElement("span");
      symbol.className = "sender-symbol";
      symbol.innerHTML = icon(row.scope === "images" ? "image" : row.scope === "filter" ? "filter" : row.kind === "domain" ? "globe" : "user");
      const detail = document.createElement("div");
      const name = document.createElement("strong");
      name.textContent = sourceLabel(row);
      const info = document.createElement("small");
      info.textContent = scopeLabel(row) + " · " + mailboxLabel(row);
      detail.append(name,info);
      const remove = ib(tr("Eintrag für {source} entfernen",{source:name.textContent}),"trash",async () => {
        remove.disabled = true;
        try {
          if (row.scope === "images") await call("trust",{email:row.source,remove:true});
          else await call("setSafeSource",{owner:row.owner,kind:row.kind,source:row.source,scope:row.scope,enabled:false});
          notify(tr("Eintrag entfernt für {mailbox}.",{mailbox:mailboxLabel(row)}));
          await load(page);
        } finally { remove.disabled = false; }
      });
      el.append(symbol,detail,spacer(),remove);
      return el;
    }

    async function load(toPage = page) {
      if (!box.isConnected) return;
      clearTimeout(timer);
      page = Math.max(1,toPage);
      const request = ++serial;
      for (const tab of tabButtons) tab.setAttribute("aria-pressed",String(tab.dataset.list === list));
      box.dataset.list = list;
      owner.closest("label").hidden=list==="blocked";
      entries.setAttribute("aria-busy","true");
      try {
        const data = await call("senderDirectory",{list,page,search:query.value,owner:list==="blocked" || owner.value === "" ? null : Number(owner.value)});
        if (request !== serial || !box.isConnected) return;
        page = data.page;
        const filtered = Boolean(query.value.trim() || (list === "safe" && owner.value));
        const signature = JSON.stringify([list,filtered,data]);
        if (signature === previousResult) return;
        previousResult = signature;
        entries.replaceChildren(...data.entries.map(entry));
        if (!data.total) {
          const empty = document.createElement("p");
          empty.className = "sender-empty";
          empty.textContent = tr(filtered ? "Keine passenden Einträge." : "Diese Liste ist leer.");
          entries.append(empty);
        }
        count.textContent = I18n.counted(data.total,"{count} Eintrag","{count} Einträge");
        position.textContent = tr("Seite {page} von {pages}",{page:I18n.number(page),pages:I18n.number(data.pages)});
        prev.disabled = page <= 1;
        next.disabled = page >= data.pages;
      } catch (error) {
        if (request !== serial || !box.isConnected) return;
        previousResult = "";
        const message = document.createElement("p");
        message.textContent = tr("Die Liste konnte nicht geladen werden.") + " " + error.message;
        entries.replaceChildren(message,button(tr("Erneut versuchen"),"refresh",() => load(page)));
        count.textContent = position.textContent = "";
        prev.disabled = next.disabled = true;
      } finally {
        if (serial === request) entries.removeAttribute("aria-busy");
      }
    }
    query.oninput = () => {
      ++serial;
      page = 1;
      clearTimeout(timer);
      timer = setTimeout(wrap(() => load(1)),120);
    };
    owner.onchange = wrap(() => load(1));
    active = {box,load};
    await load(1);
  }
  async function refresh() {
    if (active?.box.isConnected) await active.load();
  }
  return {open,render,refresh,receipt};
})();
window.sioniSenderDirectory = (entry) => {
  if (!AppLock.locked) SenderDirectory.open(typeof entry==="string" ? entry : entry?.search || "",entry?.list).catch(showError);
};
