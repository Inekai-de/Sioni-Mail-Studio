"use strict";
const MailColumns = (() => {
  const ids = ["star", "attachment", "from", "subject", "category", "date", "size"];
  const table = ids.filter(id => id !== "category");
  const compact = ["from", "subject"];
  const modes = {wide:ids, table, compact};
  const fallback = {star:25, attachment:22, from:190, subject:420, category:100, date:148, size:66};
  const minima = {star:20, attachment:18, from:58, subject:64, category:48, date:66, size:34};
  let layout = clean(), confirmed = layout, revision = 0, queued = 0, writes = Promise.resolve();
  let gesture = null;

  function clean(value) {
    const order = [...new Set([...(Array.isArray(value?.order) ? value.order : []), ...ids])].filter(id => ids.includes(id));
    const widths = {};
    for (const group of ["compact", "table"]) {
      const valid = {};
      for (const id of group === "compact" ? compact : ids) {
        const w = value?.widths?.[group]?.[id];
        if (Number.isFinite(w) && w > 0 && w <= 32768) valid[id] = w;
      }
      if (Object.keys(valid).length) widths[group] = valid;
    }
    return {order, widths};
  }
  const groupFor = mode => mode === "compact" ? "compact" : "table";
  const visible = mode => {
    const show=Views139.current()?.show;
    return layout.order.filter(id=>modes[mode]?.includes(id)&&(!show||show.includes(id)||["from","subject"].includes(id)));
  };
  const currentMode = bar => getComputedStyle(bar).getPropertyValue("--mc-mode").trim();
  const cell = (bar, id) => bar.querySelector('[data-column="' + id + '"]');

  function tracks(mode, sizes) {
    const dense=mode==="wide"&&Views139.extra.filter(k=>Views139.current()?.show?.includes(k)).length>=8;
    const grids=visible(mode).map(id => {
      let size;
      if (sizes) size = "minmax(" + minima[id] + "px," + (sizes[id] || fallback[id]) + "fr)";
      else if (id === "from") size = mode === "compact" ? "minmax(95px,.7fr)" : mode === "wide" ? "minmax(100px,.32fr)" : "minmax(78px,.32fr)";
      else if (id === "subject") size = mode === "compact" ? "minmax(120px,1fr)" : mode === "wide" ? "minmax(160px,1fr)" : "minmax(105px,1fr)";
      else if (id === "category") size = "minmax(86px,.2fr)";
      else if (id === "date") size = mode === "wide" ? "148px" : "144px";
      else if (id === "size") size = mode === "wide" ? "66px" : "65px";
      else size = fallback[id] + "px";
      if(dense&&!sizes)size=({date:"minmax(75px,119px)",size:"minmax(38px,56px)",category:"minmax(45px,.22fr)",from:"minmax(82px,.55fr)",subject:"minmax(100px,1fr)"})[id]||size;
      if (id === "from") return "[mc-from] 28px [mc-sender] " + size;
      if (id === "subject" && mode === "compact") return "[mc-subject] " + size + " [mc-extra] 61px";
      return "[mc-" + id + "] " + size;
    });
    if(mode==="wide")for(const id of Views139.extra)if(Views139.current()?.show?.includes(id))
      grids.push("[mc-"+id+"] minmax("+(dense?28:34)+"px,"+({recipient:105,account:105,folder:90,priority:72,follow:102,received:132,sent:132,files:75,answer:103,read:88,reminder:94}[id])+"px)");
    return grids.join(" ");
  }

  function paint(bar) {
    if (!bar?.isConnected) return;
    const rows = bar.parentElement;
    const show=Views139.current()?.show;
    rows.classList.toggle("dense14",Views139.extra.filter(k=>show?.includes(k)).length>=8);
    for(const id of [...ids,...Views139.extra])rows.classList.toggle("omit139-"+id,!!show&&!show.includes(id)&&!["from","subject"].includes(id));
    for(const id of Views139.extra){
      let el=bar.querySelector(".v139-"+id);
      if(!show?.includes(id)){el?.remove();continue;}
      if(!el){
        el=document.createElement("span");el.className="v139-cell v139-"+id;
        el.title=el.textContent=tr(Views139.columns[id]);bar.append(el);
      }
    }
    for (const mode of Object.keys(modes)) {
      rows.style.setProperty("--mc-" + mode, tracks(mode, layout.widths[groupFor(mode)]));
      const last = visible(mode).at(-1);
      for (const node of bar.children) node.classList.toggle("mc-last-" + mode, node.dataset.column === last);
    }
    // DOM order also determines Tab order. Keep the focused header when it moves.
    const focused = bar.contains(document.activeElement) ? document.activeElement : null;
    layout.order.forEach((id, i) => {
      const node = cell(bar, id);
      if (node && bar.children[i] !== node) bar.insertBefore(node, bar.children[i] || null);
    });
    if (focused && focused !== document.activeElement) focused.focus({preventScroll:true});
  }
  function activeBar() { return document.querySelector(".rows > .mail-columns"); }
  function save(next) {
    next = clean(next);
    if (JSON.stringify(next) === JSON.stringify(layout)) return;
    layout = next;
    ++revision; ++queued;
    paint(activeBar());
    writes = writes.then(async () => {
      try {
        if(Views139.current()){await Views139.keepLayout(next);confirmed=next;return;}
        await call("setting", {key:"mail_column_layout", value:next});
        confirmed = next;
        state.prefs.mail_column_layout = next;
      } catch (error) {
        if (layout === next) { cancel(); layout = confirmed; paint(activeBar()); }
        showError(error);
      } finally { --queued; ++revision; }
    });
  }
  function accept(value, ticket) {
    if (ticket !== revision || queued || gesture) return;
    const next = clean(value);
    if (JSON.stringify(next) !== JSON.stringify(layout)) {
      layout = confirmed = next;
      paint(activeBar());
    }
  }
  function relocate(source, target, after) {
    if (source === target) return;
    const order = layout.order.filter(id => id !== source);
    order.splice(order.indexOf(target) + Number(after), 0, source);
    save({...layout, order});
  }

  function measure(bar, mode) {
    const gap = parseFloat(getComputedStyle(bar).columnGap) || 0;
    const widths = {};
    for (const id of visible(mode)) {
      const inside = id === "from" ? 28 + gap : id === "subject" && mode === "compact" ? 61 + gap : 0;
      widths[id] = Math.max(1, cell(bar,id).getBoundingClientRect().width - inside);
    }
    return widths;
  }
  // Keep the divider under the pointer and distribute space only towards its far side.
  function resized(start, id, delta) {
    const keys = Object.keys(start), index = keys.indexOf(id);
    const neighbours = index === keys.length - 1 ? keys.slice(0,index).reverse() : keys.slice(index+1);
    const sizes = {...start};
    let left = Math.round(Math.abs(delta));
    if (delta < 0 && neighbours.length) {
      const take = Math.min(left, Math.max(0, start[id] - minima[id]));
      sizes[id] -= take; sizes[neighbours[0]] += take;
    } else {
      for (const key of neighbours) {
        const take = Math.min(left, Math.max(0, sizes[key] - minima[key]));
        sizes[key] -= take; sizes[id] += take; left -= take;
        if (left <= 0) break;
      }
    }
    return sizes;
  }
  function rememberWidths(mode, sizes) {
    const group = groupFor(mode);
    // Keep the relative weight of a temporarily hidden column when the viewport changes.
    const previous = layout.widths[group] || fallback;
    const keys = Object.keys(sizes);
    const reference = keys.reduce((n, id) => n + (previous[id] || fallback[id]), 0);
    const factor = reference / keys.reduce((n,id) => n + sizes[id], 0);
    const next = {...layout.widths[group]};
    for (const id of keys) next[id] = Math.max(.01, Math.round(sizes[id]*factor*100)/100);
    save({...layout, widths:{...layout.widths, [group]:next}});
  }

  function cancel() {
    const g = gesture;
    if (!g) return;
    gesture = null;
    cancelAnimationFrame(g.frame);
    g.bar.classList.remove("mc-resizing","mc-moving");
    g.source.classList.remove("mc-source");
    g.hit?.classList.remove("mc-before","mc-after");
    if (g.capture.hasPointerCapture(g.pointer)) g.capture.releasePointerCapture(g.pointer);
    if (g.sizes) paint(g.bar);
  }
  function hitTarget(g, x, y) {
    const rect = g.bar.getBoundingClientRect();
    if (y < rect.top - 14 || y > rect.bottom + 14 || x < rect.left || x > rect.right) return null;
    const keys = visible(g.mode);
    for (const id of keys) {
      const node = cell(g.bar,id), r = node.getBoundingClientRect();
      if (x <= r.right + 3 || id === keys.at(-1)) return {node, after:x >= r.left+r.width/2};
    }
    return null;
  }
  function move(e) {
    const g = gesture;
    if (!g || g.pointer !== e.pointerId) return;
    if (!g.bar.isConnected || currentMode(g.bar) !== g.mode) return cancel();
    const dx = e.clientX-g.x;
    if (!g.active && Math.abs(dx) < (g.sizes ? 2 : 5)) return;
    g.active = true;
    g.bar._suppressClick = true;
    if (g.sizes) {
      g.preview = resized(g.sizes, g.id, dx);
      g.bar.classList.add("mc-resizing");
      if (!g.frame) g.frame = requestAnimationFrame(() => {
        g.frame = 0;
        g.bar.parentElement?.style.setProperty("--mc-" + g.mode, tracks(g.mode, g.preview));
      });
    } else {
      g.bar.classList.add("mc-moving"); g.source.classList.add("mc-source");
      g.hit?.classList.remove("mc-before","mc-after");
      const hit = hitTarget(g, e.clientX, e.clientY);
      g.hit = hit?.node; g.after = hit?.after;
      if (g.hit && g.hit !== g.source) g.hit.classList.add(g.after ? "mc-after" : "mc-before");
    }
  }
  function setup(bar) {
    bar.addEventListener("dblclick",e=>{
      const grip=e.target.closest(".mc-grip"),mode=currentMode(bar);
      if(!grip||!modes[mode])return;
      e.stopPropagation();e.preventDefault();
      const head=grip.closest("[data-column]"),id=head.dataset.column;
      const selector={from:".sender",subject:".subject",date:"time",category:".mail-category",size:".mail-size"}[id];
      if(!selector||!modes[mode].includes(id))return;
      const sizes=measure(bar,mode),ctx=document.createElement("canvas").getContext("2d");
      let wanted=minima[id];
      for(const node of [head,...bar.parentElement.querySelectorAll(".mailrow "+selector)]){
        const css=getComputedStyle(node);ctx.font=css.fontWeight+" "+css.fontSize+" "+css.fontFamily;
        for(const line of node.innerText.split("\n"))wanted=Math.max(wanted,Math.ceil(ctx.measureText(line).width)+22);
      }
      rememberWidths(mode,resized(sizes,id,wanted-sizes[id]));
    });
    if (gesture && !gesture.bar.isConnected) cancel();
    bar.addEventListener("pointerdown", e => {
      if (!e.isPrimary || e.button !== 0) return;
      bar._suppressClick = false;
      const source = e.target.closest("[data-column]"), mode = currentMode(bar);
      if (!source || !modes[mode]) return;
      const grip = e.target.closest(".mc-grip");
      const capture = grip || source.querySelector("button");
      cancel();
      gesture = {bar, source, mode, capture, pointer:e.pointerId, id:source.dataset.column,
        x:e.clientX, sizes:grip ? measure(bar,mode) : null, active:false, frame:0};
      capture.setPointerCapture(e.pointerId);
      if (grip) e.preventDefault();
    });
    bar.addEventListener("pointermove", move);
    bar.addEventListener("pointerup", e => {
      const g = gesture;
      if (!g || g.pointer !== e.pointerId) return;
      move(e);
      if (!gesture) return;
      cancel();
      if (!g.active) return;
      if (g.sizes && g.preview[g.id] !== g.sizes[g.id]) rememberWidths(g.mode,g.preview);
      else if (!g.sizes && g.hit) relocate(g.id,g.hit.dataset.column,g.after);
    });
    bar.addEventListener("lostpointercapture", e => { if (gesture?.pointer === e.pointerId) cancel(); });
    bar.addEventListener("pointercancel", cancel);
    bar.addEventListener("click", e => {
      if (e.detail && bar._suppressClick) { e.preventDefault(); e.stopImmediatePropagation(); }
    }, true);
    bar.addEventListener("keydown", e => {
      const source = e.target.closest("[data-column]");
      if (!source || e.ctrlKey || e.metaKey || e.altKey === e.shiftKey || !["ArrowLeft","ArrowRight"].includes(e.key)) return;
      const id = source.dataset.column, mode = currentMode(bar), direction = e.key === "ArrowLeft" ? -1 : 1;
      const list = visible(mode);
      if (!list.includes(id)) return;
      e.preventDefault(); e.stopPropagation();
      if (e.altKey) {
        const target = list[list.indexOf(id) + direction];
        if (target) relocate(id,target,direction > 0);
      } else {
        const start = measure(bar,mode), next = resized(start,id,12*direction);
        if (start[id] !== next[id]) rememberWidths(mode,next);
      }
    });
    paint(bar);
  }
  window.addEventListener("blur", cancel);
  window.addEventListener("keydown", e => {
    if (gesture && e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); cancel(); }
  }, true);
  return {setup, accept, snapshot:()=>structuredClone(layout),activate:value=>{cancel();layout=confirmed=clean(value);paint(activeBar());}, ticket:() => revision, reset:() => {cancel();save(clean());}};
})();


// Named views are templates. A folder override never rewrites another folder.
const Views139=(()=>{
  const columns={star:"Favorit",attachment:"Anhang",from:"Von",subject:"Betreff",category:"Kategorie",date:"Datum",size:"Größe",recipient:"Empfänger",account:"Postfach",folder:"Ordner",priority:"Priorität",follow:"Nachverfolgung",received:"Erhalten am",sent:"Gesendet am",files:"Anzahl Anhänge",answer:"Antwortstatus",read:"Lesestatus",reminder:"Erinnerung"};
  const extra=["recipient","account","folder","priority","follow","received","sent","files","answer","read","reminder"];
  const groups={read26:"Ungelesene zuerst",none:"Ohne Gruppierung",date:"Datum",year:"Jahr",sender:"Absender",category:"Kategorie",account:"Postfach",size:"Größe"};
  const sorts={newest:"Datum ↓",oldest:"Datum ↑",sender:"Von ↑",sender_desc:"Von ↓",subject:"Betreff ↑",subject_desc:"Betreff ↓",size:"Größe ↓",size_asc:"Größe ↑",category:"Kategorie ↑",category_desc:"Kategorie ↓",favorite:"Favorit ↓",favorite_asc:"Favorit ↑",attachment:"Anhang ↓",attachment_asc:"Anhang ↑"};
  const node=(type,value="")=>Object.assign(document.createElement(type),{textContent:value});
  const uid=()=>crypto.randomUUID?.()||Date.now()+"-"+Math.random();
  const data=()=>state.prefs.views139||{};
  const scope=()=>MailList.scope();
  const role=()=>state.folders.find(f=>f.id===state.folder)?.kind||state.kind;
  const assigned=()=>data().links?.[scope()]??data().roles?.[role()]??data().all;
  const preset=()=>data().saved?.find(p=>p.id===assigned());
  const current=()=>data().local?.[scope()]||preset()?.view;
  const group=()=>current()?.group;
  const custom=()=>["read26","year","sender","category","account","size"].includes(group())||!!current()?.sub14;
  const identity=()=>JSON.stringify([scope(),assigned()||"",group()||"date"]);
  const fold=()=>data().fold?.[identity()];
  const positions=new Map();
  let writes=Promise.resolve(),version=0,waiting=0;
  function change(update){
    const task=async()=>{
      const next=structuredClone(data());
      next.saved??=[];next.links??={};next.local??={};next.fold??={};
      update(next);
      await call("setting",{key:"views139",value:next});
      state.prefs.views139=next;
    };
    version++;waiting++;
    const pending=writes.then(task,task).finally(()=>{version++;waiting--;});
    writes=pending;return pending;
  }
  function options(){
    const view=current(),f=fold();
    return {third14:view?.third14||"",fourth14:view?.fourth14||"",sub14:view?.sub14||"",last14:view?.last14||"",meta14:view?.show?.some(k=>["files","received","answer"].includes(k)),second139:view?.second||"",priority139:!!view?.show?.includes("priority"),
      ...(custom()?{group139:group(),fold139:f?.keys||[],allClosed139:!!f?.all}: {})};
  }
  function closed(key){
    const f=fold();
    return f?!!f.all!==f.keys.includes(key):state.prefs.collapsed_mail_periods?.[scope()]?.includes(key)||false;
  }
  async function toggle(key,all){
    const id=identity(),initial=custom()?[]:state.prefs.collapsed_mail_periods?.[scope()]||[];
    await change(d=>{
      const f=d.fold[id]??={all:false,keys:[...initial]};
      if(key===null){if(d.parents14)delete d.parents14[id];d.fold[id]={all,keys:[]};return;}
      f.keys=f.keys.includes(key)?f.keys.filter(x=>x!==key):[...f.keys,key];
    });
    if(id===identity())return MailList.refold();
  }
  function title(g,field=group()){
    if(field==="read26")return tr(g.label139==="0"?"Ungelesen":"Gelesen");
    if(field==="account")return state.accounts.find(a=>String(a.id)===g.label139)?.email||tr("Lokale Ordner");
    if(field==="size")return ["< 100 KB","100 KB – < 1 MB","1 MB – < 10 MB","≥ 10 MB"][+g.label139];
    return g.label139||tr("Ohne Kategorie");
  }
  function metadata(m){
    const picks=current()?.show;
    if(!picks)return "";
    let text="";
    for(const id of extra){
      if(!picks.includes(id))continue;
      let v="";if(id==="recipient")v=m.recipient;
      if(id==="account")v=state.accounts.find(a=>a.id===m.account_id)?.email||tr("Lokale Ordner");
      if(id==="folder"){const f=state.folders.find(f=>f.id===m.folder_id);v=f?.path||f?.name;}
      if(id==="priority")v=m.priority139==null?"–":tr(m.priority139>0?"Hoch":m.priority139<0?"Niedrig":"Normal");
      if(id==="follow")v=Workflows.flagInfo(m)?.label;
      if(id==="received")v=Mail14.date(m.meta14?.[0]);
      if(id==="sent")v=Mail14.date(m.date);
      if(id==="files")v=m.body_state==="full"||!m.has_attachments?String(m.meta14?.[1]??0):"–";
      if(id==="answer")v=tr(m.meta14?.[2]?"Beantwortet":"Keine Antwort gefunden");
      if(id==="read")v=tr(m.unread?"Ungelesen":"Gelesen");
      if(id==="reminder")v=m.followup_done?tr("Erledigt"):m.followup_due;
      const val=esc(v||"–");
      text+='<span class="v139-cell v139-'+id+'" title="'+val+'">'+val+'</span>';
    }
    return text;
  }
  const posKey=()=>JSON.stringify([scope(),assigned(),state.tab,state.query,state.filters]);
  function remember(){
    const target=$(".rows");if(!target)return;
    const k=posKey();positions.delete(k);
    positions.set(k,{scroll:target.scrollTop,id:state.selected,length:state.list.length,groupLimit:MailList.groupLimit(),limits:MailList.limits()});
    if(positions.size>150)positions.delete(positions.keys().next().value);
  }
  let restoring=0;
  async function apply(update){
    remember();
    const visibleBefore=JSON.stringify(current()?.show),origin=scope(), old=JSON.stringify([group(),fold(),options()]),sort=MailList.currentSort(),round=++restoring;
    await change(update);
    if(round!==restoring||origin!==scope()||!$(".rows"))return;
    const key=posKey(),pos=positions.get(key)||Mail14.position(),target=$(".rows");
    MailColumns.activate(current()?.layout||state.prefs.mail_column_layout);
    if(old!==JSON.stringify([group(),fold(),options()])||sort!==MailList.currentSort()||pos?.length>state.list.length){
      MailList.reset(pos?.limits,pos?.groupLimit);
      await loadList(false,pos?.length||100);
    }else if(visibleBefore!==JSON.stringify(current()?.show))drawRows();
    if(round!==restoring||target!==$(".rows")||key!==posKey())return;
    if(pos){
      if(!Deletion.active&&pos.id&&state.list.some(m=>m.id===pos.id)&&state.selected!==pos.id){
        state.selected=pos.id;state.checked=new Set([pos.id]);drawRows();
        if($("#reader")&&state.prefs.reading_pane_enabled!==false)Reader.show($("#reader"),pos.id,{mark:false}).catch(showError);
      }
      target.scrollTop=pos.scroll;
    }else target.scrollTop=0;
  }
  function local(patch){
    const k=scope(),base=structuredClone(current()||{});
    return apply(d=>{d.local[k]={...base,...patch};});
  }
  function keepLayout(layout){
    const k=scope(),base=current();
    return change(d=>{d.local[k]={...base,layout};});
  }
  function use(id){
    const k=scope();
    return apply(d=>{d.links[k]=id;delete d.local[k];});
  }
  function select(parent,label,items,value,id){
    const l=node("label",tr(label)),s=node("select");s.id=id;
    for(const [key,text] of Object.entries(items))s.add(new Option(tr(text),key));
    s.value=value;l.className="field";l.append(s);parent.append(l);return s;
  }
  function checked(parent,title,initial,id){
    const l=node("label"),c=node("input");c.type="checkbox";c.checked=initial;c.id=id;
    l.className="check";l.append(c," "+tr(title));parent.append(l);return c;
  }
  function nameField(parent,name){
    const l=node("label",tr("Name")),input=node("input");input.id="view-name139";input.value=name;input.maxLength=80;
    l.className="field";l.append(input);parent.append(l);return input;
  }
  function editor(named=null,copy=false,saveAs=false){
    const box=node("div"),k=scope(),v=named?.view||current()||{},needsName=named||saveAs;
    const name=needsName?nameField(box,(named?.name||"")+(copy?" · "+tr("Kopie"):"")):null;
    const grid=node("div");grid.className="v139-grid";box.append(grid);
    const order=select(grid,"Sortieren nach",sorts,v.sort||MailList.currentSort(),"sort139");
    const second=select(grid,"Danach nach",{"":"–",...sorts},v.second||"","second139");
    const third=select(grid,"Drittes Sortierfeld",{"":"–",...sorts},v.third14||"","third14");
    const fourth=select(grid,"Viertes Sortierfeld",{"":"–",...sorts},v.fourth14||"","fourth14");
    const grouping=select(grid,"Gruppierung",groups,v.group||(MailList.enabled()?"date":"none"),"group139");
    const sub=select(grid,"Untergruppe",groups,v.sub14||"none","sub14"),last=select(grid,"Dritte Ebene",groups,v.last14||"none","last14");
    const sync=()=>{if(!["oldest","newest"].includes(order.value)&&grouping.value==="date")grouping.value="none";};
    order.onchange=sync;
    grouping.onchange=()=>{if(grouping.value==="date"&&!["newest","oldest"].includes(order.value))order.value="newest";};
    box.append(node("h3",tr("Spalten")));
    const checks=node("div");checks.className="v139-grid";box.append(checks);
    const entries=Object.keys(columns).map(id=>{
      const c=checked(checks,columns[id],v.show?v.show.includes(id):!extra.includes(id),"col139-"+id);
      if(["subject","from"].includes(id)){c.checked=true;c.disabled=true;}
      return [id,c];
    });
    box.append(node("small",tr("Von und Betreff bleiben sichtbar. Bei wenig Platz wechselt die Liste zur kompakten Darstellung.")));
    modal(tr(needsName?"Ansicht speichern":"Ansicht anpassen"),box,async()=>{
      if(name&&!name.value.trim())throw Error(tr("Bitte einen Namen eingeben."));
      if(second.value&&order.value.split("_")[0]===second.value.split("_")[0]||["oldest","newest"].includes(order.value)&&["oldest","newest"].includes(second.value))throw Error(tr("Bitte zwei verschiedene Sortierfelder wählen."));
      const levels=[grouping.value,sub.value,last.value].filter(x=>x!=="none");
      const fields=[order.value,second.value,third.value,fourth.value].filter(Boolean);
      const distinct=fields.map(x=>["newest","oldest"].includes(x)?"date":x.split("_")[0]);
      if(new Set(levels).size!==levels.length||new Set(distinct).size!==distinct.length)throw Error(tr("Bitte jedes Feld pro Bereich nur einmal wählen."));
      const view={sort:fields[0],second:fields[1]||"",third14:fields[2]||"",fourth14:fields[3]||"",group:levels[0]||"none",sub14:levels[1]||"",last14:levels[2]||"",layout:v.layout||MailColumns.snapshot(),show:entries.filter(([,c])=>c.checked).map(([id])=>id)};
      await apply(d=>{
        if(!name){d.local[k]=view;return;}
        const id=named&&!copy?named.id:uid();
        if(d.saved.some(p=>p.id!==id&&p.name.toLowerCase()===name.value.trim().toLowerCase()))throw Error(tr("Name bereits vergeben."));
        const item={id,name:name.value.trim(),view};
        if(named&&!copy){d.saved=d.saved.map(p=>p.id===id?item:p);if(assigned()===id)delete d.local[k];}
        else {d.saved.push(item);d.links[k]=id;delete d.local[k];}
      });
    });
  }
  function transfer(item){
    const box=node("div"), options=[], currentView=structuredClone(item?.view||current()||{sort:MailList.currentSort(),group:MailList.enabled()?"date":"none",layout:MailColumns.snapshot()});
    const all=checked(box,"Alle Ordner",false,"all139");
    const roleList=node("div");roleList.className="v139-grid";box.append(roleList);
    const roles=item?Object.entries({inbox:"Posteingänge",sent:"Gesendet",drafts:"Entwürfe",archive:"Archive",junk:"Spam",trash:"Papierkörbe",custom:"Eigene Ordner"}).map(([id,title])=>[id,checked(roleList,title,false,"role14-"+id)]):[];
    const list=node("div");list.className="v139-folders";box.append(list);
    const add=(name,key)=>options.push([key,checked(list,name,false,"target139-"+options.length)]);
    add(tr("Alle Posteingänge"),JSON.stringify([0,"inbox",""]));
    for(const a of state.accounts)add(a.email,JSON.stringify([a.id,"inbox",""]));
    for(const f of state.folders){
      const owner=state.accounts.find(a=>a.id===f.account_id)?.email||tr("Lokale Ordner");
      add(owner+" · "+(f.path||f.name),JSON.stringify(["folder",f.id]));
    }
    all.onchange=()=>options.forEach(([,c])=>c.disabled=all.checked);
    modal(tr("Ansicht übertragen"),box,async()=>{
      if(!all.checked&&!roles.some(([,c])=>c.checked)&&!options.some(([,c])=>c.checked))throw Error(tr("Bitte einen Ordner wählen."));
      await apply(d=>{
        if(all.checked){
          const id=item?.id||uid();
          if(!item)d.saved.push({id,name:tr("Alle Ordner")+" · "+new Date().toLocaleString(),view:currentView});
          d.all=id;d.links={};d.local={};d.roles={};
        }else {for(const [kind,c] of roles)if(c.checked){d.roles??={};d.roles[kind]=item.id;if(role()===kind){delete d.links[scope()];delete d.local[scope()];}}}
        if(!all.checked)for(const [key,c] of options)if(c.checked){
          if(item){d.links[key]=item.id;delete d.local[key];}else d.local[key]=currentView;
        }
      });
    },tr("Übernehmen"));
  }
  function manage(item){
    menu(item.name,[
      [tr("Anwenden"),"check",()=>use(item.id)],
      [tr("Bearbeiten"),"edit",()=>editor(item)],
      [tr("Kopieren"),"copy",()=>editor(item,true)],
      [tr("Ansicht übertragen"),"folder",()=>transfer(item)],
      [tr("Zurücksetzen"),"restore",()=>confirmBox(tr("Zurücksetzen"),item.name,()=>apply(d=>{
        d.saved.find(p=>p.id===item.id).view={sort:"newest",group:"date",layout:{},show:Object.keys(columns).filter(k=>!extra.includes(k))};
        for(const key of Object.keys(d.local))if((d.links[key]??d.all)===item.id)delete d.local[key];
        for(const key of Object.keys(d.fold))if(JSON.parse(key)[1]===item.id)delete d.fold[key];
      }))],
      [tr("Löschen"),"trash",()=>confirmBox(tr("Ansicht löschen"),item.name,()=>apply(d=>{
        d.saved=d.saved.filter(p=>p.id!==item.id);
        for(const k of Object.keys(d.links))if(d.links[k]===item.id)delete d.links[k];
        for(const k of Object.keys(d.roles||{}))if(d.roles[k]===item.id)delete d.roles[k];
        if(d.all===item.id)delete d.all;
        for(const key of Object.keys(d.fold))if(JSON.parse(key)[1]===item.id)delete d.fold[key];
      }))]
    ]);
  }
  function menuItems(){
    return [[tr("Ansicht anpassen"),"layout",()=>editor()],
      [tr("Ansicht speichern"),"plus",()=>editor(null,false,true)],
      [tr("Ansichten verwalten"),"settings",()=>menu(tr("Ansichten verwalten"),[
        [tr("Ansicht übertragen"),"folder",()=>transfer()],
        [tr("Standardansicht"),"restore",()=>use("")],
        ...(data().saved||[]).map(p=>[p.name,"edit",()=>manage(p)])])],
      ...(data().saved||[]).map(p=>[(assigned()===p.id?"✓ ":"")+p.name,"layout",()=>use(p.id)]),
      ...(MailList.enabled()?[[tr("Alle Gruppen zuklappen"),"chevron_right",()=>toggle(null,true)],[tr("Alle Gruppen aufklappen"),"chevron_down",()=>toggle(null,false)]]:[])];
  }
  return {change,data,identity,assigned,current,options,group,custom,fold,closed,toggle,title,metadata,menuItems,editor,local,keepLayout,extra,columns,select,checked,node,uid,
    version:()=>version,protect:(stamp,prefs)=>{if(waiting||stamp!==version)prefs.views139=state.prefs.views139;}};
})();

// Sioni Mail Studio 1.4. Store settings with the active profile. Keep the
// existing editor, display policy and reader for every message action.
const Mail14=(()=>{
 const {node,select,checked,uid,data,change}=Views139;
 const rpc=(op,args={})=>call("mail14",{op,...args});
 const date=raw=>raw&&Number.isFinite(Date.parse(raw))?new Date(raw).toLocaleString(I18n.locale,{dateStyle:"short",timeStyle:"short"}):"–";
 const name=f=>(state.accounts.find(x=>x.id===f.account_id)?.email||tr("Lokal"))+" · "+(f.path||f.name);
 function badges(m){
   if(!m.labels14?.length)return esc(m.category||"");
   return [m.category,...m.labels14].map(k=>'<span class="badge14" style="border-color:'+categoryColor(k)+'" title="'+esc(k)+'">'+esc(k)+'</span>').join(" ");
 }
 async function refresh(){await snap();folders();await loadList(false);status();day();}
 async function categories(ids){
  const values=await rpc("labels",{ids}), box=node("div"),options=[];
  box.append(node("p",tr("Ein Strich bedeutet eine gemischte Auswahl. Unveränderte Einträge bleiben erhalten.")));
  for(const key of new Set([...cats(),...values.flat()])){
   const count=values.filter(x=>x.includes(key)).length,c=checked(box,key,count===values.length,uid());
   c.indeterminate=count>0&&count<values.length;c.style.accentColor=categoryColor(key);c.dataset.label14=key;
   c.onchange=()=>c.dataset.changed="1";options.push(c);
  }
  modal(tr("Kategorien bearbeiten"),box,async()=>{
   const select=flag=>options.filter(x=>x.dataset.changed&&x.checked===flag).map(x=>x.dataset.label14);
   if(options.some(x=>x.dataset.changed)){await rpc("tag",{ids,add:select(true),remove:select(false)});await refresh();}
  });
 }
 function scopes(f={}){
   const expand=ids=>{
    const chosen=new Set(ids||[]);
    if(f.deep14)for(const a of state.folders.filter(x=>chosen.has(x.id)))for(const b of state.folders){
      const prefix=a.path||a.name,path=b.path||b.name;
      if(a.account_id===b.account_id&&[a.delimiter,"/"," / "," › "].filter(Boolean).some(d=>path.startsWith(prefix+d)))chosen.add(b.id);
    }
    return [...chosen];
   };
   return {include14:expand(f.in14),exclude14:expand(f.out14)};
 }
 function search(box,f){
   const range=select(box,"Relativer Zeitraum",{"":"Keine weitere Einschränkung",week:"Letzte Kalenderwoche",month:"Letzter Monat",year:"Dieses Jahr"},f.when14||"","when14");
   const answer=select(box,"Antwortstatus",{"":"Alle",yes:"Beantwortet",no:"Keine gesendete Antwort gefunden"},f.answer14||"","answer14");
   const folders=node("details");folders.append(node("summary",tr("Ordner gezielt ein- und ausschließen")),node("p",tr("Für mehrere Postfächer oben „Alle Konten“ wählen. Diese Auswahl schränkt den Suchbereich weiter ein.")));box.append(folders);
   const summary25=folders.querySelector("summary");
   const deep=checked(folders,"Unterordner einbeziehen",f.deep14,"deep14");
   const choices=new Map();
   for(const id of f.in14||[])choices.set(id,"in");
   for(const id of f.out14||[])choices.set(id,"out");
   const missing25=[...choices.keys()].filter(id=>!state.folders.some(x=>x.id===id));
   function recount25(){
     const vals=[...choices.values()];
     summary25.textContent="Ordner auswählen · "+vals.filter(v=>v==="in").length+" einbezogen · "+vals.filter(v=>v==="out").length+" ausgeschlossen"+(missing25.some(id=>choices.get(id))?" · Quelle fehlt":"");
   }
   recount25();
   if(missing25.length)folders.open=true;
   folders.ontoggle=()=>{
    if(!folders.open||folders.dataset.ready)return;folders.dataset.ready="1";
    const filter=node("input");filter.type="search";filter.placeholder=filter.ariaLabel="Ordner oder Konto suchen";
    const list=node("div");list.className="v139-folders";folders.append(filter,list);
    for(const id of missing25){
      const choice=select(list,"Ordner fehlt · "+id,{"in":"Nicht verfügbar",out:"Nicht verfügbar","":"Aus Auswahl entfernen"},choices.get(id),"missing25-"+id);
      choice.onchange=()=>{choices.set(id,choice.value);recount25()}
    }
    filter.oninput=()=>{for(const child of list.children)child.hidden=!child.textContent.toLowerCase().includes(filter.value.trim().toLowerCase())};
    for(const folder of state.folders){
     const choice=select(list,name(folder),{"":"Standard",in:"Einbeziehen",out:"Ausschließen"},choices.get(folder.id)||"","folder14-"+folder.id);
     choice.onchange=()=>{choices.set(folder.id,choice.value);recount25()};
    }
   };
   const head=node("details");head.open=!!f.tree14;head.append(node("summary",tr("Verschachtelte Bedingungen")),node("small",tr("Für mehrere Kategorien pro Kategorie eine Bedingung anlegen.")));box.append(head);
   const fields={from:"Absender",domain:"Domain",subject:"Betreff",to:"Empfänger",body:"Text",category:"Kategorie"};
   function group(parent,rule={},depth=0){
     const body=node("fieldset");body.className="tree14";parent.append(body);
     const logic=select(body,"Verknüpfung",{and:"UND",or:"ODER"},rule.logic||"and",uid());
     const list=node("div");body.append(list);
     const btn=(title,fn)=>{const b=node("button",tr(title));b.type="button";b.onclick=fn;body.append(b);};
     function add(q={}){
       if(list.children.length>=32)return;
       const row=node("div");row.className="v139-grid";list.append(row);
       const field=select(row,"Feld",fields,q.field||"subject",uid()),input=node("input");input.value=q.value||"";input.placeholder=tr("Suchbegriff");row.append(input);
       const set=()=>{if(field.value==="category"){const menu=node("datalist");menu.id=uid();for(const k of cats())menu.append(new Option(k,k));row.append(menu);input.setAttribute("list",menu.id);}else input.removeAttribute("list");};field.onchange=set;set();
       const neg=checked(row,"Ausschließen",q.neg,uid()),del=node("button",tr("Entfernen"));del.type="button";del.onclick=()=>row.remove();row.append(del);
       row.collect=()=>input.value.trim()?{field:field.value,value:input.value.trim(),neg:neg.checked}:null;
     }
     for(const q of rule.children||[])q.children?group(list,q,depth+1):add(q);
     btn("Bedingung",()=>add());if(depth<4)btn("Untergruppe",()=>{if(list.children.length<32)group(list,{},depth+1);});if(depth)btn("Gruppe entfernen",()=>body.remove());
     body.collect=()=>{const children=Array.from(list.children,x=>x.collect()).filter(Boolean);return children.length?{logic:logic.value,children}:null;};
     return body;
   }
   const root=group(head,f.tree14||{});
   return filter=>{
    if(missing25.some(id=>choices.get(id)))throw Error("Fehlende Ordner prüfen oder ausdrücklich entfernen.");
    const ids=k=>[...choices].filter(([,v])=>v===k).map(([id])=>id);
    Object.assign(filter,{tree14:root.collect(),when14:range.value,answer14:answer.value,in14:ids("in"),out14:ids("out"),deep14:deep.checked});
    for(const k of ["tree14","when14","answer14","in14","out14","deep14"])if(!filter[k]||filter[k]?.length===0)delete filter[k];
    if(filter.tree14&&JSON.stringify(filter.tree14).length>24576)throw Error(tr("Zu viele Bedingungen."));
   };
 }
 async function rules(id){
  const rows=await rpc(id?"test":"log",{id}),panel=node("div");
  panel.append(node("p",tr(id?"Lokale Regeln in Reihenfolge. Keine dauerhaften Änderungen, kein Versand. Serverregeln sind nicht enthalten.":"Letzte 200 Ausführungen. Die Weiterleitung protokolliert den Auftrag, keine Zustellung.")));
  if(!rows.length)panel.append(node("p",tr("Keine Einträge")));
  for(const r of rows){
   panel.append(node("h4",r.rule+" · "+(r.stamp||r.summary)),node("p",r.details?r.details.join(" · "):"#"+r.mid+" · "+r.summary));
  }
  modal(tr(id?"Regeltest":"Regelprotokoll"),panel);
 }
 function undo(){confirmBox(tr("Sammelaktion zurücknehmen"),tr("Letzte gespeicherte reversible Änderung zurücknehmen? Bei zwischenzeitlichen Änderungen wird abgebrochen."),async()=>{const n=await rpc("undo");await refresh();notify(n+" · "+tr("Zurückgenommen"));},tr("Zurücknehmen"));}
 async function expand(b,m){
  if(!b){return MailTools.conversation(m.id);}
  if(b.nextElementSibling?.classList.contains("thread14")){b.nextElementSibling.remove();return;}
  const rows=await rpc("thread",{id:m.id});if(!b.isConnected)return;
  const panel=node("div");panel.className="thread14";
  const children=new Map();
  for(const row of rows){const key=row.parent14||0;if(!children.has(key))children.set(key,[]);children.get(key).push(row);}
  const stack=(children.get(0)||[]).map(x=>[x,0]).reverse();
  while(stack.length){
    const [x,level]=stack.pop();
    const label=(x.id===m.id?"● ":"")+(x.sender_name||x.sender)+" · "+x.subject+" · "+x.folder+" · "+date(x.date);
    const line=button(label,level?"reply":"mail",()=>openMessage(x),"menu-item");
    line.style.paddingInlineStart=12+Math.min(level,9)*15+"px";line.title=label;panel.append(line);
    for(const child of [...(children.get(x.id)||[])].reverse())stack.push([child,level+1]);
  }
  b.after(panel);
 }
 async function review(m){
  const rows=await rpc("review",{id:m.id}),box=node("div"),options=[];
  box.append(node("p",tr("Nur gelesene Nachrichten mit vollständig zitiertem Text ohne Kategorie, Anhang, Markierung, Favorit oder Nachverfolgung. Bitte beide Originale vergleichen. Es wird nichts vorausgewählt.")));
  for(const r of rows.filter(x=>x.quoted14)){
    const c=checked(box,r.subject+" · "+date(r.date),false,uid());options.push([r,c]);
    box.append(button(tr("Original"),"mail",()=>openMessage(r)),button(tr("Zitat prüfen"),"reply",()=>openMessage(rows.find(x=>x.id===r.quoted14))));
  }
  if(!options.length)box.append(node("p",tr("Keine geeigneten Nachrichten gefunden.")));
  modal(tr("Unterhaltung bereinigen"),box,options.length?async()=>{
   const ids=options.filter(([,c])=>c.checked).map(([r])=>r.id);
   if(!ids.length)throw Error(tr("Bitte Nachrichten auswählen."));
   await rpc("clean",{id:m.id,ids});await refresh();
  }:null,tr("Auswahl in den Papierkorb"));
 }
 const kinds={read:"Lesestatus",star:"Markierung",favorite14:"Mail-Favorit des Absenders",category:"Kategorie ersetzen",add14:"Kategorie hinzufügen",remove14:"Kategorie entfernen",followup:"Nachverfolgung",destination:"Verschieben",draft14:"Entwurf mit Textvorlage"};
 const shortcutKeys={"":"Kein Tastenkürzel",...Object.fromEntries(Array.from({length:10},(_,i)=>["Digit"+i,"Strg + Umschalt + "+i]))};
 function parts(a){return a.chain14?.length?a.chain14:Object.keys(kinds).filter(k=>a[k]!=null).map(k=>({[k]:a[k]}));}
 const kind=a=>Object.keys(kinds).find(k=>a[k]!=null);
 function describe(a){return parts(a).map(x=>tr(kinds[kind(x)]||"Aktion")).join(" → ");}
 function chain(step,refreshSteps){
  const box=node("div"),input=node("input"),list=node("div");input.placeholder=tr("Name");input.id="name14";input.value=step?Workflows.stepName(step):"";box.append(input);
  const key=select(box,"Tastenkürzel",shortcutKeys,step?.actions.key14||"","shortcut14");
  box.append(node("small",tr("Aktionen am Griff ziehen oder per Pfeil verschieben. Ein Entwurf öffnet sich anschließend zur Kontrolle. Favoriten gelten für alle Nachrichten dieses Absenders.")),list);
  let dragged;
  function add(item={}){
    const row=node("div");row.className="chain14";list.append(row);
    const grip=node("span","⠿");grip.draggable=true;grip.ondragstart=e=>{dragged=row;e.dataTransfer.setData("text/plain","Sioni");};grip.ondragend=()=>dragged=null;
    row.append(grip);row.ondragover=e=>{if(dragged)e.preventDefault();};row.ondrop=e=>{if(!dragged||row===dragged)return;e.preventDefault();row.compareDocumentPosition(dragged)&4?row.before(dragged):row.after(dragged);dragged=null;};
    const field=select(row,"Aktion",kinds,kind(item)||"read",uid()),body=node("div");row.append(body);
    function options(){
     body.replaceChildren();const k=field.value,v=item[k];
     const choice=(items,val)=>select(body,"Wert",items,val??Object.keys(items)[0],uid());
     let get;
     if(k==="draft14"){
       const type=choice({reply:"Antwort",forward:"Weiterleitung"},v?.type),text=node("textarea");text.value=v?.text||"";text.placeholder=tr("Textvorlage");body.append(text);get=()=>({type:type.value,text:text.value});
     }else if(k==="destination"){
       const all={archive:"Archiv des Kontos",inbox:"Posteingang des Kontos"};
       for(const f of state.folders)all["f"+f.id]=name(f);
       const s=choice(all,v?.folder?"f"+v.folder:v);get=()=>s.value.startsWith("f")?{folder:+s.value.slice(1)}:s.value;
     }else if(k==="followup"){
       const s=choice({today:"Heute",tomorrow:"Morgen",next_week:"Nächste Woche",done:"Erledigt",reopen:"Erneut öffnen",clear:"Entfernen"},v);get=()=>s.value;
     }else if(["add14","remove14","category"].includes(k)){
       const all=Object.fromEntries([...new Set([...cats(),...(v?[v]:[])])].map(n=>[n,n]));
       const s=choice(k==="category"?{"":"Alle entfernen",...all}:all,v);get=()=>s.value;
     }else{
       const s=choice(k==="read"?{true:"Gelesen (bereits geöffnet)",false:"Ungelesen"}:{true:"Hinzufügen",false:"Entfernen"},v);get=()=>s.value==="true";
     }
     row.get=()=>({[k]:get()});
    }
    field.onchange=options;options();
    for(const [label,fn] of [["↑",()=>row.previousElementSibling?.before(row)],["↓",()=>row.nextElementSibling?.after(row)],["×",()=>row.remove()]]){const b=node("button",label);b.type="button";b.onclick=fn;row.append(b);}
  }
  for(const x of step?parts(step.actions):[{}])add(x);
  box.append(button(tr("Aktion hinzufügen"),"plus",()=>add()));
  modal(tr("Aktionskette"),box,async()=>{
    const chain14=Array.from(list.children,r=>r.get());
    if(!chain14.length||chain14.filter(x=>x.draft14).length>1)throw Error(tr("Bitte Aktionen und höchstens einen Entwurf wählen."));
    if(key.value&&Object.values(data().keys14||{}).includes(key.value))throw Error(tr("Taste bereits für eine Kategorie vergeben."));
    if(key.value&&(await call("quickSteps")).some(x=>x.id!==step?.id&&x.actions.key14===key.value))throw Error(tr("Taste bereits vergeben."));
    await call("saveQuickStep",{data:{id:step?.id||0,name:input.value.trim(),actions:{chain14,key14:key.value}}});
    await refreshSteps();
  });
 }
 async function run(step,ids){
  const draft=parts(step.actions).find(x=>x.draft14)?.draft14;
  if(draft&&ids.length!==1)throw Error(tr("Für einen Entwurf genau eine Mail auswählen."));
  const m=state.list.find(x=>x.id===ids[0]);
  const count=await call("applyQuickStep",{id:step.id,ids});
  await refresh();
  if(draft)await call("window",{mode:"compose",seed:{type:draft.type,text:draft.text,id:ids[0],account:m?.account_id||0}});
  notify(step.name+" · "+count);
 }
 async function simulate(step,ids){
   const r=await call("preview14",{id:step.id,ids}),panel=node("div");panel.append(node("p",describe(step.actions)),node("p",tr("Simulation abgeschlossen. Es wurden keine Änderungen gespeichert.")));
   const fmt=m=>[(state.folders.find(f=>f.id===m.folder_id)?.name||"–"),m.unread?"Ungelesen":"Gelesen",m.marked135?"Markiert":"",m.favorite135?"Favorit":"",m.cats.join(", "),m.done?"Erledigt":m.due].filter(Boolean).join(" · ");
   for(let i=0;i<ids.length;i++)panel.append(node("h4",state.list.find(x=>x.id===ids[i])?.subject||"#"+ids[i]),node("p",fmt(r.before[i])+" → "+fmt(r.after[i])));
   modal(tr("Simulation")+" · "+step.name,panel,()=>run(step,ids),tr("Jetzt ausführen"));
 }
 async function shortcuts(){
  const box=node("div"),steps=await call("quickSteps");
  box.append(node("h3",tr("Kategorien")));
  const choices=cats().map(n=>[n,select(box,n,shortcutKeys,data().keys14?.[n]||"",uid())]);
  box.append(node("h3",tr("Schnellschritte")),node("small",tr("Taste in „Als Aktionskette bearbeiten“ festlegen.")));
  for(const step of steps)box.append(node("p",step.name+" · "+shortcutKeys[step.actions.key14||""]));
  box.append(node("h3","Nachrichtenaktionen"));
  const extras=["Archivieren","Verschieben","Zurückstellen","Nachrichtenaktionen"].map((n,i)=>select(box,n,shortcutKeys,data().actions25?.[i]||"",uid()));
  const conflicts=node("small");box.append(conflicts);
  const checkKeys=()=>{const keys=[...steps.map(s=>s.actions.key14),...choices.map(x=>x[1].value),...extras.map(x=>x.value)].filter(Boolean);
   conflicts.textContent=new Set(keys).size===keys.length?"":"Tastenkürzel doppelt vergeben."};
  box.addEventListener("change",checkKeys);
  modal(tr("Tastenkürzel"),box,async()=>{
   const used=[...steps.map(s=>s.actions.key14),...extras.map(x=>x.value)].filter(Boolean);
   const keys=choices.map(([n,v])=>[n,v.value]).filter(([,v])=>v);
   if(new Set([...used,...keys.map(([,v])=>v)]).size!==used.length+keys.length)throw Error(tr("Jede Taste nur einmal vergeben."));
   await change(d=>{d.keys14=Object.fromEntries(keys);d.actions25=extras.map(x=>x.value)});
  });
 }
 document.addEventListener("keydown",event=>wrap(async e=>{
  if(mode!=="main"||state.page!=="mail"||AppLock.locked||$("#dialog").open||e.repeat||!e.ctrlKey||!e.shiftKey||e.altKey||!/^Digit\d$/.test(e.code)||e.target.closest("input,textarea,select,[contenteditable=true]"))return;
  const action=data().actions25?.indexOf(e.code)??-1;
  const ids=[...state.checked];if(action>=0&&!ids.length&&state.selected)ids.push(state.selected);
  if(!ids.length)return;
  if(action>=0){
    const m=state.list.find(m=>m.id===ids[0]);if(!m||m.folder_kind==="outbox")return;
    e.preventDefault();
    if(action===0)return mailAction("archive",null,ids);
    if(action===1)return Forms.move(ids);
    if(action===2){if(["inbox","archive","custom"].includes(m.folder_kind))return MailTools.snooze(ids,m.wake);return notify("Zurückstellen ist in diesem Ordner nicht verfügbar.")}
    return messageMenu(m,ids);
  }
  e.preventDefault();const label=Object.keys(data().keys14||{}).find(k=>data().keys14[k]===e.code);
  if(label){await rpc("tag",{ids,add:[label],remove:[]});await refresh();return;}
  const step=(await call("quickSteps")).find(x=>x.actions.key14===e.code);
  if(step)await run(step,ids);
 })(event));
 const key=()=>JSON.stringify([Views139.identity(),state.tab||""]);
 const position=()=>!state.searchActive&&data().positions14?.[key()];
 let saveTimer,latest;
 function storePosition(){
  clearTimeout(saveTimer);if(!latest||AppLock.locked)return;
  const [k,v]=latest;latest=null;
  if(JSON.stringify(data().positions14?.[k])===JSON.stringify(v))return;
  change(d=>{const p=d.positions14??={};delete p[k];p[k]=v;if(Object.keys(p).length>80)delete p[Object.keys(p)[0]];}).catch(showError);
 }
 function record(t){
  if(!t.isConnected||state.searchActive||MailNavigation.focusId()||!state.list.length||Deletion.active||state.page!=="mail"||AppLock.locked)return;
  latest=[key(),{id:state.selected,scroll:t.scrollTop,length:Math.min(5000,state.list.length),limits:MailList.limits(),groupLimit:MailList.groupLimit()}];
  clearTimeout(saveTimer);saveTimer=setTimeout(storePosition,450);
 }
 async function start(){
  const target=$(".rows"),pos=position(),resume=pos&&!state.selected&&!state.checked.size&&!MailNavigation.focusId()&&!MailNavigation.restoreCount();
  if(resume){
   MailList.reset(pos.limits,pos.groupLimit);
   if(pos.id){state.selected=pos.id;state.checked.add(pos.id);firstMailPending=false;}
  }
  await loadList(false,resume?pos.length:0);
  if(target!==$(".rows"))return;
  if(resume){target.scrollTop=pos.scroll;if(state.selected===pos.id&&pos.id&&state.prefs.reading_pane_enabled!==false)await Reader.show($("#reader"),pos.id,{mark:false});}
 }
 function observe(t){
  if(t.dataset.observed14)return;
  t.dataset.observed14="1";let pending=false;
  if(window.lastObserver14)window.lastObserver14.disconnect();
  const ro=window.lastObserver14=new ResizeObserver(()=>{if(!t.isConnected){ro.disconnect();return;}if(t.querySelector(".spacer14"))drawRows(true);});
  ro.observe(t);
  t.addEventListener("scroll",()=>{
    if(pending)return;pending=true;
    requestAnimationFrame(()=>{pending=false;if(!t.isConnected)return;
      if(t.querySelector(".spacer14")&&Math.abs((t._last14||0)-t.scrollTop)>160){t._last14=t.scrollTop;drawRows(true);}
      record(t);
    });
  },{passive:true});
  t.addEventListener("click",()=>setTimeout(()=>record(t),25));
  t.addEventListener("keyup",()=>record(t));
 }
 function slice(t,parent,items,offset,render){
  const count=items.length;
  const row=parent.querySelector(":scope > .mailrow")||t.querySelector(".mailrow");
  const height=row?.getBoundingClientRect().height||t._height14||42;
  if(row)t._height14=height;
  let start=0,end=count;
  if(count>140&&height>0){
    const y=parent===t?t._y14:t._y14-t.scrollTop+t.getBoundingClientRect().top-parent.getBoundingClientRect().top;
    start=Math.min(count,Math.max(0,Math.floor(y/height)-18));
    end=Math.max(start,Math.min(count,Math.ceil((y+t.clientHeight)/height)+18));
  }
  let index=offset;
  function place(el){if(parent.children[index]!==el)parent.insertBefore(el,parent.children[index]||null);index++;}
  function space(n){if(n>0){const spacer=node("div");spacer.className="spacer14";spacer.style.height=(n*height)+"px";spacer.style.flex="none";spacer.setAttribute("aria-hidden","true");place(spacer);}}
  space(start);
  for(let i=start;i<end;i++)place(render(items[i]));
  space(count-end);
 }
 function path(g){
  const v=Views139.current();if(!v?.sub14||!g.label139)return [];
  const levels=[v.group,v.sub14,v.last14],values=JSON.parse(g.label139);
  return values.map((value,i)=>({key:JSON.stringify(values.slice(0,i+1)),label:Views139.title({label139:value},levels[i])}));
 }
 const parents=()=>data().parents14?.[Views139.identity()]||[];
 const hidden=g=>path(g).slice(0,-1).some(p=>parents().includes(p.key));
 function heads(target,groups){
  const totals=new Map(),seen=new Set(),id=Views139.identity();
  for(const g of groups)for(const p of path(g).slice(0,-1))totals.set(p.key,(totals.get(p.key)||0)+g.total);
  let index=1;
  return (g,el)=>{
    const parts=path(g);el.hidden=hidden(g);
    parts.slice(0,-1).some((p,i)=>{
      const closed=parents().includes(p.key);
      if(!seen.has(p.key)){
       seen.add(p.key);const b=button(p.label+" · "+totals.get(p.key)+(groups.at(-1)?.more139?" +":""),"chevron_right",async()=>{
        await change(d=>{const map=d.parents14??={},old=map[id]||[];map[id]=old.includes(p.key)?old.filter(x=>x!==p.key):[...old,p.key];});MailList.refold();
       },"period-toggle parent14");b.style.paddingInlineStart=8+i*12+"px";b.setAttribute("aria-expanded",String(!closed));target.insertBefore(b,target.children[index++]||null);
      }
      return closed;
    });
    if(parts.length)el.firstChild.style.paddingInlineStart=(8+(parts.length-1)*12)+"px";
    if(target.children[index]!==el)target.insertBefore(el,target.children[index]||null);index++;
    return parts.at(-1)?.label;
  };
 }
 const buckets=new Map();
 let epoch=0;
 function invalidate(){epoch++;buckets.clear();}
 async function periods(a){
  if(!a.group139||state.searchActive||a.threads||a.archive_group)return call("listPeriods",a);
  const stamp=epoch,signature=JSON.stringify([a,state.folders.filter(f=>!a.folder||f.id===a.folder).map(f=>[f.id,f.rev14,f.total,f.unread])]);
  const old=buckets.get(signature);
  if(old&&Date.now()-old.time<15000)return structuredClone(old.groups);
  const groups=await call("listPeriods",a);
  if(stamp===epoch&&groups.length&&groups.length<=120&&groups.reduce((n,g)=>n+g.rows.length,0)<=500&&!groups.some(g=>g.rows.some(m=>m.sender_photo))){
    if(buckets.size>=6)buckets.delete(buckets.keys().next().value);
    buckets.set(signature,{groups:structuredClone(groups),time:Date.now()});
  }
  return groups;
 }
 return {date,badges,scopes,search,categories,chain,describe,run,simulate,shortcuts,undo,rules,expand,review,position,observe,start,slice,hidden,heads,periods,invalidate};
})();
