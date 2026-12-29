"use strict";
const MeetingChat=(()=>{
  // Opening the conversation must not close the editor or save a pending edit.
  function attach(row,id) {
    const input=row.querySelector(".ms-join");
    if(!input || !input.value || !id || row.querySelector(".meeting-chat"))return;
    const expected=input.value;
    const status=row.querySelector("[role=status]");
    const live=()=>row.isConnected && !AppLock.locked && input.value===expected && !!row.closest("dialog[open]");
    const open=button(tr("Besprechungschat öffnen"),"external",async()=>{
      if(!live() || open.disabled)return;
      open.disabled=true;
      try{
        status.textContent="";
        const args=await WorkGraph.args("chat");
        if(!args || !live())return;
        status.textContent=tr("Besprechungschat wird gesucht …");
        const result=await call("meetingChat",{...args,id:Number(id),expected,confirmed:true});
        if(!live())return;
        if(!/^https:\/\/teams\.microsoft\.com\/l\/chat\/19:[a-zA-Z0-9._=-]+@thread\.(?:v2|skype|tacv2)\/conversations$/.test(result?.url||"")){
          throw Error(tr("Für diese Besprechung ist kein eindeutiger Teams-Chat verfügbar."));
        }
        await call("link",{url:result.url});
        status.textContent="";
      }catch(e){if(live())status.textContent=e.message;}
      finally{open.disabled=false;}
    },"meeting-chat");
    row.insertBefore(open,status);
  }
  return {attach};
})();
