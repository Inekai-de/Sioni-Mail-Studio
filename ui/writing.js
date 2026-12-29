"use strict";

// Corrections are made locally, and only while a word separator is being typed.
// A single native edit leaves the previous spelling in the editor's undo history.
const WritingAssist = (() => {
  const builtins = {
    de:{dsa:"das",dasss:"dass",udn:"und",nciht:"nicht",nihct:"nicht",wihtig:"wichtig",
      beriets:"bereits",vieleicht:"vielleicht",villeicht:"vielleicht",vorraus:"Voraus",
      interresse:"Interesse",addresse:"Adresse",adrese:"Adresse",garnicht:"gar nicht",
      erhlaten:"erhalten",rückmeldng:"Rückmeldung",rechung:"Rechnung",rehcnung:"Rechnung",
      freudnlichen:"freundlichen",fruendlichen:"freundlichen",termni:"Termin",bitet:"bitte",
      vieeln:"vielen",anhagn:"Anhang",dnak:"Dank",mti:"mit",grües:"Grüße"},
    en:{teh:"the",recieve:"receive",adress:"address",adn:"and",seperate:"separate",regads:"regards",thnaks:"thanks",pleaes:"please",tommorow:"tomorrow",attachement:"attachment"},
    fr:{bonjor:"bonjour",mercie:"merci",recevoire:"recevoir",cordialemnt:"cordialement",aujourdhui:"aujourd’hui",bientot:"bientôt"},
    es:{gracais:"gracias",salduos:"saludos",tambien:"también",manana:"mañana",respeusta:"respuesta",informacion:"información"},
    it:{graize:"grazie",saluit:"saluti",cordialemnte:"cordialmente",perchè:"perché",rispsota:"risposta",buongirono:"buongiorno"},
    pt:{obrigdo:"obrigado",respsota:"resposta",amanha:"amanhã",mensgaem:"mensagem",tambem:"também",voce:"você"}
  };
  function parsePairs(lines) {
    const pairs = new Map();
    for (const line of lines.split(/\r?\n/)) {
      if (!line.trim()) continue;
      const match = line.match(/^\s*([\p{L}]+)\s*=\s*(.+?)\s*$/u);
      if (!match || !match[2].trim()) return null;
      pairs.set(match[1].toLocaleLowerCase(I18n.locale),match[2].trim());
    }
    return pairs;
  }

  function settings(view, group, setPref, prefs, check, area) {
    const g=group(view,tr("Schreibhilfe"),tr("Die Autokorrektur greift beim Tippen. Mit Strg+Z machst du sie rückgängig."),"edit");
    const options=prefs.writing_assist || {};
    g.insertAdjacentHTML("beforeend",
      check(tr("Rechtschreibprüfung des Systems verwenden"),"writing-spell",options.spell!==false) +
      check(tr("Häufige Tippfehler und eigene Kürzel automatisch ersetzen"),"writing-correct",options.correct) +
      check(tr("Satzanfänge automatisch großschreiben"),"writing-capital",options.capital) +
      check(tr("Lokale Textvorschläge mit Tab übernehmen"),"writing-complete",options.complete===true) +
      area(tr("Eigene Kürzel, eine Zeile pro Ersetzung"),"writing-pairs",options.pairs||"",3));
    const pairs=g.querySelector("#writing-pairs");
    pairs.spellcheck=false;
    pairs.maxLength=4096;
    pairs.placeholder=tr("mfg = Mit freundlichen Grüßen");
    g.append(button(tr("Schreibhilfe speichern"),"check",async()=>{
      const text=pairs.value.trim();
      if (!parsePairs(text)) {
        pairs.focus();
        return notify(tr("Bitte pro Zeile ein Wort und die Ersetzung mit = trennen."));
      }
      const checked=key=>g.querySelector("#writing-"+key).checked;
      await setPref("writing_assist",{spell:checked("spell"),correct:checked("correct"),capital:checked("capital"),complete:checked("complete"),pairs:text});
      notify(tr("Schreibhilfe gespeichert."));
    }));
  }

  function caret(el) {
    if (el instanceof HTMLInputElement) {
      const i=el.selectionStart;
      if (i===null || i!==el.selectionEnd || (el.value[i] && !/\s/.test(el.value[i]))) return;
      return {text:el.value.slice(Math.max(0,i-256),i),start:i<=256,
        select:n=>el.setSelectionRange(i-n,i)};
    }
    const sel=getSelection(), node=sel?.anchorNode, i=sel?.anchorOffset;
    if (!sel?.isCollapsed || node?.nodeType!==Node.TEXT_NODE || !el.contains(node) ||
        node.parentElement.closest('a,code,pre,blockquote,[data-editor-signature],[contenteditable="false"]') ||
        (node.data[i] && !/\s/.test(node.data[i]))) return;
    let child=node;
    while (child.parentNode!==el && !child.previousSibling && !child.parentElement.matches("div,p,li,td"))
      child=child.parentNode;
    return {text:node.data.slice(Math.max(0,i-256),i),
      start:i<=256 && (!child.previousSibling || child.previousSibling.nodeName==="BR"),
      select:n=>sel.setBaseAndExtent(node,i-n,node,i)};
  }

  function install(editor,subject) {
    const prefs=state.prefs.writing_assist || {};
    const dictionary=builtins[I18n.code] || {};
    const custom=parsePairs(String(prefs.pairs||"")) || new Map();
    if (prefs.complete===true) WritingTools.completion(editor,custom);
    let editing=false;
    function correct(e) {
      if (editing || e.defaultPrevented || !e.cancelable || e.isComposing ||
          e.inputType!=="insertText" || !/^[ ,!?;]$/.test(e.data)) return;
      const cursor=caret(e.currentTarget);
      if (!cursor) return;
      const found=cursor.text.match(/(?:^|[\s„“"«(])([\p{L}]+)([.!?,;:]?)$/u);
      if (!found || (!found.index && !cursor.start && found[0]===found[1]+found[2])) return;
      const [,word,punct]=found, key=word.toLocaleLowerCase(I18n.locale);
      const upper=s=>s[0].toLocaleUpperCase(I18n.locale)+s.slice(1);
      const before=cursor.text.slice(0,-word.length-punct.length);
      const sentence=(cursor.start && !before.trim()) || /[.!?]\s+$/u.test(before);
      const shortcut=prefs.correct && custom.get(key);
      let result=shortcut || word;
      if (!shortcut && (word===key || word===upper(key))) {
        if (prefs.correct && Object.hasOwn(dictionary,key)) result=dictionary[key];
        if ((prefs.capital && sentence) || word!==key) result=upper(result);
      }
      if (result===word) return;
      editing=true;
      try {
        cursor.select(word.length+punct.length);
        if (document.execCommand("insertText",false,result+punct+e.data)) e.preventDefault();
        else cursor.select(0);
      } finally { editing=false; }
    }
    for (const el of [editor,subject]) if (el) {
      el.spellcheck=prefs.spell!==false;
      el.lang=I18n.locale;
      if (prefs.correct || prefs.capital) el.addEventListener("beforeinput",correct);
    }
  }

  async function suggest(container,scope) {
    const input=document.getElementById("search"),query=scope.query?.trim();
    if (!query || query.length<4 || query.length>256 || !input || AppLock.locked) return;
    const valid=()=>container.isConnected && state.searchActive && !AppLock.locked &&
      input.value.trim()===query && document.querySelector(".search select")?.value==="mail";
    const result=await call("workspaceSearch",{query,group:"spelling",scope}).catch(()=>null);
    if (!valid()) return;
    for (const variant of result?.spelling||[]) {
      container.append(button(tr("Meintest du „{text}“?",{text:variant}),"search",async()=>{
        if (!valid()) return;
        input.value=variant;
        await input.commitSearch();
      }));
    }
  }
  return {settings,install,suggest};
})();
