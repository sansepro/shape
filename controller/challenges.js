import {randomBytes,createHash} from 'node:crypto';
import {Problem} from './model.js';
const digest=v=>createHash('sha256').update(v).digest('hex');
const opaque=()=>randomBytes(32).toString('hex');
// Short-lived, memory-only grants. No password, session cookie or TOTP secret
// is embedded in a login challenge. A new enrollment is bound to its session.
export class Challenges {
 constructor({ttl=300000,max=1024,attempts=5}={}){this.ttl=ttl;this.max=max;this.attempts=attempts;this.entries=new Map()}
 prune(now=Date.now(),valid=()=>true){for(const [k,v] of this.entries)if(v.expires<=now||!valid(v))this.entries.delete(k)}
 issue(data,now=Date.now()){this.prune(now);if(this.entries.size>=this.max)throw new Problem('Слишком много запросов',429);const token=opaque();this.entries.set(digest(token),{...data,expires:now+this.ttl,remaining:this.attempts});return token}
 attempt(token,valid=()=>true,now=Date.now()){
  const k=typeof token==='string'&&/^[a-f0-9]{64}$/.test(token)?digest(token):null;
  const v=k&&this.entries.get(k);
  if(!v||v.expires<=now||!valid(v)){if(v&&v.expires<=now)this.entries.delete(k);throw new Problem('Время подтверждения истекло',410)}
  if(--v.remaining<=0)this.entries.delete(k);
  return v;
 }
 remove(token,valid=()=>true){if(typeof token==='string'&&/^[a-f0-9]{64}$/.test(token)){const k=digest(token),v=this.entries.get(k);if(v&&valid(v))this.entries.delete(k)}}
 removeWhere(pred){for(const [k,v] of this.entries)if(pred(v))this.entries.delete(k)}
 clear(){this.entries.clear()}
}
