//! libbpf loads the optional TC programs; Rust controls map lifecycle and keys.
use crate::diag::Key;
use anyhow::{bail,Result};use std::{cell::Cell,collections::HashMap,ffi::{c_void,CString},io,net::{IpAddr,SocketAddr},ptr};
#[link(name="bpf")]
extern "C" {
 fn bpf_object__open_file(path:*const libc::c_char,opts:*const c_void)->*mut c_void;
 fn libbpf_get_error(p:*const c_void)->libc::c_long;
 fn bpf_object__close(p:*mut c_void);
 fn bpf_object__load(p:*mut c_void)->libc::c_int;
 fn bpf_object__find_map_by_name(p:*const c_void,name:*const libc::c_char)->*mut c_void;
 fn bpf_map__set_max_entries(p:*mut c_void,n:u32)->libc::c_int;
 fn bpf_map__fd(p:*const c_void)->libc::c_int;
 fn bpf_object__find_program_by_name(p:*const c_void,name:*const libc::c_char)->*mut c_void;
 fn bpf_program__fd(p:*const c_void)->libc::c_int;
 fn bpf_map_update_elem(fd:i32,k:*const c_void,v:*const c_void,flags:u64)->i32;
 fn bpf_map_delete_elem(fd:i32,k:*const c_void)->i32;
 fn bpf_map_update_batch(fd:i32,keys:*const c_void,values:*const c_void,count:*mut u32,opts:*const c_void)->i32;
 fn bpf_map_delete_batch(fd:i32,keys:*const c_void,count:*mut u32,opts:*const c_void)->i32;
 fn bpf_map_lookup_batch(fd:i32,in_batch:*mut c_void,out_batch:*mut c_void,keys:*mut c_void,values:*mut c_void,count:*mut u32,opts:*const c_void)->i32;
 fn bpf_map_get_next_key(fd:i32,key:*const c_void,next:*mut c_void)->i32;
 fn bpf_map_lookup_elem(fd:i32,k:*const c_void,v:*mut c_void)->i32;
}
struct Object(*mut c_void);impl Drop for Object{fn drop(&mut self){unsafe{bpf_object__close(self.0)}}}
pub struct Bpf{_object:Object,map:i32,pub redirect:i32,pub classify:i32,capacity:usize,batch_enabled:Cell<bool>,batches:Cell<u64>,operations:Cell<u64>,fallbacks:Cell<u64>,audit_batch_enabled:Cell<bool>,audit_batches:Cell<u64>,audit_fallbacks:Cell<u64>}
fn key(src:SocketAddr,dst:SocketAddr)->[u8;40]{let mut v=[0;40];v[0]=if src.is_ipv4(){4}else{6};for (a,i) in [(src,4),(dst,20)]{match a.ip(){IpAddr::V4(x)=>v[i..i+4].copy_from_slice(&x.octets()),IpAddr::V6(x)=>v[i..i+16].copy_from_slice(&x.octets())}}v[36..38].copy_from_slice(&src.port().to_be_bytes());v[38..40].copy_from_slice(&dst.port().to_be_bytes());v}
fn error_code(r:i32)->i32{if r == -1{io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO)}else{-r}}
fn expected_entries(entries:impl Iterator<Item=(Key,u16)>)->Result<HashMap<[u8;40],u32>>{
    let mut want=HashMap::with_capacity(entries.size_hint().0.saturating_mul(2));
    for (k,id) in entries{for (s,d) in [(k.0,k.1),(k.1,k.0)]{let v=0x10000|id as u32;if want.insert(key(s,d),v).is_some_and(|old|old!=v){bail!("conflicting BPF map keys")}}}Ok(want)
}
fn consume_entries(want:&mut HashMap<[u8;40],u32>,keys:&[[u8;40]],values:&[u32])->Result<()> {
    if keys.len()!=values.len(){bail!("BPF audit key/value count differs")}
    for (k,v) in keys.iter().zip(values){if want.remove(k)!=Some(*v){bail!("unexpected, duplicate or wrong BPF map entry")}}Ok(())
}
impl Bpf{
 pub fn load(max:usize)->Result<Self>{unsafe{let path=CString::new("/usr/local/lib/shape/classifier.o")?;let p=bpf_object__open_file(path.as_ptr(),ptr::null());if p.is_null()||libbpf_get_error(p)!=0{bail!("libbpf cannot open classifier object")};let obj=Object(p);let map=bpf_object__find_map_by_name(p,c"flows".as_ptr());if map.is_null(){bail!("BPF flow map missing")};if bpf_map__set_max_entries(map,(max*2) as u32)!=0{bail!("BPF map capacity rejected")};if bpf_object__load(p)!=0{bail!("BPF load failed: check kernel, CAP_BPF/CAP_NET_ADMIN and seccomp")};let mut fds=[0;2];for (i,name) in [c"redirect_match",c"classify"].iter().enumerate(){let prog=bpf_object__find_program_by_name(p,name.as_ptr());if prog.is_null(){bail!("BPF program missing")};fds[i]=bpf_program__fd(prog);}let map=bpf_map__fd(map);if map<0||fds.iter().any(|x|*x<0){bail!("BPF FD unavailable")};Ok(Self{_object:obj,map,redirect:fds[0],classify:fds[1],capacity:max*2,batch_enabled:Cell::new(true),batches:Cell::new(0),operations:Cell::new(0),fallbacks:Cell::new(0),audit_batch_enabled:Cell::new(true),audit_batches:Cell::new(0),audit_fallbacks:Cell::new(0)})}}
 pub fn update(&self,k:&Key,id:u16,add:bool)->Result<()>{for (s,d) in [(k.0,k.1),(k.1,k.0)]{let b=key(s,d);let v=0x10000u32|id as u32;let r=unsafe{if add{bpf_map_update_elem(self.map,b.as_ptr().cast(),(&v as *const u32).cast(),0)}else{bpf_map_delete_elem(self.map,b.as_ptr().cast())}};if r!=0{let e=error_code(r);if add||e!=libc::ENOENT{return Err(io::Error::from_raw_os_error(e).into())}}}Ok(())}
 pub fn batch_stats(&self)->(u64,u64,u64){(self.batches.get(),self.operations.get(),self.fallbacks.get())}
 pub fn update_batch(&self,items:&[(Key,u16)],add:bool)->Result<()> {
    for chunk in items.chunks(64){
        self.operations.set(self.operations.get()+2*chunk.len() as u64);
        if self.batch_enabled.get(){
            let mut keys=Vec::with_capacity(chunk.len()*2);let mut values=Vec::with_capacity(chunk.len()*2);
            for (k,id) in chunk{for (s,d) in [(k.0,k.1),(k.1,k.0)]{keys.push(key(s,d));values.push(0x10000u32|*id as u32);}}
            let mut count=keys.len() as u32;self.batches.set(self.batches.get()+1);
            let r=unsafe{if add{bpf_map_update_batch(self.map,keys.as_ptr().cast(),values.as_ptr().cast(),&mut count,ptr::null())}else{bpf_map_delete_batch(self.map,keys.as_ptr().cast(),&mut count,ptr::null())}};
            if r==0&&count as usize==keys.len(){continue}
            // Same-verb operations are idempotent. Replay this chunk in order;
            // never retry across an add/delete boundary. ENOENT deletion is safe.
            let e=if r == -1{io::Error::last_os_error().raw_os_error()}else if r<0{Some(-r)}else{None};
            if matches!(e,Some(libc::EINVAL|libc::ENOSYS|libc::EOPNOTSUPP)){self.batch_enabled.set(false);}
            self.fallbacks.set(self.fallbacks.get()+1);
        }
        for (k,id) in chunk{self.update(k,*id,add)?;}
    }Ok(())
 }
 // The worker is the sole writer while an audit runs. Walk the map once,
 // validating both directions, including final partial batch on ENOENT.
 pub fn audit_stats(&self)->(u64,u64){(self.audit_batches.get(),self.audit_fallbacks.get())}
 pub fn verify_entries<I:Iterator<Item=(Key,u16)>+Clone>(&self,entries:I)->Result<usize>{
    let mut want=expected_entries(entries.clone())?;let expected=want.len();
    if self.audit_batch_enabled.get(){
        match self.verify_batched(&mut want)?{true=>return Ok(expected),false=>{self.audit_fallbacks.set(self.audit_fallbacks.get()+1);want=expected_entries(entries)?;}}
    }
    // Older kernels or oversized hash buckets: retain full verification.
    let mut current=None::<[u8;40]>;let mut count=0;
    loop{let mut next=[0u8;40];let r=unsafe{bpf_map_get_next_key(self.map,current.as_ref().map_or(ptr::null(),|k|k.as_ptr().cast()),next.as_mut_ptr().cast())};
        if r!=0{if error_code(r)==libc::ENOENT{break}return Err(io::Error::from_raw_os_error(error_code(r)).into())}
        let mut v=0u32;let r=unsafe{bpf_map_lookup_elem(self.map,next.as_ptr().cast(),(&mut v as *mut u32).cast())};if r!=0{return Err(io::Error::from_raw_os_error(error_code(r)).into())}
        consume_entries(&mut want,&[next],&[v])?;count+=1;if count>self.capacity{bail!("BPF map traversal exceeded capacity")}current=Some(next);
    }
    if !want.is_empty(){bail!("missing {} BPF map entries",want.len())}Ok(count)
 }
 fn verify_batched(&self,want:&mut HashMap<[u8;40],u32>)->Result<bool>{
    const BATCH:usize=256;let mut keys=[[0u8;40];BATCH];let mut values=[0u32;BATCH];let mut cursor=0u32;let mut first=true;let mut total=0usize;
    loop{let mut next=0u32;let mut count=BATCH as u32;
        self.audit_batches.set(self.audit_batches.get()+1);
        let r=unsafe{bpf_map_lookup_batch(self.map,if first{ptr::null_mut()}else{(&mut cursor as *mut u32).cast()},(&mut next as *mut u32).cast(),keys.as_mut_ptr().cast(),values.as_mut_ptr().cast(),&mut count,ptr::null())};
        let end=if r==0{false}else{match error_code(r){libc::ENOENT=>true,libc::EINVAL|libc::ENOSYS|libc::EOPNOTSUPP=>{self.audit_batch_enabled.set(false);return Ok(false)},libc::ENOSPC=>return Ok(false),e=>return Err(io::Error::from_raw_os_error(e).into())}};
        let n=count as usize;if n>BATCH||(!end&&n==0){bail!("invalid BPF audit batch count")}
        consume_entries(want,&keys[..n],&values[..n])?;total+=n;if total>self.capacity{bail!("BPF map traversal exceeded capacity")}
        if end{if !want.is_empty(){bail!("missing {} BPF map entries",want.len())}return Ok(true)}
        first=false;cursor=next;
    }
 }

}
#[cfg(test)]mod tests{use super::*;#[test]fn layout(){let k=key("192.0.2.1:123".parse().unwrap(),"192.0.2.2:456".parse().unwrap());assert_eq!(k[0],4);assert_eq!(&k[4..8],&[192,0,2,1]);assert_eq!(&k[20..24],&[192,0,2,2]);assert_eq!(&k[36..],&[0,123,1,200]);}}

#[cfg(test)]mod audit_tests{use super::*;
    #[test]fn verify_ipv6_forward_reverse_and_values(){let k:Key=("[2001:db8::1]:123".parse().unwrap(),"[2001:db8::2]:456".parse().unwrap());let mut expected=expected_entries([(k,16)].into_iter()).unwrap();assert_eq!(expected.len(),2);let a=key(k.0,k.1);let b=key(k.1,k.0);assert_eq!(a[0],6);assert_eq!(a[36..],[0,123,1,200]);consume_entries(&mut expected,&[a,b],&[0x10010,0x10010]).unwrap();assert!(expected.is_empty());assert!(consume_entries(&mut expected,&[a],&[0x10010]).is_err());}
    #[test]fn reject_wrong_value_and_conflict(){let k:Key=("192.0.2.1:123".parse().unwrap(),"192.0.2.2:456".parse().unwrap());let mut expected=expected_entries([(k,16)].into_iter()).unwrap();assert!(consume_entries(&mut expected,&[key(k.0,k.1)],&[0x10011]).is_err());assert!(expected_entries([(k,16),((k.1,k.0),17)].into_iter()).is_err());}
}
