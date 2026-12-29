"use strict";
const OrgBook=(()=>{
  function node(tag,cls="",text=""){
    const e=document.createElement(tag);
    if(cls)e.className=cls;
    e.textContent=text;
    return e;
  }
  const choice=(value,label)=>new Option(tr(label),value);
  const title=row=>row.name||row.email||tr("Details nicht freigegeben");
  async function open(accountId=0,picker=null,synchronize=false){
    const auth=await WorkGraph.args("directory",accountId);
    if(!auth || AppLock.locked)return;
    const account=state.accounts.find(a=>a.id===Number(auth.account));
    if(!account || (picker && Number(accountId)!==account.id))return;
    const body=node("div","org-book recipient-book"), dialog=$("#dialog");
    const content=node("div","org-panel"), status=node("small"), selected=new Map();
    const tools=node("div","org-actions"), target=node("select"), count=node("small");
    tools.append(node("strong","",account.email));
    if(picker){
      target.id="org-target";
      target.ariaLabel=tr("Einfügen in");
      for(const field of ["c-to","c-cc","c-bcc"])
        target.add(new Option(document.getElementById(field).ariaLabel,field));
      target.value=picker.field;
      tools.append(spacer(),count,target);
    }
    status.setAttribute("role","status");
    body.append(tools,content,status);
    const live=()=>dialog.open && body.isConnected && !AppLock.locked;
    const api=(op,params={})=>call("orgBook",{...auth,op,...params});
    let busy=false;
    function selection(){
      count.textContent=selected.size+tr(" ausgewählt");
      if(picker && live())$("#dialog .submit").disabled=busy||!selected.size;
    }
    async function run(label,execute) {
      if(!live() || busy)return;
      busy=true;content.inert=true;selection();
      status.textContent=label;
      $("#dialog-error").textContent="";
      try{
        const finish=await execute();
        if(live()){
          status.textContent="";
          content.inert=false;
          finish();
        }
      }catch(e){
        if(live()){
          status.textContent="";
          $("#dialog-error").textContent=e.message;
        }
      }finally{
        busy=false;content.inert=false;
        if(live())selection();
      }
    }
    function refresh(){
      const view=$(".workspace > [data-section=contacts]");
      if(view)ContactBook.refresh(view)?.catch(showError);
    }
    const labelChange=item=>(item.action==="add"?tr("Hinzufügen"):tr("Entfernen"))+" · "+item.person.email;
    function saved(){
      return run(tr("Firmenkontakte abgleichen"),async()=>{
        const preview=await api("syncReview");
        const checkedAt=new Date().toLocaleString();
        await call("studio16",{op:"save21",key:"gal",id:+auth.account,data:checkedAt});
        return ()=>{
          const back=button(tr("Zurück"),"chevron_left",()=>browse());
          const summary=node("div","org-confirm"), rows=node("div","recipient-book-options");
          content.replaceChildren(summary,rows);
          summary.append(node("strong","",tr("Firmenkontakte abgleichen")+" · "+preview.count));
          const chosen22=[];
          summary.append(node("small","","Zuletzt geprüft · "+checkedAt));
          if(!preview.changes.length){summary.append(node("small","",preview.count?"Alle gespeicherten Firmenkontakte sind aktuell.":"Noch keine Firmenkontakte gespeichert."),back);return}
          summary.append(node("small","","Nur angehakte Geschäftsdaten übernehmen. Private Felder bleiben erhalten."));
          for(const row of preview.changes){
            rows.append(node("strong","",row.old.name+" · "+row.old.email));
            for(const [key,label] of Object.entries({name:"Name",email:"E-Mail",work_phone:"Telefon",department:"Abteilung",job_title:"Position",office22:"Büro"})){
              if(!row.new[key]||row.old[key]===row.new[key])continue;
              const line=node("label","check"),c=node("input");c.type="checkbox";
              line.append(c,label+" · "+(row.old[key]||"–")+" → "+row.new[key]);rows.append(line);chosen22.push([row.old.contact,key,c])
            }
          }
          const update=button(tr("Änderungen übernehmen"),"check",async()=>{
            update.disabled=true;
            await run(tr("Firmenkontakte abgleichen"),async()=>{
              const fields22={},selected21=new Set();
              for(const [id,k,c] of chosen22)if(c.checked){selected21.add(id);(fields22[id]??=[]).push(k)}
              if(!selected21.size)throw Error("Kontakte auswählen.");
              const result=await api("syncApply",{ticket:preview.ticket,confirmed:true,fields22,selected21:[...selected21]});
              return ()=>{
                refresh();
                content.replaceChildren(node("strong","",tr("Aktualisierte Kontakte")+" · "+result.updated),back);
              };
            });
          },"primary");
          const actions=node("div","org-actions");
          actions.append(back,update);content.append(actions);
        };
      });
    }
    function card(row,allowSelection=true){
      const line=node("div","org-entry"), label=node("label","check"), detail=node("span");
      if(picker && allowSelection && row.email){
        const cb=node("input"), key=row.email.toLowerCase();
        cb.type="checkbox";cb.checked=selected.has(key);
        cb.onchange=()=>{
          if(cb.checked)selected.set(key,row);else selected.delete(key);
          selection();
        };
        label.append(cb);
      }
      detail.append(node("strong","",title(row)));
      const type=row.kind==="group" ? (row.distribution?tr("Verteiler"):tr("Gruppe")) : "";
      const subtitle=[row.email && row.email!==row.name?row.email:"",type].filter(Boolean).join(" · ");
      if(subtitle)detail.append(node("small","",subtitle));
      label.append(detail);line.append(label);
      if(!picker && allowSelection && row.email){
        line.append(button(tr("E-Mail schreiben"),"mail",()=>call("window",{
          mode:"compose",seed:{type:"new",to:row.email,account:account.id}
        })));
      }
      if(!picker && allowSelection && row.kind==="person" && row.email && row.id){
        const save=button(tr("Offline speichern"),"download",()=>run(tr("Konto und Empfänger werden geprüft …"),async()=>{
          await api("savePerson",{person:row.id,address:row.email,name:row.name});
          return ()=>{save.disabled=true;refresh();status.textContent=tr("Als Firmenkontakt gespeichert.")+" "+row.email;};
        }));
        line.append(save);
      }
      return line;
    }
    function browse(onAdd=null,cancel=null){
      const bar=node("div","org-actions");
      const mode=node("select"), input=node("input");
      mode.id="org-mode";mode.ariaLabel=tr("Suche");
      mode.add(choice("people","Personen"));
      mode.add(choice("groups","Verteiler und Gruppen"));
      input.id="org-query";input.type="search";input.autocomplete="off";input.maxLength=100;
      input.placeholder=tr("Name oder E-Mail-Adresse");input.ariaLabel=input.placeholder;
      const list=node("div","recipient-book-options"), results=node("small");
      let query=null;
      function show(){
        content.replaceChildren();
        if(cancel)content.append(button(tr("Zurück"),"chevron_left",cancel));
        content.append(bar,list,results,more);
        if(query)render();
        input.focus();
      }
      function render(){
        list.replaceChildren();
        for(const row of query.rows){
          const line=card(row,!onAdd);
          if(row.kind==="group")line.append(button(tr("Mitglieder"),"contacts",()=>details(row,show)));
          if(onAdd && row.email)line.append(button(tr("Hinzufügen"),"plus",()=>onAdd(row)));
          list.append(line);
        }
        results.textContent=query.rows.length ? String(query.rows.length)+tr(" Treffer") : tr("Keine Treffer");
        more.hidden=!query.next;
      }
      function search(next=""){
        const term=input.value.trim(),op=mode.value;
        if(!term){input.focus();return;}
        return run(tr("Firmenverzeichnis wird durchsucht …"),async()=>{
          const data=await api(op,{term,next});
          return ()=>{
            query={rows:[...(next?query.rows:[]),...data.rows],next:data.next};
            render();
          };
        });
      }
      const more=button(tr("Weitere anzeigen"),"chevron_down",()=>search(query.next));
      more.hidden=true;
      input.oninput=mode.onchange=()=>{
        query=null;list.replaceChildren();more.hidden=true;
        results.textContent="";status.textContent="";$("#dialog-error").textContent="";
      };
      input.onkeydown=e=>{
        if(e.key==="Enter"&&!e.isComposing){e.preventDefault();search();}
      };
      if(!onAdd)bar.append(mode);
      bar.append(input,button(tr("Suchen"),"search",()=>search()));
      if(!picker&&!onAdd)bar.append(button(tr("Firmenkontakte abgleichen"),"refresh",saved));
      show();
    }
    function details(group,back){
      const header=node("div","org-actions");
      const list=node("div","recipient-book-options");
      const note=node("small");
      const tools=node("div","org-actions");
      const args={group:group.id,email:group.email};
      let rights=null, rows=[], tab="members", next="", loaded=false;
      header.append(button(tr("Zurück"),"chevron_left",back),node("strong","",title(group)+" · "+group.email));
      function show(){
        content.replaceChildren(header,tools,note,list,more);
        tools.replaceChildren(
          button(tr("Mitglieder"),"contacts",()=>fetchPage("members")),
          button(group.distribution?tr("Besitzer und Rechte in Exchange Online"):tr("Besitzer"),"contacts",
            ()=>group.distribution?inspect():fetchPage("owners"))
        );
        if(group.distribution && !picker && group.email)
          tools.append(button(tr("Mit Kontaktliste vergleichen"),"contacts",chooseList));
        if(rights?.add && !picker)
          tools.append(button(tr("Mitglied hinzufügen"),"plus",()=>browse(p=>review(p,"add"),show)));
        list.replaceChildren();
        if(!loaded)note.textContent="";
        else {
          note.textContent=(tab==="members"?tr("Mitglieder"):tr("Besitzer"))+" · "+
            (rows.length?String(rows.length):tr("Keine sichtbaren Einträge"));
          if(rights && !picker && !rights.add && !rights.remove)
            note.textContent+=" · "+tr("Schreibgeschützt");
        }
        for(const p of rows){
          const row=card(p);
          if(tab==="members" && rights?.remove && !picker && p.kind==="person" && p.email)
            row.append(button(tr("Entfernen"),"trash",()=>review(p,"remove")));
          list.append(row);
        }
        more.hidden=!next;
      }
      function fetchPage(kind,continuation=""){
        return run(tr("Firmenverzeichnis wird durchsucht …"),async()=>{
          const page=await api(kind,{...args,next:continuation});
          return ()=>{
            tab=kind;next=page.next;loaded=true;
            rows=continuation?[...rows,...page.rows]:page.rows;
            show();
          };
        });
      }
      function inspect(){
        return run(tr("Besitzer und Rechte werden in Exchange Online geprüft …"),async()=>{
          const info=await api("inspect",args);
          return ()=>{
            rights=info;tab="owners";loaded=true;next="";
            rows=info.owners;show();
            if(rights.remove && !picker)
              status.textContent=tr("Zum Entfernen die Mitgliederliste öffnen.");
          };
        });
      }
      function chooseList(){
        return run(tr("Kontaktlisten"),async()=>{
          const lists=await call("contactLists");
          return ()=>{
            const select=node("select");
            select.ariaLabel=tr("Kontaktliste");
            for(const l of lists)select.add(new Option(l.name+" ("+l.members.length+")",l.id));
            const controls=node("div","org-actions");
            controls.append(button(tr("Zurück"),"chevron_left",show));
            if(lists.length)controls.append(select,button(tr("Vergleichen"),"search",()=>compare(Number(select.value)),"primary"));
            else controls.append(node("small","",tr("Bitte zuerst eine Kontaktliste anlegen.")));
            content.replaceChildren(header,controls);
          };
        });
      }
      function compare(listId){
        return run(tr("Firmenverzeichnis wird durchsucht …"),async()=>{
          const data=await api("compare",{...args,list:listId});
          return ()=>{
            const out=node("div","recipient-book-options"),actions=node("div","org-actions");
            const chosen=new Set();
            const check=button(tr("Änderungen prüfen"),"check",()=>preview(listId,Array.from(chosen)),"primary");
            check.disabled=true;
            const canEdit=rights?.add||rights?.remove;
            actions.append(button(tr("Zurück"),"chevron_left",show));
            if(canEdit)actions.append(check);
            else if(rights||!group.cloud)actions.append(node("small","",tr("Schreibgeschützt")));
            else actions.append(button(tr("Besitzer und Rechte in Exchange Online"),"contacts",inspect));
            const counts=node("small","",data.name+" · "+tr("Gemeinsam")+" "+data.same+" · "+tr("Ohne sichtbare Adresse")+" "+data.hidden);
            content.replaceChildren(node("strong","",group.email),counts,
              node("small","",tr("Nur direkte Mitglieder. Änderungen betreffen den Verteiler in Exchange Online. Die lokale Liste bleibt erhalten.")),out,actions);
            if(!data.diff.length) out.append(node("small","",tr("Keine Unterschiede bei sichtbaren Adressen.")));
            for(const p of data.diff){
              const label=node("label","check"),cb=node("input"),text=node("span");
              const add=p.action==="add";
              cb.type="checkbox";
              cb.disabled=!p.allowed || !(add?rights?.add:rights?.remove);
              const item={email:p.email,action:p.action};
              cb.onchange=()=>{
                if(cb.checked)chosen.add(item);else chosen.delete(item);
                check.disabled=!chosen.size;
              };
              const role=add?tr("Nur lokal"):tr("Nur im Verteiler");
              text.append(node("strong","",p.email),node("small","",role+" · "+(cb.disabled?tr("Schreibgeschützt"):add?tr("Hinzufügen"):tr("Entfernen"))));
              label.append(cb,text);out.append(label);
            }
          };
        });
      }
      function preview(listId,selected){
        return run(tr("Konto und Empfänger werden geprüft …"),async()=>{
          const batch=await api("batchReview",{...args,tenant:rights.tenant,list:listId,selected});
          return ()=>{
            const summary=node("div","org-confirm"),items=node("div","recipient-book-options");
            summary.append(node("strong","",batch.group.email+" · "+batch.source.name),
              node("small","",batch.upn+" · "+batch.tenant),
              node("small","",tr("Exchange prüft jeden Schritt einzeln. Bereits bestätigte Änderungen bleiben bei einem Abbruch bestehen.")));
            for(const item of batch.items)items.append(node("div","org-entry",labelChange(item)));
            const apply=button(tr("In Exchange ändern"),"check",async()=>{
              apply.disabled=true;
              await run(tr("Exchange Online prüft die Änderung …"),async()=>{
                const result=await api("batchApply",{ticket:batch.ticket,confirmed:true});
                return ()=>{
                  rights=null;
                  items.replaceChildren();
                  for(const [i,item] of result.items.entries()){
                    const state=i<result.verified?tr("Bestätigt"):i===result.verified?tr("Unbestätigt"):tr("Ausgelassen");
                    items.append(node("div","org-entry",state+" · "+labelChange(item)));
                  }
                  content.replaceChildren(node("strong","",batch.group.email+" · "+tr("Bestätigt")+" "+result.verified+"/"+result.total),items,
                    button(tr("Mitglieder"),"contacts",()=>fetchPage("members")));
                  if(result.verified!==result.total)status.textContent=tr("Änderung nicht bestätigt. Bitte vor einem neuen Versuch den Mitgliedsstand in Exchange prüfen.");
                };
              });
            },"primary");
            const controls=node("div","org-actions");
            controls.append(button(tr("Abbrechen"),"",()=>{rights=null;show();}),apply);
            content.replaceChildren(summary,items,controls);
          };
        });
      }
      function review(p,action){
        return run(tr("Konto und Empfänger werden geprüft …"),async()=>{
          const change=await api("review",{...args,action,tenant:rights.tenant,person:p.id,address:p.email});
          return ()=>{
            const summary=node("div","org-confirm");
            const label=action==="add"?tr("Mitglied hinzufügen"):tr("Mitglied entfernen");
            summary.append(node("strong","",label+"?"));
            for(const [caption,value] of [
              [tr("Konto"),change.upn],[tr("Mandant"),change.tenant],
              [tr("Verteiler"),change.group.email],[tr("Mitglied"),change.person.email]
            ]){
              const line=node("div");
              line.append(node("strong","",caption+" · "),node("bdi","",value));
              summary.append(line);
            }
            const confirm=button(label,action==="add"?"plus":"trash",async()=>{
              confirm.disabled=true;
              await run(tr("Exchange Online prüft die Änderung …"),async()=>{
                const result=await api("apply",{ticket:change.ticket,confirmed:true});
                return ()=>{
                  rights=null;
                  show();
                  status.textContent=(result.present?tr("Mitglied hinzugefügt"):tr("Mitglied entfernt"))+" · "+result.person.email;
                  if(tab==="members"){
                    rows=rows.filter(q=>q.id!==result.person.id);
                    if(result.present)rows.unshift(result.person);
                    show();
                  }
                };
              });
            },"primary");
            const actions=node("div","org-actions");
            actions.append(button(tr("Abbrechen"),"",()=>{rights=null;show();}),confirm);
            content.replaceChildren(summary,actions);
          };
        });
      }
      const more=button(tr("Weitere anzeigen"),"chevron_down",()=>fetchPage(tab,next));
      show();fetchPage("members");
    }
    modal(tr("Firmenverzeichnis"),body,picker ? ()=>{
      if(busy||!selected.size)return false;
      picker.insert(Array.from(selected.values()),target.value);
    }:null,tr("Übernehmen"));
    selection();browse();
    const last21=await call("studio16",{op:"load21",key:"gal",id:+auth.account});
    if(last21)content.prepend(node("small","","Letzte Verzeichnisprüfung · "+last21));
    if(synchronize&&!picker)await saved();
  }
  return {open,saved:()=>open(0,null,true)};
})();
