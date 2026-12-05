//! Linux SOCK_DIAG_BY_FAMILY: established TCP sockets, stable kernel cookie.
use anyhow::{bail, Context, Result};
use std::{collections::HashMap, net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr}, os::fd::{AsRawFd, FromRawFd, OwnedFd}, io};
pub type Key=(SocketAddr,SocketAddr); // local, remote
pub type Cookie=[u32;2];
pub type Snapshot=HashMap<Key,Cookie>;
fn u16n(b:&[u8])->u16{u16::from_ne_bytes(b[..2].try_into().unwrap())}
fn u32n(b:&[u8])->u32{u32::from_ne_bytes(b[..4].try_into().unwrap())}
pub fn normalize(ip:IpAddr)->IpAddr {match ip{IpAddr::V6(v)=>v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v)),x=>x}}
pub fn endpoint(s:&str)->Result<SocketAddr>{
    let s=s.strip_prefix("tcp:").unwrap_or(s);
    let (a,p)=s.rsplit_once(':').context("missing port separator")?;
    let a=a.trim_start_matches('[').trim_end_matches(']');
    if a.contains('%'){bail!("scoped IPv6 unsupported")}
    let ip=normalize(a.parse().context("invalid IP")?);let port:u16=p.parse().context("invalid port")?;
    if port==0 || ip.is_unspecified(){bail!("zero port or wildcard; check trustedXForwardedFor")}
    Ok(SocketAddr::new(ip,port))
}
fn addr(f:u8,b:&[u8],port:u16)->SocketAddr{
    let ip=if f==libc::AF_INET as u8{IpAddr::V4(Ipv4Addr::new(b[0],b[1],b[2],b[3]))}else{IpAddr::V6(Ipv6Addr::from(<[u8;16]>::try_from(&b[..16]).unwrap()))};SocketAddr::new(normalize(ip),port)
}
fn dump(family:u8,out:&mut Snapshot)->Result<()> {
    let raw=unsafe{libc::socket(libc::AF_NETLINK,libc::SOCK_RAW|libc::SOCK_CLOEXEC,libc::NETLINK_SOCK_DIAG)};
    if raw<0{return Err(io::Error::last_os_error().into())}let fd=unsafe{OwnedFd::from_raw_fd(raw)};let raw=fd.as_raw_fd();
    let timeout=libc::timeval{tv_sec:3,tv_usec:0};
    if unsafe{libc::setsockopt(raw,libc::SOL_SOCKET,libc::SO_RCVTIMEO,&timeout as *const _ as *const libc::c_void,std::mem::size_of_val(&timeout) as libc::socklen_t)}<0{return Err(io::Error::last_os_error().into())}
    let mut kernel:libc::sockaddr_nl=unsafe{std::mem::zeroed()};kernel.nl_family=libc::AF_NETLINK as u16;
    // nlmsghdr (16), inet_diag_req_v2 (56); native endian except network addresses/ports.
    let mut req=[0u8;72];req[0..4].copy_from_slice(&72u32.to_ne_bytes());req[4..6].copy_from_slice(&20u16.to_ne_bytes());req[6..8].copy_from_slice(&0x301u16.to_ne_bytes());req[8..12].copy_from_slice(&1u32.to_ne_bytes());req[16]=family;req[17]=libc::IPPROTO_TCP as u8;req[20..24].copy_from_slice(&2u32.to_ne_bytes());req[64..72].fill(0xff);
    if unsafe{libc::sendto(raw,req.as_ptr().cast(),req.len(),0,&kernel as *const _ as *const libc::sockaddr,std::mem::size_of_val(&kernel) as libc::socklen_t)} != req.len() as isize{return Err(io::Error::last_os_error().into())}
    let mut buf=vec![0u8;1024*1024];
    loop {
        let n=unsafe{libc::recv(raw,buf.as_mut_ptr().cast(),buf.len(),libc::MSG_TRUNC)};
        if n<0{return Err(io::Error::last_os_error().into())}if n==0 || n as usize>buf.len(){bail!("truncated sock_diag response")}
        let mut i=0;let n=n as usize;
        while i+16<=n {
            let len=u32n(&buf[i..]) as usize;if len<16||i+len>n{bail!("invalid netlink frame")}
            let typ=u16n(&buf[i+4..]);let flags=u16n(&buf[i+6..]);let seq=u32n(&buf[i+8..]);let p=&buf[i+16..i+len];
            if seq!=1 || flags&0x10!=0{bail!("interrupted sock_diag dump")}
            match typ {
                3=>{if p.len()>=4 && u32n(p)!=0{bail!("sock_diag dump error")};return Ok(())},
                2=>{if p.len()<4{bail!("short netlink error")};let e=u32n(p) as i32;if e!=0{return Err(io::Error::from_raw_os_error(-e).into())}},
                4=>bail!("sock_diag overrun"),
                20 if p.len()>=72 && p[0]==family && p[1]==1=>{
                    let l=addr(family,&p[8..24],u16::from_be_bytes([p[4],p[5]]));let r=addr(family,&p[24..40],u16::from_be_bytes([p[6],p[7]]));
                    let cookie=[u32n(&p[44..]),u32n(&p[48..])];if cookie!=[u32::MAX;2]{out.insert((l,r),cookie);}
                },_=>{}
            }
            i+=(len+3)&!3;
        }
    }
}
pub fn snapshot()->Result<Snapshot>{let mut out=HashMap::new();dump(libc::AF_INET as u8,&mut out)?;if let Err(e)=dump(libc::AF_INET6 as u8,&mut out){if !matches!(e.downcast_ref::<io::Error>().and_then(io::Error::raw_os_error),Some(libc::EAFNOSUPPORT)|Some(libc::EPROTONOSUPPORT)){return Err(e)}}Ok(out)}
// Exact socket query: no stale cross-batch tuple cache. For IPv4 also try a v4-mapped IPv6 socket.
fn exact_socket()->Result<OwnedFd>{
    let raw=unsafe{libc::socket(libc::AF_NETLINK,libc::SOCK_RAW|libc::SOCK_CLOEXEC,libc::NETLINK_SOCK_DIAG)};if raw<0{return Err(io::Error::last_os_error().into())}let fd=unsafe{OwnedFd::from_raw_fd(raw)};let raw=fd.as_raw_fd();let timeout=libc::timeval{tv_sec:0,tv_usec:250000};if unsafe{libc::setsockopt(raw,libc::SOL_SOCKET,libc::SO_RCVTIMEO,&timeout as *const _ as *const libc::c_void,std::mem::size_of_val(&timeout) as libc::socklen_t)}<0{return Err(io::Error::last_os_error().into())}
    Ok(fd)
}
fn exact(fd:&OwnedFd,k:&Key,family:u8,seq:u32)->Result<Option<Cookie>>{
    let raw=fd.as_raw_fd();
    let mut req=[0u8;72];req[..4].copy_from_slice(&72u32.to_ne_bytes());req[4..6].copy_from_slice(&20u16.to_ne_bytes());req[6..8].copy_from_slice(&1u16.to_ne_bytes());req[8..12].copy_from_slice(&seq.to_ne_bytes());req[16]=family;req[17]=libc::IPPROTO_TCP as u8;req[20..24].copy_from_slice(&2u32.to_ne_bytes());req[24..26].copy_from_slice(&k.0.port().to_be_bytes());req[26..28].copy_from_slice(&k.1.port().to_be_bytes());
    for (a,o) in [(k.0.ip(),28),(k.1.ip(),44)]{match a{IpAddr::V4(v) if family==libc::AF_INET as u8=>req[o..o+4].copy_from_slice(&v.octets()),IpAddr::V4(v)=>req[o..o+16].copy_from_slice(&v.to_ipv6_mapped().octets()),IpAddr::V6(v)=>req[o..o+16].copy_from_slice(&v.octets())}}req[64..72].fill(0xff);
    let mut kernel:libc::sockaddr_nl=unsafe{std::mem::zeroed()};kernel.nl_family=libc::AF_NETLINK as u16;if unsafe{libc::sendto(raw,req.as_ptr().cast(),req.len(),0,&kernel as *const _ as *const libc::sockaddr,std::mem::size_of_val(&kernel) as libc::socklen_t)}!=req.len() as isize{return Err(io::Error::last_os_error().into())}
    let mut buf=[0u8;8192];let n=unsafe{libc::recv(raw,buf.as_mut_ptr().cast(),buf.len(),libc::MSG_TRUNC)};if n<0{return Err(io::Error::last_os_error().into())}if n<16||n as usize>buf.len(){bail!("short exact reply")};let len=u32n(&buf) as usize;if len<16||len>n as usize||u32n(&buf[8..])!=seq{bail!("invalid exact reply")};let p=&buf[16..len];match u16n(&buf[4..]){2 if p.len()>=4=>{let e=u32n(p) as i32;if e== -libc::ENOENT||e== -libc::ESRCH{return Ok(None)}if e!=0{return Err(io::Error::from_raw_os_error(-e).into())}Ok(None)},20 if p.len()>=72=>{if p[0]!=family||p[1]!=1{return Ok(None)}let l=addr(family,&p[8..24],u16::from_be_bytes([p[4],p[5]]));let r=addr(family,&p[24..40],u16::from_be_bytes([p[6],p[7]]));let cookie=[u32n(&p[44..]),u32n(&p[48..])];if (l,r)!=*k||cookie==[u32::MAX;2]{bail!("exact query mismatch")};Ok(Some(cookie))},_=>bail!("unexpected exact reply")}
}
fn parse_ss(text:&str)->Snapshot{let mut out=HashMap::new();for l in text.lines(){let p:Vec<&str>=l.split_whitespace().collect();if p.len()<5{continue}let (Ok(local),Ok(remote))=(endpoint(p[2]),endpoint(p[3]))else{continue};let Some(c)=p[4..].iter().find_map(|s|s.strip_prefix("sk:").and_then(|v|u64::from_str_radix(v,16).ok()))else{continue};out.insert((local,remote),[c as u32,(c>>32) as u32]);}out}
#[derive(Clone,Copy,Debug)]pub enum Backend{Netlink,Ss}
impl Backend{
    pub fn select(mode:&str)->Result<Self>{match mode{"netlink"=>{snapshot()?;Ok(Self::Netlink)},"ss"=>{Self::Ss.read()?;Ok(Self::Ss)},"auto"=>match snapshot(){Ok(_)=>Ok(Self::Netlink),Err(e)=>{eprintln!("SOCK_DIAG unavailable ({e:#}); using batched ss snapshots");Self::Ss.read()?;Ok(Self::Ss)}},_=>bail!("socket_backend must be auto, netlink or ss")}}
    pub fn read_keys(self,keys:&std::collections::HashSet<Key>,threshold:usize)->Result<Snapshot>{if keys.is_empty(){return Ok(HashMap::new())}if matches!(self,Self::Ss)||keys.len()>threshold{return self.read()}let fd=match exact_socket(){Ok(fd)=>fd,Err(_)=>return self.read()};let mut seq=0u32;let mut query=|k:&Key,family:u8|{seq=seq.wrapping_add(1);exact(&fd,k,family,seq)};let mut out=HashMap::new();for k in keys{let result=if k.0.is_ipv4(){match query(k,libc::AF_INET as u8){Ok(None)=>query(k,libc::AF_INET6 as u8),x=>x}}else{query(k,libc::AF_INET6 as u8)};match result{Ok(Some(c))=>{out.insert(*k,c);},Ok(None)=>{},Err(_)=>return self.read()}}// A miss may be a dual-stack or bound-device socket: verify via dump before skipping.
        if out.len()!=keys.len(){return self.read()}Ok(out)}
    pub fn read(self)->Result<Snapshot>{match self{Self::Netlink=>snapshot(),Self::Ss=>{let p=std::process::Command::new("ss").args(["-Htn","-e","state","established"]).output()?;if !p.status.success(){bail!("ss snapshot failed")};Ok(parse_ss(&String::from_utf8(p.stdout)?))}}}
}
#[cfg(test)]mod tests{use super::*;#[test]fn parse(){assert_eq!(endpoint("tcp:127.0.0.1:45000").unwrap().port(),45000);assert_eq!(endpoint("[::ffff:192.0.2.1]:123").unwrap().ip().to_string(),"192.0.2.1");assert!(endpoint("192.0.2.1:0").is_err());assert!(endpoint("0.0.0.0:2").is_err());assert!(endpoint("udp:192.0.2.1:2").is_err());}#[test]fn ss_parse(){let a= parse_ss("0 0 192.0.2.1:11112 192.0.2.2:53124 uid:0 ino:12 sk:123456789ab");assert_eq!(a.values().next(),Some(&[0x456789ab,0x123]));}#[test]fn live(){let l=std::net::TcpListener::bind("127.0.0.1:0").unwrap();let a=std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();let (b,_)=l.accept().unwrap();let s=snapshot().unwrap();assert!(s.contains_key(&(b.local_addr().unwrap(),a.local_addr().unwrap())));}}

/// Destruction multicast is a hint, not the authority: periodic cookie snapshots
/// are retained to handle missed events, closed-but-not-destroyed sockets and queue loss.
pub struct DestroyEvents(OwnedFd);
impl DestroyEvents {
 pub fn open()->Result<Self>{let raw=unsafe{libc::socket(libc::AF_NETLINK,libc::SOCK_RAW|libc::SOCK_CLOEXEC|libc::SOCK_NONBLOCK,libc::NETLINK_SOCK_DIAG)};if raw<0{return Err(io::Error::last_os_error().into())}let fd=unsafe{OwnedFd::from_raw_fd(raw)};let mut sa:libc::sockaddr_nl=unsafe{std::mem::zeroed()};sa.nl_family=libc::AF_NETLINK as u16;sa.nl_groups=1|4;if unsafe{libc::bind(raw,(&sa as *const libc::sockaddr_nl).cast(),std::mem::size_of_val(&sa) as _)}<0{return Err(io::Error::last_os_error().into())}Ok(Self(fd))}
 pub fn drain(&self)->Result<Vec<(Key,Cookie)>>{let mut result=vec![];let mut buf=[0u8;65536];for _ in 0..64{let n=unsafe{libc::recv(self.0.as_raw_fd(),buf.as_mut_ptr().cast(),buf.len(),libc::MSG_TRUNC)};if n<0{let e=io::Error::last_os_error();if e.kind()==io::ErrorKind::WouldBlock{break}return Err(e.into())}if n==0{break}if n as usize>buf.len(){bail!("destroy multicast truncated")};let mut i=0;while i+16<=n as usize{let len=u32n(&buf[i..]) as usize;if len<16||i+len>n as usize{bail!("invalid destroy event")};let p=&buf[i+16..i+len];if u16n(&buf[i+4..])==20&&p.len()>=72&&(p[0]==libc::AF_INET as u8||p[0]==libc::AF_INET6 as u8){let l=addr(p[0],&p[8..24],u16::from_be_bytes([p[4],p[5]]));let r=addr(p[0],&p[24..40],u16::from_be_bytes([p[6],p[7]]));let c=[u32n(&p[44..]),u32n(&p[48..])];if c!=[u32::MAX;2]{result.push(((l,r),c));}}i+=(len+3)&!3;}}Ok(result)}
}
