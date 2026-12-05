/* Optional kernel classifier. Control plane remains Rust. Use the same
 * mirred action as flower, rather than changing IFB reinjection semantics. */
#include <linux/bpf.h>
#include <linux/if_ether.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_endian.h>
struct flow_key { __u8 family; __u8 pad[3]; __u8 src[16]; __u8 dst[16]; __u8 ports[4]; };
struct { __uint(type,BPF_MAP_TYPE_HASH); __uint(max_entries,131072); __uint(map_flags,BPF_F_NO_PREALLOC); __type(key,struct flow_key); __type(value,__u32); } flows SEC(".maps");
static __always_inline int read_net(struct __sk_buff *skb,__u32 off,void *dst,__u32 len){return bpf_skb_load_bytes_relative(skb,off,dst,len,BPF_HDR_START_NET);}
static __always_inline __u32 lookup(struct __sk_buff *skb){
    struct flow_key key={}; __u8 h[40]={}; __u8 proto=0; __u32 off=0;
    if (skb->protocol==bpf_htons(ETH_P_IP)) {
        if(read_net(skb,0,h,20)<0 || (h[0]>>4)!=4) return 0;
        if((h[6]&0x1f)||h[7]) return 0; /* non-initial fragment */
        off=(h[0]&15)*4; if(off<20) return 0;
        proto=h[9]; key.family=4;
        __builtin_memcpy(key.src,h+12,4); __builtin_memcpy(key.dst,h+16,4);
    } else if(skb->protocol==bpf_htons(ETH_P_IPV6)) {
        if(read_net(skb,0,h,40)<0 || (h[0]>>4)!=6) return 0;
        key.family=6;proto=h[6];off=40;
        __builtin_memcpy(key.src,h+8,16); __builtin_memcpy(key.dst,h+24,16);
        #pragma unroll
        for(int i=0;i<6;i++) {
            if(proto==6) break;
            if(proto!=0 && proto!=43 && proto!=60 && proto!=44 && proto!=51) return 0;
            __u8 ext[8]={}; if(read_net(skb,off,ext,8)<0) return 0;
            if(proto==0||proto==43||proto==60) off+=(ext[1]+1)*8;
            else if(proto==44){if(ext[2]||(ext[3]&0xf8))return 0;off+=8;}
            else if(proto==51) off+=(ext[1]+2)*4;
            else return 0;
            proto=ext[0];
        }
    } else return 0;
    if(proto!=6||read_net(skb,off,key.ports,4)<0) return 0;
    __u32 *v=bpf_map_lookup_elem(&flows,&key); return v?*v:0;
}
SEC("tc") int redirect_match(struct __sk_buff *skb){return lookup(skb)?-1:0;}
SEC("tc") int classify(struct __sk_buff *skb){return lookup(skb);}
char LICENSE[] SEC("license")="GPL";
