"use strict";
const EventEditor = (() => {
  const halfHour = 30 * 60000, day = 86400000;
  const levels = I18n.table(() => ([
    {value:1,label:I18n.translate("Sehr wichtig"),style:"urgent"},
    {value:3,label:I18n.translate("Wichtig"),style:"important"},
    {value:5,label:I18n.translate("Normal"),style:"normal"},
    {value:9,label:I18n.translate("Niedrig"),style:"low"},
  ]));
  function level(value) {
    const n = Number(value);
    return n >= 1 && n <= 2 ? levels[0] : n >= 3 && n <= 4 ? levels[1] :
      n >= 6 && n <= 9 ? levels[3] : levels[2];
  }
  function marker(value, withText = false) {
    const priority = level(value);
    if (priority.style === "normal") return null;
    const mark = document.createElement("span");
    mark.className = "event-priority " + priority.style;
    mark.title = I18n.translate("Priorität: ") + priority.label;
    mark.setAttribute("role","img");
    mark.setAttribute("aria-label",mark.title);
    mark.innerHTML = icon("flag");
    if (withText) mark.append(document.createTextNode(priority.label));
    return mark;
  }
  const isColor = value => /^#[0-9a-f]{6}$/i.test(value);
  function categories(current = "") {
    // Renaming or deleting a label in preferences must not discard a saved assignment on edit.
    return [...new Set([...cats(),current])].filter(name => typeof name === "string" && name.trim())
      .map(name => ({name,color:categoryColor(name)}));
  }
  const available=I18n.table(()=>[
    ["free",tr("Frei")],["busy",tr("Beschäftigt")],["tentative",tr("Vorläufig")],
    ["oof",tr("Abwesend")],["workingElsewhere",tr("Arbeit an anderem Ort")]
  ]);
  function availability(item) {
    if(item.invitation_declined)return "free";
    if(available.some(([key])=>key===item.show_as))return item.show_as;
    const raw=String(item.ical_raw||"").replace(/\r?\n[ \t]/g,"");
    const status=raw.match(/^X-MICROSOFT-CDO-BUSYSTATUS(?:;[^:\n]+)?:(\w+)/mi)?.[1]?.toUpperCase();
    if(status==="WORKINGELSEWHERE")return "workingElsewhere";
    if(status==="FREE"||/^TRANSP(?:;[^:\n]+)?:TRANSPARENT\b/mi.test(raw))return "free";
    if(status==="OOF")return "oof";
    if(status==="TENTATIVE"||/^STATUS(?:;[^:\n]+)?:TENTATIVE\b/mi.test(raw))return "tentative";
    return "busy";
  }
  function inPerson(item) {
    return item.in_person==null ? /^X-SIONI-IN-PERSON(?:;[^:\n]+)?:TRUE\b/mi.test(item.ical_raw||"") : !!item.in_person;
  }
  function isPrivate(item) {
    return item.calendar_private==null ? /^CLASS(?:;[^:\n]+)?:(?:PRIVATE|CONFIDENTIAL)\b/mi.test(String(item.ical_raw||"").replace(/\r?\n[ \t]/g,"")) : !!item.calendar_private;
  }
  function meetingType(item) {
    const value=item.meeting_type||String(item.ical_raw||"").match(/^X-SIONI-MEETING-TYPE(?:;[^:\n]+)?:(online|onsite|hybrid)\b/im)?.[1]?.toLowerCase();
    return ["online","onsite","hybrid"].includes(value)?value:"";
  }
  function meetingLabel(item) {
    if(item.inPerson??inPerson(item))return tr("Teilnahme vor Ort erforderlich");
    switch(item.meetingType||meetingType(item)){
      case "onsite":return tr("Vor Ort");
      case "online":return tr("Onlinebesprechung");
      case "hybrid":return tr("Teilnahme vor Ort oder online");
      default:return "";
    }
  }
  function changedPresentation(body,item){
    const type=body.querySelector("#i-meeting_type"),privacy=body.querySelector("#i-calendar_private");
    return (!!body.querySelector("#privacy133") && body.querySelector("#privacy133").value!==(item.privacy133||"")) || (type && type.value!==meetingType(item)) || (privacy && privacy.checked!==isPrivate(item));
  }
  function statusText(row) {
    return [available.find(([k])=>k===row.showAs)?.[1],row.declined&&tr("Abgelehnt"),meetingLabel(row)].filter(Boolean).join(" · ");
  }
  function bindAvailability(body,item) {
    const fields=document.createElement("div");
    fields.className="fields2 event-availability";
    const label=document.createElement("label"),status=document.createElement("select");
    label.className="field";status.id="i-show_as";
    for(const [key,name] of available)status.add(new Option(name,key));
    status.value=availability(item);
    const check=document.createElement("label"),presence=document.createElement("input");
    presence.type="checkbox";presence.id="i-in_person";presence.checked=inPerson(item);
    label.append(tr("Anzeigen als"),status);
    check.className="check";check.append(presence,tr("Teilnahme vor Ort erforderlich"));
    const type=elField("Terminart","select","i-meeting_type");
    for(const [code,txt] of [["","Nicht festgelegt"],["onsite","Vor Ort"],["online","Online"],["hybrid","Hybrid"]])
      type.control.add(new Option(tr(txt),code));
    type.control.value=meetingType(item);
    const privacy=document.createElement("label"),flag=document.createElement("input"),lock=document.createElement("span");
    flag.type="checkbox";flag.id="i-calendar_private";flag.checked=isPrivate(item);
    privacy.className="check";lock.innerHTML=icon("lock");
    privacy.append(flag,lock,tr("Privat"));
    const hint=document.createElement("small");
    hint.className="dialog-detail";hint.id="private-calendar-note";
    hint.textContent=tr("Bei einer Sioni-Freigabe sehen andere nur „Gebucht“. Eingeladene Personen erhalten die Termindetails.");
    flag.setAttribute("aria-describedby",hint.id);
    flag.onchange=()=>hint.hidden=!flag.checked;flag.onchange();
    const update=()=>{
      const remote=["online","hybrid"].includes(type.control.value);
      if(remote)presence.checked=false;
      check.hidden=remote;
    };
    type.control.addEventListener("change",()=>{
      presence.checked=type.control.value==="onsite"; update();
      presence.dispatchEvent(new Event("change",{bubbles:true}));
    });
    update();
    fields.append(label,type.label,privacy,check,hint);
    if(!item.dav_source){
      const secret=elField("Vertraulichkeit","select","privacy133");
      secret.control.add(new Option(tr("Standard"),""));
      secret.control.add(new Option(tr("Vertraulich"),"confidential"));
      secret.control.value=item.privacy133||"";
      const book=body.querySelector("#i-book");
      function localOnly(){secret.label.hidden=!!book?.value?.startsWith("dav:");}
      book?.addEventListener("change",localOnly);localOnly();
      secret.control.onchange=()=>{if(secret.control.value){flag.checked=true;flag.dispatchEvent(new Event("change"));}};
      flag.addEventListener("change",()=>{if(!flag.checked)secret.control.value="";});
      fields.append(secret.label);
    }
    function elField(title,kind,id){
      const label=document.createElement("label"),control=document.createElement(kind);
      label.className="field";control.id=id;label.append(tr(title),control);return {label,control};
    }
    body.querySelector("#i-location").closest("label").before(fields);
    if(item.invitation_declined)status.disabled=true;
  }
  function ruleColor(row) {
    const normalize=value=>String(value||"").normalize("NFC").toLowerCase();
    const rules=state.prefs?.planner_grid?.rules;
    if(!Array.isArray(rules))return "";
    for(const rule of rules) {
      if(!rule?.match || !isColor(rule.color))continue;
      if(rule.field==="meetingType" && row.meetingType && row.meetingType===rule.match)return rule.color;
      if(rule.field==="priority") {
        if(level(row.priority).style===rule.match)return rule.color;
      } else if(["title","location","participants"].includes(rule.field) &&
         normalize(row[rule.field]).includes(normalize(rule.match)))return rule.color;
    }
    return "";
  }
  function eventColor(row) {
    if (!row.shared) {
      const match=ruleColor(row);
      if(match)return match;
      if (row.category) return categoryColor(row.category);
      if (isColor(row.color) && row.color !== "#3985ff") return row.color;
    }
    return isColor(row.calendarColor) ? row.calendarColor : "#3985ff";
  }
  function bindCategory(body, item) {
    const color = body.querySelector("#i-color");
    if (!color) return;
    const field = document.createElement("label");
    field.className = "field";
    const select = document.createElement("select");
    select.id = "i-category";
    select.add(new Option(I18n.translate("Keine Kategorie"),""));
    for (const {name} of categories(item.category)) {
      const label = cats() === marks && marks.includes(name) ? I18n.translate(name) : name;
      select.add(new Option(label,name));
    }
    select.value = item.category || "";
    const hint = document.createElement("small");
    hint.id = "event-category-hint";
    hint.className = "dialog-detail";
    hint.textContent = I18n.translate("Die Kategorie bestimmt die Farbe. Ohne Kategorie gilt wieder die Terminfarbe.");
    select.setAttribute("aria-label",I18n.translate("Kategorie"));
    field.append(I18n.translate("Kategorie"),select,hint);
    color.closest(".fields2").after(field);
    function refresh() {
      // The form still holds (and saves) the previous colour, including imported custom values.
      color.disabled = !!select.value;
      hint.hidden = !select.value;
      if (select.value) select.setAttribute("aria-describedby",hint.id);
      else select.removeAttribute("aria-describedby");
      select.style.borderInlineStart = select.value ? "6px solid " + categoryColor(select.value) : "";
    }
    select.addEventListener("change",refresh);
    refresh();
    return select;
  }
  function localMinute(stamp) {
    if (!Number.isFinite(stamp)) return "";
    const d = new Date(stamp);
    return new Date(stamp - d.getTimezoneOffset()*60000).toISOString().slice(0,16);
  }
  function localValue(value) {
    if (!value) return "";
    if (value.length === 10) return value + "T09:00";
    return value.endsWith("Z") ? localMinute(Date.parse(value)) : value.slice(0,16);
  }
  function civilDay(value, offset) {
    return new Date(Date.parse(value.slice(0,10) + "T00:00:00Z") + offset*day).toISOString().slice(0,10);
  }
  // A local clock reading can occur twice. Keep the exact saved occurrence when possible.
  function utcFromInput(value, previous, earliest = -Infinity) {
    if (!value) return NaN;
    if (Number.isFinite(previous) && previous >= earliest && localMinute(previous) === value) return previous;
    const first = new Date(value), tomorrow = new Date(first);
    tomorrow.setDate(tomorrow.getDate()+1);
    const shift = (tomorrow.getTimezoneOffset()-first.getTimezoneOffset())*60000;
    if (shift > 0) {
      const second = +first + shift;
      if (localMinute(second) === value && second >= earliest &&
          (+first < earliest || (Number.isFinite(previous) &&
          new Date(previous).getTimezoneOffset() === new Date(second).getTimezoneOffset()))) return second;
    }
    return +first;
  }
  function utcOffset(stamp) {
    const minutes = -new Date(stamp).getTimezoneOffset(), absolute = Math.abs(minutes);
    return "UTC" + (minutes < 0 ? "−" : "+") + String(Math.floor(absolute/60)).padStart(2,"0") +
      ":" + String(absolute%60).padStart(2,"0");
  }
  function spanText(minutes,whole=false) {
    const unit=(n,u)=>new Intl.NumberFormat(I18n.locale,{style:"unit",unit:u,unitDisplay:"short"}).format(n);
    if(whole)return unit(Math.round(minutes/1440)+1,"day");
    const h=Math.floor(minutes/60), m=minutes%60;
    return [h?unit(h,"hour"):"",m||!h?unit(m,"minute"):""].filter(Boolean).join(" ");
  }
  async function bind(body, item) {
    const start = body.querySelector("#i-start"), end = body.querySelector("#i-end");
    const all = body.querySelector("#i-all_day");
    const category = bindCategory(body,item);
    bindAvailability(body,item);
    let impliedEnd = "";
    if (!item.end && item.ical_raw && /(?:^|\n)DURATION[;:]/i.test(item.ical_raw)) {
      const {default:ICAL} = await import("./ical.min.js");
      const comp = ICAL.Component.fromString(item.ical_raw);
      const span = comp.getFirstPropertyValue("duration");
      if (span && item.start) {
        const value = item.start.length === 16 ? item.start + ":00" : item.start;
        const finish = ICAL.Time.fromString(value);
        finish.addDuration(span);
        impliedEnd = finish.toString();
      }
    }
    const storedEnd = item.end || impliedEnd;
    const sourceUtc = item.start?.endsWith("Z") && (!storedEnd || storedEnd.endsWith("Z"));
    let startInstant = Date.parse(item.start), endInstant = Date.parse(storedEnd);
    let duration = halfHour, wholeDays = 0, timedClocks;
    const zoneNote = document.createElement("small");
    zoneNote.className = "dialog-detail"; zoneNote.hidden = true;
    zoneNote.id = "event-zone-note";
    const span=document.createElement("output");
    span.id="event-duration";span.className="dialog-detail";
    span.setAttribute("for","i-start i-end i-all_day");
    start.closest(".fields2").after(span,zoneNote);
    TaskBlocks.eventEditor(body,item);
    for (const control of [start,end]) control.setAttribute("aria-describedby",span.id+" "+zoneNote.id);
    function timedUtc() { return sourceUtc && !all.checked; }
    function beginTime() {
      if (!timedUtc()) return start.valueAsNumber;
      startInstant = utcFromInput(start.value,startInstant);
      return startInstant;
    }
    function finishTime() {
      if (!timedUtc()) return end.valueAsNumber;
      endInstant = utcFromInput(end.value,endInstant,startInstant);
      return endInstant;
    }
    function showOffsets() {
      const delta=timedUtc()?endInstant-startInstant:end.valueAsNumber-start.valueAsNumber;
      span.hidden=!(delta>=0 && start.value && end.value);
      span.textContent=span.hidden?"":I18n.translate("Dauer")+" · "+spanText(Math.round(delta/60000),all.checked);
      const different = timedUtc() && Number.isFinite(startInstant) && Number.isFinite(endInstant) &&
        utcOffset(startInstant) !== utcOffset(endInstant);
      zoneNote.hidden = !different;
      if (different) zoneNote.textContent = I18n.translate("Beginn ") + utcOffset(startInstant) + I18n.translate(" · Ende ") + utcOffset(endInstant);
    }
    function configure() {
      start.type = end.type = all.checked ? "date" : "datetime-local";
      end.required = true;
      end.min = "";
      end.setCustomValidity("");
    }
    function minimum() {
      // During a clock change, a later instant may have an earlier local clock reading.
      end.min = timedUtc() ? "" : start.value;
    }
    function moveEnd() {
      minimum();
      const begin = beginTime();
      if (!Number.isFinite(begin)) { showOffsets(); return; }
      const finish = begin + (all.checked ? wholeDays*day : duration);
      if (timedUtc()) {
        endInstant = finish;
        end.value = localMinute(finish);
      } else end.valueAsNumber = finish;
      end.setCustomValidity("");
      showOffsets();
    }
    function keepDuration() {
      const begin = beginTime(), finish = finishTime(), delta = finish - begin;
      const valid = Number.isFinite(delta) && delta >= 0;
      end.setCustomValidity(delta < 0 ? I18n.translate("Das Ende liegt vor dem Beginn.") : "");
      if (valid) {
        if (all.checked) wholeDays = Math.round(delta/day);
        else duration = delta;
      }
      showOffsets();
      return valid;
    }
    function acceptEnd() {
      if (!keepDuration() && start.value) moveEnd();
    }
    configure();
    const first = localValue(item.start || Planner.selectedDate());
    // An existing start-only timed event has zero duration. The half-hour suggestion is for new entries.
    const startOnly = !!item.id && !storedEnd;
    const last = localValue(storedEnd || (startOnly ? item.start : ""));
    if (all.checked) {
      start.value = first.slice(0,10);
      const exclusive = last.slice(0,10);
      end.value = exclusive > start.value ? civilDay(exclusive,-1) : start.value;
    } else {
      start.value = first;
      end.value = last;
    }
    if(!item.id && (!storedEnd||item.click133) && !all.checked){
      const privacy=body.querySelector("#i-calendar_private");
      let custom=false;
      const suggest=()=>{
        if(custom||all.checked)return;
        const minutes=state.prefs?.planner_grid?.plan133?.[privacy?.checked?"private":"business"];
        if(minutes){
          const cut=!privacy?.checked&&state.prefs.planner_grid.plan133.shorten25&&minutes>5?(minutes<60?5:10):0;
          duration=(minutes-cut)*60000;moveEnd();
        }
      };
      suggest();privacy?.addEventListener("change",suggest);
      end.addEventListener("input",()=>custom=true);
    }
    minimum();
    acceptEnd();
    const original = {start:start.value,end:end.value,all:all.checked};
    start.addEventListener("input",moveEnd);
    start.addEventListener("change",() => {
      moveEnd();
      if (timedUtc() && start.value && Number.isFinite(startInstant)) start.value = localMinute(startInstant);
    });
    end.addEventListener("input",keepDuration);
    // Chromium fires change for every digit. Never replace a partial end time.
    end.addEventListener("change",keepDuration);
    end.addEventListener("blur",() => {
      keepDuration();
      if (timedUtc() && end.value && end.validity.valid && Number.isFinite(endInstant)) end.value = localMinute(endInstant);
    });
    all.addEventListener("change",() => {
      const a = start.value, b = end.value;
      configure();
      if (all.checked) {
        start.value = a.slice(0,10);
        const lastDay = b.slice(0,10);
        const midnight = lastDay > start.value && b.endsWith("T00:00");
        timedClocks = {start:a.slice(10),end:b.slice(10),midnight};
        end.value = midnight ? civilDay(lastDay,-1) : lastDay || start.value;
      } else if (a) {
        start.value = a + (timedClocks?.start || "T09:00");
        const lastDay = b || a;
        const finish = timedClocks?.midnight ? civilDay(lastDay,1) : lastDay;
        end.value = finish + (timedClocks?.end || "T09:30");
        // A shortened all-day range can put the previous end clock before its new start.
        if (!keepDuration()) duration = halfHour;
      }
      minimum();
      acceptEnd();
    });
    const collectBuffers=TimeBuffers.editor(body,item,span,start,end,all);
    return data => {
      if (!keepDuration()) throw Error(tr("Bitte Beginn und Ende prüfen."));
      collectBuffers(data);
      if (category) data.category = category.value;
      // Preserve imported CLASS:CONFIDENTIAL and don't override a newer server
      // privacy value unless the user explicitly changes the switch.
      const secret=body.querySelector("#privacy133");
      if(secret&&!data.dav_source)data.privacy133=secret.value;
      if(data.privacy133)data.calendar_private=true;
      else if(data.calendar_private===isPrivate(item) && (item.calendar_private==null || item.dav_source))delete data.calendar_private;
      if(data.meeting_type==="")data.meeting_type=meetingType(item)||item.meeting_type==="unspecified"?"unspecified":"";
      const selected = Number(data.priority);
      data.priority = selected === level(item.priority).value ? Number(item.priority || 0) : selected;
      data.start = start.value;
      data.end = end.value;
      if (all.checked) data.end = civilDay(end.value,1);
      else for (const key of ["start","end"]) {
        const raw = item[key];
        const instant = key === "start" ? startInstant : endInstant;
        if (timedUtc()) {
          data[key] = raw && instant === Date.parse(raw) ? raw : new Date(instant).toISOString().replace(/\.000Z$/,"Z");
        } else if (!item.all_day && raw && data[key] === localValue(raw)) data[key] = raw;
        else if ((raw || (key === "end" ? impliedEnd || item.start : ""))?.endsWith("Z"))
          data[key] = new Date(data[key]).toISOString().replace(/\.000Z$/,"Z");
      }
      const sameRange = original.start === start.value && original.end === end.value;
      const sameInstant = timedUtc() ? startInstant === endInstant : start.value === end.value;
      if (original.all === all.checked && ((impliedEnd && sameRange) || (startOnly && sameInstant))) data.end = "";
    };
  }
  return {levels,level,marker,bind,spanText,categories,eventColor,availability,inPerson,isPrivate,meetingType,meetingLabel,changedPresentation,statusText};
})();
