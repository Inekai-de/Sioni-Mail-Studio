"use strict";
const MailReceipts = (() => {
  // All hints stay in the window. No directory query is sent to a provider.
  function hints(own, recipients, familiar) {
    const sender=own.toLowerCase(), domain=sender.split("@").pop();
    const unique=new Set(recipients.map(m=>m.toLowerCase()).filter(m=>m!==sender && /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(m)));
    const external=[...unique].filter(m=>m.split("@").pop()!==domain);
    const fresh=[...unique].filter(m=>!familiar.has(m));
    const notes=[];
    if(unique.size>=10) notes.push(tr("Großer Verteiler ({count})",{count:unique.size}));
    if(external.length) notes.push(tr("Andere Domain ({count})",{count:external.length}));
    if(fresh.length) notes.push(tr("Ungewohnte Adresse ({count})",{count:fresh.length}));
    return {text:notes.join(" · "),fresh, external};
  }
  // Only warn on a close spelling of a known address with the same local part
  // or a common provider. Never send a lookup, substitute a recipient or expose
  // one Bcc recipient to another.
  const providers=["gmail.com","googlemail.com","outlook.com","hotmail.com","icloud.com",
    "yahoo.com","yahoo.de","gmx.de","gmx.net","web.de","t-online.de","proton.me","protonmail.com"];
  const valid=address=>/^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(address);
  const domain=address=>address.slice(address.lastIndexOf("@")+1);
  let directory={account:0,known:new Set(),byName:new Map()},directoryLoad;
  // A fast click on Send can precede the first local lookup. Wait for the
  // current lookup, including a replacement started by an account switch.
  async function ready(){
    let pending;
    do {pending=directoryLoad;await Promise.all([pending,DeliveryTips.ready()]);} while(pending!==directoryLoad);
  }
  function buildDirectory(account,known,people=[]) {
    const byName=new Map(),byHost=new Map();
    for(const address of known)if(valid(address)){
      const [name,host]=address.split("@");
      if(!byName.has(name))byName.set(name,new Set());
      byName.get(name).add(host);
      // One-edit checks use short, same-domain candidates only. Numerical
      // mailbox aliases and plus addressing are often deliberate variants.
      if(/^[\p{L}._-]{5,64}$/u.test(name)){
        const key=host+"@"+name.length;
        if(!byHost.has(key))byHost.set(key,[]);
        byHost.get(key).push(name);
      }
    }
    const names=new Map(),ambiguous=new Map(),hosts=new Set();
    for(const [label,email] of people){
      const key=(label||"").trim().toLowerCase().replace(/\s+/g," ");
      hosts.add(domain(email));
      if(!key||key.includes("@"))continue;
      if(!names.has(key))names.set(key,new Set());
      names.get(key).add(email);
    }
    for(const group of names.values())if(group.size>1)for(const addr of group)ambiguous.set(addr,group);
    directory={account,known,byName,byHost,ambiguous,hosts};
  }
  function similar(a,b){
    if(a===b || Math.abs(a.length-b.length)>1 || a.length>254)return false;
    let i=0;
    while(a[i]===b[i])i++;
    if(a.length>b.length)return a.slice(i+1)===b.slice(i);
    if(b.length>a.length)return b.slice(i+1)===a.slice(i);
    return a.slice(i+1)===b.slice(i+1) ||
      (a[i]===b[i+1] && a[i+1]===b[i] && a.slice(i+2)===b.slice(i+2));
  }
  function likelyTypo(address,account) {
    const [name,host]=address.split("@");
    if(providers.includes(host) || (directory.account===account && directory.known.has(address)))return "";
    const known=directory.account===account && directory.byName.get(name);
    if(known)for(const candidate of known)if(similar(host,candidate))return candidate;
    if(directory.account===account&&directory.hosts&&!directory.hosts.has(host)){
      const skeleton=x=>x.replace(/[0о]/gu,"o").replace(/[1іl]/gu,"i").replace(/а/gu,"a").replace(/е/gu,"e").replace(/р/gu,"p").replace(/с/gu,"c");
      for(const saved of directory.hosts){
        if(skeleton(host)===skeleton(saved)||(saved.length>=8&&host.split(".").pop()===saved.split(".").pop()&&similar(host,saved)))return saved;
      }
    }
    return providers.find(candidate=>{
      const [label,tld]=candidate.split(".");
      const [text,suffix,...extra]=host.split(".");
      if(extra.length)return false;
      if(text===label)return tld==="com" && ["con","cmo","ocm","comm","comn"].includes(suffix);
      // Do not suggest a different provider just because the TLD differs.
      return suffix===tld && similar(label,text) && (label.length>=5 || label.split("").sort().join("")===text.split("").sort().join(""));
    }) || "";
  }
  function similarContact(address,account) {
    if(directory.account!==account||directory.known.has(address)||!directory.byHost)return "";
    const [name,host]=address.split("@");
    if(!/^[\p{L}._-]{5,64}$/u.test(name))return "";
    let result="";
    for(const n of [name.length,name.length-1,name.length+1]){
      const group=directory.byHost.get(host+"@"+n)||[];
      // Large organisations often have many one-letter name variants.
      if(group.length>800)return "";
      for(const other of group){
        if(!similar(name,other))continue;
        if(result)return ""; // ambiguous, do not recommend one person over another
        result=other+"@"+host;
      }
    }
    return result;
  }
  function risks(type,data) {
    const sender=state.accounts.find(a=>a.id===data.account_id)?.email?.toLowerCase();
    if(!sender)return null;
    const parse=value=>RecipientPicker.spans(value||"").map(p=>RecipientPicker.normalized(p.raw)).filter(valid);
    const fields=[parse(data.to),parse(data.cc),parse(data.bcc)];
    const visible=new Set([...fields[0],...fields[1]]);
    const exposed=[...new Set(fields[2].filter(address=>visible.has(address) && address!==sender))];
    visible.delete(sender);
    const external=[...visible].filter(address=>domain(address)!==domain(sender));
    const mixed=external.length>0 && external.length<visible.size;
    const replyAll=type==="replyAll" && visible.size>=3;
    const all=new Set(fields.flat());all.delete(sender);
    const broad=visible.size>=DeliveryTips.limit() || (replyAll && external.length>0 && visible.size>=5 && new Set([...visible].map(domain)).size>1);
    // Blind copies count for the actual delivery count, not the public one.
    const blindRound=all.size>=10 && all.size>visible.size;
    const typos=[],near=[];
    for(const address of all) {
      if(address===sender)continue;
      const candidate=likelyTypo(address,data.account_id);
      if(candidate)typos.push({address,candidate,field:fields.findIndex(list=>list.includes(address))});
      else{
        const contact=(directory.account===data.account_id&&[...(directory.ambiguous?.get(address)||[])].find(x=>x!==address&&!all.has(x)))||similarContact(address,data.account_id);
        if(contact)near.push({address,contact,field:fields.findIndex(list=>list.includes(address))});
      }
      if(typos.length+near.length===4)break;
    }
    return {visible,exposed,external,mixed,replyAll,broad,typos,near,blindRound,count:all.size};
  }
  function review(type,data,approved,proceed) {
    if(data.calendar)return false;
    const delivery=DeliveryTips.warnings(data);
    const stamp=JSON.stringify([data.account_id,data.to,data.cc,data.bcc,delivery]);
    if(stamp===approved)return false;
    const risk=risks(type,data);
    if(!risk || (!risk.exposed.length && !risk.broad && !risk.typos.length && !risk.near.length && !risk.blindRound && !delivery.length)){
      // A stale confirmation does not cover a changed list, even if it is now familiar.
      if(approved)throw Error(tr("Die Nachricht wurde geändert. Bitte öffne die Vorschau erneut."));
      return false;
    }
    const panel=document.createElement("div");
    const paragraph=text=>{const p=document.createElement("p");p.textContent=text;panel.append(p);};
    for(const text of delivery)paragraph(text);
    for(const t of risk.typos)paragraph(tr("Möglicher Tippfehler bei {address}. Meintest du die Domain {candidate}?",t));
    for(const t of risk.near)paragraph(tr("Ungewohnte Adresse {address}. Die bekannte Adresse {contact} ist sehr ähnlich. Bitte prüfen.",t));
    if(risk.blindRound)paragraph(tr("Rundmail an {count} Personen, davon {blind} in Bcc. Bitte die Anzahl prüfen.",{count:risk.count,blind:risk.count-risk.visible.size}));
    if(risk.exposed.length)paragraph(tr("Diese Bcc-Adressen stehen auch sichtbar in An oder Cc · {addresses}",{addresses:risk.exposed.join(", ")}));
    if(risk.broad)paragraph(tr("Bei dieser Nachricht sehen {count} Empfänger die Adressen in An und Cc. Davon gehören {external} zu anderen Domains.",
      {count:risk.visible.size,external:risk.external.length}));
    if(risk.broad || risk.exposed.length){
      const hide=document.getElementById("c-hide-addresses");
      if(hide && !hide.disabled)panel.append(menuItem([tr("Adressen verbergen"),"shield",()=>hide.click()]));
    }
    const field=["c-to","c-cc","c-bcc"][risk.typos[0]?.field??risk.near[0]?.field??(risk.blindRound?2:0)];
    panel.append(menuItem([tr("Empfänger bearbeiten"),"edit",()=>document.getElementById(field)?.focus()]));
    modal(tr("Empfänger prüfen"),panel,()=>proceed(stamp),tr("Trotzdem senden"));
    panel.querySelector("button:last-child")?.focus();
    return true;
  }
  function install(account, inputs, addresses, contacts) {
    const label=document.createElement("small");
    label.id="recipient-hints";
    label.setAttribute("role","status");
    label.hidden=true;
    inputs[2].closest(".recipient-row").after(label);
    let known=null, generation=0, timer;
    const delivery=DeliveryTips.install(account,inputs,addresses,draw);
    function draw(){
      if(!label.isConnected || AppLock.locked || !known)return;
      const sender=state.accounts.find(a=>a.id===Number(account.value))?.email;
      if(!sender){label.hidden=true;return;}
      const note=hints(sender,addresses(),known);
      const risk=risks(seed.type,{account_id:Number(account.value),to:inputs[0].value,cc:inputs[1].value,bcc:inputs[2].value});
      const details=[delivery(),note.text];
      if(risk?.mixed)details.push(tr("Eigene und andere Domains in An oder Cc"));
      if(risk?.replyAll)details.push(tr("Antwort an alle ({count})",{count:risk.visible.size}));
      if(risk?.exposed.length)details.push(tr("Bcc-Adresse auch sichtbar"));
      if(risk?.typos.length)details.push(tr("Domain prüfen · {address}",risk.typos[0]));
      if(risk?.near.length)details.push(tr("Ähnliche Adresse · {contact}",risk.near[0]));
      label.textContent=details.filter(Boolean).join(" · ");
      label.title=[note.fresh.length?tr("Weder im Adressbuch noch unter den letzten 300 gesendeten Mails.")+" "+note.fresh.join(", "):"",note.external.length?note.external.join(", "):""].filter(Boolean).join("\n");
      label.hidden=!label.textContent;
    }
    function later(){ clearTimeout(timer); timer=setTimeout(draw,180); }
    async function refresh(){
      const run=++generation;
      known=null;
      label.hidden=true;
      const [recent,book,reports,people]=await Promise.all([call("recipientHints",{account_id:Number(account.value)}),contacts(),DeliveryTips.load(Number(account.value)),call("daily132",{op:"people"}).catch(()=>[])]);
      if(run!==generation||!label.isConnected||AppLock.locked)return;
      DeliveryTips.setLocal(Number(account.value),reports);
      known=new Set([...recent,...book,...state.accounts.map(a=>a.email.toLowerCase())]);
      buildDirectory(Number(account.value),known,Array.isArray(people)?people:[]);
      draw();
    }
    for(const input of inputs)input.addEventListener("input",later);
    const update=()=>{directoryLoad=refresh().catch(error=>console.debug(error.message));};
    account.addEventListener("change",update);
    window.addEventListener("focus",update);
    update();
  }
  const notices=[];
  let timer;
  function arrivals(items){
    if(AppLock.locked)return;
    for(const item of items)notices.push({...item,root:state.root});
    if(timer)return;
    function next(){
      timer=null;
      if(AppLock.locked){notices.length=0;return}
      if(notices.length>=3){
        const count=notices.filter(x=>x.root===state.root).length;notices.length=0;
        if(count){notify(count+" Leseanfragen · nichts gesendet");$("#toast").append(button("Alle prüfen","",Comfort28.notices))}
        return
      }
      const item=notices.shift();
      if(item?.root===state.root)notify("Lesebestätigung angefordert · "+item.sender+" · "+item.subject+" · "+item.fields.join(" · ")+" · Nichts gesendet");
      if(notices.length)timer=setTimeout(next,5600);
    }
    timer=setTimeout(next,500);
  }
  function reader(meta,m,valid){
    Studio16.reply(meta,m);
    Comfort28.decision(meta,m);
    const status=m.receipt_status;
    if(status){
      const reports=status.reports;
      const count=reports.filter(r=>r.kind==="displayed").length;
      const line=document.createElement(reports.length?"details":"div");
      const summary=document.createElement(reports.length?"summary":"small");
      summary.textContent=tr("Lesebestätigung angefordert · {count} von {total} als angezeigt gemeldet",{count,total:status.total});
      line.append(summary);
      const descriptions={displayed:tr("Angezeigt"),deleted:tr("Gelöscht"),processed:tr("Verarbeitet"),dispatched:tr("Weitergegeben")};
      for(const report of reports){
        const item=document.createElement("div");
        item.textContent=[report.recipient,descriptions[report.kind],report.date && dateTime(report.date)].filter(Boolean).join(" · ");
        line.append(item);
      }
      meta.append(line);
    }
    const request=m.receipt_request;
    if(!request || m.links_blocked || m.screening?.warn || (m.pgp_kind==="encrypt"&&!m.pgp_opened) || (m.smime_kind&&!m.smime_opened)){
      if(m.receipt_notice){
        const info=document.createElement("div");
        info.className="attachments";
        info.style.overflowWrap="anywhere";
        info.textContent="Lesebestätigung angefordert · Absender "+m.receipt_notice.sender+" · "+m.receipt_notice.fields.join(" · ")+" · Keine Bestätigung gesendet. Versand gesperrt. "+(m.receipt_notice.blocked||(!request?"Postfach, Nachricht oder Identität nicht bestätigt.":"Schutzprüfung oder Entschlüsselung erforderlich."));
        meta.append(info);
      }
      return;
    }
    const prompt=document.createElement("div");
    prompt.className="attachments";
    const note=document.createElement("small");
    note.textContent=request.to+" bittet um eine Lesebestätigung von "+request.from+". Noch nichts gesendet.";
    const send=button(tr("Lesebestätigung senden"),"check",event=>event.isTrusted && act("send"));
    const no=button(tr("Nicht senden"),"close",()=>act("decline"));
    async function act(choice){
      if(send.disabled||!valid()||AppLock.locked||!prompt.isConnected)return;
      send.disabled=no.disabled=true;
      try{
        if(choice==="send"){
          if(!await Planning133.confirmText("Lesebestätigung senden?",request.from+" → "+request.to+"\n"+m.subject,"Jetzt senden"))return;
          if(!valid()||AppLock.locked||!prompt.isConnected)return;
        }
        await call("receiptDecision",{id:m.id,choice,request,confirmed:choice==="send"});
        delete m.receipt_notice;
        delete m.receipt_request;
        prompt.remove();
        if(choice==="send"){
          notify(tr("Lesebestätigung im Postausgang."));
          if(mode==="main")await snap();
        }
      }finally{send.disabled=no.disabled=false;}
    }
    prompt.append(note,send,no);
    meta.append(prompt);
  }
  return {arrivals,install,reader,hints,review,risks,ready};
})();
