import {randomBytes,scrypt,timingSafeEqual} from 'node:crypto';
import {promisify} from 'node:util';
import {isIP} from 'node:net';
import {Problem} from './model.js';
const derive=promisify(scrypt);
export function httpsOrigin(raw){
  if(typeof raw!=='string'||raw.length>1024)throw new Problem('Некорректный HTTPS-адрес');
  let u;try{u=new URL(raw)}catch{throw new Problem('Некорректный HTTPS-адрес')}
  if(u.protocol!=='https:'||u.username||u.password||u.pathname!=='/'||u.search||u.hash)throw new Problem('Требуется HTTPS-адрес без пути');
  const host=u.hostname.replace(/^\[|\]$/g,'');
  if(!isIP(host)&&!(/^(?=.{1,253}$)(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)*[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(host)))throw new Problem('Некорректный хост');
  return u.origin;
}
export function grpcDefault(publicUrl){return httpsOrigin(publicUrl)}
export function certificateSan(grpcUrl){const host=new URL(httpsOrigin(grpcUrl)).hostname.replace(/^\[|\]$/g,'');return `${isIP(host)?'IP':'DNS'}:${host}`}
export async function createAdmin(body,origin,token){
  if(typeof token!=='string'||typeof body.code!=='string'||!/^[0-9a-f]{64}$/.test(body.code)||!timingSafeEqual(Buffer.from(body.code),Buffer.from(token)))throw new Problem('Неверный код установки',403);
  const publicUrl=httpsOrigin(body.public_url);if(origin!==publicUrl)throw new Problem('Недопустимый Origin',403);
  const grpcUrl=publicUrl;
  if(typeof body.username!=='string'||!/^[\p{L}\p{N}_.@-]{1,80}$/u.test(body.username))throw new Problem('Некорректный логин');
  if(typeof body.password!=='string'||Buffer.byteLength(body.password)<16||Buffer.byteLength(body.password)>1024)throw new Problem('Пароль: 16–1024 байт');
  const salt=randomBytes(32);const verifier=await derive(body.password,salt,64);
  return {username:body.username,salt:salt.toString('hex'),verifier:verifier.toString('hex'),publicUrl,grpcUrl};
}
export async function verifyAdmin(config,username,password){
  if(!config||typeof username!=='string'||typeof password!=='string'||Buffer.byteLength(password)>1024)return false;
  const actual=await derive(password,Buffer.from(config.salt,'hex'),64);
  return timingSafeEqual(actual,Buffer.from(config.verifier,'hex'))&&username===config.username;
}
