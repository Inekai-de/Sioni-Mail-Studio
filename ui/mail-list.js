"use strict";
const MailList = (() => {
  const labels = I18n.table(() => ({pinned:I18n.translate("Angeheftet"), future:I18n.translate("Zukünftig"), today:I18n.translate("Heute"), yesterday:I18n.translate("Gestern"),
    week:I18n.translate("Diese Woche"), last_week:I18n.translate("Letzte Woche"), two_weeks:I18n.translate("Vorletzte Woche"),
    month:I18n.translate("Diesen Monat"), last_month:I18n.translate("Letzten Monat"), older:I18n.translate("Älter"), undated:I18n.translate("Ohne Datum")}));
  const date = I18n.formatter(Intl.DateTimeFormat, {day:"2-digit",month:"2-digit",year:"numeric"});
  const weekday = I18n.formatter(Intl.DateTimeFormat,{weekday:"short"});
  const clock = I18n.formatter(Intl.DateTimeFormat, {hour:"2-digit",minute:"2-digit"});
  const number = I18n.formatter(Intl.NumberFormat, {maximumFractionDigits:1});
  const PAGE = 40;
  let groups = null, limits = {}, pending = Promise.resolve();
  let groupLimit=40;
  const sorts = I18n.table(() => ([
    {label:I18n.translate("Favorit"), style:"col-star", icon:"marker", keys:["favorite","favorite_asc"], desc:true},
    {label:I18n.translate("Anhang"), style:"col-attachment", icon:"attachment", keys:["attachment","attachment_asc"], desc:true},
    {label:I18n.translate("Von"), style:"col-from", keys:["sender","sender_desc"]},
    {label:I18n.translate("Betreff"), style:"col-subject", keys:["subject","subject_desc"]},
    {label:I18n.translate("Kategorie"), style:"col-category", keys:["category","category_desc"]},
    {label:I18n.translate("Datum"), style:"col-date", keys:["newest","oldest"], desc:true},
    {label:I18n.translate("Größe"), style:"col-size", keys:["size","size_asc"], desc:true}
  ]));
  const special = () => ["snoozed","outbox","followup"].includes(state.kind);
  const scope = () => {
    const base=state.folder ? ["folder",state.folder] : [state.localScope ? "local" : state.account,state.kind,state.category || ""];
    if (state.filters.favorite_label) base.push(state.filters.favorite_label);
    return JSON.stringify(base);
  };
  const pendingSorts = new Map();
  const currentSort = () => pendingSorts.get(scope())?.key || Views139.current()?.sort || state.sortViews?.[scope()] || (special() ? "automatic" : state.prefs.mail_sort || "newest");
  const enabled = () => !MailNavigation.focusId() && (Views139.custom() || (Views139.group()==="date"&&["newest","oldest"].includes(currentSort()))) || !Views139.group() && !MailNavigation.focusId() && state.prefs.mail_date_groups !== false && ["newest","oldest"].includes(currentSort()) && !special();
  let sorting=Promise.resolve();
  function setSort(key) {
    if(Views139.current())return Views139.local({sort:key,...(Views139.group()==="date"&&!["newest","oldest"].includes(key)?{group:"none"}:{})});
    const view=scope(), request={key};
    pendingSorts.set(view,request);
    const save=async()=>{
      try {
        await call("setMailSort",{scope:view,sort:key});
        state.sortViews[view]=key;
        if (pendingSorts.get(view)!==request || view!==scope() || !$(".rows")) return;
        groups=null; limits={}; state.list=[]; $(".rows").scrollTop=0;
        loadList(false).catch(showError);
      } finally {
        if(pendingSorts.get(view)===request)pendingSorts.delete(view);
      }
    };
    sorting=sorting.then(save,save);
    return sorting;
  }
  function compactSort() {
    const current=currentSort(),box=document.createElement("div");box.className="sort-choose";
    const apply=key=>{formDone();return setSort(key);};
    if(special())box.append(button(I18n.translate("Ordnerreihenfolge"),"clock",()=>apply("automatic"),"menuitem"));
    for(const spec of sorts) {
      const line=document.createElement("div");
      const label=document.createElement("span");label.textContent=spec.label;
      line.append(label);
      for(const [index,key] of spec.keys.entries()){
        const desc=Boolean(spec.desc)!==Boolean(index);
        const b=button(desc?I18n.translate("Absteigend"):I18n.translate("Aufsteigend"),desc?"down":"up",()=>apply(key),"sort-direction");
        b.setAttribute("aria-label",spec.label+" "+b.title);b.setAttribute("aria-pressed",String(key===current));line.append(b);
      }
      box.append(line);
    }
    modal(I18n.translate("Nachrichten sortieren"),box);
  }
  const closed = () => new Set((Views139.custom()?(groups||[]).map(g=>g.key):Object.keys(labels)).filter(k=>Views139.closed(k)));
  function boundaries(now = new Date()) {
    const year = now.getFullYear(), month = now.getMonth(), day = now.getDate();
    const start = delta => +new Date(year, month, day + delta) / 1000;
    const monday = -((now.getDay() + 6) % 7);
    return {tomorrow:start(1),today:start(0),yesterday:start(-1),week:start(monday),
      last_week:start(monday-7),two_weeks:start(monday-14),
      month:+new Date(year,month,1)/1000,last_month:+new Date(year,month-1,1)/1000};
  }
  function metadata(m) {
    const t = Number.isFinite(m.date_epoch) ? new Date(m.date_epoch * 1000) : null;
    const stamp = t && Number.isFinite(+t) ? '<time datetime="'+esc(t.toISOString())+'">'+
      '<span class="mail-weekday">'+weekday.format(t).replace(/\.$/,"")+' </span>'+date.format(t)+' '+clock.format(t)+'</time>' :
      I18n.html('<time title="Datum unbekannt">–</time>');
    const bytes = Number(m.size);
    let size = "–", title = I18n.translate("Nachrichtengröße unbekannt");
    if (bytes > 0 && Number.isFinite(bytes)) {
      const units = ["B","KB","MB","GB","TB"];
      let value = bytes, unit = 0;
      while (value >= 1024 && unit < units.length-1) { value /= 1024; ++unit; }
      size = number.format(value)+" "+units[unit];
      title = number.format(bytes)+I18n.translate(" Byte");
    }
    const attached = Boolean(m.thread_attachments ?? m.has_attachments);
    const attachmentLabel = m.thread_count > 1 ? I18n.translate("Unterhaltung enthält einen Anhang") : I18n.translate("Mit Anhang");
    const threadHint = m.thread_count > 1 ? I18n.translate(" · Angezeigte Nachricht") : "";
    return stamp+'<span class="mail-size" title="'+esc(title+threadHint)+'">'+size+'</span>'+
      (attached ? '<span class="mail-clip" role="img" aria-label="'+attachmentLabel+'" title="'+attachmentLabel+'">'+icon("attachment")+'</span>' : '');
  }
  function place(parent, node, index) {
    if (parent.children[index] !== node) parent.insertBefore(node, parent.children[index] || null);
  }
  function columns(target) {
    let bar=target.querySelector(":scope > .mail-columns");
    if (!bar) {
      bar=document.createElement("div");bar.className="mail-columns";
      bar.setAttribute("role","group");bar.setAttribute("aria-label",I18n.translate("Nachrichten sortieren"));
      for(const spec of sorts){
        const b=button(spec.label,spec.icon || "",()=>setSort(currentSort()===spec.keys[0]?spec.keys[1]:spec.keys[0]),"sort-col "+spec.style);
        if(spec.icon) b.querySelector(".txt").className="visually-hidden";
        const cell = document.createElement("div");
        cell.className = "mc-cell";
        cell.dataset.column = spec.style.slice(4);
        const grip = document.createElement("span");
        grip.className = "mc-grip";
        grip.setAttribute("aria-hidden","true");
        grip.title = tr("Ziehen, um die Spaltenbreite zu ändern");
        b.setAttribute("aria-keyshortcuts","Alt+ArrowLeft Alt+ArrowRight Shift+ArrowLeft Shift+ArrowRight");
        cell.append(b,grip);
        bar.append(cell);
      }
      bar.oncontextmenu=e=>{e.preventDefault();Views139.editor();};
      target.prepend(bar);
      MailColumns.setup(bar);
    }
    const active=currentSort();
    for (const spec of sorts) {
      const b=bar.querySelector("." + spec.style), pos=spec.keys.indexOf(active),direction=pos<0?"":(Boolean(spec.desc)!==Boolean(pos)?"absteigend":"aufsteigend");
      b.dataset.order=direction;
      b.setAttribute("aria-pressed",String(pos>=0));
      const name=tr("{column} sortieren",{column:spec.label})+(direction?" · "+tr(direction==="absteigend"?"Absteigend":"Aufsteigend"):"");
      b.setAttribute("aria-label",name);
      b.title=name+"\n"+tr("Ziehen zum Verschieben. Alt + ←/→ verschiebt, Umschalt + ←/→ ändert die Breite.");
    }
    const selector=$(".compact-sort");
    if(selector) {
      const spec=sorts.find(s=>s.keys.includes(active));
      selector.querySelector(".txt").textContent=spec ? spec.label+" "+(Boolean(spec.desc)!==Boolean(spec.keys.indexOf(active))?"↓":"↑") : I18n.translate("Ordnerreihenfolge");
    }
  }
  function removeSearchHits(ids, operation) {
    if (!state.searchActive || !ids.length) return;
    const folder=state.folder && state.folders.find(item=>item.id===state.folder);
    if (operation==="trash" && (state.kind==="trash" || folder?.kind==="trash" || folder?.trash_root)) return;
    const deleted = new Set(ids);
    SearchOptions.discard(ids);
    // Discard any older group or flat page that returns while the removal is being drawn.
    ++seq;
    if (groups) {
      for (const group of groups) {
        const kept=group.rows.filter(row=>!deleted.has(row.id));
        group.total-=group.rows.length-kept.length;
        group.rows=kept;
      }
      groups=groups.filter(group=>group.total>0);
      flatten();
    } else {
      state.list=state.list.filter(row=>!deleted.has(row.id));
    }
    drawRows();
  }
  function flatten() {
    const hidden = closed();
    state.list = groups.flatMap(group => hidden.has(group.key)||Mail14.hidden(group) ? [] : group.rows);
  }
  function toggle(key){return Views139.toggle(key);}
  function refold(){
    if(!groups)return;
    const hidden=closed();
    flatten();Workflows.reconcileSelection();drawRows();
    if(groups.some(g=>!hidden.has(g.key)&&!g.rows.length))return loadList(false);
  }
  let nextPage = null;
  function watchPaging(target, flatButton) {
    let loading = false, queued = false, failedButton = null, previous = target.scrollTop, frame = 0;
    const threshold = 200;
    async function fetchPage(key, manual) {
      if (loading || !target.isConnected) return;
      const group = key && groups?.find(g => g.key === key);
      if (key ? !group || closed().has(key) || group.rows.length >= group.total : groups || flatButton.hidden) return;
      const more = key ? target.querySelector('[data-period="' + key + '"] .period-more') : flatButton;
      if (!manual && more === failedButton) return;
      if (more && more === failedButton) more.title = tr("Weitere Nachrichten laden");
      loading = true;
      failedButton = null;
      const origin = seq, count = group?.rows.length;
      const keyboard = manual && document.activeElement === more;
      more?.setAttribute("aria-busy","true");
      try {
        if (key) {
          const [page] = await call("listPeriods", {...args(), boundaries:boundaries(), periodPage:{key,offset:count,label:group.label139}});
          if (origin !== seq || !target.isConnected || !groups?.includes(group) || closed().has(key)) return;
          limits[key] = count + PAGE;
          if (!page || page.rows[0]?.id !== group.rows[count-1]?.id) {
            await loadList(false);
          } else {
            group.rows.push(...page.rows.slice(1));
            group.total = page.total;
            flatten();
            drawRows(true);
          }
          if (keyboard && more.hidden && more.isConnected) {
            more.previousElementSibling.children[count]?.focus({preventScroll:true});
          }
        } else {
          await loadList(true);
        }
      } catch (error) {
        queued = false;
        failedButton = more;
        if (manual) showError(error);
        else if (more) more.title = tr("Zum erneuten Laden klicken.");
      } finally {
        loading = false;
        more?.removeAttribute("aria-busy");
        if (queued && target.isConnected) { queued = false; schedule(); }
      }
    }
    function nearEnd() {
      frame = 0;
      if (!target.isConnected || state.prefs.auto_page_mail === false) return;
      if (loading) { queued = true; return; }
      if (!groups) {
        if (target.scrollHeight - target.scrollTop - target.clientHeight <= threshold) fetchPage(null, false);
        return;
      }
      const box = target.getBoundingClientRect();
      for (const more of target.querySelectorAll(".period-more:not([hidden])")) {
        const edge = more.getBoundingClientRect();
        if (edge.top > box.bottom + threshold) break;
        if (edge.bottom >= box.top && edge.height > 0) {
          fetchPage(more.parentElement.dataset.period, false);
          break;
        }
      }
    }
    function schedule() { if (!frame) frame = requestAnimationFrame(nearEnd); }
    target.addEventListener("scroll", () => {
      if (target.scrollTop > previous) schedule();
      previous = target.scrollTop;
    }, {passive:true});
    flatButton.onclick = wrap(()=>{if(groups?.at(-1)?.more139){
      for(const g of groups)if(g.rows.length)limits[g.key]=g.rows.length;groupLimit+=40;return loadList(false);
    }return fetchPage(null,true);});
    nextPage = fetchPage;
  }
  async function adjacent(row, direction) {
    const target = row.closest(".rows");
    const section = row.closest(".mail-period");
    const atPageEnd = direction > 0 && !row.nextElementSibling?.classList.contains("mailrow");
    const more = section ? section.querySelector(".period-more") : $(".more-rows");
    if (atPageEnd && more && !more.hidden) {
      if (state.prefs.auto_page_mail === false) return more;
      await nextPage(section?.dataset.period || null, true);
      if (!row.isConnected || target !== $(".rows")) return null;
      if (!row.nextElementSibling?.classList.contains("mailrow") && !more.hidden) return more;
    }
    const index = state.list.findIndex(item => item.id === Number(row.dataset.mid));
    const id = index >= 0 && state.list[index + direction]?.id;
    return id ? target.querySelector('.mailrow[data-mid="' + id + '"]') : null;
  }
  function newSection(key) {
    const el = document.createElement("section");
    el.className = "mail-period";
    el.dataset.period = key;
    const head = document.createElement("button");
    head.type = "button";
    head.className = "period-toggle";
    head.id = "period-heading-"+key;
    head.setAttribute("aria-controls","period-rows-"+key);
    head.innerHTML = icon("chevron_right")+'<span class="period-label">'+esc(labels[key]||'')+'</span><span class="period-count"></span>';
    head.onclick = wrap(() => toggle(key));
    const body = document.createElement("div");
    body.className = "period-rows";
    body.id = "period-rows-"+key;
    body.setAttribute("role","listbox");
    body.setAttribute("aria-labelledby",head.id);
    body.setAttribute("aria-multiselectable","true");
    const more = button(I18n.translate("Weitere Nachrichten laden"),"chevron_down",() => nextPage(key, true),"period-more");
    const pick=document.createElement("input");pick.type="checkbox";pick.className="period-choice26";
    pick.onchange=wrap(()=>Deletion.day26(key));el.append(pick,head,body,more);
    return el;
  }
  function render(target, makeRow) {
    columns(target);
    target._y14=target.scrollTop;
    target.querySelectorAll(".parent14,.spacer14,.thread14").forEach(el=>el.remove());
    const oldRows = new Map([...target.querySelectorAll(".mailrow")].map(row => [Number(row.dataset.mid),row]));
    const oldSections = new Map([...target.querySelectorAll(".mail-period")].map(el => [el.dataset.period,el]));
    const row = m => { const old = oldRows.get(m.id); oldRows.delete(m.id); return makeRow(m,old); };
    if (groups) {
      target.setAttribute("role","region");
      const hidden = closed();
      const groupHead=Mail14.heads(target,groups);
      groups.forEach((group,index) => {
        const {key,total,rows} = group;
        const el = oldSections.get(key) || newSection(key);
        oldSections.delete(key);
        const leaf=groupHead(group,el);
        const [pick,head,body,more] = el.children;
        const label=leaf??(group.label139!==undefined?Views139.title(group):labels[key]);
        head.querySelector(".period-label").textContent=label;
        const expanded = !hidden.has(key);
        pick.hidden=!Deletion.active||!expanded;
        pick.ariaLabel=label+" · Gruppe auswählen";pick.dataset.group26=key;
        check26(pick,group);
        head.setAttribute("aria-expanded",String(expanded));
        head.lastChild.textContent = number.format(total);
        body.hidden = !expanded;
        more.hidden = !expanded || rows.length >= total || !rows.length;
        more.setAttribute("aria-label",I18n.translate("Weitere Nachrichten laden · ")+label);
        if (expanded&&!el.hidden) Mail14.slice(target,body,rows,0,row);
      });
    } else {
      target.setAttribute("role","listbox");
      Mail14.slice(target,target,state.list,1,row);
    }
    for (const node of oldRows.values()) node.remove();
    for (const node of oldSections.values()) node.remove();
  }
  function previewText(value) {
    // Some newsletters put invisible spacing and long redirect URLs in the preheader.
    return value.replace(/&(?:amp;)?(?:nbsp|ensp|emsp|thinsp|#0*160|#x0*a0);/gi, " ")
      .replace(/&(?:amp;)?(?:zwnj|#0*8204|#x0*200c);/gi, "\u200c")
      .replace(/&(?:amp;)?(?:zwj|#0*8205|#x0*200d);/gi, "\u200d")
      .replace(/&(?:amp;)?(?:zwsp|shy|#0*(?:8203|173|65279)|#x0*(?:200b|ad|feff));/gi, "")
      .replace(/[\u200b\ufeff\u00ad]/gu, "")
      .replace(/(^|\s)[\u200c\u200d]+(?=\s|$)/gu, "$1")
      .replace(/^[\s\u200c\u200d]+|[\s\u200c\u200d]+$/gu, "")
      .replace(/https?:\/\/[^\s<>]{55,}/gi, url => {
        try { return new URL(url).hostname + "/…"; } catch { return url; }
      })
      .replace(/\s+/gu, " ").trim();
  }
  function check26(box,g){
    if(box.hidden)return;
    const count=g.rows.reduce((n,m)=>n+Number(state.checked.has(m.id)),0);
    box.checked=count===g.total;box.indeterminate=count>0&&!box.checked;
  }
  function visible26(){const hidden=closed();return (groups||[]).filter(g=>!hidden.has(g.key)&&!Mail14.hidden(g))}
  async function complete26(items){
    for(const g of items)while(g.rows.length<g.total){
      const size=g.rows.length;
      if(!visible26().includes(g))return false;
      await nextPage(g.key,true);if(g.rows.length===size)return false;
    }
    return items.every(g=>visible26().includes(g));
  }
  function refresh26(){if(!groups)return;const map=new Map(groups.map(g=>[g.key,g]));for(const box of document.querySelectorAll(".rows .period-choice26")){const g=map.get(box.dataset.group26);if(g)check26(box,g)}}
  return {visible26,complete26,refresh26,scope,refold,adjacent, removeSearchHits, watchPaging, previewText, enabled, columns, currentSort, compactSort, special, boundaries, metadata, render,
    limits() { return {...limits}; },
    groupLimit:()=>groupLimit,
    reset(previous,cap=40) { groupLimit=cap;groups=null; limits=previous || {}; },
    options() { const sizes={...limits}; if(!Views139.custom())for (const key of closed()) sizes[key]=0; return {groupLimit139:groupLimit,limits:sizes,boundaries:boundaries()}; },
    accept(value) { groups=value; flatten(); },
    any() { return Boolean(groups?.length); },
    flat() { groups=null; },
  };
})();