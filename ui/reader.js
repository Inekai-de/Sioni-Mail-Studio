"use strict";
const Reader = (() => {
  const tags = new Set(
    "a abbr b big blockquote br caption center code col colgroup dd del div dl dt em figcaption figure font h1 h2 h3 h4 h5 h6 hr i img ins li ol p pre s small span strike strong sub sup table tbody td tfoot th thead tr u ul".split(
      " ",
    ),
  );
  const discard = new Set(
    "script noscript iframe object embed form input select textarea button base link meta template svg math canvas audio video source track applet frame frameset style title head".split(
      " ",
    ),
  );
  const props = new Set(
    "color background background-color font font-family font-size font-weight font-style line-height letter-spacing text-align text-decoration text-decoration-line text-transform white-space vertical-align word-break overflow-wrap display float clear width min-width max-width height min-height max-height margin margin-top margin-right margin-bottom margin-left padding padding-top padding-right padding-bottom padding-left border border-width border-color border-style border-top border-right border-bottom border-left border-radius border-collapse border-spacing table-layout list-style-type direction box-sizing".split(
      " ",
    ),
  );
  const attr = new Set(
    "align valign width height colspan rowspan border cellpadding cellspacing bgcolor color face size class id lang dir title alt".split(
      " ",
    ),
  );
  function cleanCss(css) {
    const out = [];
    for (const key of css) {
      if (!props.has(key)) continue;
      const val = css.getPropertyValue(key);
      if (
        val.length > 300 ||
        /url\s*\(|image\s*\(|image-set|var\s*\(|attr\s*\(|expression|[@\\{};]/i.test(
          val,
        )
      )
        continue;
      out.push(
        key + ":" + val + (css.getPropertyPriority(key) ? " !important" : ""),
      );
    }
    return out.join(";");
  }
  function cleanSheet(raw) {
    if (raw.length > 240000) return "";
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(raw.replace(/@import[^;]*;/gi, ""));
      let remaining = 1200;
      const list = (rules) => {
        let result = "";
        for (const rule of rules) {
          if (--remaining < 0) break;
          if (
            rule.type === CSSRule.STYLE_RULE &&
            rule.selectorText.length < 450 &&
            !/[{}@<>\\]/.test(rule.selectorText)
          ) {
            const css = cleanCss(rule.style);
            if (css) result += rule.selectorText + "{" + css + "}";
          } else if (
            rule.type === CSSRule.MEDIA_RULE &&
            /^[\w\s():.,\-/%]+$/.test(rule.conditionText)
          ) {
            result +=
              "@media " + rule.conditionText + "{" + list(rule.cssRules) + "}";
          }
        }
        return result;
      };
      return list(sheet.cssRules);
    } catch {
      return "";
    }
  }
  function trimHtmlSpace(value) {
    let start = 0, end = value.length;
    const space = /[\t\n\f\r ]/;
    while (start < end && space.test(value[start])) start++;
    while (end > start && space.test(value[end - 1])) end--;
    return value.slice(start, end);
  }
  function htmlHref(value) {
    // Some HTML templates indent absolute links inside the quoted attribute.
    // Preserve the URL itself, including its query and any suspicious interior characters.
    if (value.length > 8192) return value;
    const target = trimHtmlSpace(value);
    return /^https?:\/\//i.test(target) ? target : value;
  }
  function web(url, withMail = false, image = false) {
    if ((!image && url.length > 8192) || /[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/u.test(url)) return "";
    try {
      const u = new URL(url);
      if (
        (u.protocol === "https:" ||
          u.protocol === "http:" ||
          (withMail && u.protocol === "mailto:")) &&
        !u.username &&
        !u.password
      )
        return u.href;
    } catch {}
    return "";
  }
  function markLink(node, target, links) {
    // Only the application can dispatch a link. A frame never navigates to the target.
    node.setAttribute("href", "#");
    node.setAttribute("title", target);
    node.setAttribute("data-sioni-link", String(links.length));
    links.push(target);
  }

  const localPart = "[\\p{L}\\p{N}!#$%&'*+/=?^_\x60{|}~-]+";
  const address = localPart + "(?:\\." + localPart + ")*@(?:[\\p{L}\\p{N}](?:[\\p{L}\\p{N}-]*[\\p{L}\\p{N}])?\\.)+[\\p{L}\\p{N}][\\p{L}\\p{N}-]*";
  const boundary = "(?<![\\p{L}\\p{N}.!#$%&'*+/=?^_\x60{|}~@-])";
  const textLinks = new RegExp(boundary + "((?:https?://|www\\.|mailto:)[^\\s<>\"«»“”„]+|" + address + ")", "giu");
  const emailLinks = new RegExp(boundary + "(" + address + ")", "giu");

  function trimWebEnd(value) {
    const open = {"(":0, "[":0, "{":0}, close = {")":"(", "]":"[", "}":"{"};
    for (const c of value) {
      if (c in open) open[c]++;
      else if (c in close) open[close[c]]--;
    }
    let end = value.length;
    while (end) {
      const c = value[end-1];
      if (c in close && open[close[c]] < 0) open[close[c]]++;
      else if (!".,;:!?'’…".includes(c)) break;
      end--;
    }
    return value.slice(0,end);
  }

  // Inspect the inert source. Never insert sender-controlled nodes into a live document.
  function inspectContent(plain,html) {
    const links=[], seen=new Set(), lines=[];
    const encoder=new TextEncoder(),limit=new Uint8Array(8192);
    let truncated=false,visited=0;
    function add(label,target) {
      if(links.length>=4096){truncated=true;return;}
      const {read}=encoder.encodeInto(target,limit);
      const long=read<target.length;
      if(label.length>2048 || long)truncated=true;
      label=label.slice(0,2048).replace(/[\uD800-\uDBFF]$/,"").replace(/\s+/g," ").trim();
      const url=target.slice(0,read);
      const key=JSON.stringify([label,url]);
      if(seen.has(key))return;
      seen.add(key);
      links.push({label,url,long});
    }
    function scan(text) {
      if(!/[@:]|www\./i.test(text))return;
      for(const match of text.matchAll(textLinks)){
        if(links.length>=4096){truncated=true;break;}
        const label=trimWebEnd(match[0]);
        const target=/^www\./i.test(label)?"https://"+label:
          /^(https?:\/\/|mailto:)/i.test(label)?label:"mailto:"+label;
        add(label,target);
      }
    }
    if(html){
      const template=document.createElement("template");
      template.innerHTML=html;
      const skip=new Set(["style","script","template","noscript","head","title","iframe","object","embed"]);
      const breaks=new Set(["p","br","div","tr","li","section","blockquote","h1","h2","h3","h4","hr","table"]);
      function visit(el,depth,inLink) {
        if(++visited>60000 || depth>100){truncated=true;return;}
        if(el.nodeType===Node.TEXT_NODE){
          lines.push(el.data.replace(/\s+/g," "));
          if(!inLink)scan(el.data);
          return;
        }
        const tag=el.localName;
        if(skip.has(tag))return;
        if(tag==="a" || tag==="area"){
          const href=el.getAttribute("href")??el.getAttribute("xlink:href");
          if(href!==null){
            const label=el.textContent.trim() || el.querySelector("img[alt]")?.getAttribute("alt")
              || el.getAttribute("alt") || el.getAttribute("aria-label") || el.getAttribute("title") || "";
            add(label,htmlHref(href));
            inLink=true;
          }
        }
        if(breaks.has(tag))lines.push("\n");
        if(tag==="img" && el.hasAttribute("alt"))lines.push(el.getAttribute("alt"));
        for(let child=el.firstChild;child;child=child.nextSibling){
          visit(child,depth+1,inLink);
          if(visited>60000)break;
        }
        if(tag==="td" || tag==="th")lines.push(" ");
        if(breaks.has(tag))lines.push("\n");
      }
      visit(template.content,0,false);
    }
    if(plain)scan(plain);
    return {links,text:plain?.trim() || lines.join("").split("\n").map(line=>line.trim()).filter(Boolean).join("\n"),truncated};
  }

  function linkedText(parent, value, links, emailsOnly = false) {
    if (!links || !/[@:]|www\./i.test(value)) { parent.append(value); return; }
    const doc = parent.ownerDocument;
    let offset = 0;
    for (const match of value.matchAll(emailsOnly ? emailLinks : textLinks)) {
      if (links.length >= 4096) break;
      let label = match[0], target;
      if (/^(?:https?:\/\/|www\.|mailto:)/i.test(label)) {
        label = trimWebEnd(label);
        target = /^www\./i.test(label) ? "https://" + label : label;
      } else {
        const at = label.lastIndexOf("@");
        target = "mailto:" + encodeURIComponent(label.slice(0,at)) + label.slice(at);
      }
      const safe = web(target, true);
      if (!safe) continue;
      const link = doc.createElement("a");
      markLink(link, safe, links);
      link.textContent = label;
      parent.append(value.slice(offset,match.index), link);
      offset = match.index + label.length;
    }
    parent.append(value.slice(offset));
  }

  function imageReference(raw) {
    if (!raw) return "";
    const value = trimHtmlSpace(raw);
    if (/^data:image\/(?:png|jpeg|gif|webp);base64,[a-z\d+/=\s]+$/i.test(value)) return value;
    if (!value) return "";
    if (/^cid:/i.test(value)) return value;
    return web(value.startsWith("//") ? "https:" + value : value, false, true);
  }
  function firstImageCandidate(list) {
    // Commas inside a URL belong to it (e.g. CDN resizing parameters).
    // A descriptor or a trailing comma separates srcset candidates.
    if (!list) return "";
    let offset = 0;
    while (offset < list.length) {
      while (offset < list.length && /[,\t\n\f\r ]/.test(list[offset])) offset++;
      const start = offset;
      while (offset < list.length && !/[\t\n\f\r ]/.test(list[offset])) offset++;
      let end = offset;
      while (end > start && list[end - 1] === ",") end--;
      if (end === offset) {
        const next = list.indexOf(",", offset);
        const descriptor = trimHtmlSpace(list.slice(offset, next < 0 ? list.length : next));
        offset = next < 0 ? list.length : next + 1;
        if (descriptor && !/^(?:\d+w|(?:\d+|\d*\.\d+)x)$/.test(descriptor)) continue;
      }
      const url = imageReference(list.slice(start, end));
      if (url) return url;
    }
    return "";
  }
  function imageSource(img) {
    const src = imageReference(img.getAttribute("src"));
    // Lazy-loading templates often put an inline 1x1 GIF or PNG in src.
    if (src && !/^data:image\/(?:gif;base64,R0lGOD[dl]hAQABA|png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB)/.test(src))
      return src;
    return imageReference(img.getAttribute("data-src")) ||
      imageReference(img.getAttribute("data-original")) ||
      firstImageCandidate(img.getAttribute("data-srcset")) ||
      firstImageCandidate(img.getAttribute("srcset")) || src;
  }
  // Only extend the clickable area of a single, visible, already validated
  // button to its own table-cell padding. Never guess a URL from sender code.
  function buttonLink(element) {
    const direct = element?.closest?.("a[data-sioni-link]");
    if (direct) return direct;
    if (element?.localName !== "td" || element.childElementCount !== 1) return null;
    const candidate = element.firstElementChild;
    if (!candidate.matches("a[data-sioni-link]") ||
        Array.from(element.childNodes).some(n => n !== candidate && n.textContent.trim())) return null;
    const view = element.ownerDocument.defaultView;
    const bounds = candidate.getBoundingClientRect();
    const style = view.getComputedStyle(candidate);
    return bounds.width > 0 && bounds.height > 0 && style.visibility === "visible" &&
      (candidate.textContent.trim() || candidate.querySelector("img")) ? candidate : null;
  }
  function printSymbol(img, source) {
    // Sender-provided labels and filenames are hints for print layout only.
    // Do not infer the meaning of arbitrary pictures or modify their bytes.
    const name = /^data:/i.test(source) ? "" : source.split(/[?#]/,1)[0].split("/").pop();
    const hints = [img.getAttribute("alt"),img.getAttribute("title"),name].join(" ");
    if (/(?:^|[^a-z])(?:qr(?:[ _-]?code)?|data[ _-]?matrix|aztec|abholcode)(?:[^a-z]|$)/i.test(hints)) return "matrix";
    if (/(?:^|[^a-z])(?:bar[ _-]?code|strichcode|code[ _-]?(?:128|39)|ean[ _-]?(?:8|13))(?:[^a-z]|$)/i.test(hints)) return "linear";
    return "";
  }
  function sanitize(raw, cids = {}, activeLinks = null, printing = false) {
    const input = document.createElement("template");
    input.innerHTML = raw;
    const work = document.implementation.createHTMLDocument("");
    const parent = work.createElement("div");
    let css = "", colored = false;
    const urls = [],
      indices = new Map(),
      omitted = new Set(),
      links = [];
    const resource = (node, attrName, value) => {
      if (!value) return;
      const inline = (data) => {
        if (attrName === "background" && /^data:image\/(?:png|jpeg|gif|webp);base64,[a-z\d+/=\s]+$/i.test(data)) {
          // background= is ignored on divs and other modern mail layouts.
          node.style.backgroundImage = 'url("' + data.replace(/\s/g,"") + '")';
        } else if (attrName === "src") node.setAttribute("src", data);
      };
      if (/^cid:/i.test(value)) {
        let key = value.slice(4).trim().replace(/^<|>$/g, "").toLowerCase();
        try {
          key = decodeURIComponent(key).toLowerCase();
        } catch {}
        if (cids && Object.hasOwn(cids, key) && cids[key]) inline(cids[key]);
        return;
      }
      if (/^data:/i.test(value)) {
        inline(value);
        return;
      }
      let i = indices.get(value);
      if (i === undefined) {
        i = urls.length;
        urls.push(value);
        indices.set(value, i);
      }
      node.setAttribute(
        attrName === "src" ? "data-sioni-image" : "data-sioni-background",
        String(i),
      );
    };
    function visit(src, dest) {
      if (src.nodeType === 3) {
        if (activeLinks === true && !dest.closest("a")) linkedText(dest, src.nodeValue, links);
        else dest.append(work.createTextNode(src.nodeValue));
        return;
      }
      if (src.nodeType !== 1) return;
      const t = src.localName.toLowerCase();
      if (t === "style") {
        css += cleanSheet(src.textContent || "");
        return;
      }
      if (t === "head") {
        for (const sheet of src.querySelectorAll("style"))
          css += cleanSheet(sheet.textContent || "");
        return;
      }
      // Some senders put a button inside a normal anchor. Keep its label
      // and safe presentation, but never its form, handlers or submission.
      const buttonLabel = t === "button" && dest.closest?.("a[data-sioni-link]");
      if (discard.has(t) && !buttonLabel) return;
      let target = dest;
      if (tags.has(t) || buttonLabel) {
        target = work.createElement(buttonLabel || (t === "a" && activeLinks === false) ? "span" : t);
        dest.append(target);
        for (const a of src.attributes) {
          if (attr.has(a.name) && a.value.length <= 1000)
            target.setAttribute(a.name, a.value);
        }
        const style = cleanCss(src.style);
        if (style) target.setAttribute("style", style);
        if (target.hasAttribute("color") || target.hasAttribute("bgcolor") ||
            target.style.color || target.style.backgroundColor || src.hasAttribute("background"))
          colored = true;
        if (t === "a" && activeLinks !== false) {
          const h = web(htmlHref(src.getAttribute("href") || ""), true);
          if (h) markLink(target, h, links);
        }
        if (t === "img") {
          const image = imageSource(src);
          resource(target, "src", image);
          const symbol = printing && printSymbol(src,image);
          if (symbol) target.setAttribute("data-sioni-symbol",symbol);
        }
        const cssImage = (src.style.backgroundImage || "").match(
          /^url\((?:"([^"]+)"|'([^']+)'|([^"'()]+))\)$/i,
        );
        const background = imageReference(src.getAttribute("background")) ||
          imageReference(cssImage && (cssImage[1] || cssImage[2] || cssImage[3]));
        if (background) resource(target, "background", background);
      }
      return target;
    }
    // An iterative walk keeps deeply nested newsletters intact without
    // recursing or silently losing the pictures at the end of long mail.
    const stack = [{nodes:input.content.childNodes, dest:parent, at:0}];
    while (stack.length) {
      const cursor = stack[stack.length - 1];
      if (cursor.at >= cursor.nodes.length) { stack.pop(); continue; }
      const node = cursor.nodes[cursor.at++];
      const dest = visit(node, cursor.dest);
      if (dest && node.childNodes.length) stack.push({nodes:node.childNodes, dest, at:0});
    }
    // Only detached, allowlisted nodes enter the frame. No sender markup enters the application document.
    return {
      markup: parent.innerHTML,
      colored: colored || /(?:^|[;{])\s*(?:color|background(?:-color)?)\s*:/i.test(css),
      css: css.replace(/</g, ""),
      urls,
      omitted: omitted.size,
      links,
    };
  }
  function doc(clean, transparent = false) {
    const paper = transparent ? "transparent" : "#fff";
    const night = 'html[data-sioni-dark="1"]', amber = 'html[data-sioni-dark="amber"]';
    const darkCanvas = !transparent ? "" : "@media screen{" + (clean.colored ?
      night + "," + amber + "{background:#e2e2e2}" :
      night + "{color-scheme:dark;background:#000;color:#eee;--mail-link:#9ed6ff}" +
      amber + "{color-scheme:dark;background:#181818;color:#f1efeb;--mail-link:#ffdb83}" +
      night + " body," + amber + " body{color:inherit}" +
      night + " a," + amber + " a{color:var(--mail-link)}") + "}";
    const html = transparent ? '<html data-sioni-dark="' + Appearance.documentTone() + '">' : "<html>";
    return (
      '<!doctype html>' + html + '<head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src \'none\'; img-src data: blob:; style-src \'unsafe-inline\'; form-action \'none\'; base-uri \'none\'"><meta name="referrer" content="no-referrer"><meta name="viewport" content="width=device-width,initial-scale=1"><style>html{color-scheme:light}body{background:' + paper + ';color:#20252a;font:15px/1.45 Segoe UI,Arial,sans-serif;margin:12px;overflow-wrap:break-word}img{max-width:100%}table{max-width:100%}pre{white-space:pre-wrap}a{color:#075dac}' +
      darkCanvas + clean.css + (transparent ? ReaderTools.highlightStyle : "") +
      "</style></head><body>" +
      clean.markup +
      "</body></html>"
    );
  }
  const headerViews = new WeakMap();
  function headerState(container, id) {
    let view = headerViews.get(container);
    if (!view || view.id !== id) {
      view = {id, open:false, text:null, pending:null};
      headerViews.set(container, view);
    }
    return view;
  }
  async function copyHeader(text) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const field = document.createElement("textarea");
      field.className = "clipboard-source";
      field.value = text;
      const previous = document.activeElement;
      (document.querySelector("dialog[open]") || document.body).append(field);
      field.focus({preventScroll:true});
      field.select();
      const supply = (e) => {
        e.preventDefault();
        e.clipboardData.setData("text/plain", text);
      };
      document.addEventListener("copy", supply);
      let copied;
      try { copied = document.execCommand("copy"); }
      finally {
        document.removeEventListener("copy", supply);
        field.remove();
        previous?.focus({preventScroll:true});
      }
      if (!copied) throw Error(I18n.translate("Kopieren war nicht möglich. Markiere den Header und drücke Strg+C."));
    }
    notify(I18n.translate("Original-Header kopiert."));
  }
  function headerPanel(view, initiallyOpen = false, auth = "") {
    const details = document.createElement("details");
    details.className = "original-header";
    const summary = document.createElement("summary");
    summary.innerHTML = icon("chevron_right") + I18n.html("<span>Original-Header</span>");
    const tools = document.createElement("div");
    tools.className = "header-actions";
    const status = document.createElement("span");
    status.setAttribute("role","status");
    const copy = button(I18n.translate("Header kopieren"), "copy", () => copyHeader(view.text));
    const retry = button(I18n.translate("Erneut laden"), "refresh", () => load());
    retry.hidden = true;
    copy.disabled = true;
    tools.append(copy, status, retry);
    const pre = document.createElement("pre");
    pre.className = "original-header-text";
    pre.tabIndex = 0;
    pre.setAttribute("aria-label",I18n.translate("Vollständiger Original-Header"));
    details.append(summary);
    if(auth==="pass" || auth==="fail"){
      const report=document.createElement("p");
      report.textContent=tr(auth==="pass"?"Der Postfachanbieter hat die Absenderdomain bestätigt.":"Dein Postfachanbieter konnte die Absenderdomain nicht bestätigen.");
      details.append(report);
    }
    details.append(tools, pre);
    async function load() {
      retry.hidden = true;
      try {
        if (view.text === null) {
          status.textContent = I18n.translate("Header wird geladen …");
          view.pending ||= call("originalHeaders", {id:view.id})
            .then((text) => { view.text = text; })
            .finally(() => { view.pending = null; });
          await view.pending;
        }
        if (!details.isConnected) return;
        pre.textContent = view.text;
        status.textContent = view.text ? "" : I18n.translate("Diese Nachricht enthält keine Kopfzeilen.");
        copy.disabled = !view.text;
      } catch (err) {
        if (!details.isConnected) return;
        status.textContent = err.message;
        copy.disabled = true;
        retry.hidden = false;
      }
    }
    details.ontoggle = () => {
      if (!details.isConnected) return;
      view.open = details.open;
      if (details.open) load();
    };
    details.open = initiallyOpen || view.open;
    return details;
  }
  let epoch = 0;
  let refreshCurrentPolicy = null;
  async function refreshPolicy() {
    if (refreshCurrentPolicy) await refreshCurrentPolicy();
  }
  let readIntent = 0;
  let releaseVisibility = null;
  function cancelAutoRead() {
    readIntent++;
    releaseVisibility?.();
    releaseVisibility = null;
  }
  function stop() {
    if (typeof MailSpeech !== "undefined") MailSpeech.stop();
    MailPictures.reset();
    ReaderTools.stop();
    epoch++;
    cancelAutoRead();
  }
  async function show(container, id, options = {}) {
    if (typeof MailSpeech !== "undefined") MailSpeech.stop();
    const mine = ++epoch;
    MailPictures.reset();
    ReaderTools.stop();
    refreshCurrentPolicy = null;
    if (options.intent === undefined) cancelAutoRead();
    const intent = options.intent ?? readIntent;
    if (!id) {
      headerViews.delete(container);
      if (mode === "main") mailListBack();
      delete container.dataset.messageId;
      container.replaceChildren(
        emptyState("mail", I18n.translate("Wähle eine Nachricht aus.")),
      );
      return;
    }
    container.dataset.messageId = String(id);
    let m = options.message || (await call("message", { id }));
    if (epoch !== mine || !container.isConnected || !m) return;
    const valid = () => mine === epoch && container.isConnected;
    const activeLinks = m.folder_kind !== "junk" && !m.links_blocked;
    let policyRequest = 0;
    refreshCurrentPolicy = async (loadImagesOnce = false) => {
      const request = ++policyRequest;
      const current = () => valid() && !AppLock.locked && request === policyRequest;
      if (!current()) return;
      const next = await call("mailContentPolicy",{id});
      if (!current() || !next) return;
      const changedTrust = next.trusted_source !== m.trusted_source ||
        !!next.skip_link_comparison !== !!m.skip_link_comparison;
      if (changedTrust) {
        // The local message carries fresh screening. Never merge its outer policy
        // into a previously decrypted body or carry over a one-time image grant.
        const fresh = await call("message", {id});
        if (!current() || !fresh || String(fresh.id) !== String(id)) return;
        const scrollTop = container.querySelector(".mailbody")?.contentDocument?.scrollingElement?.scrollTop ??
          container.querySelector(".mailtext")?.scrollTop;
        return show(container,id,{message:fresh,fetch:false,mark:false,scrollTop});
      }
      if ((m.smime_opened && (!m.smime_signature?.trusted || !next.explicitly_trusted)) ||
          ((m.pgp_opened || m.smime_opened) && m.screening?.warn)) next.auto_images = false;
      if (!loadImagesOnce && next.links_blocked === m.links_blocked && next.auto_images === m.auto_images &&
          next.image_sender_allowed === m.image_sender_allowed && next.folder_kind === m.folder_kind) return;
      await show(container,id,{message:{...m,...next},fetch:false,mark:false,loadImagesOnce});
    };
    const bodyLinks = activeLinks ? [] : null;
    function bindLinks(node, targets) {
      if (!activeLinks) return;
      node.addEventListener("click", event => {
        const link = buttonLink(event.target);
        if (!link) return;
        event.preventDefault();
        const url = targets[Number(link.dataset.sioniLink)];
        if (!url || !valid()) return;
        const label = link.innerText?.trim() || link.querySelector("img")?.alt || "";
        const privateWarning = !!(m.pgp_opened || m.smime_opened) && !!m.screening?.warn;
        MailGuard.openLink(id, url, label, privateWarning, valid, m.account_id).catch(showError);
      });
    }
    const revision = options.revision ?? m.read_revision;
    function contentDisplayed(content) {
      if (options.scrollTop && valid()) {
        const scroller = content.contentDocument?.scrollingElement || content;
        scroller.scrollTop = options.scrollTop;
      }
      if (mode !== "reader" || !options.mark || intent !== readIntent || !valid() ||
          ["drafts", "outbox"].includes(m.folder_kind)) return;
      let visible=false;
      function checkVisibility() {
        if (!visible || !valid() || readIntent !== intent || document.hidden || !document.hasFocus() ||
            AppLock.locked || !content.isConnected || content.closest("[inert]") || document.querySelector("dialog[open]")) return;
        const bounds=content.getBoundingClientRect();
        if(bounds.right<=0 || bounds.left>=innerWidth || bounds.bottom<=0 || bounds.top>=innerHeight) return;
        cancelAutoRead();
        MailNavigation.rememberMail(id);
        call("markDisplayedRead", {id,revision,view:"reader"}).catch(showError);
      }
      // Observe the rendered body, not an always-visible toolbar or the surrounding window.
      const observer=new IntersectionObserver(entries=>{
        const entry=entries[entries.length-1];
        visible=entry.isIntersecting && entry.intersectionRect.width>0 && entry.intersectionRect.height>0;
        checkVisibility();
      });
      observer.observe(content);
      document.addEventListener("visibilitychange",checkVisibility);
      document.addEventListener("close",checkVisibility,true);
      window.addEventListener("focus",checkVisibility);
      releaseVisibility=()=>{
        observer.disconnect();
        document.removeEventListener("visibilitychange",checkVisibility);
        document.removeEventListener("close",checkVisibility,true);
        window.removeEventListener("focus",checkVisibility);
      };
    }
    const root = document.createElement("div");
    root.className = "reader standalone-reader";
    const bar = document.createElement("div");
    bar.className = "toolbar";
    if (mode === "main") bar.append(button(I18n.translate("Zur Nachrichtenliste"), "chevron_left", mailListBack, "reader-back"));
    const add = (name, ico, fn) => bar.append(button(name, ico, fn));
    const compose = (type) => {
      const foot=container.querySelector(".replyfoot");
      if(type==="reply" && foot && InlineReply.enabled(m)) return InlineReply.expand(foot,m);
      return type==="reply" ? InlineReply.regular(m) : openComposer(type,m);
    };
    if (m.folder_kind === "outbox") {
      add(I18n.translate("Versand bearbeiten"), "clock", () => MailTools.outboxMenu(m));
      const info = document.createElement("small");
      info.textContent = MailTools.summary(m);
      bar.append(info);
    } else {
      if (m.folder_kind === "drafts") {
        add(I18n.translate("Entwurf bearbeiten"), "edit", () => compose("draft"));
      } else {
        add(I18n.translate("Antworten"), "reply", () => compose("reply"));
        add(I18n.translate("Allen antworten"), "reply_all", () => compose("replyAll"));
        add(I18n.translate("Weiterleiten"), "forward", () => compose("forward"));
      }
      add(I18n.translate("Archivieren"), "archive", () => mailAction("archive", null, [id]));
      Deletion.readerActions(bar,m);
      if (m.folder_kind !== "drafts" && m.folder_kind !== "sent") {
        const mark = button(
          m.folder_kind === "junk" ? I18n.translate("Kein Spam") : I18n.translate("Als Spam markieren"),
          m.folder_kind === "junk" ? "check" : "spam",
          async () => {
            const next = mark.dataset.spam !== "undo";
            await spamAction([id], next);
            if (valid())
              await show(container, id, { mark: false, fetch: false });
          },
        );
        Workflows.spamButton(mark, m.folder_kind);
        bar.append(mark);
        if(m.folder_kind==="junk" && m.sender) add(tr("Absender immer zulassen"),"shield",()=>alwaysAllowSpamSender(id));
      }
      bar.append(ib(I18n.translate("Drucken …"),"print",()=>call("window",{mode:"print",seed:{id,action:"print"}})),ib(I18n.translate("Als PDF speichern …"),"download",()=>call("window",{mode:"print",seed:{id,action:"pdf"}})));
      bar.append(spacer(), Workflows.readerButton(m), Workflows.starButton(m), ib(I18n.translate("Favoritenfarbe wählen"),"chevron_down",()=>MailFavorites.choose([m.id])));
      bar.append(
        ib(I18n.translate("Weitere Aktionen"), "more", async () => {
          const marks = await call("mailMarks", { id });
          if (!marks) throw Error(I18n.translate("Diese Nachricht existiert nicht mehr."));
          const filing = await call("attention", { id });
          messageMenu({ ...m, ...marks, ...filing }, [id]);
        }),
      );
    }
    const finder = ReaderTools.finder(root);
    if (m.body_state === "full" && (m.pgp_kind !== "encrypt" || m.pgp_opened) && (!m.smime_kind || m.smime_opened)) {
      if (typeof MailSpeech !== "undefined")
        bar.insertBefore(MailSpeech.reader(root,valid),bar.querySelector(".spacer"));
      bar.insertBefore(finder.toggle,bar.querySelector(".spacer"));
      bar.insertBefore(finder.zoom,bar.querySelector(".spacer"));
    }
    root.append(bar,finder.panel);
    const meta = document.createElement("div");
    meta.className = "reader-meta";
    meta.innerHTML =
      "<h1>" +
      esc(m.subject || I18n.translate("(Ohne Betreff)")) +
      '</h1><div class="address">' +
      avatar(m.sender_name || m.sender) +
      '<div><div class="from">' +
      esc(m.sender_name || m.sender) +
      "</div><small></small></div><time>" +
      esc(dateTime(m.date)) +
      '</time></div><div class="recipients"></div>';
    if (activeLinks && m.trusted_source && !m.screening?.warn) {
      const label = tr(m.trusted_source === "domain" ? "Sichere Domain" : "Sicherer Absender");
      const mark = ib(label,"shield",() => safeSourceMenu(id));
      mark.classList.add("sender-trusted-mark");
      meta.querySelector(".from").append(mark);
    }
    linkedText(meta.querySelector(".address small"), m.sender || "", bodyLinks, true);
    linkedText(meta.querySelector(".recipients"), I18n.translate("An ") + (m.recipient || "–") + (m.cc ? I18n.translate(" · Cc ") + m.cc : ""), bodyLinks, true);
    bindLinks(meta, bodyLinks);
    if(m.filing_reason)meta.append(MailDocuments.filing(m.filing_reason));
    meta.append(headerPanel(headerState(container, id),false,m.screening?.provider_auth));
    meta.append(ReaderTools.noteButton(m));
    if(m.extra?.classification && typeof MailPolicy!=="undefined")meta.append(MailPolicy.tag(m.extra.classification));
    if(typeof MailReactions!=="undefined")MailReactions.attach(meta,m,valid);
    if(m.receipt_request||m.receipt_status||m.receipt_notice)MailReceipts.reader(meta,m,valid);
    root.append(meta);
    if(m.calendar_invite){const invite=button(I18n.translate("Kalender verbinden"),"share_calendar",async()=>{
      await CalendarShare.act(m.calendar_invite,"accept");if(invite.isConnected)invite.remove();
    },"primary");root.append(invite);}
    if (m.screening?.warn) root.append(MailGuard.notice(m.screening, m.auto_images));
    const fileChecks=new Map();
    for(const item of m.file_notices||[]){
      if(!fileChecks.has(item.reason))fileChecks.set(item.reason,[]);
      if(item.filename)fileChecks.get(item.reason).push(item.filename);
    }
    for(const [reason,names] of fileChecks){
      const note=document.createElement(names.length>1?"details":"p");note.className="guard-notice";
      if(names.length>1){
        const title=document.createElement("summary");title.textContent=tr(reason)+" ("+I18n.number(names.length)+")";
        note.append(title,document.createTextNode(names.join(", ")));
      }else note.textContent=[tr(reason),...names].join(" · ");
      root.append(note);
    }
    if (m.pgp_kind || m.smime_kind)
      root.append(
        (m.smime_kind ? MailSecurity.smimeBanner : MailSecurity.banner)(m, (updated) => {
          if (valid())
            return show(container, id, {
              ...options,
              message: updated,
              intent, revision,
              fetch: false,
            });
        }),
      );
    if (m.attachments?.length && (!m.smime_kind || m.smime_opened)) {
      const files = document.createElement("div");
      files.className = "attachments";
      const attachments = m.attachments.filter(x => x.is_attachment ?? !x.content_id);
      if (attachments.length > 1) files.append(AttachmentPreview.saveAllButton(attachments,m.id));
      let checkedInvitation=false;
      for (const a of attachments) {
        if (a.content_type === "text/calendar" || /\.ics$/i.test(a.filename)) {
          files.append(
            button(I18n.translate("Kalendereinladung öffnen"), "calendar", () =>
              MailTools.invitation(a, m),
            ),
          );
          if (!checkedInvitation) MailTools.invitationHint?.(a,m,files,valid);
          checkedInvitation=true;
        }
        const group = document.createElement("span");
        group.className = "reader-attachment";
        if (AttachmentPreview.supports(a)) {
          const preview = button(a.filename,"eye",() => AttachmentPreview.open(a),"attachment-name");
          preview.title = I18n.translate("Vorschau öffnen · ") + a.filename;
          preview.setAttribute("aria-label",preview.title);
          group.append(preview,ib(I18n.translate("Anhang speichern · ") + a.filename,"download",() => AttachmentPreview.save(a)));
        } else {
          group.append(button(a.filename,"download",() => AttachmentPreview.save(a)));
        }
        AttachmentPreview.bindDrag(group.firstElementChild, a);
        files.append(group);
      }
      if (files.children.length) root.append(files);
    }
    container.replaceChildren(root);
    if (m.body_state !== "full") {
      const wrap = emptyState(
        "mail",
        m.body_state === "blocked"
          ? I18n.translate(m.body_note || "Der Dateischutz hat den Inhalt blockiert.")
          : I18n.translate("Der Nachrichteninhalt liegt auf dem Mailserver."),
      );
      root.append(wrap);
      if (m.body_state === "headers") {
        const load = button(I18n.translate("Nachrichteninhalt laden"), "download", pull);
        wrap.append(load);
        if(!["junk","trash"].includes(m.folder_kind)&&!m.protected_parts){
          const cached=await call("studio16",{op:"cached19",id}).catch(()=>null);
          if(!valid())return;
          if(cached?.content){const preview=document.createElement("div");preview.style.whiteSpace="pre-wrap";preview.style.overflowWrap="anywhere";preview.textContent=cached.content;
            wrap.querySelector("p").textContent="Offline-Klartext · für Anhänge und vollständige Darstellung das Original laden.";wrap.append(preview);return}
        }
        async function pull() {
          load.disabled = true;
          load.textContent = I18n.translate("Nachrichteninhalt wird geladen …");
          try {
            const reply = await call("body", { id });
            if (valid() && reply)
              await show(container, id, {
                ...options,
                intent, revision,
                message: reply,
              });
          } catch (e) {
            if (valid()) {
              load.disabled = false;
              load.textContent = I18n.translate("Erneut laden");
              wrap.querySelector("p").textContent = e.message;
            }
          }
        }
        if (
          !["junk", "trash"].includes(m.folder_kind) &&
          options.fetch !== false
        )
          pull();
      }
      return;
    }
    if ((m.pgp_kind === "encrypt" && !m.pgp_opened) || (m.smime_kind && !m.smime_opened)) return;
    const bindPrint27=element=>{
      element.addEventListener("contextmenu",event=>{
        const selection=element.ownerDocument.getSelection();
        if(!selection||selection.isCollapsed||!element.contains(selection.anchorNode)||!element.contains(selection.focusNode)||event.target.closest?.("a,img"))return;
        const text=selection.toString().trim();if(!text)return;
        event.preventDefault();
        const run=headers27=>call("window",{mode:"print",seed:{id:m.id,selection27:text,headers27}});
        menu("Textauswahl",[
          ["Kopieren","copy",()=>navigator.clipboard.writeText(text)],
          ["Auswahl drucken …","print",()=>run(false)],
          ["Auswahl mit Absender, Datum und Betreff drucken …","print",()=>run(true)]
        ]);
      });
    };
    if (!m.body_html) {
      const text = document.createElement("div");
      text.className = "mailtext";
      linkedText(text, m.body_text || I18n.translate("(Kein Nachrichtentext)"), bodyLinks);
      bindLinks(text, bodyLinks);
      root.append(text);
      bindPrint27(text);finder.attach(text);
      contentDisplayed(text);
    } else {
      const clean = sanitize(m.body_html, m.cids, activeLinks);
      const frame = document.createElement("iframe");
      frame.className = "mailbody";
      frame.title = I18n.translate("Nachrichteninhalt");
      frame.setAttribute("sandbox", "allow-same-origin");
      frame.referrerPolicy = "no-referrer";
      const banner = document.createElement("div");
      banner.className = "image-tools";
      const info = document.createElement("span");
      info.textContent = activeLinks ? tr("Externe Bilder sind blockiert.") : tr("Externe Bilder sind in dieser Nachricht gesperrt.");
      banner.append(info);
      const loaded = new Map(), failures = new Map();
      let imageDocument;
      const placements = new Map();
      const total = clean.urls.length + (clean.omitted || 0);
      const current = () => valid() && !AppLock.locked;
      let pictureTicket, busy = false;
      function reason(code) {
        const http = /^http_([1-5][0-9]{2})$/.exec(code);
        if (http) return tr("Server meldet HTTP {status}", {status:http[1]});
        switch (code) {
          case "timeout": return tr("Zeitüberschreitung");
          case "network": return tr("Verbindung fehlgeschlagen");
          case "unsafe": return tr("Bildadresse unzulässig");
          case "redirect": return tr("Weiterleitung fehlgeschlagen");
          case "format": return tr("Bildformat nicht unterstützt");
          case "invalid": return tr("Bilddaten beschädigt oder unvollständig");
          case "decode": return tr("Bild konnte nicht angezeigt werden");
          default: return tr("Bild konnte nicht geladen werden");
        }
      }
      function details() {
        if (!current()) return;
        // Never expose personalized URLs, query strings or server response text.
        const list = document.createElement("div");
        function line(value) {
          const row = document.createElement("p");
          row.textContent = value;
          list.append(row);
        }
        clean.urls.forEach((url, index) => {
          if (failures.has(url))
            line(tr("Bild {number}", {number:I18n.number(index+1)}) + " · " + reason(failures.get(url)));
        });
        if (clean.omitted) line(tr("Zu viele Bildquellen") + " · " + I18n.number(clean.omitted));
        modal(tr("Bilddetails"), list);
      }
      function progress() {
        info.textContent = tr("Geladene Bilder: {loaded} von {total}.", {
          loaded:I18n.number(loaded.size), total:I18n.number(total),
        });
        detailBtn.hidden = !failures.size && !clean.omitted;
        retryBtn.hidden = busy || !failures.size;
      }
      async function displayable(src) {
        if (typeof src !== "string" || !(/^(?:blob:|data:image\/(?:png|jpeg|gif|webp);base64,)/i.test(src))) return false;
        try {
          const image = new Image();
          image.src = src;
          await image.decode();
          return image.naturalWidth > 0 && image.naturalHeight > 0;
        } catch { return false; }
      }
      async function pictures(once) {
        if (!current() || busy) return;
        const pending = clean.urls.filter(url => !loaded.has(url));
        if (!pending.length) return;
        busy = true;
        onceBtn.hidden = retryBtn.hidden = true;
        info.textContent = tr("Bilder werden geladen …");
        try {
          pictureTicket ||= MailPictures.begin(id);
          for (let start=0; start<pending.length; start+=4) {
            if (!current()) return;
            const urls = pending.slice(start,start+4);
            const reply = await call("images", {id, urls, once, pictureTicket, detailed:true, stream:true});
            if (!current() || !reply) return;
            const map = reply.pictures || reply;
            for (const url of urls) {
              if (!current()) return;
              let data;
              try { data = await MailPictures.materialize(id,pictureTicket,url,map[url],current); }
              catch { failures.set(url,"failed"); continue; }
              const ok = await displayable(data);
              if (!current()) return;
              if (ok) { loaded.set(url,data); failures.delete(url); }
              else failures.set(url,data ? "decode" : reply.failures?.[url] || "failed");
              apply(url); progress();
            }
            progress();
          }
          busy = false;
          progress();
        } catch (e) {
          if (current()) {
            info.textContent = e.message || tr("Bild konnte nicht geladen werden");
            retryBtn.hidden = false;
          }
        } finally { busy = false; }
      }
      function apply(url) {
        const d = frame.contentDocument;
        if (!d || !loaded.size || !current()) return;
        // Index once per frame, even when a large newsletter reuses an image
        // in many places. Reindex on load if requests finished during parsing.
        if (imageDocument !== d || !url) {
          imageDocument = d;
          placements.clear();
          for (const el of d.querySelectorAll("[data-sioni-image],[data-sioni-background]")) {
            for (const marker of ["data-sioni-image","data-sioni-background"]) {
              if (!el.hasAttribute(marker)) continue;
              const key = clean.urls[Number(el.getAttribute(marker))];
              if (!placements.has(key)) placements.set(key,[]);
              placements.get(key).push([el,marker]);
            }
          }
          for (const [key,data] of loaded) place(key,data);
        } else if (loaded.has(url)) place(url,loaded.get(url));
      }
      function place(key, data) {
        for (const [el,marker] of placements.get(key) || []) {
          if (marker === "data-sioni-image") el.src = data;
          else el.style.backgroundImage = 'url("' + data + '")';
        }
        placements.delete(key);
      }
      const onceBtn = button(tr("Bilder laden"), "download", () => pictures(true));
      const retryBtn = button(tr("Fehlende Bilder erneut laden"), "download", () => pictures(!m.auto_images));
      const detailBtn = button(tr("Bilddetails"), "info", details);
      retryBtn.hidden = detailBtn.hidden = true;
      if (activeLinks) banner.append(onceBtn,retryBtn,detailBtn);
      if (
        activeLinks && !m.auto_images && m.sender && !m.screening?.warn && !["junk", "trash"].includes(m.folder_kind) &&
        !m.image_sender_allowed
      ) {
        const grant = button(
          tr("Nur Bilder dieses Absenders erlauben"),
          "shield",
          async () => {
            await call("trust", { email: m.sender });
            grant.hidden = true;
            SenderDirectory.receipt(tr("Bildfreigabe für {source} gespeichert.",{source:m.sender}),m.sender);
            if (valid()) await refreshCurrentPolicy(true);
          },
        );
        banner.append(grant);
      }
      if (clean.urls.length) root.append(banner);
      frame.addEventListener(
        "load",
        () => {
          if (!valid() || !frame.contentDocument) return;
          Appearance.syncDocument(frame);
          bindPrint27(frame.contentDocument.body);finder.attach(frame.contentDocument.body);
          bindLinks(frame.contentDocument, clean.links);
          apply();
          contentDisplayed(frame);
        },
        { once: true },
      );
      frame.srcdoc = doc(clean, true);
      root.append(frame);
      if (clean.urls.length && activeLinks && (m.auto_images || options.loadImagesOnce)) pictures(!m.auto_images);
    }
    if (m.folder_kind !== "drafts") {
      const foot = document.createElement("div");
      foot.className = "replyfoot";
      root.append(foot);
      InlineReply.mount(foot,m);
    }
  }
  return { show, refreshPolicy, sanitize, imageSource, buttonLink, web, inspectContent, doc, headerPanel, cancelAutoRead, stop };
})();
