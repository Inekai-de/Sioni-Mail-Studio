"use strict";
const LdapBook=(()=>{
  function element(tag,cls="",text=""){
    const e=document.createElement(tag);if(cls)e.className=cls;
    e.textContent=text;return e;
  }
  async function open(){
    const saved=await call("ldapBook",{op:"settings"});
    if(AppLock.locked)return;
    const body=element("section","org-book org-panel");
    const inputs=element("div","org-panel");
    function field(parent,title,key,placeholder,type="text"){
      const label=element("label","field",tr(title));
      const input=element("input");
      input.id="ldap-"+key;
      input.type=type;
      input.placeholder=placeholder;
      input.value=saved[key]??"";
      input.autocomplete=type==="password"?"new-password":"off";
      input.spellcheck=false;input.maxLength=2048;
      label.append(input);parent.append(label);
      return input;
    }
    const host=field(inputs,"LDAP-Server","host","ldap.example.org");
    host.required=true;
    const port=field(inputs,"LDAPS-Port","port","636","number");
    port.min="1";port.max="65535";port.required=true;port.value=saved.port||636;
    const base=field(inputs,"Suchbasis (DN)","base","dc=example,dc=org");
    const user=field(inputs,"Anmeldename (optional)","user","uid=anna,ou=people,dc=example,dc=org");
    const pass=field(inputs,"Passwort","password","","password");
    pass.maxLength=4096;
    const check=element("label","check"),remember=element("input");
    remember.type="checkbox";remember.checked=Boolean(saved.host);
    check.append(remember,document.createTextNode(tr("Verbindung ohne Passwort merken")));
    const actions=element("div","org-actions");
    const status=element("small","dialog-detail");
    status.setAttribute("role","status");
    const results=element("div","org-panel");
    const reset=button(tr("Verbindung vergessen"),"trash",async()=>{
      await call("ldapBook",{op:"remove"});
      if(!body.isConnected)return;
      for(const field of [host,base,user,pass])field.value="";
      port.value=636;remember.checked=false;reset.hidden=true;
      results.replaceChildren();status.textContent="";host.focus();
    });
    reset.hidden=!saved.host;
    actions.append(check,reset);inputs.append(actions);
    const query=field(inputs,"Name oder E-Mail-Adresse","query",tr("Suchen"),"search");
    query.required=true;query.minLength=2;query.maxLength=128;
    const hint=element("small","dialog-detail",tr("Nur lesender Zugriff über LDAPS. Das Passwort gilt für diese Suche."));
    body.append(hint,inputs,status,results);
    inputs.oninput=()=>{results.replaceChildren();status.textContent="";};
    for(const field of [host,port,user])field.addEventListener("input",()=>{pass.value="";});
    modal(tr("LDAP-Verzeichnis"),body,async()=>{
      const active=()=>body.isConnected && $("#dialog").open && !AppLock.locked;
      inputs.inert=true;results.replaceChildren();status.textContent=tr("Suche läuft …");
      const password=pass.value;
      pass.value="";
      try{
        const data=await call("ldapBook",{op:"search",host:host.value,port:Number(port.value),base:base.value,user:user.value,password,query:query.value,remember:remember.checked});
        if(!active())return false;
        if(remember.checked)reset.hidden=false;
        status.textContent=(data.results.length+" "+tr("Treffer"))+
          (data.partial?" · "+tr("Unvollständiges Ergebnis. Bitte die Suche eingrenzen."):"");
        for(const row of data.results){
          const line=element("div","org-entry"),text=element("div","org-panel");
          text.append(element("strong","",row.name||row.email));
          if(row.name)text.append(element("small","",row.email));
          line.append(text,button(tr("E-Mail schreiben"),"mail",()=>call("window",{mode:"compose",seed:{type:"new",to:row.email,account:state.account}})),
            button(tr("Neuer Kontakt"),"plus",()=>Forms.item("contacts",0,{name:row.name,work_email:row.email})));
          results.append(line);
        }
        status.tabIndex=-1;status.focus();
      }catch(error){status.textContent="";throw error;}finally{inputs.inert=false;}
      return false;
    },tr("Suchen"));
    $("#dialog").addEventListener("close",()=>{if(!body.isConnected||!$("#dialog").open)pass.value="";},{once:true});
    (saved.host?query:host).focus();
  }
  return {open};
})();
