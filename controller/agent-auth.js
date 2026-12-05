import {randomBytes,verify,X509Certificate} from 'node:crypto';
export const PROTOCOL=3;
const prefix=Buffer.from('shape.v1.Control/Connect\0','utf8');
export const challenge=()=>randomBytes(32);
export function verifyProof(node,nonce,proof,now=Date.now()){
  if(!node?.enabled||!node.fingerprint||!node.certificate||!Buffer.isBuffer(nonce)||nonce.length!==32||!Buffer.isBuffer(proof)||proof.length<8||proof.length>256)return false;
  try{const cert=new X509Certificate(node.certificate);return cert.fingerprint256===node.fingerprint&&now>=Date.parse(cert.validFrom)&&now<Date.parse(cert.validTo)&&cert.publicKey.asymmetricKeyType==='ec'&&verify('sha256',Buffer.concat([prefix,Buffer.from(node.id),Buffer.from([0]),nonce]),cert.publicKey,proof)}catch{return false}
}

// First message is a hello; second must prove possession of the registered key.
// Only a verified stream is attached to live state. Each nonce is stream-local.
export function agentAuthenticator({findNode,attach,send,deny,maxPending=64,timeout=10000}){
 let pendingCount=0;
 return call=>{
  call.on('error',()=>{});
  if(pendingCount>=maxPending){deny(call);return}
  pendingCount++;const nonce=challenge();let pending=true;
  const release=()=>{if(pending){pending=false;pendingCount--;clearTimeout(timer)}};
  const timer=setTimeout(()=>{release();deny(call)},timeout);timer.unref();
  for(const event of ['close','cancelled','error','end'])call.once(event,release);
  const reject=()=>{release();deny(call)};
  call.once('data',hello=>{if(!pending)return;
   const id=hello.node_id,n=findNode(id);
   if(hello.protocol_version!==PROTOCOL||!n?.enabled||!n.fingerprint||hello.proof?.length){reject();return}
   call.once('data',msg=>{if(!pending)return;release();const current=findNode(id);
    if(msg.protocol_version!==PROTOCOL||msg.node_id!==id||!verifyProof(current,nonce,msg.proof)){reject();return}attach(call,current);
   });send(call,{protocol_version:PROTOCOL,challenge:nonce});
  });
 };
}
