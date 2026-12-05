import {readFile,writeFile,mkdtemp,rm,chmod,access} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {randomBytes} from 'node:crypto';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {certificateSan} from './setup.js';
const exec=promisify(execFile);
const exists=async p=>access(p).then(()=>true,e=>{if(e.code==='ENOENT')return false;throw e});
export async function initializeCA(data){
  const CA=join(data,'client-ca.pem'),CAKEY=join(data,'client-ca.key');
  if(await exists(CA)!==await exists(CAKEY))throw new Error('incomplete CA; restore the original files');
  if(!await exists(CA)){await exec('openssl',['req','-x509','-newkey','ec','-pkeyopt','ec_paramgen_curve:P-256','-nodes','-days','3650','-subj','/CN=shape-control-ca','-addext','basicConstraints=critical,CA:TRUE,pathlen:0','-addext','keyUsage=critical,keyCertSign,cRLSign','-keyout',CAKEY,'-out',CA],{timeout:15000});await chmod(CAKEY,0o600);}
  return {CA,CAKEY,ca:await readFile(CA)};
}
export async function serverCredentials({CA,CAKEY},grpcUrl){
  const d=await mkdtemp(join(tmpdir(),'shape-server-'));
  try{const key=join(d,'key.pem'),csr=join(d,'request.pem'),cert=join(d,'cert.pem'),ext=join(d,'extensions');
    await exec('openssl',['req','-new','-newkey','ec','-pkeyopt','ec_paramgen_curve:P-256','-nodes','-subj','/CN=shape-controller','-keyout',key,'-out',csr],{timeout:10000});
    await writeFile(ext,`basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=${certificateSan(grpcUrl)}\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid,issuer\n`);
    await exec('openssl',['x509','-req','-in',csr,'-CA',CA,'-CAkey',CAKEY,'-set_serial','0x'+randomBytes(16).toString('hex'),'-days','365','-sha256','-extfile',ext,'-out',cert],{timeout:10000});
    return {key:await readFile(key),cert:await readFile(cert)};
  }finally{await rm(d,{recursive:true,force:true})}
}
