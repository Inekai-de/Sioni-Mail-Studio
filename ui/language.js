"use strict";

// Only application-owned source strings go through this catalog. Messages, addresses,
// folder paths and other user data are inserted by the caller after translation.
const I18n = (() => {
  const languages = {de:"Deutsch", en:"English", es:"Español", fr:"Français", it:"Italiano", pt:"Português"};
  const locales = {de:"de-DE", en:"en-GB", es:"es-ES", fr:"fr-FR", it:"it-IT", pt:"pt-PT"};
  const observers = new Set();
  let pack = window.SIONI?.languagePack || {code:"de"};
  if (!Object.hasOwn(languages, pack.code)) pack = {code:"de"};
  document.documentElement.lang = pack.code;

  function translate(source, values, context) {
    if (typeof source !== "string") return source;
    const key = source.trim();
    const target = (context && pack.messages?.[key + '#' + context]) || pack.messages?.[key];
    let text = typeof target === "string" ? source.slice(0,source.indexOf(key)) + target + source.slice(source.indexOf(key)+key.length) : source;
    if (values) text = text.replace(/\{(\w+)\}/g, (token, name) => Object.hasOwn(values,name) ? String(values[name]) : token);
    return text;
  }

  function html(source) {
    if (pack.code === "de") return source;
    // The caller passes a literal fragment, before any personal data is appended.
    const escape = s => s.replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;").replace(/"/g,"&quot;").replace(/'/g,"&#39;");
    const local = value => {
      const raw = value.replaceAll("&amp;","&");
      const text = translate(raw);
      return text === raw ? value : escape(text);
    };
    return source.replace(/(\b(?:aria-label|title|placeholder|data-placeholder|alt)\s*=\s*)(["'])(.*?)\2/gi,
      (_, name, q, v) => name+q+local(v)+q)
      .replace(/(^|>)([^<>]+)(?=<|$)/g, (_, start, v) => start+local(v));
  }

  function table(create) {
    const output = create();
    observers.add(() => {
      const fresh = create();
      if (Array.isArray(output)) output.splice(0,output.length,...fresh);
      else if (output instanceof Map) {output.clear(); for(const [key,value] of fresh) output.set(key,value);}
      else Object.assign(output,fresh);
    });
    return output;
  }
  function formatter(Type, options) {
    let fmt = new Type(locales[pack.code],options);
    observers.add(() => {fmt = new Type(locales[pack.code],options);});
    return {
      format: value => fmt.format(value),
      formatRange: (a,b) => fmt.formatRange(a,b),
      compare: (a,b) => fmt.compare(a,b),
    };
  }
  const numberFormat = formatter(Intl.NumberFormat);
  let plurals = new Intl.PluralRules(locales[pack.code]);
  observers.add(() => { plurals = new Intl.PluralRules(locales[pack.code]); });
  const number = value => numberFormat.format(value);
  function counted(value, singular, plural) {
    return translate(plurals.select(value) === "one" ? singular : plural, {count: number(value)});
  }
  function staticDocument() {
    const sources = [];
    for (const el of document.querySelectorAll("#app-lock-screen h1,#app-lock-screen label,#app-lock-screen small,#app-lock-screen button,#dialog .cancel,#dialog .submit,#dialog .close")) {
      for (const n of el.childNodes) if(n.nodeType===Node.TEXT_NODE && n.nodeValue.trim()) sources.push([n,"",n.nodeValue]);
      for (const a of ["title","aria-label"]) if(el.hasAttribute(a)) sources.push([el,a,el.getAttribute(a)]);
    }
    const render = () => {
      for (const [node,attr,source] of sources) {
        if(attr) node.setAttribute(attr,translate(source)); else node.nodeValue=translate(source);
      }
    };
    render();observers.add(render);
  }
  function apply(value) {
    if (!value || !Object.hasOwn(languages,value.code) || value.code===pack.code) return false;
    pack=value;
    if(window.SIONI) window.SIONI.languagePack=value;
    document.documentElement.lang = value.code;
    for(const refresh of observers) refresh();
    return true;
  }
  function chooser(parent, save) {
    const countries = new Intl.DisplayNames([locales[pack.code]], {type:"region"});
    const items = Object.entries(languages).map(([code, name]) => {
      const region = locales[code].split("-")[1];
      return {value:code, name, lang:locales[code], region, detail:countries.of(region)};
    });
    SettingsChoice.create(parent, {
      id: "ui-language",
      label: translate("Anzeigesprache"),
      hint: translate("Die Auswahl gilt sofort im Hauptfenster und für neu geöffnete Fenster."),
      items,
      current: () => pack.code,
      save,
      preview: item => {
        const flag = document.createElement("span");
        flag.className = "language-flag";
        flag.dataset.region = item.region;
        return flag;
      },
    });
  }
  function progress(message, step) {
    if (typeof step?.importFolder === "string")
      return translate("{folder} · {count} übernommen", {folder: step.importFolder, count: number(step.importedCount)});
    if (step?.literalLabel) return message;
    if (!message || pack.code==="de") return message;
    if (Object.hasOwn(pack.messages||{},message)) return translate(message);
    for (const prefix of ["Verbinde mit ", "Outlook übernimmt "]) {
      if (message.startsWith(prefix)) return translate(prefix+"{target}",{target:message.slice(prefix.length)});
    }
    const separator=message.indexOf(" · ");
    if (separator>0) {
      const prefix=message.slice(0,separator);
      if (["Nachrichtenstatus abgleichen","IMAP-Ordner lesen","Inhalte lokal gesichert","Inhalte lokal sichern"].includes(prefix))
        return translate(prefix)+message.slice(separator);
    }
    return message;
  }
  const keyAddressErrors = [
    [/^Für (.+) fehlt ein bestätigter OpenPGP-Schlüssel\.$/, "Für {address} fehlt ein bestätigter OpenPGP-Schlüssel."],
    [/^Der Schlüssel für (.+) kann nicht zum Verschlüsseln verwendet werden\.$/, "Der Schlüssel für {address} kann nicht zum Verschlüsseln verwendet werden."],
    [/^Für (.+) fehlt ein bestätigtes S\/MIME-Zertifikat\.$/, "Für {address} fehlt ein bestätigtes S/MIME-Zertifikat."],
    [/^Das Zertifikat für (.+) ist für diese Nachricht ungültig\.$/, "Das Zertifikat für {address} ist für diese Nachricht ungültig."],
  ];
  const diagnosticTemplates = [
    "„{subject}“ ist beim POP3-Anbieter nicht mehr vollständig abrufbar. Das Postfach bleibt bei POP3.",
    "Tabelle {t} fehlt.",
    "„{email}“ ist keine gültige E-Mail-Adresse.",
    "Prüfsumme stimmt nicht: {name}",
    "Für {value1} fehlt der erste Kalenderabgleich.",
    "Versendet. Lokale Kopie fehlgeschlagen: {e}",
    "Versendet. Antwortkontakte konnten nicht gespeichert werden. {e}",
    "Diese Sammlung unterstützt keine {value1}.",
    "Bildserver meldet {value1}",
    "Der Update-Server meldet HTTP {code}.",
    "Ordner konnte nicht beim Anbieter angelegt werden: {e}",
    "Kein lokaler Filter antwortet auf Port {port}.",
    "Bitte die Desktop-App für {p} registrieren und deren Client-ID eingeben.",
    "Versand unklar. Vor erneutem Senden im Postfach prüfen. {e}",
    "Outlook konnte {name} nicht ausführen.",
    "Der POP3-Server unterstützt {cmd} nicht.",
    "Datei nicht lesbar: {value1}",
    "„{value1}“ (UID {uid}) konnte nicht vollständig geladen werden",
    "In „{subject}“ fehlt eine lokale Datei. Bitte den Datenordner und den Schutzverlauf prüfen",
    "Der lokale Anhang in „{subject}“ ist unvollständig. Bitte den Datenordner prüfen.",
    "Das lokale Original von „{subject}“ hat sich verändert. Bitte die Nachricht im IMAP-Postfach prüfen.",
    "Der Ordner „{name}“ ist zweimal vorhanden. Bitte die Ordner zuerst unter Daten → Importordner zusammenführen zuordnen.",
    "„{subject}“ in „{folder}“ liegt nur als Kopfzeile vor. Das Konto bleibt bei IMAP. Bitte die Nachricht im alten Postfach prüfen und den Wechsel erneut starten.",
    "Unbekannte Aktion: {cmd}",
    "Ungültiger Ordnerpfad in {value1}.",
    "Die CSV-Spalte „{column}“ enthält ungültige Einträge.",
  ].map(key => {
    const fields = [];
    const pattern = key.split(/(\{\w+\})/).map(part => {
      if (part.startsWith("{")) {
        fields.push(part.slice(1, -1));
        return "([\\s\\S]+?)";
      }
      return part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    }).join("");
    return {key, fields, match: new RegExp("^" + pattern + "$")};
  });
  function error(message, depth = 0) {
    if (typeof message!=="string" || pack.code==="de") return message;
    if (Object.hasOwn(pack.messages||{},message.trim())) return translate(message);
    const throttle=/^Zu viele Versuche[.] Bitte noch ([0-9]+) Sekunden warten[.]$/.exec(message);
    if(throttle) return translate("Zu viele Versuche. Bitte noch {seconds} Sekunden warten.",{seconds:throttle[1]});
    for (const [pattern,key] of keyAddressErrors) {
      const match = pattern.exec(message);
      if (match) return translate(key,{address:match[1]});
    }
    const pgpFailure = "OpenPGP konnte den Vorgang nicht abschließen.";
    if (message.startsWith(pgpFailure+" ")) return translate(pgpFailure)+message.slice(pgpFailure.length);
    // Localise Sioni's explanation, retaining the Windows error code and the system's own detail.
    const windows = /^(?:(Die S\/MIME-Signatur konnte nicht bestätigt werden|Entschlüsselung mit den eigenen Windows-Zertifikaten fehlgeschlagen): )?Windows-Zertifikatsdienst meldet (0x[0-9A-F]{8})\. ([\s\S]*)$/.exec(message);
    if (windows) {
      const text = translate("Windows-Zertifikatsdienst meldet {code}. {detail}",{code:windows[2],detail:windows[3]});
      return windows[1] ? translate(windows[1])+": "+text : text;
    }
    for (const entry of diagnosticTemplates) {
      const parts = entry.match.exec(message);
      if (!parts) continue;
      const values = Object.fromEntries(entry.fields.map((field, index) => [field, parts[index+1]]));
      return translate(entry.key, values);
    }
    // Translate recognised local contexts in a chain without changing a server reply or file path.
    const separator=message.indexOf(" · ");
    if(separator>0 && depth<4 && Object.hasOwn(pack.messages || {}, message.slice(0,separator))) {
      return translate(message.slice(0,separator))+" · "+error(message.slice(separator+3),depth+1);
    }
    const colon=message.indexOf(": ");
    if (colon > 0 && depth < 4 && Object.hasOwn(pack.messages || {}, message.slice(0, colon))) {
      return translate(message.slice(0, colon)) + ": " + error(message.slice(colon+2), depth+1);
    }
    return message;
  }
  document.addEventListener("DOMContentLoaded",staticDocument,{once:true});
  return {translate,html,table,formatter,number,counted,apply,chooser,error,progress,
    get code(){return pack.code;}, get locale(){return locales[pack.code];},get help(){return pack.help||{};}};
})();
const tr = I18n.translate;
