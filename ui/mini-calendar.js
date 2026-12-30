"use strict";
const MiniCalendar = (() => {
  let anchor, lastSelection = "", mobileOpen = false;
  const tr = (s, args) => I18n.translate(s, args);
  const node = (tag, cls, text) => {
    const e = document.createElement(tag);
    e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  };
  const first = (d, months = 0) => new Date(d.getFullYear(), d.getMonth() + months, 1);
  const add = (d, days) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + days);
  const start27=()=>state.prefs.week_start27??1;
  const first27=d=>add(d,-((d.getDay()+7-start27())%7));
  const monday = d => add(d, -((d.getDay() + 6) % 7));
  const count = () => Number(state.prefs.calendar_mini_months ?? 2);
  const monthName = d => d.toLocaleDateString(I18n.locale, {month:"long",year:"numeric"});
  const fullName = d => d.toLocaleDateString(I18n.locale, {weekday:"long",day:"numeric",month:"long",year:"numeric"});
  function week(d) {
    const thursday = add(monday(d), 3);
    return Math.floor((Date.UTC(thursday.getFullYear(), thursday.getMonth(), thursday.getDate()) - Date.UTC(thursday.getFullYear(),0,1)) / 604800000) + 1;
  }
  function mount(side, toggle, api) {
    const pane = node("div","mini-months");
    side.append(pane);
    const size = count(), weeks = state.prefs.calendar_mini_weeks === true;
    let selected = api.selected, run = 0, focusDate;
    const visible = new Map(api.sources.filter(s=>s.visible).map(s=>[s.key,s]));
    toggle.setAttribute("aria-controls",side.id);
    toggle.setAttribute("aria-expanded",String(mobileOpen));
    side.classList.toggle("mobile-open", mobileOpen);
    toggle.onclick = () => {
      mobileOpen = !mobileOpen;
      side.classList.toggle("mobile-open",mobileOpen);
      toggle.setAttribute("aria-expanded",String(mobileOpen));
    };
    function align(date) {
      if (!anchor || (Planner.iso(date)!==lastSelection && (date<anchor || date>=first(anchor,size||1)))) anchor=first(date);
      lastSelection=Planner.iso(date);
    }
    align(selected);
    function focusKey(key) {
      const matches=[...pane.querySelectorAll('.mini-date[data-date="'+key+'"]')];
      const b=matches.find(x=>!x.classList.contains("outside")) || matches[0];
      if(b){pane.querySelectorAll('.mini-date[tabindex="0"]').forEach(x=>x.tabIndex=-1); b.tabIndex=0; b.focus({preventScroll:true});}
    }
    function moveMonth(amount) {anchor=first(anchor,amount);focusDate=undefined;paint();}
    function revealDate(date) {
      const key=Planner.iso(date);
      if (date<anchor || date>=first(anchor,size)){anchor=first(date); focusDate=key; paint();}
      focusKey(key);
    }
    function changeFocus(e,date) {
      const offsets={ArrowLeft:-1,ArrowRight:1,ArrowUp:-7,ArrowDown:7,Home:-((date.getDay()+7-start27())%7),End:6-((date.getDay()+7-start27())%7)};
      let next;
      if (e.key in offsets) next=add(date,offsets[e.key]);
      else if(e.key==="PageUp" || e.key==="PageDown"){
        const month=first(date,e.key==="PageUp"?-1:1);next=add(month,Math.min(date.getDate(),add(first(month,1),-1).getDate())-1);
      } else return;
      e.preventDefault();revealDate(next);
    }
    async function markers(start,end,serial) {
      if(!visible.size)return;
      const collection=await Planner.occurrences(Planner.iso(start),Planner.iso(end),[...visible.values()].some(s=>s.share));
      if(run!==serial || !pane.isConnected)return;
      const colors=new Map();
      for(const item of collection.items){
        const book=visible.get(CalendarBooks.keyFor(item)); if(!book)continue;
        let date=new Date(Math.max(item.begin,+start));date=new Date(date.getFullYear(),date.getMonth(),date.getDate());
        const until=Math.min(Math.max(item.end,item.begin+1),+end);
        for(; +date<until; date=add(date,1)){
          const key=Planner.iso(date);
          if(!colors.has(key))colors.set(key,new Set());
          colors.get(key).add(book.color);
        }
      }
      for(const b of pane.querySelectorAll(".mini-date")){
        const dots=colors.get(b.dataset.date);
        if(!dots)continue;
        b.setAttribute("aria-label",tr("{date} · mit Terminen",{date:b.title}));
        const mark=node("span","mini-marks");mark.setAttribute("aria-hidden","true");
        for(const color of [...dots].slice(0,3)){const dot=node("i","");dot.style.backgroundColor=color;mark.append(dot);}
        b.append(mark);
      }
    }
    function paint(){
      const serial=++run;pane.replaceChildren();
      if(!size)return;
      const today=Planner.iso(new Date()), picked=Planner.iso(selected);
      const start=first27(anchor), end=add(first27(add(first(anchor,size),-1)),7);
      const focus=focusDate || (selected>=anchor && selected<first(anchor,size)?picked:Planner.iso(anchor));
      for(let i=0;i<size;i++){
        const month=first(anchor,i), heading=node("div","mini-heading");
        if(i===0)heading.append(ib(tr("Vorheriger Monat"),"chevron_left",()=>{moveMonth(-1);pane.querySelector(".mini-heading button")?.focus();}));
        heading.append(node("h3","",monthName(month)));
        if(i===0)heading.append(ib(tr("Nächster Monat"),"chevron_right",()=>{moveMonth(1);pane.querySelector(".mini-heading button:last-child")?.focus();}));
        const grid=node("div","mini-grid");grid.classList.toggle("with-weeks",weeks);
        grid.setAttribute("role","group");grid.setAttribute("aria-label",monthName(month));
        if(weeks)grid.append(node("span","mini-wd",tr("KW").trim()));
        for(let wd=0;wd<7;wd++){
          const d=new Date(2024,0,start27()+wd);const dayshort=d.toLocaleDateString(I18n.locale,{weekday:"short"}).replace(/\.$/,"");
          const h=node("span","mini-wd",dayshort);h.title=d.toLocaleDateString(I18n.locale,{weekday:"long"});grid.append(h);
        }
        const limit=add(first27(add(first(month,1),-1)),7);
        for(let date=first27(month);date<limit;date=add(date,1)){
          if(weeks && date.getDay()===start27())grid.append(node("span","mini-week",I18n.number(week(add(date,(8-date.getDay())%7)))));
          const key=Planner.iso(date), outside=date.getMonth()!==month.getMonth();
          const b=button(fullName(date),"",async()=>{
            focusDate=key;selected=date;lastSelection=key;
            if(date<anchor || date>=first(anchor,size))anchor=first(date);
            if(matchMedia("(max-width: 880px)").matches){mobileOpen=false;}
            await api.pick(date);
            const live=document.querySelector('.mini-date:not(.outside)[data-date="'+key+'"]');
            if(!matchMedia("(max-width: 880px)").matches)live?.focus({preventScroll:true});
          },"mini-date");
          b.dataset.date=key;b.replaceChildren(node("span","",date.getDate()));
          b.title=fullName(date);b.setAttribute("aria-label",b.title);b.classList.toggle("outside",outside);
          b.classList.toggle("in-range",key>=api.from && key<api.until);
          b.setAttribute("aria-pressed",String(key===picked));if(key===today)b.setAttribute("aria-current","date");
          b.tabIndex=key===focus&&!outside?0:-1;b.onkeydown=e=>changeFocus(e,date);grid.append(b);
        }
        const block=node("section","mini-month");block.append(heading,grid);pane.append(block);
      }
      MicrosoftCalendar.refreshWindow(pane,[...visible.values()],Planner.iso(start),Planner.iso(end),()=>{
        if(serial===run)return api.refreshed();
      },message=>{if(serial===run)pane.title=message;}).catch(showError);
      markers(start,end,serial).catch(e=>{if(serial===run&&pane.isConnected)pane.title=e.message;});
    }
    paint();
    return date=>{selected=date;align(date);focusDate=undefined;paint();};
  }
  return {mount,focusDay:date=>{anchor=first(date);lastSelection=Planner.iso(date);}};
})();
