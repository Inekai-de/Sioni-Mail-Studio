"use strict";
const ReplyCheck = (() => {
  // Compose context stays in draft_extra, never in the MIME message or SMTP envelope.
  // Avoid storing quoted mail bodies, original blind copies or the entire source.
  const mailbox = value => RecipientPicker.normalized(String(value || ""));
  const addresses = value => RecipientPicker.spans(String(value || ""))
    .map(p => mailbox(p.raw)).filter(a => a && a.includes("@"));
  function source(message, header) {
    const owner = state.accounts.find(a => a.id === message.account_id);
    return {
      account_id:message.account_id, received:owner?.email || "",
      folder_kind:message.folder_kind, sender:message.sender, reply_to:message.reply_to,
      recipient:message.recipient, cc:message.cc, header
    };
  }
  function quoted(data, header) {
    const text=String(data.text || "");
    // A user who has removed the quoted part should not get the warning.
    if (/^[ \t]*>+[ \t]*[^\s>]/m.test(text)) return true;
    if (header) {
      const index=text.lastIndexOf(header);
      if (index >= 0 && /[^\s>]/.test(text.slice(index + header.length))) return true;
    }
    return /<blockquote\b/i.test(data.html || "") ||
      (!!header && text.includes(header) && /<img\b/i.test(data.html || ""));
  }
  function assess(data) {
    const src=data.reply_check;
    if (!data.is_reply || data.calendar || !src || typeof src!=="object") return null;
    const from=state.accounts.find(a => a.id===data.account_id);
    if (!from) return null;
    const self = new Set(state.accounts.map(a => mailbox(a.email)));
    const expected=mailbox(src.received);
    const authored=src.folder_kind==="sent" || self.has(mailbox(src.sender));
    const mismatch=!authored && expected && expected!==mailbox(from.email);
    const original=mismatch && state.accounts.find(a => a.enabled && a.id===src.account_id && mailbox(a.email)===expected);
    const known=new Set([...self,...[src.sender,src.reply_to,src.recipient,src.cc].flatMap(addresses)]);
    if(expected)known.add(expected);
    const fresh=[...new Set([data.to,data.cc,data.bcc].flatMap(addresses))].filter(a => !known.has(a));
    const added=fresh.length && quoted(data,src.header) ? fresh : [];
    if (!mismatch && !added.length) return null;
    return {from,expected,mismatch,original,added};
  }
  function review(data,approved,proceed) {
    const risk=assess(data);
    if (!risk) return false;
    const stamp=JSON.stringify([data.account_id,data.to,data.cc,data.bcc,risk.expected,risk.added]);
    if (stamp===approved) return false;
    const panel=document.createElement("div");
    panel.className="reply-check";
    const line=text=>{
      const p=document.createElement("p");
      p.style.overflowWrap="anywhere";
      p.textContent=text;
      panel.append(p);
    };
    if (risk.mismatch) {
      line(tr("Diese Nachricht kam über {received}. Du antwortest über {selected}.",
        {received:risk.expected,selected:risk.from.email}));
      if (risk.original) panel.append(menuItem([tr("Zu {email} wechseln",{email:risk.original.email}),"mail",()=>{
        const select=document.getElementById("c-account");
        select.value=String(risk.original.id);
        select.dispatchEvent(new Event("change",{bubbles:true}));
      }]));
      else line(tr("Das ursprüngliche Empfangskonto ist nicht mehr verfügbar."));
    }
    if (risk.added.length) {
      line(tr("Diese neuen Empfänger erhalten auch den zitierten Nachrichtenverlauf."));
      line(risk.added.join(", "));
      const added=new Set(risk.added);
      const field=["to","cc","bcc"].find(key=>addresses(data[key]).some(a=>added.has(a)));
      panel.append(menuItem([tr("Empfänger bearbeiten"),"edit",()=>document.getElementById("c-"+field)?.focus()]));
      panel.append(menuItem([tr("Nachrichtenverlauf prüfen"),"search",()=>document.getElementById("c-edit")?.focus()]));
    }
    modal(tr("Antwort prüfen"),panel,()=>proceed(stamp),
      risk.mismatch ? tr("Mit {email} senden",{email:risk.from.email}) : tr("Trotzdem senden"));
    // Leave focus on a non-sending action, even when the former account is gone.
    (panel.querySelector("button") || document.querySelector("#dialog .cancel"))?.focus();
    return true;
  }
  return {source,review};
})();
