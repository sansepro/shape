// A single request for the current agent/query; changing context cancels obsolete work.
export class AccountRequests {
  constructor(timeout=10000){this.timeout=timeout;this.active=null}
  cancel(){const previous=this.active;this.active=null;previous?.controller.abort()}
  run(key,task,onResult,onError,onSettled=()=>{}){
    if(this.active?.key===key)return this.active.promise;
    this.cancel();
    const controller=new AbortController(),entry={key,controller};this.active=entry;
    const timer=setTimeout(()=>controller.abort(),this.timeout);
    // Defer task invocation until the entry is installed, even for synchronous errors.
    entry.promise=Promise.resolve().then(()=>task(controller.signal)).then(result=>{
      if(this.active===entry&&!controller.signal.aborted)onResult(result);
      else if(this.active===entry)onError(Error('Превышено время ожидания'));
    },error=>{if(this.active===entry)onError(controller.signal.aborted?Error('Превышено время ожидания'):error)}).finally(()=>{
      clearTimeout(timer);if(this.active===entry){this.active=null;onSettled()}
    });
    return entry.promise;
  }
}
export function accountMetaKey(meta){return JSON.stringify([meta?.revision||'',!!meta?.pending,!!meta?.offline,!!meta?.stale,!!meta?.has_snapshot])}
export function shouldFetchAccounts({key,lastKey,meta,lastMeta,lastCheck,now,eventsOnline,lastEvent,pending,failed}){
  if(key!==lastKey)return true;
  const elapsed=now-lastCheck;
  if(elapsed<500)return false;
  if(failed)return elapsed>=2000;
  if(!eventsOnline||now-lastEvent>15000)return elapsed>=3000;
  return accountMetaKey(meta)!==lastMeta||elapsed>=(pending?2000:15000);
}
