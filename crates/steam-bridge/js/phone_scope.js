// Scope fragment for «Отправить на телефон» (tasks 313, 315). Steam's own objects come from the bridge resolver
// (js/modules.js). Only __phoneCheck is a network call, and it is a query (HasMobileDevice). The export and upload
// helpers below are used only by the live send in phone_send.js.
const __W=window.__dsW, __Phone=__W('MobileDevice'), __Request=__W('Request'), __PhoneReq=__W('CMobileDevice_HasMobileDevice_Request');
const __OK=1; // EResult
const __phoneCheck=async(min)=>{
  const w=__Request.Init(__PhoneReq);
  w.Body().set_push_enabled_only(true);
  w.Body().set_app_type(0);
  w.Body().set_minimum_version(min);
  const res=await __Phone.HasMobileDevice(window.cm.GetServiceTransport(),w);
  if(res.GetEResult()!==__OK)return {query_ok:false,eresult:res.GetEResult()};
  return {query_ok:true,eresult:res.GetEResult(),found_device:!!res.Body().found_device(),up_to_date:!!res.Body().up_to_date()};
};
// File from a local path, as stock u() in module 96513 does it: SetPendingFilePath, then a hidden file input whose
// accept token resolves to that path. Nothing is read or changed on disk.
const __pickFile=async(path)=>{
  const tok="fable"+Date.now().toString(36)+Math.random().toString(36).slice(2,8);
  if(!(await SteamClient.Browser.SetPendingFilePath(tok,path)))throw new Error("Unable to get File object");
  return await new Promise((resolve,reject)=>{
    const doc=window.document;const x=doc.createElement("input");
    x.setAttribute("type","file");x.setAttribute("accept",".valvefile"+tok);x.style.display="none";
    const done=()=>{try{doc.body.removeChild(x)}catch(_){}};
    const t=setTimeout(()=>{done();reject(new Error("file pick timed out"))},15000);
    x.addEventListener("change",()=>{clearTimeout(t);const f=x.files[0];done();f?resolve(f):reject(new Error("no file"))});
    x.addEventListener("cancel",()=>{clearTimeout(t);done();reject(new Error("Unable to get File object"))});
    doc.body.appendChild(x);SteamClient.Browser.NotifyUserActivation();x.click();
  });
};
