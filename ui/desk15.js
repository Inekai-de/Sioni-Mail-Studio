"use strict";
const Desk15=(()=>{
 const colors=["#54bbf4","#ac8fea","#6bc798","#edb151","#eb8298","#55caca"];
 function el(tag,cls="",value=""){
  const x=document.createElement(tag);x.className=cls;x.textContent=value;return x;
 }
 function choice(label,opts,value,change){
  const x=el("select");x.ariaLabel=tr(label);x.title=x.ariaLabel;
  for(const [k,v] of opts)x.add(new Option(tr(v),k));
  x.value=value;x.onchange=wrap(()=>change(x.value));return x;
 }
 function link(name,glyph,num,active,fn,i){
  const b=button(name,glyph,fn,"dlink"+(active?" current":""));b.setAttribute("aria-pressed",String(active));
  if(i!=null){const dot=el("i","dot");dot.style.background=colors[i%colors.length];b.prepend(dot)}
  if(num!=null)b.append(el("small","",String(num)));return b;
 }
 function search(input){
  const box=el("label","search15");box.innerHTML=icon("search");box.append(input);return box;
 }
 function frame(view,mode){
  view.classList.add("desk15",mode);
  const side=el("aside","side15"),mid=el("section","mid15"),right=el("article","right15"),grid=el("div","grid15");
  grid.append(side,mid,right);view.replaceChildren(grid);
  function reveal(){grid.classList.add("show15")}
  function back(){return button(tr("Zurück"),"chevron_left",()=>grid.classList.remove("show15"),"back15")}
  return {grid,side,mid,right,reveal,back};
 }
 function contacts(view,tools,layout,filter,side,draw){
  view.classList.add("desk15","people15");
  const rail=el("aside","side15"),links=el("div"),title=el("h2","",tr("Alle Kontakte")),sort=ib("A–Z / Z–A","sort",()=>{reverse=!reverse;sort.title=reverse?"Z–A":"A–Z";draw()}),head=el("div","head15");
  let reverse=false;
  head.append(title,sort);side.prepend(head);
  rail.append(tools.querySelector(".primary"),links,tools);layout.prepend(rail);
  view.querySelector(".section-header").remove();filter.add(new Option(tr("Zuletzt hinzugefügt"),"recent15"));
  return {reverse:()=>reverse,refresh(data){
   const counts=new Map([["",data.length],["recent15",Math.min(data.length,25)]]);
   for(const c of data){
    const x=Organize.contactInfo(c);for(const k of [...(x.favorite?["favorite"]:[]),...(x.categories.length?x.categories.map(v=>"cat:"+v):["uncategorized"])])counts.set(k,(counts.get(k)||0)+1);
   }
   if(!filter.querySelector('[value="recent15"]'))filter.add(new Option(tr("Zuletzt hinzugefügt"),"recent15"));
   links.replaceChildren();let j=0;
   for(const opt of [...filter.options].sort((a,b)=>(a.value==="recent15"?1.5:a.index)-(b.value==="recent15"?1.5:b.index))){
    const k=opt.value,group=k.startsWith("cat:")||k==="uncategorized";
    if(k==="uncategorized")links.append(el("h3","",tr("Gruppen")));
    const name=k==="favorite"?tr("Favoriten"):opt.text;
    if(filter.value===k)title.textContent=name;
    links.append(link(name,group?"":k==="favorite"?"star":k?"clock":"contacts",counts.get(k)||0,filter.value===k,()=>{filter.value=k;filter.onchange()},group?j++:null));
   }
  }};
 }
 function quick(c,compose){
  const bar=el("div","quick15"),email=c.email||c.home_email||c.work_email,phone=c.mobile||c.phone||c.work_phone;
  if(email)bar.append(button(tr("E-Mail"),"mail",()=>compose(email)));
  if(phone)bar.append(button(tr("Anrufen"),"phone",()=>confirmBox(tr("Anrufen"),phone,()=>call("desk15",{op:"phone",number:phone.replace(/[\s()/.\-]/g,"")}),tr("Anrufen"))));
  bar.append(button(tr("Termin"),"calendar",()=>Forms.item("events",0,{title:tr("Termin")+" · "+(c.name||email||""),start:Planner.selectedDate(),notes:email||"",...CalendarBooks.target()})));
  if(email)bar.append(button("Einladen","send",()=>Forms.item("events",0,{title:"Termin · "+(c.name||email),start:Planner.selectedDate(),invite16:email,...CalendarBooks.target()})));
  bar.append(button("Verknüpfen","contacts",()=>Studio16.contacts(c)));
  return bar;
 }
 return {colors,el,choice,link,frame,search,contacts,quick};
})();
