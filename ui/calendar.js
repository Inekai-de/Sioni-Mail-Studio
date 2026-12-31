"use strict";
const Planner = (() => {
  let worker,
    seq = 0,
    cursor = new Date(),
    viewMode = "Monat",
    threeDayStart,
    revision = -1,
    records;
  const pending = new Map(),
    cache = new Map();
  function iso(d) {
    return [
      d.getFullYear(),
      String(d.getMonth() + 1).padStart(2, "0"),
      String(d.getDate()).padStart(2, "0"),
    ].join("-");
  }
  function shift(d, count) {
    const n = new Date(d);
    n.setDate(n.getDate() + count);
    return n;
  }
  const start27=()=>state.prefs.week_start27??1;
  const first27=d=>shift(d,-((d.getDay()+7-start27())%7));
  const isoRow27=d=>shift(d,(8-d.getDay())%7);
  function monday(d) {
    return shift(d, -((d.getDay() + 6) % 7));
  }
  function range() {
    const d = new Date(
      cursor.getFullYear(),
      cursor.getMonth(),
      cursor.getDate(),
    );
    if (viewMode === "Tag") return [d, shift(d, 1)];
    if (viewMode === "3 Tage") {
      if (!threeDayStart || d<threeDayStart || d>=shift(threeDayStart,3)) threeDayStart=d;
      return [threeDayStart,shift(threeDayStart,3)];
    }
    if ((viewMode === "Woche" || viewMode === "Arbeitswoche")) {
      const a = first27(d);
      return [a, shift(a, 7)];
    }
    const a = first27(new Date(d.getFullYear(), d.getMonth(), 1));
    const last = new Date(d.getFullYear(), d.getMonth() + 1, 0);
    return [a, shift(first27(last), 7)];
  }
  function runWorker(request) {
    return new Promise((resolve, reject) => {
      if (!worker) {
        worker = new Worker("calendar-worker.js", { type: "module" });
        worker.onmessage = ({ data }) => {
          const wait = pending.get(data.id);
          if (!wait) return;
          pending.delete(data.id);
          data.error ? wait.reject(Error(I18n.error(data.error))) : wait.resolve(data);
        };
        worker.onerror = () => {
          for (const w of pending.values())
            w.reject(Error(I18n.translate("Der Kalender konnte nicht geladen werden.")));
          pending.clear();
          cache.clear();
          worker.terminate();
          worker = null;
        };
      }
      const id = ++seq;
      pending.set(id, { resolve, reject });
      worker.postMessage({ id, ...request });
    });
  }
  function displayOccurrences(data) {
    return data.issues.length ? {...data, issues:data.issues.map(text => I18n.error(text))} : data;
  }
  let sharedRecords, shareVersion=-1;
  async function occurrences(from, to, shared=false) {
    if (revision !== state.calendarRevision) {
      revision=state.calendarRevision; records=null; cache.clear();
    }
    if (shareVersion !== CalendarShare.revision) {
      shareVersion=CalendarShare.revision; sharedRecords=null; cache.clear();
    }
    const key=[from,to,shared].join("|");
    if (cache.has(key)) return displayOccurrences(await cache.get(key));
    if (!records) records=call("organizer",{table:"events"}).catch(e=>{records=null;throw e;});
    if (shared && !sharedRecords) sharedRecords=call("shareRecords").catch(e=>{sharedRecords=null;throw e;});
    const sharedPromise=shared ? sharedRecords : [];
    const result=Promise.all([records,sharedPromise]).then(([mine,others])=>{
      const all=mine.concat(others);
      return all.length ? runWorker({from,to,records:all}) : {items:[],issues:[]};
    });
    if (cache.size>=8) cache.delete(cache.keys().next().value);
    cache.set(key,result);
    try {return displayOccurrences(await result);} catch(e) {if(cache.get(key)===result)cache.delete(key);throw e;}
  }
  const shortDay = I18n.formatter(Intl.DateTimeFormat, {weekday:"short", day:"numeric", month:"short"});
  async function dayItems(box) {
    const today = new Date(), todayKey = iso(today), tomorrowKey = iso(shift(today, 1));
    const result = await occurrences(todayKey, iso(shift(today, 8)));
    if (!box.isConnected) return;
    const now = Date.now();
    const rows = result.items.filter(v => v.end > now || v.begin >= now || (v.allDay && v.day === todayKey)).slice(0,6);
    const fragment = document.createDocumentFragment();
    for (const v of rows) {
      const start = new Date(v.begin), startKey = iso(start);
      const day = startKey === todayKey ? tr("Heute") : startKey === tomorrowKey ? tr("Morgen") : shortDay.format(start);
      const when = day + " · " + (v.allDay ? tr("Ganztägig") : clock.format(start));
      const flag = EventEditor.marker(v.priority);
      const name = [v.title, when, flag?.title].filter(Boolean).join(" · ");
      const item = button(name, "", () => CalendarActions.edit(v), "dayitem day-event");
      const stamp = element("time","day-event-time",when);
      stamp.dateTime = v.allDay ? startKey : start.toISOString();
      if (flag) stamp.append(flag);
      item.replaceChildren(stamp,element("span","day-event-title",v.title));
      privacyFlag(item.querySelector(".day-event-title"),v);
      if(v.category)item.style.setProperty("--day-event-accent",EventEditor.eventColor(v));
      else if (/^#[0-9a-f]{6}$/i.test(v.color) && v.color.toLowerCase()!=="#3985ff") item.style.setProperty("--day-event-accent",v.color);
      fragment.append(item);
    }
    if (!rows.length) fragment.append(element("p","day-empty",tr("Keine anstehenden Termine.")));
    box.replaceChildren(fragment);
    box.title = result.issues.join(" ");
  }
  const palette = I18n.table(() => ([
    ["#3985ff", I18n.translate("Blau")], ["#35bfa0", I18n.translate("Jade")], ["#a18aef", I18n.translate("Violett")],
    ["#e7ae57", I18n.translate("Bernstein")], ["#e68ba3", I18n.translate("Rose")], ["#5abbdc", I18n.translate("Türkis")],
  ]));
  function element(tag, cls, text) {
    const node = document.createElement(tag);
    node.className = cls;
    if (text !== undefined) node.textContent = text;
    return node;
  }
  const clock = I18n.formatter(Intl.DateTimeFormat, { hour: "2-digit", minute: "2-digit" });
  const fullDate = I18n.formatter(Intl.DateTimeFormat, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  function weekNumber(date) {
    const thursday = new Date(Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()));
    thursday.setUTCDate(thursday.getUTCDate() + 3 - (thursday.getUTCDay() + 6) % 7);
    return Math.ceil(((thursday - Date.UTC(thursday.getUTCFullYear(), 0, 1)) / 86400000 + 1) / 7);
  }
  function periodText(row, date) {
    if (row.allDay) return I18n.translate("Ganztägig");
    const start = date.getTime(), end = shift(date, 1).getTime();
    const from = row.begin < start ? "00:00" : clock.format(row.begin);
    if (row.end <= row.begin) return from;
    return from + " – " + (row.end >= end ? "24:00" : clock.format(row.end));
  }
  // Use the higher contrast foreground even for user-defined category colours.
  function blockInk(hex) {
    const linear = i => {
      const c = parseInt(hex.slice(i,i+2),16) / 255;
      return c <= .04045 ? c / 12.92 : ((c+.055) / 1.055) ** 2.4;
    };
    const luminance = .2126 * linear(1) + .7152 * linear(3) + .0722 * linear(5);
    return (luminance + .05) ** 2 >= .0525 ? "#000" : "#fff";
  }
  function color(node, row) {
    const shade = EventEditor.eventColor(row);
    node.style.setProperty("--event-color",shade);
    if(node.classList.contains("time-event"))node.style.setProperty("--block-ink",blockInk(shade));
    node.dataset.showAs=row.showAs||"busy";
    if(row.inPerson)node.dataset.inPerson="true";
  }
  function privacyFlag(parent,row){
    if(row.calendarPrivate!==true)return;
    const mark=element("span","event-private");mark.innerHTML=icon("lock");
    mark.title=tr("Privat");mark.setAttribute("role","img");mark.setAttribute("aria-label",mark.title);
    parent.prepend(mark);
  }
  function eventButton(row, day, kind) {
    const when = periodText(row, day);
    const b = button(when + " · " + row.title, "", () => row.shared ? CalendarShare.read(row,day) : CalendarActions.edit(row), kind);
    b.dataset.eventId = row.id;
    const title = element("strong","event-title",row.title);
    privacyFlag(title,row);
    const flag = EventEditor.marker(row.priority,kind === "agenda-event");
    const stamp = element("span","event-time",when);
    b.replaceChildren(stamp,title);
    if (flag) {
      if (kind === "agenda-event") b.append(flag);
      else if (kind === "time-event") stamp.prepend(flag);
      else title.prepend(flag);
    }
    if(row.conflict){b.classList.add("conflicting");b.append(element("small","conflict-label",I18n.translate("Überschneidung")));}
    const status=EventEditor.statusText(row);
    if (kind === "agenda-event") {
      const details = [row.location, row.category, row.source, status].filter(Boolean).join(" · ");
      if (details) b.append(element("small", "event-details", details));
    }
    if(kind==="time-event" && (row.inPerson || row.showAs!=="busy"))
      b.append(element("small","event-show-as",status));
    b.title = [when, row.title, row.location, row.category, row.source, status].filter(Boolean).join(" · ");
    if (flag) b.title += " · " + flag.title;
    if(row.calendarPrivate===true)b.title+=" · "+tr("Privat");
    b.setAttribute("aria-label",b.title);
    color(b, row);
    CalendarActions.bind(b,row);
    return b;
  }
  function headingFor(d) {
    return d.toLocaleDateString(I18n.locale, { weekday: "long", day: "numeric", month: "long" });
  }
  function agenda(day, rows,source=null) {
    const list = element("aside", "agenda-list");
    list.setAttribute("aria-label", I18n.translate("Tagesagenda"));
    list.append(element("h2", "agenda-heading", I18n.translate("Tagesagenda")),
      element("p", "agenda-date", headingFor(day)),
      element("p", "agenda-week", I18n.translate("KW ") + weekNumber(day) + " · " + shift(monday(day),3).getFullYear()));
    const place=CalendarActions.workplace(day);
    if(place)list.append(element("p","agenda-workplace",tr("Arbeitsort")+" · "+place));
    for (const row of rows) {
      const event=eventButton(row,day,"agenda-event");
      if(!row.shared)event.title+=" · "+tr("Termin bearbeiten");
      if(row.shared || row.sourceId || !CalendarBooks.local().length){list.append(event);continue;}
      const group=element("div","agenda-event-actions");
      const move=ib(tr("„{title}“ verschieben",{title:row.title}),"folder_move",()=>CalendarBooks.moveEvent(row));
      group.append(event,move);list.append(group);
    }
    if (!rows.length) list.append(element("p", "agenda-empty", I18n.translate("An diesem Tag sind keine Termine eingetragen.")));
    if(!source?.readOnly)list.append(button(I18n.translate("Termin hinzufügen"), "plus", () => Forms.item("events", 0, {start: iso(day),...CalendarBooks.target(source)}), "agenda-add"));
    return list;
  }
  function monthGrid(days, byDay, choose, source=null) {
    let pending;
    const grid = element("div", "calendar");
    grid.style.setProperty("--weeks", days.length / 7);
    grid.setAttribute("role", "group");
    grid.setAttribute("aria-label", I18n.translate("Monatskalender"));
    const show27=state.prefs.month_kw27===true;
    if(show27){grid.style.gridTemplateColumns="3em repeat(7,minmax(0,1fr))";grid.append(element("span","weekday","KW"))}
    for (const wd of Array.from({length:7}, (_,i) => new Date(2024,0,start27()+i).toLocaleDateString(I18n.locale,{weekday:"short"})))
      grid.append(element("span", "weekday", wd));
    const today = iso(new Date());
    for (const d of days) {
      if(show27&&d.getDay()===start27()){
        const monday27=isoRow27(d);
        const kw=button(String(weekNumber(monday27)),"",()=>{cursor=new Date(d);viewMode="Woche";return Forms.section("events")},"weekday");
        kw.title="KW "+weekNumber(monday27)+" · "+fullDate.format(monday27);kw.style.padding="0";grid.append(kw);
      }
      const key = iso(d), rows = byDay.get(key);
      const cell = button(fullDate.format(d), "", e => {
        clearTimeout(pending);
        if(e.detail>1)return;
        if(e.detail && d.getMonth()!==cursor.getMonth()){
          pending=setTimeout(wrap(()=>cell.isConnected&&!AppLock.locked&&choose(d)),550);
        }else return choose(d);
      }, "calday");
      cell.addEventListener("dblclick",wrap(e=>{
        clearTimeout(pending);
        if(e.ctrlKey||e.metaKey||e.shiftKey||e.altKey||AppLock.locked||!cell.isConnected||
           e.target.closest(".month-event,.more-events")||source?.readOnly)return;
        if(rows.length===1){
          const row=rows[0];
          return row.shared?CalendarShare.read(row,d):CalendarActions.edit(row);
        }
        return Forms.item("events",0,{start:key,...CalendarBooks.target(source)});
      }));
      cell.dataset.date = key;TaskBlocks.dropDay(cell,key);
      cell.title = fullDate.format(d) + (rows.length ? " · " + rows.length + I18n.translate(" Termine") : "");
      cell.classList.toggle("outside", d.getMonth() !== cursor.getMonth());
      cell.classList.toggle("weekend", [0, 6].includes(d.getDay()));
      if (key === today) cell.setAttribute("aria-current", "date");
      cell.setAttribute("aria-pressed", String(key === iso(cursor)));
      cell.tabIndex = key === iso(cursor) ? 0 : -1;
      const number = element("span", "date-number", d.getDate());
      cell.replaceChildren(number);
      if (d.getDate() === 1 && d.getMonth() !== cursor.getMonth())
        number.append(element("small", "month-abbr", " " + d.toLocaleDateString(I18n.locale, {month:"short"})));
      const marks = element("span", "day-marks");
      for (const row of rows.slice(0, 2)) {
        const chip = element("span", "month-event");
        color(chip, row);
        CalendarActions.bind(chip,row);
        chip.addEventListener("dblclick",wrap(e=>{
          clearTimeout(pending);
          if(e.ctrlKey||e.metaKey||e.shiftKey||e.altKey||AppLock.locked||!chip.isConnected)return;
          return row.shared?CalendarShare.read(row,d):CalendarActions.edit(row);
        }));
        const flag = EventEditor.marker(row.priority);
        if (flag) {
          chip.prepend(flag);
          chip.title = row.title + " · " + flag.title;
          chip.classList.add("with-priority");
        }
        if (!row.allDay) chip.append(element("time", "", row.day < key ? "↳" : clock.format(row.begin)));
        privacyFlag(chip,row);
        chip.append(element("span", "cut", row.title));
        marks.append(chip);
      }
      if (rows.length > 2) {
        const extra = element("span","more-events","+" + (rows.length-2));
        const highest = rows.slice(2).reduce((found,r) => {
          const value = EventEditor.level(r.priority).value;
          return Math.min(found,value);
        },5);
        if (highest < 5) extra.prepend(EventEditor.marker(highest));
        marks.append(extra);
      }
      const flagged = rows.filter(r => EventEditor.level(r.priority).style !== "normal");
      if (flagged.length) cell.setAttribute("aria-label",cell.title + " · " +
        flagged.map(r => r.title + ", " + EventEditor.level(r.priority).label).join(" · "));
      cell.append(marks);
      if (rows.length) cell.ariaLabel += ", " + rows.length + (rows.length === 1 ? I18n.translate(" Termin") : I18n.translate(" Termine"));
      cell.onkeydown = wrap(async (e) => {
        const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: 7, ArrowUp: -7 }[e.key];
        if (!step) return;
        e.preventDefault();
        await choose(shift(d, step), true);
      });
      grid.append(cell);
    }
    return grid;
  }
  // Only simultaneous appointments share the available width of a day column.
  function lanes(events) {
    let ends = [], group = [];
    function finish() {
      for (const item of group) item.count = ends.length;
      ends = []; group = [];
    }
    for (const event of events) {
      if (ends.every((end) => end <= event.start)) finish();
      let slot = ends.findIndex((end) => end <= event.start);
      if (slot < 0) slot = ends.length;
      event.slot = slot;
      ends[slot] = event.until;
      group.push(event);
    }
    finish();
  }
  // Distances on the grid describe wall-clock minutes, including the last
  // boundary at 24:00. Never add milliseconds to midnight on a DST day.
  let scrollMinute;
  const slotClock = m => [Math.floor(m/60),m%60].map(n=>String(n).padStart(2,"0")).join(":");
  function restoreTimes(container) {
    for (const board of container.querySelectorAll(".schedule")) {
      const px = () => board.querySelector(".schedule-body").getBoundingClientRect().height/1440;
      board.scrollTop = (scrollMinute ?? Number(board.dataset.first)) * px();
      board.onscroll = () => {
        if (!board.isConnected || !px()) return;
        scrollMinute = Math.round(board.scrollTop/px());
        for (const other of container.querySelectorAll(".schedule"))
          if (other !== board && Math.abs(other.scrollTop-board.scrollTop)>1) other.scrollTop=board.scrollTop;
      };
    }
  }
  function bindSelection(board, col, day, book, choose) {
    CalendarActions.column(col,day,book);
    TaskBlocks.column(col,day,book);
    if (!book || book.readOnly) return;
    col.classList.add("time-pick");
    col.tabIndex=0;
    col.setAttribute("aria-label",headingFor(day)+" · "+I18n.translate("Zeitraum ziehen oder mit den Pfeiltasten wählen. Umschalt verlängert, Eingabe öffnet den Termin."));
    const grid22=CalendarActions.prefs(),{step}=grid22, cap=board.querySelector(".schedule-cap");
    const point = y => {
      const rect=col.getBoundingClientRect();
      return Math.max(0,Math.min(1440,Math.round((y-rect.top)*1440/rect.height/step)*step));
    };
    let anchor, edge, pointer=null, frame, lastY, hint, mark, scope;
    function interval() {
      const from=Math.min(anchor,edge,1440-step);
      const until=anchor===edge?Math.min(from+(state.prefs.planner_grid?.plan133?.business||Math.max(30,step)),1440):Math.max(anchor,edge);
      return CalendarActions.pause22(from,until,grid22);
    }
    function paint() {
      const [a,b]=interval(), rect=col.getBoundingClientRect();
      mark.style.top=(a/14.4)+"%"; mark.style.height=((b-a)/14.4)+"%";
      hint.textContent=slotClock(a)+" – "+slotClock(b)+" · "+EventEditor.spanText(b-a);
      const start=new Date(day),end=new Date(day);
      start.setHours(0,a,0,0);end.setHours(0,b,0,0);
      const clashes=CalendarActions.conflict(+start,+end);
      mark.classList.toggle("conflict",clashes);hint.classList.toggle("conflict",clashes);
      if(clashes)hint.textContent+=" · "+CalendarActions.clashLabel(+start,+end);
      const bottom=board.getBoundingClientRect().bottom, top=cap.getBoundingClientRect().bottom;
      const y=rect.top+rect.height*edge/1440;
      hint.style.left=Math.max(4,Math.min(innerWidth-hint.offsetWidth-6,rect.left+6))+"px";
      hint.style.top=Math.max(top+2,Math.min(y+6,bottom-hint.offsetHeight-3))+"px";
    }
    function clear() {
      if (!scope) return;
      scope.abort();scope=null;
      cancelAnimationFrame(frame);
      mark.remove();hint.remove();
      if(pointer!==null && col.hasPointerCapture(pointer)) col.releasePointerCapture(pointer);
      pointer=null;
    }
    function begin(minute) {
      anchor=edge=minute;
      scope=new AbortController();
      const options={signal:scope.signal};
      window.addEventListener("blur",clear,options);
      window.addEventListener("keydown",ev=>{
        if(ev.key==="Escape"){ev.preventDefault();ev.stopPropagation();clear();}
      },{...options,capture:true});
      const observer=new MutationObserver(()=>{if(!col.isConnected)clear();});
      observer.observe(document.body,{childList:true,subtree:true});
      scope.signal.addEventListener("abort",()=>observer.disconnect());
      mark=element("div","time-mark");hint=element("div","time-hint");
      hint.setAttribute("role","status");col.append(mark);document.body.append(hint);
      paint();
    }
    async function commit() {
      const [a,b]=interval();
      clear();
      if (!col.isConnected || state.page!=="events" || document.querySelector("dialog[open]")) return;
      if(anchor===edge&&CalendarActions.pickPaste(iso(day),a,book))return;
      const stamp=m=>m===1440?iso(shift(day,1))+"T00:00":iso(day)+"T"+slotClock(m);
      const start=stamp(a),end=stamp(b);
      for(const value of [start,end]) {
        const d=new Date(value);
        if(iso(d)+"T"+slotClock(d.getHours()*60+d.getMinutes())!==value) {
          notify(I18n.translate("Diese Uhrzeit entfällt durch die Zeitumstellung. Bitte wähle eine andere Uhrzeit."));return;
        }
      }
      scrollMinute=Math.round(board.scrollTop*1440/col.getBoundingClientRect().height);
      await choose(day,false);
      await Forms.item("events",0,{...CalendarBooks.target(book),start,end,click133:anchor===edge});
      document.getElementById("i-title")?.focus({preventScroll:true});
    }
    function autoScroll() {
      if(!scope || pointer===null || !col.isConnected){clear();return;}
      const top=cap.getBoundingClientRect().bottom,bottom=Math.min(innerHeight,board.getBoundingClientRect().bottom);
      const dy=Math.min(0,lastY-top-20)+Math.max(0,lastY-bottom+20);
      if(dy) {
        const before=board.scrollTop;
        board.scrollTop+=Math.sign(dy)*Math.min(14,Math.ceil(Math.abs(dy)/3));
        if(board.scrollTop!==before){edge=point(lastY);paint();}
      }
      frame=requestAnimationFrame(autoScroll);
    }
    col.addEventListener("pointerdown",ev=>{
      if(ev.target!==col || ev.button!==0 || !ev.isPrimary || pointer!==null || ev.pointerType==="touch")return;
      ev.preventDefault();clear();col.focus({preventScroll:true});
      pointer=ev.pointerId;col.setPointerCapture(pointer);
      lastY=ev.clientY;begin(point(lastY));
    });
    col.addEventListener("pointermove",ev=>{
      if(pointer!==ev.pointerId)return;
      lastY=ev.clientY;edge=point(lastY);paint();
      cancelAnimationFrame(frame);frame=requestAnimationFrame(autoScroll);
    });
    col.addEventListener("pointerup",ev=>{
      if(pointer!==ev.pointerId || ev.button!==0)return;
      edge=point(ev.clientY);commit().catch(showError);
    });
    for(const type of ["lostpointercapture","pointercancel"])
      col.addEventListener(type,ev=>{if(pointer===ev.pointerId)clear();});
    col.addEventListener("blur",()=>{if(pointer===null)clear();});
    col.addEventListener("keydown",ev=>{
      if (ev.target!==col || pointer!==null || !["ArrowUp","ArrowDown","Home","End","Enter"].includes(ev.key))return;
      ev.preventDefault();ev.stopPropagation();
      if(!scope)begin(Math.min(1440-step,point(cap.getBoundingClientRect().bottom+2)));
      if(ev.key==="Enter"){if(!ev.repeat)commit().catch(showError);return;}
      const limit=ev.shiftKey?1440:1440-step;
      edge=ev.key==="Home"?0:ev.key==="End"?limit:Math.min(limit,Math.max(0,edge+(ev.key==="ArrowUp"?-step:step)));
      if(!ev.shiftKey)anchor=edge;
      const rect=col.getBoundingClientRect(),y=rect.top+rect.height*edge/1440;
      const top=cap.getBoundingClientRect().bottom+5,bottom=board.getBoundingClientRect().bottom-40;
      board.scrollTop+=Math.min(0,y-top)+Math.max(0,y-bottom);
      paint();
    });
  }
  function timetable(days, byDay, choose, book, reserved) {
    const board = element("div", "schedule");
    board.classList.toggle("weekly", days.length > 1);
    const ruler = element("div", "schedule-ruler"), columns = [];
    const columnsHead = element("div", "schedule-head");
    columnsHead.append(element("span", "schedule-corner", I18n.translate("Uhr")));
    const whole = element("div", "schedule-allday");
    whole.append(element("span", "schedule-key", I18n.translate("Ganztägig")));
    const lo=0, hi=24;
    let first=480, hasAllDay=false;
    function minutes(ts, d) {
      if (ts <= +d) return 0;
      if (ts >= +shift(d, 1)) return 1440;
      const t = new Date(ts);
      return t.getHours() * 60 + t.getMinutes();
    }
    for (const day of days) {
      const key = iso(day), rows = byDay.get(key), selected = key === iso(cursor);
      const label = day.toLocaleDateString(I18n.locale, { weekday:"short", day:"numeric", month:"numeric" });
      const h = button(label, "", () => choose(day), "schedule-day");
      h.dataset.date=key;
      const place=CalendarActions.workplace(day);
      if(place){
        h.append(element("small","schedule-workplace",place));
        h.title=label+" · "+tr("Arbeitsort")+" · "+place;
        h.setAttribute("aria-label",h.title);
      }
      h.setAttribute("aria-pressed", String(selected));
      if (key === iso(new Date())) h.setAttribute("aria-current", "date");
      columnsHead.append(h);
      const all = element("div", "schedule-allcol");
      all.dataset.date=key;
      all.classList.toggle("current-column", selected);
      whole.append(all);
      const events = [];
      for (const row of rows) {
        if (row.allDay) {
          hasAllDay = true;
          all.append(eventButton(row, day, "all-event"));
        } else {
          const start = minutes(row.begin, day);
          // Do not inflate short events into the next booking. Keep a marker for
          // point events and repeated local times when the clocks go back.
          const stop = minutes(row.end, day);
          const until = stop > start ? stop : Math.min(1440, start + Math.max(1, (row.end-row.begin)/60000));
          events.push({row, start, until});
          first=Math.min(first,Math.floor(start/60)*60);
        }
      }
      events.sort((a,b) => a.start - b.start || b.until - a.until);
      lanes(events);
      columns.push({day, events, selected});
    }
    board.dataset.first=first;
    const cap=element("div","schedule-cap");
    cap.append(columnsHead);
    if (hasAllDay) cap.append(whole);
    board.append(cap);
    const body = element("div", "schedule-body");
    board.style.setProperty("--columns", days.length);
    board.style.setProperty("--hours", hi - lo);
    for (let hour = lo; hour < hi; hour++) ruler.append(element("time", "", String(hour).padStart(2, "0") + ":00"));
    Planning133.zone(days,ruler,columnsHead,whole,body,lo);
    body.append(ruler);
    for (const {day, events, selected} of columns) {
      const col = element("div", "schedule-col");
      col.classList.toggle("current-column", selected);
      col.classList.toggle("weekend", [0,6].includes(day.getDay()));
      TimeBuffers.paint(col,day,reserved);
      for (const event of events) {
        const b = eventButton(event.row, day, "time-event");
        const span = (hi - lo) * 60;
        b.classList.toggle("compact-block", event.until - event.start < 45);
        b.style.top = (event.start - lo * 60) / span * 100 + "%";
        b.style.height = (event.until - event.start) / span * 100 + "%";
        b.style.left = event.slot / event.count * 100 + "%";
        b.style.width = 100 / event.count + "%";
        col.append(b);
      }
      bindSelection(board,col,day,book,choose);
      body.append(col);
    }
    board.append(body);
    return board;
  }
  async function render(view) {
    view.classList.add("calendar-page");
    const [a, b] = range(), mode = viewMode;
    const days = [];
    const weekly=mode==="Woche"||mode==="Arbeitswoche";
    for (let d = a; d < b; d = shift(d, 1))
      if(mode!=="Arbeitswoche"||CalendarActions.hours(d).active)days.push(d);
    if(!days.length)days.push(a);
    if(mode==="Arbeitswoche"&&!days.some(d=>iso(d)===iso(cursor)))cursor=new Date(days[0]);
    const nav = element("div", "toolrow planner-nav");
    MailFocus.calendarLink(nav);
    const reopen = () => Forms.section("events");
    await Promise.all([CalendarShare.header(view.querySelector(".section-header")),CalendarBooks.load()]);
    if(!view.isConnected)return;
    async function change(dir) {
      if (mode === "Monat") {
        const last = new Date(cursor.getFullYear(), cursor.getMonth() + dir + 1, 0);
        cursor = new Date(last.getFullYear(), last.getMonth(), Math.min(cursor.getDate(), last.getDate()));
      } else if (mode==="3 Tage") cursor=shift(a,dir*3);
      else cursor = shift(cursor, dir * (weekly ? 7 : 1));
      await reopen();
    }
    const navigation = element("div", "calendar-steppers");
    navigation.append(ib(I18n.translate("Vorheriger Zeitraum"), "chevron_left", () => change(-1)),
      button(I18n.translate("Heute"), "", () => {cursor = new Date(); threeDayStart=null; MiniCalendar.focusDay(cursor); return reopen();}),
      ib(I18n.translate("Nächster Zeitraum"), "chevron_right", () => change(1)));
    const monthYear = { month:"long", year:"numeric" };
    const label = mode === "Monat" ? cursor.toLocaleDateString(I18n.locale, monthYear)
      : mode === "Tag" ? headingFor(cursor)
      : new Intl.DateTimeFormat(I18n.locale, { day:"numeric", month:"short", year:"numeric" }).formatRange(days[0], days.at(-1))+(weekly?" · "+tr("KW")+" "+weekNumber(isoRow27(a)):"");
    const modes = element("div", "calendar-modes");
    modes.setAttribute("role","group"); modes.ariaLabel = I18n.translate("Kalenderansicht");
    for (const name of ["Tag","3 Tage","Arbeitswoche","Woche","Monat"]) {
      const t = button(I18n.translate(name), "", () => {if(viewMode!==name)threeDayStart=null;viewMode = name; return reopen();});
      t.setAttribute("aria-pressed", String(name === mode)); modes.append(t);
    }
    nav.append(element("h2","period-title",label), navigation, spacer(), modes, button(I18n.translate("Freie Zeiten"),"clock",()=>Availability.open(iso(cursor))));
    PlannerExtras.keyboard(nav,async d=>{cursor=new Date(d);threeDayStart=null;MiniCalendar.focusDay(cursor);await reopen();});
    const columns=element("div","calendar-columns"),side=element("aside","calendar-side"),main=element("div","calendar-main");
    side.id="calendar-side";side.setAttribute("aria-label",I18n.translate("Kalendernavigation"));
    const toggle=button(I18n.translate("Kalendernavigation"),"calendar",()=>{},"mini-toggle");
    view.append(toggle);
    columns.append(side,main);view.append(columns);main.append(nav);
    CalendarShare.picker(main,reopen);
    const sources=CalendarBooks.all(),layout=CalendarBooks.layout(sources);
    const selectMini=MiniCalendar.mount(side,toggle,{selected:cursor,from:iso(a),until:iso(b),sources,refreshed:reopen,
      pick:async date=>{cursor=new Date(date);threeDayStart=null;await reopen();}});
    TaskBlocks.mount(side);
    CalendarBooks.controls(side,sources);
    const shown=sources.filter(s=>s.visible), visible=new Map(shown.map(s=>[s.key,s]));
    if(!shown.length){main.append(element("p","book-empty",I18n.translate("Wähle einen Kalender aus, um seine Termine zu sehen.")));return;}
    // A drive home or a preparation can cross a day boundary.
    const extra=mode==="Monat"?0:1;
    const result=await occurrences(iso(shift(a,-2*extra)),iso(shift(b,3*extra)),shown.some(s=>s.share)),issues=result.issues;
    const items=[];
    for(const row of result.items){
      const calendarKey=CalendarBooks.keyFor(row), book=visible.get(calendarKey);
      if(book)items.push({...row,calendarKey,calendarColor:book.color,source:book.name});
    }
    if(shown.length>1) {
      const blocks=items.map(row=>{const [begin,end]=TimeBuffers.bounds(row);return {row,begin,end,busy:row.busy,calendarKey:row.calendarKey};});
      CalendarShare.markConflicts(blocks);
      for(const block of blocks)if(block.conflict)block.row.conflict=true;
    }
    const extra133=await Planning133.range(a,b);
    for(const row of items)if(row.busy!==false){
      const [x,y]=TimeBuffers.bounds(row);
      if(extra133.some(e=>x<e.end&&y>e.begin))row.conflict=true;
    }
    const reserved=items.filter(r=>!r.allDay && (r.travel_before||r.travel_after||r.followup_minutes||r.preparation));
    if (!view.isConnected) return;
    const byDay = new Map(days.map(d => [iso(d), items.filter(row =>
      row.begin < +shift(d,1) && (row.end > +d || row.begin >= +d))]));
    CalendarActions.attach({nav,reserved:items.concat(extra133),items:[...new Set([...byDay.values()].flat())],
      print:()=>CalendarOutput.print({mode,days,byDay,cursor,shown,issues})});
    const body = element("div", "planner-body");
    body.classList.toggle("joint-planner",layout==="comparison"||layout==="timeline");
    body.classList.toggle("books-beside",layout==="beside");
    main.append(body);
    let selectedBook=null;
    async function choose(d, focus = false, book=null) {
      selectedBook=book;
      const outside = mode === "Monat" && d.getMonth() !== cursor.getMonth();
      cursor = new Date(d);
      if (outside) await reopen();
      else {
        const old=body.querySelector(":scope > .agenda-list");
        if(mode==="Monat"&&old&&body.querySelector(".calday")){
          for(const cell of body.querySelectorAll(".calday")){
            const active=cell.dataset.date===iso(d);
            cell.setAttribute("aria-pressed",String(active));cell.tabIndex=active?0:-1;
          }
          const rows=byDay.get(iso(d))||[];
          const fresh=agenda(d,book?rows.filter(r=>r.calendarKey===book.key):rows,book);
          if(book)fresh.querySelector(".agenda-heading").textContent=tr("Tagesagenda · ")+book.name;
          old.replaceWith(fresh);
        }else draw();
        selectMini(cursor);CalendarActions.display();
      }
      if (focus || mode === "Monat") (body.querySelector('[data-book="'+(book?.key||'')+'"] .calday[data-date="'+iso(d)+'"]')||body.querySelector('.calday[data-date="'+iso(d)+'"]'))?.focus({preventScroll:true});
      if (!focus && mode === "Monat" && matchMedia("(max-width: 1060px)").matches)
        setTimeout(()=>{if(body.isConnected&&iso(cursor)===iso(d)&&!document.querySelector("dialog[open]"))
          body.querySelector(".agenda-list")?.scrollIntoView({block:"nearest"});},550);
    }
    function draw() {
      const selected = new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate());
      if(layout==="timeline"){body.replaceChildren(PlannerExtras.schedule(days,byDay,selected,eventButton,choose,shown,mode));return;}
      if(layout==="comparison"){body.replaceChildren(CalendarShare.compare(mode,days,byDay,selected,eventButton,choose,shown));return;}
      if(layout==="beside"){
        const boards=element("div","book-boards"+(weekly?" week-boards":""));
        for(const book of shown){
          const panel=element("section","book-board"),head=element("header","book-board-heading");
          panel.dataset.book=book.key;panel.style.setProperty("--book-color",book.color);
          head.append(element("h3","",book.name));if(!book.readOnly)head.append(ib(I18n.translate("Termin in ")+book.name+I18n.translate(" hinzufügen"),"plus",()=>Forms.item("events",0,{start:iso(selected),...CalendarBooks.target(book)})));
          const scope=new Map([...byDay].map(([day,rows])=>[day,rows.filter(r=>r.calendarKey===book.key)]));
          const pick=(day,focus)=>choose(day,focus,book);
          panel.append(head,mode==="Monat"?monthGrid(days,scope,pick,book):timetable(days,scope,pick,book,reserved.filter(r=>r.calendarKey===book.key)));boards.append(panel);
        }
        const rows=byDay.get(iso(selected))||[];
        const list=agenda(selected,selectedBook?rows.filter(r=>r.calendarKey===selectedBook.key):rows,selectedBook);
        if(selectedBook)list.querySelector(".agenda-heading").textContent=I18n.translate("Tagesagenda · ")+selectedBook.name;
        body.replaceChildren(boards,list);restoreTimes(body);return;
      }
      const writable=shown.filter(book=>!book.readOnly), target=CalendarBooks.target();
      const book=writable.find(b=>(b.local||null)===target.local_calendar && (b.dav||0)===target.dav_source) || writable[0];
      body.replaceChildren(
        mode === "Monat" ? monthGrid(days, byDay, choose) : timetable(days, byDay, choose, book,reserved),
        agenda(selected, byDay.get(iso(selected)) || []));
      restoreTimes(body);
    }
    draw();CalendarActions.display();
    MicrosoftCalendar.refreshWindow(main,shown,iso(a),iso(b),reopen,message=>main.append(element("p","calendar-issue",message))).catch(showError);
    if (issues.length) main.append(element("p", "calendar-issue", issues.join(" ")));
  }
  async function openDay(value) {
    if(mode!=="main" || AppLock.locked)return;
    const date=new Date(value+"T12:00");
    if(!/^\d{4}-\d{2}-\d{2}$/.test(value) || !Number.isFinite(+date) || iso(date)!==value)
      throw Error(tr("Ungültiges Datum."));
    if(document.querySelector("dialog[open]")){
      notify(tr("Bitte zuerst den offenen Dialog schließen."));
      return;
    }
    cursor=date;threeDayStart=null;viewMode="Tag";
    MiniCalendar.focusDay(cursor);
    await navigate("events");
  }
  window.sioniCalendarDay=message=>openDay(message?.date).catch(showError);
  return {
    openDay,
    render,
    palette,
    dayItems,
    occurrences,
    expandForPlanning: (records,from,to)=>runWorker({records,from,to,planning:true}),
    project: (records,spec)=>runWorker({records,spec,zone:Intl.DateTimeFormat().resolvedOptions().timeZone}),
    iso,
    selectedToday: () => iso(new Date()),
    selectedDate: () => iso(cursor),
  };
})();
