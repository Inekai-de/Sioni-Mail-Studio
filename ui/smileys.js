import {smileyCodes} from "./smiley-codes.js";

const classic = new Map([
  [":)", "🙂"], [":-)", "🙂"], ["=)", "🙂"], [";)", "😉"], [";-)", "😉"],
  [":D", "😄"], [":-D", "😄"], ["xD", "😆"], ["XD", "😆"], [":P", "😛"], [":-P", "😛"],
  [":(", "🙁"], [":-(", "🙁"], [":'(", "😢"], [":'-(", "😢"], [":O", "😮"], [":-O", "😮"],
  [":|", "😐"], [":-|", "😐"], ["8-)", "😎"], [":*", "😘"], [":-*", "😘"], ["<3", "❤️"], ["</3", "💔"],
  [":-d", "😄"], [":-p", "😛"], [":-o", "😮"], [":-/", "😕"], ["B-)", "😎"], [">:(", "😠"]
]);
const classicCodes = [...classic.keys()].sort((a,b) => b.length-a.length);
const aliases = new Map();
const shortcuts = new Map();
for (const [code, glyph] of classic) {
  if (!shortcuts.has(glyph)) shortcuts.set(glyph, []);
  shortcuts.get(glyph).push(code);
}
for (const [glyph, ...names] of smileyCodes) {
  for (const name of names) aliases.set(name, glyph);
}
const pageSize = 24;
const tr = (key, values) => I18n.translate(key, values);
const fold = text => text.trim().toLowerCase().normalize("NFKD").replace(/\p{M}/gu, "").replace(/\s+/g, "_");

// Inspect only the current typing run. Pasting, undo, IME composition, and draft loading are separate operations.
function watchTyping(editor) {
  let typed = false;
  editor.addEventListener("beforeinput", e => {
    typed = !e.isComposing && e.inputType === "insertText" && e.data?.length === 1;
  });
  editor.addEventListener("input", e => {
    const eligible = typed && !e.isComposing && e.inputType === "insertText";
    typed = false;
    if (!eligible || !":)(DdPpOo/|*3".includes(e.data)) return;
    const selection = window.getSelection(), node = selection.focusNode;
    const plainField = editor instanceof HTMLTextAreaElement;
    if (plainField ? editor.selectionStart !== editor.selectionEnd :
        (!selection.isCollapsed || node?.nodeType !== Node.TEXT_NODE || !editor.contains(node) || node.parentElement.closest("a,code,pre"))) return;
    const end = plainField ? editor.selectionStart : selection.focusOffset;
    const prefix = (plainField ? editor.value : node.data).slice(Math.max(0, end - 160), end);
    const named = /:([a-z0-9_+-]+):$/i.exec(prefix);
    let code = named?.[0], glyph = named && aliases.get(named[1].toLowerCase());
    if (!glyph) {
      code = classicCodes.find(c => prefix.endsWith(c));
      glyph = classic.get(code);
    }
    if (!glyph) return;
    const before = prefix.slice(0, -code.length);
    const word = before.match(/\S*$/)[0];
    if (/[@/\\]/.test(word) || /^(?:www\.|mailto:)/i.test(word) || (before.length === word.length && end > prefix.length)) return;
    if(plainField){
      editor.setRangeText(glyph,end-code.length,end,"end");
      editor.dispatchEvent(new Event("input",{bubbles:true}));
      return;
    }
    const range = document.createRange();
    range.setStart(node, end - code.length);
    range.setEnd(node, end);
    selection.removeAllRanges();
    selection.addRange(range);
    document.execCommand("insertText", false, glyph);
  });
}

function openPicker(insert) {
  const panel = document.createElement("section");
  panel.className = "smiley-picker";
  const filter = document.createElement("input");
  filter.type = "search"; filter.placeholder = tr("Smiley oder Textcode suchen");
  filter.ariaLabel = filter.placeholder;
  const grid = document.createElement("div");
  grid.className = "smiley-grid";
  const hint = document.createElement("code");
  hint.className = "smiley-code";
  const nav = document.createElement("div");
  nav.className = "smiley-pages";
  const count = document.createElement("small");
  count.setAttribute("role","status");
  let matches = smileyCodes, page = 0;
  const previous = ib(tr("Vorherige Seite"), "chevron_left", () => { page--; render(); });
  const next = ib(tr("Nächste Seite"), "chevron_right", () => { page++; render(); });
  nav.append(previous, count, next);
  panel.append(filter, grid, hint, nav);
  function render() {
    grid.replaceChildren();
    const visible = matches.slice(page * pageSize, (page + 1) * pageSize);
    for (const [glyph, code] of visible) {
      const item = document.createElement("button");
      const label = [":" + code + ":", ...(shortcuts.get(glyph) || [])].join("  ");
      item.type = "button"; item.textContent = glyph; item.title = label; item.ariaLabel = label;
      item.onfocus = item.onpointerenter = () => { hint.textContent = label; };
      item.onclick = () => { formDone(); insert(glyph); };
      grid.append(item);
    }
    previous.disabled = page === 0;
    next.disabled = (page + 1) * pageSize >= matches.length;
    hint.textContent = grid.firstElementChild?.title || "";
    count.textContent = matches.length ? tr("Seite {page} von {pages}", {page: page + 1, pages: Math.ceil(matches.length/pageSize)}) : tr("Keine Treffer");
  }
  filter.oninput = () => {
    const query = fold(filter.value);
    const name = query.replace(/^:|:$/g, "");
    matches = query ? smileyCodes.filter(([glyph, ...codes]) =>
      glyph === query || (shortcuts.get(glyph) || []).some(code => code.toLowerCase() === query) ||
      (name && codes.some(code => code.includes(name)))) : smileyCodes;
    page = 0; render();
  };
  filter.onkeydown = e => {
    if (["ArrowDown","Enter"].includes(e.key)) {
      e.preventDefault();
      if (e.key === "Enter" && matches.length === 1) grid.firstElementChild?.click();
      else grid.firstElementChild?.focus();
    }
  };
  grid.onkeydown = e => {
    const shift = {ArrowLeft:-1, ArrowRight:1, ArrowUp:-6, ArrowDown:6}[e.key];
    if (!shift) return;
    e.preventDefault();
    const index = [...grid.children].indexOf(e.target);
    grid.children[Math.min(grid.children.length - 1, Math.max(0, index + shift))]?.focus();
  };
  render(); modal(tr("Smilies"), panel); filter.focus();
}

export const Smileys = {openPicker, watchTyping};
