"use strict";
// Keep the appointment's actual start/end unchanged. The two surrounding windows
// are calculated from each occurrence, so resizing and moving never desync them.
const TimeBuffers=(()=>{
  const minute=60000, keys=["travel_before","preparation","travel_after","followup_minutes"];
  const minutes=clock=>Number(clock.slice(0,2))*60+Number(clock.slice(3,5));
  const shift=(day,n)=>new Date(day.getFullYear(),day.getMonth(),day.getDate()+n);
  const local=(day,m)=>new Date(day.getFullYear(),day.getMonth(),day.getDate(),0,m);
  const el=(name,cls,text)=>{const node=document.createElement(name);if(cls)node.className=cls;if(text)node.textContent=text;return node;};
  function windows(day) {
    const h=CalendarActions.hours(day);
    if(!h.active)return [];
    const spans=[[minutes(h.start),minutes(h.end)]];
    if(h.start2 && h.end2 && h.start2>=h.end && h.end2>h.start2)spans.push([minutes(h.start2),minutes(h.end2)]);
    return spans;
  }
  function bounds(row) {
    if(row.allDay || row.shared || row.busy===false)return [row.begin,row.end];
    return [row.begin-((row.travel_before||0)+(row.preparation||0))*minute,row.end+((row.travel_after||0)+(row.followup_minutes||0))*minute];
  }
  async function intervals(first,after,exclude) {
    const rows=await Planner.occurrences(Planner.iso(shift(first,-3)),Planner.iso(shift(after,4)),true);
    if(rows.issues.length)throw Error(rows.issues.join(" "));
    const hidden=new Set(CalendarBooks.all().filter(b=>b.share&&!b.visible).map(b=>b.key));
    const extra=await Planning133.range(first,after);
    return rows.items.concat(extra).filter(r=>r.busy!==false && (!r.shared ? !exclude || r.id!==exclude :
        !hidden.has(CalendarBooks.keyFor(r)))).map(bounds).filter(([a,b])=>b>a).sort((a,b)=>a[0]-b[0]);
  }
  // Work in elapsed time for durations and in local clock time for the grid.
  function findSlots(busy,{from,until,minutes:duration,limit=5,before=0,after=0}) {
    const result=[],step=CalendarActions.prefs().step;
    let index=0, available=+from;
    for(let d=shift(from,0);d<until;d=shift(d,1)) {
      for(const [lo,hi] of windows(d)) {
        const last=Math.min(+local(d,hi),+until);
        for(let m=Math.ceil((lo+before)/step)*step;m<hi;m+=step) {
          const start=local(d,m);
          if(start.getHours()*60+start.getMinutes()!==m)continue;
          const a=+start-before*minute,b=+start+(duration+after)*minute;
          if(b>last)break;
          if(a<available || a<+local(d,lo))continue;
          while(index<busy.length && busy[index][1]<=a)index++;
          if(index<busy.length && busy[index][0]<b)continue;
          result.push(start);available=b;
          if(result.length>=limit)return result;
        }
      }
    }
    return result;
  }
  function nextToday(busy,start,end,before,after) {
    if(!(end>start))return "";
    const from=new Date(Math.max(start,Date.now())),until=shift(new Date(start),1);
    if(from>=until)return "";
    const [option]=findSlots(busy,{from,until,minutes:(end-start)/minute,limit:1,before,after});
    return option?new Intl.DateTimeFormat(I18n.locale,{hour:"2-digit",minute:"2-digit"}).format(option):"";
  }
  async function suggest(options) {
    const from=new Date(options.from);
    const until=new Date(Math.min(+options.until,+shift(from,90)));
    if(!(until>from) || !(options.minutes>0) || options.minutes>1440)return [];
    return findSlots(await intervals(from,until,options.exclude),{...options,from,until});
  }
  function editor(body,item,span,start,end,all) {
    const book=body.querySelector("#i-book"),show=body.querySelector("#i-show_as");
    const detail=el("details","buffer-fields"),head=el("summary"),fields=el("div","buffer-inputs"),
      notice=el("section","buffer-notice");
    notice.hidden=true;notice.setAttribute("aria-live","polite");
    detail.append(head,fields,el("small","dialog-detail",tr("Nur in deinem Kalender. Die Uhrzeiten der Einladung bleiben gleich.")));
    const depart=el("input"),alarm=el("label","check");depart.type="checkbox";
    depart.checked=!!(item.travel_before||item.preparation)&&item.second_minutes===(item.travel_before||0)+(item.preparation||0);
    depart.defaultChecked=depart.checked;alarm.append(depart,"Ans Losfahren erinnern · ersetzt die zweite Erinnerung");detail.append(alarm);
    span.after(notice,detail);
    const labels=[tr("Hinfahrt"),tr("Vorbereitung"),tr("Rückfahrt"),tr("Nachbereitung")];
    const controls=keys.map((key,i)=>{
      const label=el("label","field",labels[i]+" · "+tr("Minuten"));
      const input=el("input");input.id="time-"+key;input.type="number";input.min="0";input.max="1440";
      input.step="1";input.placeholder="0";input.value=item[key]||"";
      input.addEventListener("invalid",()=>{detail.open=true;});
      label.append(input);fields.append(label);return input;
    });
    let generation=0,timer;
    const value=i=>Math.max(0,Math.min(1440,Number(controls[i].value)||0));
    const localStamp=date=>Planner.iso(date)+"T"+[date.getHours(),date.getMinutes()].map(x=>String(x).padStart(2,"0")).join(":");
    const active=()=>!all.checked && (book?!book.value.startsWith("dav:"):!item.dav_source) && !item.shared;
    function update() {
      generation++;clearTimeout(timer);
      notice.hidden=true;notice.replaceChildren();
      detail.hidden=!active();
      for(const input of controls)input.disabled=detail.hidden;
      const before=detail.hidden?0:value(0)+value(1), after=detail.hidden?0:value(2)+value(3);
      head.textContent=tr("Fahrzeit und Vorbereitung")+(before+after?" · "+EventEditor.spanText(before+after):"");
      if(all.checked || ["free","workingElsewhere"].includes(show?.value))return;
      const from=new Date(start.value),until=new Date(end.value),duration=(until-from)/minute;
      if(!Number.isFinite(duration)||duration<=0||duration>1440)return;
      const serial=generation;
      const valid=()=>serial===generation && body.isConnected && !AppLock.locked;
      timer=setTimeout(async()=>{
        if(!valid())return;
        try{
          const next=shift(from,8),busy=await intervals(from,next,item.id);
          if(!valid() || !busy.some(([a,b])=>a<+until+after*minute && b>+from-before*minute))return;
          const slots=findSlots(busy,{from:new Date(Math.max(+from,Date.now())),until:next,minutes:duration,limit:3,before,after});
          notice.append(el("small","",slots.length?tr("Überschneidung · Andere Startzeit übernehmen"):tr("Überschneidung · Keine passende Arbeitszeit in den nächsten sieben Tagen.")));
          const options=el("div","toolrow");
          const fmt=new Intl.DateTimeFormat(I18n.locale,{weekday:"short",day:"2-digit",month:"2-digit",hour:"2-digit",minute:"2-digit"});
          for(const date of slots){
            const use=button(fmt.format(date),"",()=>{
              if(!valid())return;
              start.value=localStamp(date);start.dispatchEvent(new Event("input",{bubbles:true}));
              start.dispatchEvent(new Event("change",{bubbles:true}));
              end.value=localStamp(new Date(+date+duration*minute));end.dispatchEvent(new Event("input",{bubbles:true}));
              end.dispatchEvent(new Event("change",{bubbles:true}));
            },"buffer-suggestion");
            use.dataset.start=localStamp(date);options.append(use);
          }
          if(slots.length)notice.append(options);
          notice.hidden=false;
        }catch(e){if(valid()){notice.textContent=tr("Terminprüfung nicht möglich.")+" "+e.message;notice.hidden=false;}}
      },180);
    }
    for(const c of [start,end,all,book,show,...controls])if(c){
      c.addEventListener("change",update);c.addEventListener("input",update);
    }
    update();
    return data=>{
      if(!active() || data.dav_source){
        if(!data.dav_source && all.checked)for(const k of keys)data[k]=0;
        else for(const k of keys)delete data[k];
        return;
      }
      keys.forEach((key,i)=>data[key]=value(i));
      if(depart.checked){
        const minutes=data.travel_before+data.preparation;
        if(!minutes)throw Error("Bitte Hinfahrt oder Vorbereitung eintragen.");
        data.second_minutes=minutes===data.reminder_minutes?-1:minutes;
      }else if(depart.defaultChecked)data.second_minutes=-1;
    };
  }
  function split(row,d,dayname,active) {
    const side=el("section","work-split"),open=el("button","work-second-toggle"),fields=el("section","work-second-fields");
    open.type="button";open.setAttribute("aria-label",dayname+" · "+tr("Zweiter Zeitraum"));
    open.title=open.getAttribute("aria-label");
    const second=["start2","end2"].map((key,i)=>{
      const input=el("input");input.type="time";
      input.setAttribute("aria-label",dayname+" · "+tr("Zweiter Zeitraum")+" · "+(i?tr("Ende"):tr("Beginn")));
      input.value=d[key]||["13:00","17:00"][i];fields.append(input);return input;
    });
    let enabled=!!(d.start2&&d.end2);
    function display(){
      open.disabled=!active.checked;open.textContent=enabled?"−":"+";
      open.setAttribute("aria-expanded",String(enabled));
      if(enabled)row.append(fields);else fields.remove();
      for(const t of second){t.disabled=!enabled||!active.checked;t.required=!t.disabled;}
    }
    open.onclick=()=>{enabled=!enabled;display();if(enabled)second[0].focus();};
    active.addEventListener("change",display);
    row.classList.add("has-work-split");
    side.append(open);row.append(side);display();
    return ()=>enabled&&active.checked?{start2:second[0].value,end2:second[1].value}:{};
  }
  function paint(col,day,rows) {
    const hi=+shift(day,1),lo=+day;
    function block(a,b,cls,title) {
      if(b<=lo||a>=hi||b<=a)return;
      const at=t=>new Date(t).getHours()*60+new Date(t).getMinutes();
      const from=a<=lo?0:at(a),to=b>=hi?1440:at(b);
      if(to<=from)return;
      const box=el("span","reserved-time "+cls,title);
      box.style.top=from/14.4+"%";box.style.height=(to-from)/14.4+"%";
      col.append(box);
    }
    for(const r of Planning133.blocks([day]))block(r.begin,r.end,"prep block133",r.title);
    for(const r of rows){
      if(r.shared || r.busy===false || r.allDay)continue;
      const [a,b]=bounds(r),cut=r.begin-(r.preparation||0)*minute;
      block(a,cut,"travel",tr("Hinfahrt"));
      block(cut,r.begin,"prep",tr("Vorbereitung"));
      const back=r.end+(r.travel_after||0)*minute;
      block(r.end,back,"travel",tr("Rückfahrt"));
      block(back,b,"prep",tr("Nachbereitung"));
    }
  }
  function outside(col,day,horizontal=false) {
    const ranges=windows(day);
    if(ranges.length!==2)return;
    const band=el("span","work-second-band");
    const [a,b]=[ranges[0][1],ranges[1][0]];
    band.style[horizontal?"left":"top"]=a/14.4+"%";band.style[horizontal?"width":"height"]=(b-a)/14.4+"%";
    band.setAttribute("aria-hidden","true");col.append(band);
  }
  return {windows,bounds,suggest,nextToday,editor,split,paint,outside};
})();
