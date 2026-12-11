//! Minimal Linux RTNETLINK control plane for the owned HTB/IFB/flower rules.
//! All integer fields use native byte order except network headers/addresses.
use anyhow::{bail,Context,Result};
use serde_json::{json,Value};
use std::{collections::HashMap,cell::{Cell,RefCell},ffi::CString,fs,io,net::IpAddr,os::fd::{AsRawFd,FromRawFd,OwnedFd}};
const REQUEST:u16=1;const ACK:u16=4;const DUMP:u16=0x300;const CREATE:u16=0x400;const EXCL:u16=0x200;const REPLACE:u16=0x100;
const ROOT:u32=0xffff_ffff;const INGRESS:u32=0xffff_fff2;const EGRESS:u32=0xffff_fff3;const CLSACT:u32=0xffff_0000;
fn n16(b:&[u8])->u16{u16::from_ne_bytes(b[..2].try_into().unwrap())}fn n32(b:&[u8])->u32{u32::from_ne_bytes(b[..4].try_into().unwrap())}fn n64(b:&[u8])->u64{u64::from_ne_bytes(b[..8].try_into().unwrap())}
fn u32s(v:&[u32])->Vec<u8>{v.iter().flat_map(|x|x.to_ne_bytes()).collect()}
fn attr(o:&mut Vec<u8>,kind:u16,v:&[u8]){let n=v.len()+4;assert!(n<=u16::MAX as usize);o.extend((n as u16).to_ne_bytes());o.extend(kind.to_ne_bytes());o.extend(v);while o.len()%4!=0{o.push(0)}}
fn a32(o:&mut Vec<u8>,k:u16,v:u32){attr(o,k,&v.to_ne_bytes())}fn text(o:&mut Vec<u8>,k:u16,s:&str){let mut v=s.as_bytes().to_vec();v.push(0);attr(o,k,&v)}
fn each_attr<'a>(mut p:&'a[u8],mut visit:impl FnMut(u16,&'a[u8]))->Result<()>{while p.len()>=4{let n=n16(p) as usize;if n<4||n>p.len(){bail!("bad netlink attribute")};visit(n16(&p[2..])&0x3fff,&p[4..n]);let step=(n+3)&!3;if step>p.len(){break}p=&p[step..]}Ok(())}
fn attrs(p:&[u8])->Result<Vec<(u16,&[u8])>>{let mut out=vec![];each_attr(p,|k,v|out.push((k,v)))?;Ok(out)}
fn attr_value(p:&[u8],kind:u16)->Result<Option<&[u8]>>{let mut out=None;each_attr(p,|k,v|{if k==kind&&out.is_none(){out=Some(v)}})?;Ok(out)}
fn s(v:&[u8])->String{String::from_utf8_lossy(v.split(|b|*b==0).next().unwrap_or(&[])).into_owned()}
fn get<'a>(a:&[(u16,&'a[u8])],k:u16)->Option<&'a[u8]>{a.iter().find(|(t,_)|*t==k).map(|(_,v)|*v)}
pub fn index(d:&str)->Result<u32>{let d=CString::new(d)?;let i=unsafe{libc::if_nametoindex(d.as_ptr())};if i==0{bail!("interface missing: {}",d.to_string_lossy())}Ok(i)}
fn cached_index(cache:&mut HashMap<String,u32>,d:&str)->Result<u32>{if let Some(&i)=cache.get(d){return Ok(i)}let i=index(d)?;cache.insert(d.to_owned(),i);Ok(i)}
fn ifname(i:u32)->Result<String>{let mut buf=[0 as libc::c_char;libc::IF_NAMESIZE];let p=unsafe{libc::if_indextoname(i,buf.as_mut_ptr())};if p.is_null(){return Err(io::Error::last_os_error().into())}Ok(unsafe{std::ffi::CStr::from_ptr(p)}.to_string_lossy().into_owned())}
pub fn errno(e:&anyhow::Error,n:i32)->bool{e.chain().any(|e|e.downcast_ref::<io::Error>().and_then(io::Error::raw_os_error)==Some(n))}
const MAX_BATCH:usize=16;
const MAX_BATCH_BYTES:usize=48*1024;
struct Mutation{typ:u16,flags:u16,payload:Vec<u8>,delete:bool,label:String}
fn append_request(out:&mut Vec<u8>,typ:u16,flags:u16,seq:u32,p:&[u8]){
    out.extend(((p.len()+16) as u32).to_ne_bytes());out.extend(typ.to_ne_bytes());out.extend((flags|REQUEST).to_ne_bytes());out.extend(seq.to_ne_bytes());out.extend(0u32.to_ne_bytes());out.extend(p);while out.len()%4!=0{out.push(0)}
}
struct Nl{fd:OwnedFd,seq:Cell<u32>,buf:RefCell<Vec<u8>>,batches:Cell<u64>,mutations:Cell<u64>}
impl Nl{
 fn new()->Result<Self>{let raw=unsafe{libc::socket(libc::AF_NETLINK,libc::SOCK_RAW|libc::SOCK_CLOEXEC,libc::NETLINK_ROUTE)};if raw<0{return Err(io::Error::last_os_error().into())}let fd=unsafe{OwnedFd::from_raw_fd(raw)};let t=libc::timeval{tv_sec:2,tv_usec:0};if unsafe{libc::setsockopt(raw,libc::SOL_SOCKET,libc::SO_RCVTIMEO,(&t as *const libc::timeval).cast(),std::mem::size_of_val(&t) as _)}<0{return Err(io::Error::last_os_error().into())}let mut local:libc::sockaddr_nl=unsafe{std::mem::zeroed()};local.nl_family=libc::AF_NETLINK as _;if unsafe{libc::bind(raw,(&local as *const libc::sockaddr_nl).cast(),std::mem::size_of_val(&local) as _)}<0{return Err(io::Error::last_os_error().into())}Ok(Self{fd,seq:Cell::new(0),buf:RefCell::new(vec![0u8;65536]),batches:Cell::new(0),mutations:Cell::new(0)})}
 fn req(&self,typ:u16,flags:u16,p:&[u8])->Result<Vec<(u16,Vec<u8>)>>{let mut out=Vec::new();self.req_visit(typ,flags,p,|kind,body|{out.push((kind,body.to_vec()));Ok(())})?;Ok(out)}
 fn req_visit(&self,typ:u16,flags:u16,p:&[u8],mut visit:impl FnMut(u16,&[u8])->Result<()>)->Result<()>{let seq=self.seq.get().wrapping_add(1);self.seq.set(seq);let mut m=Vec::with_capacity(p.len()+16);m.extend(((p.len()+16) as u32).to_ne_bytes());m.extend(typ.to_ne_bytes());m.extend((flags|REQUEST).to_ne_bytes());m.extend(seq.to_ne_bytes());m.extend(0u32.to_ne_bytes());m.extend(p);let raw=self.fd.as_raw_fd();let mut kernel:libc::sockaddr_nl=unsafe{std::mem::zeroed()};kernel.nl_family=libc::AF_NETLINK as _;if unsafe{libc::sendto(raw,m.as_ptr().cast(),m.len(),0,(&kernel as *const libc::sockaddr_nl).cast(),std::mem::size_of_val(&kernel) as _)}!=m.len() as isize{return Err(io::Error::last_os_error().into())}let mut buf=self.buf.borrow_mut();let mut visit_error=None;loop{let mut from:libc::sockaddr_nl=unsafe{std::mem::zeroed()};let mut addrlen=std::mem::size_of_val(&from) as libc::socklen_t;let n=unsafe{libc::recvfrom(raw,buf.as_mut_ptr().cast(),buf.len(),libc::MSG_TRUNC,(&mut from as *mut libc::sockaddr_nl).cast(),&mut addrlen)};if n<0{let e=io::Error::last_os_error();if e.kind()==io::ErrorKind::Interrupted{continue}return Err(e.into())}if addrlen as usize!=std::mem::size_of_val(&from)||from.nl_family!=libc::AF_NETLINK as u16||from.nl_pid!=0{bail!("non-kernel rtnetlink reply")}if n<16||n as usize>buf.len(){bail!("truncated rtnetlink reply")}let mut pos=0;while pos+16<=n as usize{let h=&buf[pos..n as usize];let len=n32(h) as usize;if len<16||len>h.len(){bail!("invalid netlink header")};let kind=n16(&h[4..]);let f=n16(&h[6..]);if n32(&h[8..])!=seq{pos+=(len+3)&!3;continue}if f&0x10!=0{bail!("interrupted netlink dump")}let body=&h[16..len];match kind{2=>{if body.len()<4{bail!("short netlink ACK")};let e=n32(body) as i32;if e!=0{return Err(io::Error::from_raw_os_error(-e).into())}return visit_error.map_or(Ok(()),Err)},3=>{if body.len()>=4&&n32(body)!=0{bail!("netlink dump failed")}return visit_error.map_or(Ok(()),Err)},4=>bail!("netlink overrun"),_=>{if visit_error.is_none(){if let Err(e)=visit(kind,body){visit_error=Some(e);}}if flags&DUMP!=DUMP&&flags&ACK==0&&f&2==0{return visit_error.map_or(Ok(()),Err)}}}pos+=(len+3)&!3;}}}
 // A datagram is processed in order by RTNETLINK, but is not atomic.
 // Drain every ACK even when a command fails; caller reconciles partial writes.
 fn mutate(&self,ops:&[Mutation])->Result<()> {
    if ops.is_empty(){return Ok(())}if ops.len()>MAX_BATCH{bail!("rtnetlink batch too large")}
    let mut packet=Vec::with_capacity(ops.iter().map(|o|o.payload.len()+19).sum());
    let mut pending=Vec::with_capacity(ops.len());
    for (i,o) in ops.iter().enumerate(){let seq=self.seq.get().wrapping_add(1);self.seq.set(seq);append_request(&mut packet,o.typ,o.flags|ACK,seq,&o.payload);pending.push((seq,i));}
    if packet.len()>MAX_BATCH_BYTES{bail!("rtnetlink packet too large")}
    self.batches.set(self.batches.get()+1);self.mutations.set(self.mutations.get()+ops.len() as u64);
    let raw=self.fd.as_raw_fd();let mut kernel:libc::sockaddr_nl=unsafe{std::mem::zeroed()};kernel.nl_family=libc::AF_NETLINK as _;
    if unsafe{libc::sendto(raw,packet.as_ptr().cast(),packet.len(),0,(&kernel as *const libc::sockaddr_nl).cast(),std::mem::size_of_val(&kernel) as _)}!=packet.len() as isize{return Err(io::Error::last_os_error().into())}
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(2);let mut buf=self.buf.borrow_mut();let mut failure=None;
    while !pending.is_empty(){
        if std::time::Instant::now()>=deadline{bail!("rtnetlink batch ACK deadline; {} missing",pending.len())}
        let mut from:libc::sockaddr_nl=unsafe{std::mem::zeroed()};let mut addrlen=std::mem::size_of_val(&from) as libc::socklen_t;
        let n=unsafe{libc::recvfrom(raw,buf.as_mut_ptr().cast(),buf.len(),libc::MSG_TRUNC,(&mut from as *mut libc::sockaddr_nl).cast(),&mut addrlen)};
        if n<0{let e=io::Error::last_os_error();if e.kind()==io::ErrorKind::Interrupted{continue}return Err(e).context("rtnetlink batch ACK")}
        if addrlen as usize!=std::mem::size_of_val(&from)||from.nl_family!=libc::AF_NETLINK as u16||from.nl_pid!=0{continue}
        if n<16||n as usize>buf.len(){bail!("truncated rtnetlink batch reply")}
        let mut pos=0;while pos+16<=n as usize{let h=&buf[pos..n as usize];let len=n32(h) as usize;if len<16||len>h.len(){bail!("invalid rtnetlink batch header")}
            let kind=n16(&h[4..]);let seq=n32(&h[8..]);if kind==4{bail!("rtnetlink overrun")}
            if let Some(slot)=pending.iter().position(|(s,_)|*s==seq){
                if kind!=2||len<20{bail!("unexpected rtnetlink ACK type/length")}
                let (_,i)=pending.swap_remove(slot);let e=n32(&h[16..]) as i32;
                if e!=0&&!(ops[i].delete&&(e == -libc::ENOENT||e == -libc::ESRCH))&&failure.is_none(){failure=Some(anyhow::Error::new(io::Error::from_raw_os_error(-e)).context(ops[i].label.clone()));}
            }pos+=(len+3)&!3;
        }
    }
    match failure{Some(e)=>Err(e),None=>Ok(())}
 }

}
fn linkmsg(i:u32,flags:u32,change:u32)->Vec<u8>{let mut p=vec![0;4];p.extend(u32s(&[i,flags,change]));p}
fn tcmsg(i:u32,handle:u32,parent:u32,info:u32)->Vec<u8>{let mut p=vec![0;4];p.extend(u32s(&[i,handle,parent,info]));p}
fn handle(s:&str)->Result<u32>{if let Some((a,b))=s.split_once(':'){Ok((u32::from_str_radix(a,16)?<<16)|if b.is_empty(){0}else{u32::from_str_radix(b,16)?})}else{Ok(u32::from_str_radix(s.trim_start_matches("0x"),16)?)}}
fn after<'a>(a:&[&'a str],k:&str)->Result<&'a str>{a.iter().position(|v|*v==k).and_then(|i|a.get(i+1)).copied().with_context(||format!("missing {k}"))}
fn proto(s:&str)->Result<u16>{match s{"ip"=>Ok(0x0800),"ipv6"=>Ok(0x86dd),_=>bail!("unsupported protocol {s}")}}
fn parent(a:&[&str])->Result<u32>{if a.contains(&"root"){Ok(ROOT)}else if a.contains(&"ingress"){Ok(INGRESS)}else if a.contains(&"egress"){Ok(EGRESS)}else{handle(after(a,"parent")?)}}
fn ipbytes(a:IpAddr)->Vec<u8>{match a{IpAddr::V4(v)=>v.octets().to_vec(),IpAddr::V6(v)=>v.octets().to_vec()}}
fn tc_ticks()->Result<f64>{let t=fs::read_to_string("/proc/net/psched")?;let v:Vec<u32>=t.split_whitespace().map(|s|u32::from_str_radix(s,16)).collect::<std::result::Result<_,_>>()?;if v.len()<3||v[1]==0||v[2]==0{bail!("invalid psched clock")};let a=if v[2]==1_000_000_000{v[1]}else{v[0]};Ok(a as f64/v[1] as f64*v[2] as f64/1e6)}
fn rate_spec(rate:u64)->Vec<u8>{let mut v=vec![3,1,0,0];v.extend((-1i16).to_ne_bytes());v.extend(0u16.to_ne_bytes());v.extend((rate.min(u32::MAX as u64) as u32).to_ne_bytes());v}
fn ticks(rate:u64,size:u64,f:f64)->u32{(size as f64/rate as f64*1e6*f).ceil().min(u32::MAX as f64) as u32}
// Linux UAPI TCA_FQ_CODEL_LIMIT=2, FLOWS=5, MEMORY_LIMIT=9.
fn fq_codel_opts(a:&[&str])->Result<Vec<u8>>{let mut o=vec![];for (key,kind) in [("limit",2),("flows",5),("memory_limit",9)]{if a.contains(&key){let value:u32=after(a,key)?.parse()?;if value==0{bail!("invalid fq_codel {key}")};a32(&mut o,kind,value);}}Ok(o)}
fn htb_opts(rate:u64,ceil:u64,prio:u32,quantum:u32,f:f64)->Result<Vec<u8>>{if rate==0||ceil<rate{bail!("invalid HTB rates")};let r=rate.checked_mul(125).context("rate overflow")?;let c=ceil.checked_mul(125).context("ceil overflow")?;let mut v=rate_spec(r);v.extend(rate_spec(c));v.extend(u32s(&[ticks(r,r/100+1600,f),ticks(c,c/100+1600,f),quantum,0,prio]));let mut o=vec![];attr(&mut o,1,&v);for (k,b) in [(4,r),(3,c)]{let mut table=[0u8;1024];for (i,word) in table.chunks_exact_mut(4).enumerate(){word.copy_from_slice(&ticks(b,(i as u64+1)*8,f).to_ne_bytes());}attr(&mut o,k,&table);}if r>=u32::MAX as u64{attr(&mut o,6,&r.to_ne_bytes())}if c>=u32::MAX as u64{attr(&mut o,7,&c.to_ne_bytes())}Ok(o)}
fn mirred(target:u32,cookie:Option<&[u8]>)->Vec<u8>{let mut opt=vec![];attr(&mut opt,2,&u32s(&[0,0,4,0,0,1,target]));let mut act=vec![];text(&mut act,1,"mirred");attr(&mut act,2,&opt);if let Some(c)=cookie{attr(&mut act,6,c);}let mut list=vec![];attr(&mut list,1,&act);list}
fn cookie_bytes(s:&str)->Result<Vec<u8>>{if s.len()!=32||!s.bytes().all(|b|b.is_ascii_hexdigit()){bail!("invalid action cookie")};(0..s.len()).step_by(2).map(|i|Ok(u8::from_str_radix(&s[i..i+2],16)?)).collect()}
fn action_cookie_raw(options:&[u8],kind:&str)->Result<Option<[u8;16]>>{
    let k=match kind{"flower"=>3,"bpf"=>1,_=>return Ok(None)};
    let Some(list)=attr_value(options,k)?else{return Ok(None)};
    let mut count=0;let mut action=None;each_attr(list,|_,v|{count+=1;if action.is_none(){action=Some(v)}})?;
    if count!=1{return Ok(None)}let Some(action)=action else{return Ok(None)};
    if attr_value(action,1)?.and_then(|v|v.split(|b|*b==0).next())!=Some(&b"mirred"[..]){return Ok(None)}
    Ok(attr_value(action,6)?.and_then(|c|c.try_into().ok()))
}
fn action_cookie(options:&[u8],kind:&str)->Result<Option<String>>{Ok(action_cookie_raw(options,kind)?.map(|c|c.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("")))}
#[derive(Debug)]pub struct FilterRow{pub pref:u32,pub handle:u32,pub protocol:&'static str,pub kind:&'static str,pub chain:u32,pub cookie:Option<[u8;16]>}
fn filter_row(p:&[u8],i:u32)->Result<Option<FilterRow>>{
    if p.len()<20||n32(&p[4..])!=i{return Ok(None)}
    let info=n32(&p[16..]);let pref=info>>16;let handle=n32(&p[8..]);
    if !matches!(pref,49150|49151)||handle==0{return Ok(None)}
    let protocol=match u16::from_be(info as u16){0x0800=>"ip",0x86dd=>"ipv6",_=>"other"};
    let mut kind_attr=None;let mut options=None;let mut chain_attr=None;each_attr(&p[20..],|k,v|match k{1 if kind_attr.is_none()=>kind_attr=Some(v),2 if options.is_none()=>options=Some(v),11 if chain_attr.is_none()=>chain_attr=Some(v),_=>{}})?;
    let kind=match kind_attr.and_then(|v|v.split(|b|*b==0).next()){Some(v) if v==b"flower"=>"flower",Some(v) if v==b"bpf"=>"bpf",_=>"other"};
    let chain=chain_attr.filter(|v|v.len()>=4).map(n32).unwrap_or(0);
    let cookie=match options{Some(o)=>action_cookie_raw(o,kind)?,None=>None};
    Ok(Some(FilterRow{pref,handle,protocol,kind,chain,cookie}))
}

pub struct Native{nl:Nl,tick:f64}
impl Native{
 pub fn batch_stats(&self)->(u64,u64){(self.nl.batches.get(),self.nl.mutations.get())}
 pub fn new()->Result<Self>{let x=Self{nl:Nl::new()?,tick:tc_ticks()?};x.links()?;Ok(x)}
 pub fn links(&self)->Result<Vec<Value>>{let mut out=vec![];for (t,p) in self.nl.req(18,DUMP,&linkmsg(0,0,0))?{if t!=16||p.len()<16{continue}let a=attrs(&p[16..])?;if let Some(n)=get(&a,3){out.push(json!({"ifname":s(n),"ifalias":get(&a,20).map(s).unwrap_or_default(),"ifindex":n32(&p[4..])}));}}Ok(out)}
 pub fn ip(&self,a:&[&str])->Result<()> {let op=*a.get(1).context("missing link operation")?;let mut p;let (t,flags)=match op{"add"=>{p=linkmsg(0,0,0);text(&mut p,3,after(a,"name")?);let mut info=vec![];text(&mut info,1,after(a,"type")?);attr(&mut p,18,&info);(16,CREATE|EXCL)},"set"=>{p=linkmsg(index(after(a,"dev")?)?,if a.contains(&"up"){1}else{0},if a.contains(&"up"){1}else{0});if a.contains(&"alias"){text(&mut p,20,after(a,"alias")?)}(16,0)},"del"=>{p=linkmsg(index(after(a,"dev")?)?,0,0);(17,0)},_=>bail!("unsupported link operation")};self.nl.req(t,flags|ACK,&p)?;Ok(())}
 pub fn route(&self,local:IpAddr,remote:IpAddr)->Result<String>{let bits=if remote.is_ipv4(){32}else{128};let mut p=vec![if bits==32{2}else{10},bits,bits,0,0,0,0,0,0,0,0,0];attr(&mut p,1,&ipbytes(remote));attr(&mut p,2,&ipbytes(local));for (t,p) in self.nl.req(26,0,&p)?{if t==24&&p.len()>=12{let a=attrs(&p[12..])?;if let Some(v)=get(&a,4).filter(|v|v.len()>=4){return ifname(n32(v))}}}bail!("no route interface")}
 pub fn visit_filters(&self,dev:&str,par:u32,mut visit:impl FnMut(FilterRow))->Result<()> {let i=index(dev)?;self.nl.req_visit(46,DUMP,&tcmsg(i,0,par,0),|_,p|{if let Some(row)=filter_row(p,i)?{visit(row);}Ok(())})}
 pub fn list(&self,dev:&str,typ:u16,par:u32)->Result<Vec<Value>>{let i=index(dev)?;let mut out=vec![];for (_,p) in self.nl.req(typ,DUMP,&tcmsg(i,0,par,0))?{if p.len()<20||n32(&p[4..])!=i{continue}let a=attrs(&p[20..])?;let info=n32(&p[16..]);let pr=info>>16;let protocol=match u16::from_be(info as u16){0x0800=>"ip",0x86dd=>"ipv6",_=>"other"};let kind=get(&a,1).map(s).unwrap_or_default();let mut v=json!({"kind":kind,"handle":n32(&p[8..]),"parent":n32(&p[12..]),"pref":pr,"protocol":protocol,"chain":get(&a,11).filter(|v|v.len()>=4).map(n32).unwrap_or(0)});if typ==46{if let Some(o)=get(&a,2){if let Some(c)=action_cookie(o,v["kind"].as_str().unwrap_or(""))?{v["cookie"]=json!(c);}}}if typ==42&&v["kind"]=="htb"{if let Some(o)=get(&a,2){let o=attrs(o)?;if let Some(b)=get(&o,1).filter(|b|b.len()>=44){let rate=get(&o,6).filter(|b|b.len()>=8).map(n64).unwrap_or(n32(&b[8..]) as u64);let ceil=get(&o,7).filter(|b|b.len()>=8).map(n64).unwrap_or(n32(&b[20..]) as u64);v["rate_kbit"]=json!(rate/125);v["ceil_kbit"]=json!(ceil/125);}}}if typ==38&&v["kind"]=="fq_codel"{if let Some(o)=get(&a,2){let o=attrs(o)?;for (name,kind) in [("limit",2),("flows",5),("memory_limit",9)]{if let Some(b)=get(&o,kind).filter(|b|b.len()>=4){v[name]=json!(n32(b));}}}}out.push(v);}Ok(out)}
 pub fn query(&self,prog:&str,a:&[&str])->Result<Vec<Value>>{if prog=="ip"{if a.contains(&"route"){let remote:IpAddr=after(a,"get")?.parse()?;let local:IpAddr=after(a,"from")?.parse()?;return Ok(vec![json!({"dev":self.route(local,remote)?})])}return self.links()}let d=after(a,"dev")?;if a.contains(&"qdisc"){self.list(d,38,0)}else if a.contains(&"filter"){self.list(d,46,parent(a)?)}else{bail!("unsupported native query")}}
 fn encode_tc(&self,a:&[&str],indexes:&mut HashMap<String,u32>)->Result<Mutation> {let dev=after(a,"dev")?;let i=cached_index(indexes,dev)?;let op=*a.get(1).context("missing TC operation")?;let del=op=="del";let flags=ACK|match op{"add"=>CREATE|EXCL,"change"=>0,"replace"=>CREATE|REPLACE,"del"=>0,_=>bail!("unsupported TC operation")};let mut p;let typ;match a[0]{"qdisc"=>{let cls=a.contains(&"clsact");let par=if cls{0xffff_fff1}else{parent(a)?};let h=if cls{CLSACT}else if a.contains(&"handle"){handle(after(a,"handle")?)?}else{0};p=tcmsg(i,h,par,0);typ=if del{37}else{36};if !del{let kind=if cls{"clsact"}else if a.contains(&"htb"){"htb"}else{"fq_codel"};text(&mut p,1,kind);if kind=="htb"{let mut o=vec![];attr(&mut o,2,&u32s(&[3,10,u32::from_str_radix(after(a,"default")?,16)?,0,0]));attr(&mut p,2,&o)}else if kind=="fq_codel"{let o=fq_codel_opts(a)?;if !o.is_empty(){attr(&mut p,2,&o);}}}},"class"=>{let h=handle(after(a,"classid")?)?;let par=if a.contains(&"parent"){parent(a)?}else{0};p=tcmsg(i,h,par,0);typ=if del{41}else{40};if !del{let rate=after(a,"rate")?.trim_end_matches("kbit").parse()?;let ceil=after(a,"ceil")?.trim_end_matches("kbit").parse()?;let prio=after(a,"prio").unwrap_or("0").parse()?;let quantum=after(a,"quantum").unwrap_or("0").parse()?;text(&mut p,1,"htb");attr(&mut p,2,&htb_opts(rate,ceil,prio,quantum,self.tick)?)}},"filter"=>{let pref:u32=after(a,"pref")?.parse()?;let et=proto(after(a,"protocol")?)?;let h=if a.contains(&"handle"){handle(after(a,"handle")?)?}else{0};p=tcmsg(i,h,parent(a)?,(pref<<16)|et.to_be() as u32);typ=if del{45}else{44};if !del{let mut o=vec![];let source:IpAddr=after(a,"src_ip")?.parse()?;let dest:IpAddr=after(a,"dst_ip")?.parse()?;let (sk,dk)=if source.is_ipv4(){(10,12)}else{(14,16)};let b=ipbytes(source);attr(&mut o,sk,&b);attr(&mut o,sk+1,&vec![255;b.len()]);let b=ipbytes(dest);attr(&mut o,dk,&b);attr(&mut o,dk+1,&vec![255;b.len()]);attr(&mut o,8,&et.to_be_bytes());attr(&mut o,9,&[6]);for (k,n) in [(18,"src_port"),(19,"dst_port")]{let port:u16=after(a,n)?.parse()?;attr(&mut o,k,&port.to_be_bytes());attr(&mut o,if k==18{35}else{36},&u16::MAX.to_be_bytes());}a32(&mut o,22,1);if a.contains(&"classid"){a32(&mut o,1,handle(after(a,"classid")?)?)}else{let pos=a.iter().position(|v|*v=="redirect").context("missing mirred target")?;let target=*a.get(pos+2).context("missing mirred target")?;let cookie=cookie_bytes(after(a,"cookie")?)?;attr(&mut o,3,&mirred(cached_index(indexes,target)?,Some(&cookie)));}text(&mut p,1,"flower");attr(&mut p,2,&o)}else if h!=0{let kind=if a.contains(&"bpf"){"bpf"}else{"flower"};text(&mut p,1,kind)}},_=>bail!("unsupported TC object")};Ok(Mutation{typ,flags,payload:p,delete:del,label:a.join(" ")})}
 pub fn tc(&self,a:&[&str])->Result<()> {let o=self.encode_tc(a,&mut HashMap::new())?;let r=self.nl.req(o.typ,o.flags,&o.payload);match r{Ok(_)=>Ok(()),Err(e) if o.delete&&(errno(&e,libc::ENOENT)||errno(&e,libc::ESRCH))=>Ok(()),Err(e)=>Err(e).context(o.label)}}
 // Caller flushes at map boundaries; never reorder class/filter dependencies.
 pub fn tc_batch(&self,commands:&[String])->Result<()> {let mut ops=Vec::with_capacity(MAX_BATCH);let mut indexes=HashMap::new();let mut size=0;for cmd in commands{let args:Vec<_>=cmd.split_whitespace().collect();let op=self.encode_tc(&args,&mut indexes)?;let bytes=(op.payload.len()+19)&!3;if !ops.is_empty()&&(ops.len()==MAX_BATCH||size+bytes>MAX_BATCH_BYTES){self.nl.mutate(&ops)?;ops.clear();size=0;}size+=bytes;ops.push(op);}self.nl.mutate(&ops)}
 pub fn bpf_filter(&self,dev:&str,par:u32,protocol:&str,pref:u32,fd:i32,redirect:Option<&str>,cookie:Option<&str>)->Result<()> {let et=proto(protocol)?;let mut p=tcmsg(index(dev)?,1,par,(pref<<16)|et.to_be() as u32);let mut o=vec![];a32(&mut o,6,fd as u32);text(&mut o,7,"shape_lookup");a32(&mut o,9,1);if let Some(d)=redirect{let c=cookie_bytes(cookie.context("missing redirect ownership cookie")?)?;attr(&mut o,1,&mirred(index(d)?,Some(&c)));}text(&mut p,1,"bpf");attr(&mut p,2,&o);self.nl.req(44,ACK|CREATE|EXCL,&p)?;Ok(())}
}
#[cfg(test)]mod tests{use super::*;#[test]fn encoding(){assert_eq!(handle("1:10").unwrap(),0x10010);assert_eq!(rate_spec(125000).len(),12);let o=htb_opts(2000,10000,0,1514,15.625).unwrap();let a=attrs(&o).unwrap();assert_eq!(get(&a,1).unwrap().len(),44);assert_eq!(get(&a,4).unwrap().len(),1024);assert_eq!(get(&a,3).unwrap().len(),1024);assert_eq!(mirred(42,None).len()%4,0);}}

#[cfg(test)]mod ownership_tests{use super::*;#[test]fn cookie_roundtrip(){let c=[0x42u8;16];for (kind,k) in [("flower",3),("bpf",1)]{let mut o=vec![];attr(&mut o,k,&mirred(42,Some(&c)));assert_eq!(action_cookie(&o,kind).unwrap().as_deref(),Some("42424242424242424242424242424242"));}let mut o=vec![];attr(&mut o,3,&mirred(42,None));assert!(action_cookie(&o,"flower").unwrap().is_none());}}

#[cfg(test)]mod fair_queue_tests{
    use super::*;
    #[test]fn native_fq_codel_limits_match_tc_options(){let o=fq_codel_opts(&["fq_codel","limit","256","flows","128","memory_limit","524288"]).unwrap();let a=attrs(&o).unwrap();assert_eq!(n32(get(&a,2).unwrap()),256);assert_eq!(n32(get(&a,5).unwrap()),128);assert_eq!(n32(get(&a,9).unwrap()),524288);assert!(fq_codel_opts(&["fq_codel"]).unwrap().is_empty());assert!(fq_codel_opts(&["fq_codel","limit","0"]).is_err());}
}

#[cfg(test)]mod mutation_tests{use super::*;#[test]fn batch_headers_alignment_and_sequences(){let mut b=vec![];append_request(&mut b,40,ACK,7,&[1,2,3]);append_request(&mut b,44,ACK,8,&[4;20]);assert_eq!(n32(&b),19);assert_eq!(n32(&b[8..]),7);assert_eq!(b[19],0);assert_eq!(n32(&b[20..]),36);assert_eq!(n32(&b[28..]),8);assert_eq!(n16(&b[26..]),REQUEST|ACK);}}

#[cfg(test)]mod audit_tests{use super::*;
    fn row(pref:u32,handle:u32,chain:u32,kind:&str,cookie:Option<&[u8]>)->Vec<u8>{let mut p=tcmsg(2,handle,INGRESS,(pref<<16)|u16::to_be(0x0800) as u32);text(&mut p,1,kind);a32(&mut p,11,chain);let mut opt=Vec::new();attr(&mut opt,if kind=="bpf"{1}else{3},&mirred(3,cookie));attr(&mut p,2,&opt);p}
    #[test]fn typed_filter_dump_preserves_identity(){let c=[5u8;16];let p=row(49150,16,0,"flower",Some(&c));let r=filter_row(&p,2).unwrap().unwrap();assert_eq!((r.pref,r.handle,r.chain,r.protocol,r.kind,r.cookie),(49150,16,0,"ip","flower",Some(c)));assert!(filter_row(&p,3).unwrap().is_none());let p=row(49150,1,2,"bpf",None);let r=filter_row(&p,2).unwrap().unwrap();assert_eq!(r.chain,2);assert_eq!(r.cookie,None);assert_eq!(r.kind,"bpf");}
    #[test]fn typed_filter_dump_ignores_headers_and_other_priorities(){assert!(filter_row(&row(49150,0,0,"flower",None),2).unwrap().is_none());assert!(filter_row(&row(10,16,0,"flower",None),2).unwrap().is_none());}
}
