//! libbpf loads the optional TC programs; Rust controls map lifecycle and keys.
use crate::diag::Key;
use anyhow::{bail,Result};use std::{ffi::{c_void,CString},io,net::{IpAddr,SocketAddr},ptr};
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
 fn bpf_map_lookup_elem(fd:i32,k:*const c_void,v:*mut c_void)->i32;
}
struct Object(*mut c_void);impl Drop for Object{fn drop(&mut self){unsafe{bpf_object__close(self.0)}}}
pub struct Bpf{_object:Object,map:i32,pub redirect:i32,pub classify:i32}
fn key(src:SocketAddr,dst:SocketAddr)->[u8;40]{let mut v=[0;40];v[0]=if src.is_ipv4(){4}else{6};for (a,i) in [(src,4),(dst,20)]{match a.ip(){IpAddr::V4(x)=>v[i..i+4].copy_from_slice(&x.octets()),IpAddr::V6(x)=>v[i..i+16].copy_from_slice(&x.octets())}}v[36..38].copy_from_slice(&src.port().to_be_bytes());v[38..40].copy_from_slice(&dst.port().to_be_bytes());v}
impl Bpf{
 pub fn load(max:usize)->Result<Self>{unsafe{let path=CString::new("/usr/local/lib/shape/classifier.o")?;let p=bpf_object__open_file(path.as_ptr(),ptr::null());if p.is_null()||libbpf_get_error(p)!=0{bail!("libbpf cannot open classifier object")};let obj=Object(p);let map=bpf_object__find_map_by_name(p,c"flows".as_ptr());if map.is_null(){bail!("BPF flow map missing")};if bpf_map__set_max_entries(map,(max*2) as u32)!=0{bail!("BPF map capacity rejected")};if bpf_object__load(p)!=0{bail!("BPF load failed: check kernel, CAP_BPF/CAP_NET_ADMIN and seccomp")};let mut fds=[0;2];for (i,name) in [c"redirect_match",c"classify"].iter().enumerate(){let prog=bpf_object__find_program_by_name(p,name.as_ptr());if prog.is_null(){bail!("BPF program missing")};fds[i]=bpf_program__fd(prog);}let map=bpf_map__fd(map);if map<0||fds.iter().any(|x|*x<0){bail!("BPF FD unavailable")};Ok(Self{_object:obj,map,redirect:fds[0],classify:fds[1]})}}
 pub fn update(&self,k:&Key,id:u16,add:bool)->Result<()>{for (s,d) in [(k.0,k.1),(k.1,k.0)]{let b=key(s,d);let v=0x10000u32|id as u32;let r=unsafe{if add{bpf_map_update_elem(self.map,b.as_ptr().cast(),(&v as *const u32).cast(),0)}else{bpf_map_delete_elem(self.map,b.as_ptr().cast())}};if r!=0{let e=io::Error::last_os_error();if add||e.raw_os_error()!=Some(libc::ENOENT){return Err(e.into())}}}Ok(())}
 pub fn contains(&self,k:&Key,id:u16)->bool{[(k.0,k.1),(k.1,k.0)].iter().all(|(s,d)|{let b=key(*s,*d);let mut v=0u32;let r=unsafe{bpf_map_lookup_elem(self.map,b.as_ptr().cast(),(&mut v as *mut u32).cast())};r==0&&v==(0x10000|id as u32)})}
}
#[cfg(test)]mod tests{use super::*;#[test]fn layout(){let k=key("192.0.2.1:123".parse().unwrap(),"192.0.2.2:456".parse().unwrap());assert_eq!(k[0],4);assert_eq!(&k[4..8],&[192,0,2,1]);assert_eq!(&k[20..24],&[192,0,2,2]);assert_eq!(&k[36..],&[0,123,1,200]);}}
