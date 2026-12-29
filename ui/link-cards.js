"use strict";

// Keep the preview outside the editable DOM. Neither the saved mail nor a reply
// should contain the local permission details or any of the controls.
const LinkCards = (() => {
  const documentType = /\.(pdf|doc[xm]?|dot[xm]?|xls[bxm]?|xlt[xm]?|ppt[xm]?|pps[xm]?|pot[xm]?|odt|ods|odp|odg|rtf|txt|csv|tsv|md|pages|numbers|key|epub|one|vsdx?|loop|fluid)$/i;
  const cloudTypes = {w:"Word",x:"Excel",p:"PowerPoint",b:"PDF",o:"OneNote",v:"Video",i:"Bild"};
  const installed = new WeakSet();
  function text(tag, value, cls) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (value) node.textContent = value;
    return node;
  }
  function clean(value) {
    return String(value || "").replace(/[\u0000-\u001f\u007f-\u009f\u00ad\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/g,"").trim();
  }
  function describe(raw) {
    if (!/^https?:\/\//i.test(raw) || /[\\\r\n\t]/.test(raw)) return;
    let url;
    try { url = new URL(raw); } catch { return; }
    if (url.username || url.password) return;
    const host = url.hostname;
    const cloud = /(^|\.)(sharepoint\.com|onedrive\.com|1drv\.ms)$/.test(host) || host === "onedrive.live.com";
    const path = url.pathname;
    const token = (path.match(/^\/:([a-z]+):\//i)?.[1] ||
      (/(^|\.)1drv\.ms$/.test(host) ? path.match(/^\/([a-z]+)\//i)?.[1] : ""))?.toLowerCase();
    let name = path.split("/").pop();
    try { name = decodeURIComponent(name); } catch {}
    if (cloud || !documentType.test(name)) {
      for (const [key, value] of url.searchParams) {
        if (/^(file(name)?|download|id)$/i.test(key) && documentType.test(value)) {
          name = value.split("/").pop();
          break;
        }
      }
    }
    name = clean(name);
    const ext = name.match(documentType)?.[1]?.toLowerCase();
    const loop = /(^|\.)loop\.(cloud\.microsoft|microsoft\.com|office\.com)$/.test(host)
      || (cloud && (token === "fl" || token === "loop")) || ext === "loop" || ext === "fluid";
    const docs = host === "docs.google.com" && path.match(/^\/(document|spreadsheets|presentation)\/d\//)?.[1];
    if (!ext && !loop && !cloud && !docs) return;
    if (!ext && path === "/" && !url.search && !url.hash) return;
    const fallback = loop ? tr("Loop-Komponente") : docs ? "Google Docs" :
      /(^|\.)sharepoint\.com$/.test(host) && !host.endsWith("-my.sharepoint.com") ? "SharePoint" : "OneDrive";
    const type = loop ? "Loop" : ext ? ext.toUpperCase() :
      (docs && {document:"Google Docs",spreadsheets:"Google Sheets",presentation:"Google Slides"}[docs]) ||
      (Object.hasOwn(cloudTypes, token) && tr(cloudTypes[token])) || tr("Dateilink");
    // Opaque SharePoint and OneDrive identifiers are not filenames.
    return {url:url.href, name:ext ? name : fallback, type, host:url.host, loop,
      checkable:cloud && url.protocol === "https:" && !url.port && token !== "f"};
  }

  function collect(editor) {
    const links = new Map();
    function add(raw) {
      const item = describe(raw);
      if (item && !links.has(item.url)) links.set(item.url,item);
    }
    // A link's actual target always takes precedence over its display text.
    const tree = document.createTreeWalker(editor,NodeFilter.SHOW_ELEMENT|NodeFilter.SHOW_TEXT,{
      acceptNode(node) {
        if (node.nodeType === Node.TEXT_NODE) return NodeFilter.FILTER_ACCEPT;
        if (node.matches("script,style,[hidden],template")) return NodeFilter.FILTER_REJECT;
        if (node.matches("a[href]")) {
          add(node.getAttribute("href").trim());
          return NodeFilter.FILTER_REJECT;
        }
        return NodeFilter.FILTER_SKIP;
      }
    });
    let node;
    while ((node = tree.nextNode())) {
      for (const match of node.data.matchAll(/https?:\/\/[^\s<>"„“”«»]+/gi)) {
        let raw = match[0].replace(/[.,;:!?]+$/,"");
        for (const [open,close] of [["(",")"],["[","]"],["{","}"]]) {
          if (raw.endsWith(close) && raw.split(close).length > raw.split(open).length) raw = raw.slice(0,-1);
        }
        add(raw);
      }
    }
    return links;
  }

  const roleLabel = role => tr(role === "read" ? "Nur lesen" : role === "write" ? "Bearbeiten" : role === "owner" ? "Besitzer" : "Andere Berechtigung");
  function summary(account, file) {
    const head = text("div", "", "card-file-summary");
    head.append(text("strong", file.name), text("bdi", file.host));
    const email = state.accounts.find(a => String(a.id) === String(account))?.email;
    if (email) head.append(text("small",tr("Microsoft-Konto") + " · " + email,"muted"));
    return head;
  }
  function accessList(info) {
    const panel = text("div", "", "card-grants");
    for (const grant of info.grants) {
      const name = clean(grant.name);
      const email = clean(grant.email);
      const subject = [name,email !== name ? email : ""].filter(Boolean).join(" · ") || tr(
        grant.scope === "anonymous" ? "Jeder mit dem Link" :
        grant.scope === "organization" ? "Organisation mit Link" :
        grant.scope === "existingAccess" ? "Personen mit vorhandenem Zugriff" :
        "Keine Namensangabe");
      const row = text("div");
      row.append(text("bdi",subject),text("span",roleLabel(grant.role)));
      const expires = Date.parse(grant.expires);
      if (Number.isFinite(expires)) row.append(text("small",
        tr("Gültig bis") + " " + new Date(expires).toLocaleString(I18n.locale), "muted"));
      panel.append(row);
    }
    if (!info.grants.length) panel.append(text("p",tr("Keine Freigaben sichtbar.")));
    return panel;
  }

  function review(args, info, current, suggested="") {
    const body = text("div","","card-permissions");
    body.append(summary(args.account,info.target),accessList(info),
      text("p",tr("Microsoft zeigt je nach Berechtigung nur einen Teil der Freigaben."),"muted"));
    if (info.more) body.append(text("p",tr("Es gibt weitere Freigaben. Öffne die Datei im Browser, um sie zu prüfen.")));
    const fields = text("div","","fields2");
    const address = text("label",tr("E-Mail-Adresse"),"field");
    const who = text("input");
    who.type = "email";who.value=suggested;
    who.required = true;
    who.autocomplete = "off";
    address.append(who);
    const permission = text("label",tr("Berechtigung"),"field");
    const role = text("select");
    for (const value of ["read","write"]) role.add(new Option(roleLabel(value),value));
    permission.append(role);
    fields.append(address,permission);
    body.append(text("strong",tr("Person einladen")),fields);
    modal(tr("Dateifreigaben"),body,()=>{
      current();
      const email = who.value.trim(), value = role.value;
      const panel = text("div","","card-confirmation");
      panel.append(summary(args.account,info.target),text("bdi",email,"card-recipient"),
        text("strong",roleLabel(value)),
        text("p",tr("Microsoft sendet sofort eine separate Einladung. Die Freigabe bleibt auch dann bestehen, wenn du den Entwurf verwirfst.")));
      const check = text("label","","check");
      const agreed = text("input");
      agreed.type = "checkbox";
      agreed.required = true;
      check.append(agreed,text("span",tr("Ich bestätige diese Dateifreigabe.")));
      panel.append(check);
      modal(tr("Dateifreigabe bestätigen"),panel,async()=>{
        current();
        if (!agreed.checked) return false;
        // A failed POST may have gone through. Require a fresh check before retrying.
        agreed.checked = false;
        agreed.disabled = true;
        try {
          const result = await job("linkCards",{...args,op:"invite",target:info.target,check:info.check,email,
            role:value,confirmed:true},tr("Dateifreigabe"));
          if (result?.invited) notify(tr("Microsoft hat die Einladung bestätigt."));
        } catch (error) {
          if (panel.isConnected) $("#dialog .submit").hidden = true;
          throw error;
        }
      },tr("Jetzt freigeben"));
      $("#dialog .cancel").textContent = tr("Abbrechen");
    },tr("Einladung prüfen"));
  }

  function card(item,editor) {
    const row = text("div","","document-card");
    function current() {
      if (!editor.isConnected || !collect(editor).has(item.url))
        throw Error(tr("Der Link steht nicht mehr in der Nachricht."));
    }
    const label = item.loop ? tr("Loop im Browser öffnen") : tr("Im Browser öffnen");
    const open = button(label,item.loop ? "link" : "file",()=>{
      current();
      return call("link",{url:item.url});
    },"card-open");
    const title = text("bdi",item.name);
    const details = text("small",item.type + " · " + item.host);
    details.dir = "ltr";
    $(".txt",open).replaceChildren(title,details);
    open.title = [label,item.name,item.host].join(" · ");
    open.setAttribute("aria-label",open.title);
    row.append(open);
    if (item.checkable) {
      const inspect = button(tr("Freigaben prüfen"),"shield",async()=>{
        if (inspect.disabled) return;
        inspect.disabled = true;
        try {
          current();
          const account = await WorkGraph.args("files",0);
          if (!account) return;
          current();
          const args = {...account,url:item.url};
          const info = await job("linkCards",{...args,op:"inspect"},tr("Freigaben prüfen"));
          if (!info?.target || AppLock.locked) return;
          current();
          // Replace an opaque link label only after the user requested inspection.
          title.textContent = info.target.name;
          const ext = info.target.name.match(documentType)?.[1];
          if (ext && !item.loop) details.textContent = ext.toUpperCase() + " · " + item.host;
          open.title = [label,info.target.name,item.host].join(" · ");
          open.setAttribute("aria-label",open.title);
          review(args,info,current);
        } finally { inspect.disabled = false; }
      },"card-inspect");
      row.append(inspect);
    }
    return row;
  }

  function install(editor) {
    if (installed.has(editor)) return;
    installed.add(editor);
    const strip = text("section","","link-cards");
    strip.setAttribute("aria-label",tr("Dateilinks"));
    strip.hidden = true;
    editor.before(strip);
    let timer, previous = [];
    function render() {
      const found = collect(editor);
      const urls = [...found.keys()];
      if (urls.length === previous.length && previous.every((url,i)=>url === urls[i])) return;
      previous = urls;
      strip.replaceChildren(...Array.from(found.values(),item=>card(item,editor)));
      strip.hidden = !found.size;
    }
    new MutationObserver(()=>{
      clearTimeout(timer);
      timer = setTimeout(render,180);
    }).observe(editor,{subtree:true,childList:true,characterData:true,attributes:true,attributeFilter:["href","hidden"]});
    render();
  }
  return {install,collect,review};
})();
