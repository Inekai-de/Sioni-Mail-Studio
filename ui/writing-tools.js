"use strict";
// Keep all controls and suggestions outside the editable element. The existing
// draft writer sees only accepted text and handles edits through the native input event.
const WritingTools=(()=>{
  const skip='a,code,pre,blockquote,[data-editor-signature],[contenteditable="false"],script,style';
  const fold=t=>t.toLocaleLowerCase(I18n.locale);
  const el=(name,cls,value)=>{
    const node=document.createElement(name);node.className=cls;
    if(value)node.textContent=value;
    return node;
  };
  const enabled=editor=>editor.isConnected && !AppLock.locked && !editor.closest("[inert]") && editor.isContentEditable;
  const header=t=>/^\s*(?:>|-- $|On .+ wrote:|Am .+ schrieb .+:|Le .+ a écrit|El .+ escribió|Il .+ ha scritto|Em .+ escreveu)/i.test(t)
    || t.trim()===tr("Weitergeleitete Nachricht");
  // Examine authored text only. Recognition is deliberately local and shared
  // with the direct reply editor, so the existing opt-out remains authoritative.
  function mentionsAttachment(value,custom){
    const text=String(value||"").replace(/^[ \t]*>.*$/gmu,"").split(/\r?\n(?:--[ \t]*\r?\n|>|On .{1,240} wrote:|Am .{1,240} schrieb |Weitergeleitete Nachricht)/i,1)[0]
      .replace(/\S+/gu,t=>/^(?:https?:\/\/|www\.)|@/iu.test(t)?" ":t)
      .replace(/\b(?:ohne|kein(?:e|en|em|er)?|without|no|sans|sin|sem|senza)\s+(?:einen?\s+|any\s+|an?\s+)?(?:Datei(?:en)?|Anhang|Anhänge|Anlage(?:n)?|attachment(?:s)?|allegat[aoie]|anex[oa]s?|adjunt[oa]s?|pièces? jointes?)(?!\p{L})/giu," ");
    if(typeof state!=="undefined"){
      const words=custom??localStorage.getItem("attachment25:"+state.root+":"+I18n.code)??"";
      if(words.split(",").map(v=>fold(v.trim())).some(w=>w.length>=2&&fold(text).includes(w)))return true;
    }
    return /(?:^|[^\p{L}\p{N}])(?:anbei|anhang|anhänge|angehängt(?:e[nrms]?)?|beigefügt(?:e[nrms]?)?|beiliegend(?:e[nrms]?)?|mitgeschickt|mitgesendet|im\s+anhang|(?:in der|als|siehe|in den)\s+anlage(?:n)?|(?:hänge|hängen|füge|fügen)\s+(?:ich|wir)\s+[^.!?\n]{1,85}\s+(?:an|bei)|(?:sende|schicke|übersende)(?:n)?\s+(?:ich|wir|dir|Ihnen|euch)\s+[^.!?\n]{0,55}?(?:Datei(?:en)?|PDF|Dokumente?|Unterlagen)|attached|attachments?|enclosed|adjunt[oa]s?|pièces? jointes?|ci-joint(?:e|es|s)?|allegat[oaie]|anex[oa]s?|anexad[oa]s?)(?![\p{L}\p{N}])/iu.test(text) ||
      /[\p{L}\p{N}_-]\.(?:docx?|xlsx?|pptx?|pdf|od[tsp]|zip|csv|rtf|txt|jpe?g|png)(?![\p{L}\p{N}])/iu.test(text);
  }

  // Offer replacements, never rewrite the draft during analysis. Formatting,
  // URLs, signatures and quotes keep the offsets of the original text node.
  function languageChecks(clean,line,make,found){
    function check(re,label,replacement){
      for(const m of clean.matchAll(re)){
        const end=m.index+m[0].length;
        if(line.slice(m.index,end)!==m[0])continue;
        const fix=replacement?.(m);
        if(fix!==null && fix!==m[0])found.push(make(m.index,end,tr(label),fix));
      }
    }
    check(/(?<=\p{L})[,;:!?](?=\p{L})/gu,"Leerzeichen nach Satzzeichen",m=>m[0]+" ");
    check(/(?<=\p{L})[ \t\u00a0]{2,}(?=\p{L})/gu,"Mehrfacher Wortabstand",()=>" ");
    check(/(?<=\p{L})(?:,{2,}|;{2,}|:{2,})(?!\p{N})/gu,"Doppeltes Satzzeichen",m=>m[0][0]);
    check(/(?<=[.!?][ \t\u00a0])\p{Ll}\p{L}{0,48}(?!\p{L})/gu,"Satzanfang prüfen",m=>{
      // Avoid recommendations after abbreviations and dates.
      if(/(?:\b(?:bzw|usw|ca|etc|dr|prof|inkl|nr|vgl|z|b|u|a|i|e|g)|\d)\.\s$/iu.test(line.slice(Math.max(0,m.index-12),m.index)))return null;
      return m[0][0].toLocaleUpperCase(I18n.locale)+m[0].slice(1);
    });
    if(I18n.code==="de"){
      check(/\b(ich|wir) (glaube|hoffe|denke|glauben|hoffen|denken|wissen|weiß|vermute|vermuten) (dass|ob)\b/giu,"Komma vor dem Nebensatz",m=>m[1]+" "+m[2]+", "+m[3]);
      check(/\b(du) (hatt|hat|habe)\b/giu,"Verbform prüfen",m=>m[1]+" hast");
      check(/\b(wir) (bist|ist|bin)\b/giu,"Verbform prüfen",m=>m[1]+" sind");
      check(/\b(ich) (sind|bist)\b/giu,"Verbform prüfen",m=>m[1]+" bin");
      check(/\b(und|oder|aber|bitte|auch|noch|schon)(?:\s+\1){2,}\b/giu,"Wortwiederholung",m=>m[1]);
      check(/\baufgrund der Tatsache, dass\b/giu,"Formulierung vereinfachen",m=>m[0][0]==="A"?"Weil":"weil");
    }
    const style={
      de:[/\b(?:im Voraus vorab|bereits schon|einzigste[nmrs]?|letzten Endes letztendlich|persönlich anwesend vor Ort)\b/giu,/\b(?:zurück antworten|zurück antwortet|zurück antwortest)\b/giu],
      en:[/\b(?:past history|advance planning|future plans|repeat again)\b/giu],
      fr:[/\b(?:monter en haut|descendre en bas)\b/giu],
      es:[/\b(?:subir arriba|bajar abajo)\b/giu],
      it:[/\b(?:salire su|scendere giù)\b/giu],
      pt:[/\b(?:subir para cima|descer para baixo)\b/giu]
    };
    for(const pattern of style[I18n.code]||[])check(pattern,"Formulierung vereinfachen");
    if(I18n.code!=="de"){
      // Only offer selected pronoun/verb pairs in the active UI language.
      const forms={
        en:[/\b(?:I (?:is|are)|(?:we|they|you) (?:is|am)|(?:she|he) (?:am|are))\b/giu,
          {i:"am",we:"are",they:"are",you:"are",he:"is",she:"is"}],
        es:[/\b(?:yo (?:somos|eres)|tú (?:soy|somos)|nosotr[oa]s (?:soy|eres|es))\b/giu,
          {yo:"soy",tú:"eres",nosotros:"somos",nosotras:"somos"}],
        fr:[/\b(?:je (?:sommes|êtes)|tu (?:suis|sommes)|nous (?:suis|êtes)|vous (?:suis|sommes))\b/giu,
          {je:"suis",tu:"es",nous:"sommes",vous:"êtes"}],
        it:[/\b(?:io (?:sei|siamo)|tu (?:sono|siamo)|noi (?:sono|sei)|voi (?:sei|siamo))\b/giu,
          {io:"sono",tu:"sei",noi:"siamo",voi:"siete"}],
        pt:[/\b(?:eu (?:somos|és)|tu (?:sou|somos)|nós (?:sou|és))\b/giu,
          {eu:"sou",tu:"és",nós:"somos"}]
      }[I18n.code];
      if(forms)check(forms[0],"Verbform prüfen",m=>{
        const [who,verb]=m[0].split(" "),fix=forms[1][fold(who)];
        return fix?who+" "+(verb.toUpperCase()===verb?fix.toUpperCase():fix):null;
      });
      return;
    }
    const like=(source,word)=>source===source.toUpperCase()?word.toUpperCase():
      /^\p{Lu}/u.test(source)?word[0].toUpperCase()+word.slice(1):word;
    check(/\b(?:wegen dem|trotz dem|während dem)(?=\s+(?:Termin|Treffen|Gespräch|Urlaub|Anruf|Besuch)\b)/gu,"Genitiv prüfen");
    check(/\b(?:ich möchte|wir möchten|ich muss|wir müssen|du kannst) (?:gerne |bitte )?zu (?:fragen|senden|schicken|kommen|besprechen)\b/giu,"Verbform prüfen",m=>m[0].replace(" zu "," "));
    check(/\b(ihr)\s+seit(?=\s+(?:gestern|heute|morgen|jetzt|hier|da|alle|schon|sehr|auch|immer|wieder|richtig|bereit|dabei|willkommen|herzlich|eingeladen)\b|[.!?])/giu,
      "„seit“ oder „seid“ prüfen",m=>m[0].replace(/seit$/i,w=>like(w,"seid")));
    check(/\bseid(?=\s+(?:gestern|heute|damals|Jahren|Monaten|Wochen|Tagen|Montag|Dienstag|Mittwoch|Donnerstag|Freitag|Samstag|Sonntag|letzte[rm]|\d{1,4})\b)/giu,
      "„seit“ oder „seid“ prüfen",m=>/\bihr\s+$/i.test(line.slice(0,m.index))?null:like(m[0],"seit"));
    check(/\b(?:ich\s+(?:sind|bist|haben|hast)|du\s+(?:bin|sind|haben|habe)|wir\s+(?:ist|bin|bist|hat|hast)|ihr\s+(?:sind|ist|hat|haben))\b/giu,
      "Verbform prüfen",m=>{
        const words=m[0].split(/\s+/),pronoun=fold(words[0]),verb=words[1];
        // Nouns such as „Haben“ must not be changed into verbs.
        if(verb[0]!==verb[0].toLowerCase())return null;
        return m[0].slice(0,-verb.length)+({ich:["bin","habe"],du:["bist","hast"],wir:["sind","haben"],ihr:["seid","habt"]}[pronoun][/^h/.test(verb)?1:0]);
      });
    check(/\b(?:hoffen?|denken?|glauben?|wissen|weiß|weiss|finden?|bitten|bedauern?|bedauere|bestätigen?|vermuten?|freue mich|freuen uns|schön|wichtig|möglich|sicher)(?:,\s*|\s+)das(?=\s+(?:ich|du|er|sie|es|wir|ihr|man)\b)/giu,
      "„das“ oder „dass“ prüfen",m=>m[0].replace(/(?:,\s*|\s+)das$/i,", dass"));
    check(/(?<=\p{L})[ \u00a0]+(?:dass|obwohl|sodass|weil|falls|bevor|nachdem|sobald|damit)(?=[ \u00a0]+(?:ich|du|er|sie|es|wir|ihr|man|der|die|das|mein|dein|ein|eine)\b)/giu,
      "Komma vor dem Nebensatz prüfen",m=>/\b(?:und|oder|auch|nur|so|außer|ohne|als|nicht|gerade|schon)$/iu.test(line.slice(0,m.index))?null:", "+m[0].trim());
    check(/\b(?:besser|größer|kleiner|schneller|langsamer|teurer|günstiger|früher|später|mehr|weniger) +wie\b/giu,
      "Vergleich mit „als“ prüfen",m=>m[0].replace(/wie$/i,"als"));
    check(/\b(?:zumindestens|einzigste[nrms]?|standart|vorraus|im vorraus|garnicht|wiederspiegeln)\b/giu,
      "Schreibweise prüfen",m=>{
        const low=fold(m[0]);
        return low==="standart"?"Standard":low==="vorraus"?"Voraus":like(m[0],
          low.startsWith("einzig")?low.replace("zigst","zig"):({"zumindestens":"zumindest","im vorraus":"im Voraus","garnicht":"gar nicht","wiederspiegeln":"widerspiegeln"})[low]);
      });
  }
  function* issues(editor) {
    const custom=new Set((typeof state!=="undefined"&&state.prefs?.daily132?.dict||"").split(/\r?\n/).map(x=>fold(x.trim())).filter(Boolean));
    const walk=document.createTreeWalker(editor,NodeFilter.SHOW_TEXT);
    for(let node=walk.nextNode();node;node=walk.nextNode()){
      if(node.parentElement.closest(skip))continue;
      let offset=0;
      for(const line of node.data.split("\n")){
        if(header(line))return;
        const make=(from,to,note,fix)=>({node,from:offset+from,to:offset+to,note,fix,
          sample:line.slice(Math.max(0,from-22),Math.min(to+22,from+85))});
        // Ignore URLs, mailboxes and placeholders, preserving source offsets.
        const clean=line.replace(/\S+/gu,s=>/@|:\/\/|www\.|\{\{/iu.test(s)?" ".repeat(s.length):s);
        const found=[];
        languageChecks(clean,line,make,found);
        for(const m of clean.matchAll(/(?<![\p{L}\p{N}_-])(\p{L}{2,})[ \t\u00a0]+\1(?![\p{L}\p{N}_-])/giu)){
          const end=m.index+m[0].length;
          if(line.slice(m.index,end)===m[0])found.push(make(m.index,end,tr("Doppeltes Wort"),m[1]));
        }
        for(const m of line.matchAll(/\p{L}([ \t\u00a0]+)(?=[,.!?])/gu)){
          if(clean[m.index]===" " || (I18n.code==="fr" && /[!?]/.test(line[m.index+m[0].length])))continue;
          found.push(make(m.index+m[0].length-m[1].length,m.index+m[0].length,tr("Leerzeichen vor Satzzeichen"),""));
        }
        for(const m of clean.matchAll(/[^.!?]+/gu)){
          if((m[0].match(/\p{L}+/gu)||[]).length>30)found.push(make(m.index,m.index+m[0].length,tr("Langer Satz · Aufteilen prüfen")));
        }
        yield* found.filter(x=>!custom.has(fold(node.data.slice(x.from,x.to)))).sort((a,b)=>a.from-b.from);
        offset+=line.length+1;
      }
    }
  }
  function reviewButton(editor,tools){
    editor.spellcheck=state.prefs.writing_assist?.spell!==false;
    editor.lang=I18n.code;
    editor.addEventListener("beforeinput",e=>{
      if(!e.cancelable||e.isComposing||e.inputType!=="insertText"||!/^ $/.test(e.data))return;
      const selection=window.getSelection();
      if(!selection?.isCollapsed||!selection.rangeCount)return;
      const n=selection.anchorNode,i=selection.anchorOffset;
      if(n?.nodeType!==3||!editor.contains(n)||n.parentElement.closest("blockquote,a,code,pre,[contenteditable=false]"))return;
      const key=n.data.slice(0,i).match(/(?:^|\s)([^\s@/:=]+)$/u)?.[1];
      if(!key)return;
      for(const rule of (state.prefs.options134?.rules||"").split(/\r?\n/)){
        const pos=rule.indexOf("="),replacement=rule.slice(pos+1).trim();
        if(pos<=0||key!==rule.slice(0,pos).trim()||!replacement)continue;
        selection.setBaseAndExtent(n,i-key.length,n,i);
        if(document.execCommand("insertText",false,replacement+" "))e.preventDefault();
        else selection.collapse(n,i);
        break;
      }
    });
    const inline=editor.closest(".inline-reply");
    let panel,iterator;
    function close(){
      panel?.remove();panel=iterator=null;
      toggle.setAttribute("aria-expanded","false");
    }
    function next(){
      if(!enabled(editor))return close();
      const issue=iterator.next().value;
      const title=el("strong","",issue?.note||tr("Keine weiteren Hinweise."));
      const message=el("div","writing-note");
      message.append(title);
      panel.replaceChildren(message);
      if(issue){
        const {node,from,to,fix,sample}=issue;
        const source=node.data;
        message.append(el("span","",sample));
        const select=()=>{
          if(!enabled(editor)||!editor.contains(node)||source!==node.data||node.parentElement.closest(skip))return false;
          editor.focus({preventScroll:true});
          getSelection().setBaseAndExtent(node,from,node,to);
          const range=getSelection().getRangeAt(0), bounds=editor.getBoundingClientRect();
          const rect=range.getBoundingClientRect();
          if(rect.top<bounds.top || rect.bottom>bounds.bottom)editor.scrollTop+=rect.top-bounds.top-20;
          return true;
        };
        if(!select())return close();
        if(fix!==undefined){
          const apply=button(fix?tr("Ersetzen durch „{word}“",{word:fix}):tr("Leerzeichen entfernen"),"check",()=>{
            if(!select())return close();
            close();
            if(fix)document.execCommand("insertText",false,fix);
            else document.execCommand("delete");
          });
          apply.classList.add("writing-apply");panel.append(apply);
        }
        panel.append(button(tr("Überspringen"),"",next,"writing-skip"));
      }
      panel.append(ib(tr("Schließen"),"close",()=>{close();editor.focus();}));
    }
    const toggle=ib(tr("Text prüfen"),"check",()=>{
      if(panel)return close();
      if(!enabled(editor))return;
      panel=el("div","writing-review");
      panel.setAttribute("role","status");
      toggle.setAttribute("aria-expanded","true");
      if(inline)inline.querySelector(".inline-format").append(panel);
      else editor.before(panel);
      iterator=issues(editor);next();
    });
    toggle.classList.add("writing-check");
    toggle.setAttribute("aria-expanded","false");
    if(inline)inline.querySelector(".inline-actions").prepend(toggle);
    else tools.append(toggle);
    editor.addEventListener("input",close);
    editor.addEventListener("keydown",ev=>{if(panel && ev.key==="Escape"){ev.preventDefault();close();}});
  }
  function completion(editor,custom){
    const choices=[...new Set([
      ...custom.values(),tr("Mit freundlichen Grüßen"),tr("Vielen Dank für Ihre Nachricht."),
      tr("Vielen Dank für deine Rückmeldung."),tr("Ich freue mich auf Ihre Antwort."),
      tr("Für Rückfragen stehe ich gerne zur Verfügung."),tr("Guten Morgen"),tr("Viele Grüße")
    ])];
    // Load the user's own templates only after opt-in. Never mine sent mail,
    // message bodies, previous drafts or another profile.
    call("organizer",{table:"message_templates"}).then(rows=>{
      if(!enabled(editor))return;
      for(const row of rows){
        if(!row.body||row.body.length>4000)continue;
        const text=ComposeTools.readTemplate(row.body).text.split(/[\r\n]/,1)[0].trim();
        if(text.length>4&&text.length<=150&&!/[{}<>@]|https?:\/\//i.test(text))choices.push(text);
      }
    }).catch(()=>{});
    let active=null,tip;
    function clear(){
      tip?.remove();active=tip=null;
    }
    function current(){
      const s=getSelection();
      return active && enabled(editor) && document.activeElement===editor && s?.isCollapsed &&
        s.anchorNode===active.node && s.anchorOffset===active.offset && active.node.data===active.text;
    }
    function show(e){
      clear();
      if(e.isComposing||e.inputType!=="insertText"||!enabled(editor)||document.activeElement!==editor)return;
      const s=getSelection(),node=s?.anchorNode,offset=s?.anchorOffset;
      if(!s?.isCollapsed||node?.nodeType!==Node.TEXT_NODE||!editor.contains(node)||
         node.parentElement.closest(skip+",td,th")||(node.data[offset]&&!/\s/.test(node.data[offset])))return;
      const left=node.data.slice(Math.max(0,offset-160),offset).split("\n").pop();
      if(!left||header(left)||/@|:\/\/|www\./i.test(left.split(/\s/).pop()))return;
      const word=left.match(/(?:^|\s)(\p{L}+)$/u)?.[1];
      let insert=word && custom.get(fold(word)), remove=insert?word.length:0, prefix=0;
      if(!insert){
        const lower=fold(left);
        let best=3;
        for(const choice of choices){
          const start=fold(choice);
          for(let index=lower.lastIndexOf(start.slice(0,3));index>=0;){
            const n=left.length-index;
            if(n>best && n<choice.length && (!index||/\s/.test(left[index-1]))&&start.startsWith(lower.slice(index))){
              insert=choice.slice(n);best=prefix=n;
            }
            if(!index)break;
            index=lower.lastIndexOf(start.slice(0,3),index-1);
          }
        }
      }
      if(!insert||insert===word)return;
      // Replace the typed prefix with itself plus the completion so that
      // native undo restores the prefix, not the entire typed paragraph.
      active={node,offset,text:node.data,insert:node.data.slice(offset-prefix,offset)+insert,remove:remove||prefix};
      tip=el("div","writing-completion");
      tip.setAttribute("role","status");
      tip.append(el("span","",insert),el("kbd","","Tab"),el("kbd","","Esc"));
      editor.after(tip);
      const caret=s.getRangeAt(0).getBoundingClientRect();
      tip.style.left=Math.max(4,Math.min(caret.left,innerWidth-tip.offsetWidth-8))+"px";
      tip.style.top=Math.max(4,caret.bottom+tip.offsetHeight+6<innerHeight?caret.bottom+4:caret.top-tip.offsetHeight-4)+"px";
    }
    editor.addEventListener("input",show);
    for(const ev of ["blur","pointerdown","compositionstart","scroll"])editor.addEventListener(ev,clear);
    editor.addEventListener("keydown",e=>{
      if(!active)return;
      if(!current()||e.isComposing||e.defaultPrevented||e.ctrlKey||e.altKey||e.metaKey||e.shiftKey)return clear();
      if(e.key==="Escape"){e.preventDefault();e.stopPropagation();clear();return;}
      if(e.key!=="Tab")return clear();
      const {node,offset,remove,insert}=active;
      clear();
      e.preventDefault();e.stopPropagation();
      if(remove)getSelection().setBaseAndExtent(node,offset-remove,node,offset);
      document.execCommand("insertText",false,insert);
      clear();
    });
  }
  return {reviewButton,completion,mentionsAttachment};
})();
