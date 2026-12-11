/* Compile the exact production parser with host mocks; does not test the verifier. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../bpf/classifier.c"
static unsigned char packet[512];
static unsigned int size;
static struct flow_key expected;
static __u32 classid=0x10010;
static int bpf_skb_load_bytes_relative(struct __sk_buff *skb,__u32 off,void *dst,__u32 n,__u32 start){
    (void)skb;
    if(start!=BPF_HDR_START_NET || off>size || n>size-off)return -1;
    memcpy(dst,packet+off,n);return 0;
}
static void *bpf_map_lookup_elem(const void *map,const void *key){return map==&flows&&!memcmp(key,&expected,sizeof(expected))?&classid:NULL;}
static void put16(unsigned int off,unsigned int v){packet[off]=v>>8;packet[off+1]=v;}
static void tcp(unsigned int off){put16(off,123);put16(off+2,456);packet[off+12]=0x50;}
static void ip4(unsigned int ihl){memset(packet,0,sizeof(packet));memset(&expected,0,sizeof(expected));size=ihl+20;packet[0]=0x40|(ihl/4);packet[9]=6;put16(2,size);packet[12]=192;packet[15]=1;packet[16]=192;packet[19]=2;expected.family=4;memcpy(expected.src,packet+12,4);memcpy(expected.dst,packet+16,4);tcp(ihl);memcpy(expected.ports,packet+ihl,4);}
static void ip6(const unsigned char *types,unsigned int n){memset(packet,0,sizeof(packet));memset(&expected,0,sizeof(expected));packet[0]=0x60;packet[6]=n?types[0]:6;packet[8]=0x20;packet[23]=1;packet[24]=0x20;packet[39]=2;expected.family=6;memcpy(expected.src,packet+8,16);memcpy(expected.dst,packet+24,16);unsigned int off=40;for(unsigned int i=0;i<n;i++){packet[off]=i+1<n?types[i+1]:6;if(types[i]==51){packet[off+1]=2;off+=16;}else off+=8;}tcp(off);size=off+20;put16(4,size-40);memcpy(expected.ports,packet+off,4);}
static unsigned int passed;
static void check(const char *name,int family,int match){struct __sk_buff skb={.protocol=bpf_htons(family==4?ETH_P_IP:family==6?ETH_P_IPV6:ETH_P_ARP)};int a=redirect_match(&skb),b=classify(&skb);if(a!=(match?-1:0)||b!=(match?(int)classid:0)){fprintf(stderr,"FAIL %s: redirect=%d classify=%d\n",name,a,b);exit(1);}passed++;printf("PASS: %s\n",name);}
int main(void){
    ip4(20);check("IPv4 TCP",4,1);packet[3]=30;check("IPv4 declared length too short",4,0);
    ip4(24);check("IPv4 options",4,1);packet[6]=0x20;check("IPv4 first fragment",4,1);packet[7]=1;check("IPv4 later fragment",4,0);
    ip4(20);size=23;check("IPv4 truncated TCP",4,0);ip4(20);packet[32]=0x40;check("TCP invalid data offset",4,0);
    ip4(20);packet[32]=0x60;check("TCP options exceed IP length",4,0);ip4(20);packet[9]=17;check("IPv4 UDP",4,0);
    ip4(20);expected.ports[3]^=1;check("unregistered tuple",4,0);ip4(20);check("non-IP protocol",0,0);
    ip4(20);put16(2,0);check("IPv4 zero length offload",4,1);
    ip6(NULL,0);check("IPv6 TCP",6,1);put16(4,4);check("IPv6 declared length too short",6,0);
    ip6(NULL,0);put16(4,0);check("IPv6 zero length offload",6,1);
    unsigned char exts[]={0,43,60,44,51,60,60};
    ip6(exts,6);check("IPv6 six extension headers",6,1);ip6(exts,7);check("IPv6 seven extension headers rejected",6,0);
    ip6(exts,1);packet[41]=255;check("IPv6 extension exceeds payload",6,0);
    ip6(exts,1);size=43;check("IPv6 truncated extension",6,0);
    unsigned char frag[]={44};ip6(frag,1);packet[43]=1;check("IPv6 first fragment",6,1);packet[43]=8;check("IPv6 later fragment",6,0);
    unsigned char ah[]={51};ip6(ah,1);check("IPv6 authentication header",6,1);packet[41]=0;check("IPv6 invalid AH length",6,0);
    unsigned char unknown[]={50};ip6(unknown,1);check("IPv6 ESP unsupported",6,0);
    ip6(NULL,0);unsigned char temp[16];memcpy(temp,packet+8,16);memcpy(packet+8,packet+24,16);memcpy(packet+24,temp,16);memcpy(expected.src,packet+8,16);memcpy(expected.dst,packet+24,16);put16(40,456);put16(42,123);memcpy(expected.ports,packet+40,4);check("IPv6 reversed tuple",6,1);
    printf("PASS: %u classifier parser cases\n",passed);return 0;
}
