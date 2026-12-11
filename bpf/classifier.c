/* Optional kernel classifier. Control plane remains Rust. Use the same
 * mirred action as flower, rather than changing IFB reinjection semantics. */
#include <linux/bpf.h>
#include <linux/if_ether.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_endian.h>
struct flow_key { __u8 family; __u8 pad[3]; __u8 src[16]; __u8 dst[16]; __u8 ports[4]; };
_Static_assert(sizeof(struct flow_key)==40,"flow key ABI must match Rust");
struct { __uint(type,BPF_MAP_TYPE_HASH); __uint(max_entries,131072); __uint(map_flags,BPF_F_NO_PREALLOC); __type(key,struct flow_key); __type(value,__u32); } flows SEC(".maps");
static __always_inline int read_net(struct __sk_buff *skb,__u32 off,void *dst,__u32 len){return bpf_skb_load_bytes_relative(skb,off,dst,len,BPF_HDR_START_NET);}
static __always_inline __u32 be16(const __u8 *p){return ((__u32)p[0]<<8)|p[1];}
/* The original limit of six IPv6 extension headers is unchanged. An explicit
 * bounded sequence avoids depending on Clang's loop-unrolling heuristic.
 * No direct packet pointers: helpers also support non-linear skbs. */
static __always_inline int ipv6_step(struct __sk_buff *skb,__u8 *proto,__u32 *off,__u32 end){
    if (*proto==6) return 0;
    if (*proto!=0 && *proto!=43 && *proto!=60 && *proto!=44 && *proto!=51) return -1;
    __u8 ext[8]={};
    if (*off>end || end-*off<8 || read_net(skb,*off,ext,8)<0) return -1;
    __u32 len;
    if (*proto==44){if(ext[2]||(ext[3]&0xf8))return -1;len=8;}
    else if (*proto==51){if(ext[1]<1)return -1;len=((__u32)ext[1]+2)*4;}
    else len=((__u32)ext[1]+1)*8;
    if (len>end-*off) return -1;
    *off+=len;*proto=ext[0];return 0;
}
static __always_inline __u32 lookup(struct __sk_buff *skb){
    struct flow_key key={}; __u8 h[40]={}; __u8 proto=0; __u32 off=0,end=0xffffffffU;
    if (skb->protocol==bpf_htons(ETH_P_IP)) {
        if(read_net(skb,0,h,20)<0 || (h[0]>>4)!=4) return 0;
        if((h[6]&0x1f)||h[7]) return 0; /* non-initial fragment */
        off=(h[0]&15)*4; if(off<20) return 0;
        /* A zero length is possible for large offloaded skbs. In that case
         * rely on the skb read helper, not a 16-bit declared packet length. */
        __u32 len=be16(h+2);if(len)end=len;
        proto=h[9]; key.family=4;
        __builtin_memcpy(key.src,h+12,4); __builtin_memcpy(key.dst,h+16,4);
    } else if(skb->protocol==bpf_htons(ETH_P_IPV6)) {
        if(read_net(skb,0,h,40)<0 || (h[0]>>4)!=6) return 0;
        key.family=6;proto=h[6];off=40;
        __u32 payload=be16(h+4);if(payload)end=40+payload;
        __builtin_memcpy(key.src,h+8,16); __builtin_memcpy(key.dst,h+24,16);
        if(ipv6_step(skb,&proto,&off,end)<0) return 0;
        if(ipv6_step(skb,&proto,&off,end)<0) return 0;
        if(ipv6_step(skb,&proto,&off,end)<0) return 0;
        if(ipv6_step(skb,&proto,&off,end)<0) return 0;
        if(ipv6_step(skb,&proto,&off,end)<0) return 0;
        if(ipv6_step(skb,&proto,&off,end)<0) return 0;
    } else return 0;
    /* Do not interpret bytes beyond the declared IP packet as TCP ports.
     * Validate the minimum TCP header and data-offset nibble as well. */
    __u8 tcp[20]={};
    if(proto!=6||off>end||end-off<sizeof(tcp)||read_net(skb,off,tcp,sizeof(tcp))<0) return 0;
    __u32 tcp_len=(tcp[12]>>4)*4;if(tcp_len<20||tcp_len>end-off)return 0;
    __builtin_memcpy(key.ports,tcp,4);
    __u32 *v=bpf_map_lookup_elem(&flows,&key); return v?*v:0;
}
SEC("tc") int redirect_match(struct __sk_buff *skb){return lookup(skb)?-1:0;}
SEC("tc") int classify(struct __sk_buff *skb){return lookup(skb);}
char LICENSE[] SEC("license")="GPL";
