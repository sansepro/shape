import {randomBytes,createHmac,createHash,timingSafeEqual,scrypt} from 'node:crypto';
import {promisify} from 'node:util';
import {Problem} from './model.js';
const derive=promisify(scrypt), alphabet='ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';
export function base32(bytes){let out='',acc=0,bits=0;for(const b of bytes){acc=(acc<<8)|b;bits+=8;while(bits>=5){bits-=5;out+=alphabet[(acc>>bits)&31]}}if(bits)out+=alphabet[(acc<<(5-bits))&31];return out}
function decode(s){let acc=0,bits=0,out=[];for(const c of s){const n=alphabet.indexOf(c);if(n<0)throw Error('invalid base32');acc=(acc<<5)|n;bits+=5;if(bits>=8){bits-=8;out.push((acc>>bits)&255)}}return Buffer.from(out)}
export function totp(secret,step){const counter=Buffer.alloc(8);counter.writeBigUInt64BE(BigInt(step));const h=createHmac('sha1',decode(secret)).update(counter).digest(),offset=h[h.length-1]&15;return String((h.readUInt32BE(offset)&0x7fffffff)%1000000).padStart(6,'0')}
export function matchTotp(secret,code,last=-1,now=Date.now()){if(typeof code!=='string'||!/^\d{6}$/.test(code))return null;const step=Math.floor(now/30000);for(const n of [step,step-1,step+1])if(n>last&&n>=0&&timingSafeEqual(Buffer.from(code),Buffer.from(totp(secret,n))))return n;return null}
const hash=v=>createHash('sha256').update(v).digest('hex');
export function newFactor(username){const secret=base32(randomBytes(20));return {secret,uri:`otpauth://totp/${encodeURIComponent('shape:'+username)}?secret=${secret}&issuer=shape&algorithm=SHA1&digits=6&period=30`}}
export function activateFactor(secret,code,now=Date.now()){const step=matchTotp(secret,code,-1,now);if(step===null)throw new Problem('Неверный код 2FA',403);const recovery=Array.from({length:10},()=>randomBytes(10).toString('hex'));return {factor:{secret,last_step:step,recovery:recovery.map(hash)},recovery}}
// Return a new administrator object; callers persist it before issuing a session.
export function verifyFactor(admin,code,now=Date.now()){if(!admin.totp)return admin;const f=admin.totp;const step=matchTotp(f.secret,code,f.last_step??-1,now);if(step!==null)return {...admin,totp:{...f,last_step:step}};if(typeof code==='string'&&/^[0-9a-f]{20}$/i.test(code)){const digest=hash(code.toLowerCase()),index=f.recovery.indexOf(digest);if(index>=0)return {...admin,totp:{...f,recovery:f.recovery.filter((_,i)=>i!==index)}}}throw new Problem('Неверный или использованный код 2FA',403)}
export function changeUsername(admin,name){if(typeof name!=='string'||!/^[\p{L}\p{N}_.@-]{1,80}$/u.test(name))throw new Problem('Некорректный логин');return {...admin,username:name}}
export async function changePassword(admin,password){if(typeof password!=='string'||Buffer.byteLength(password)<16||Buffer.byteLength(password)>1024)throw new Problem('Пароль: 16–1024 байт');const salt=randomBytes(32),verifier=await derive(password,salt,64);return {...admin,salt:salt.toString('hex'),verifier:verifier.toString('hex')}}
export const userView=a=>({username:a.username,totp_enabled:!!a.totp,recovery_remaining:a.totp?.recovery.length??0});
