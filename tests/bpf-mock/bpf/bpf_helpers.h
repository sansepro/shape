/* Host-only mocks for the production parser. Never included in BPF builds. */
#ifndef SHAPE_TEST_BPF_HELPERS
#define SHAPE_TEST_BPF_HELPERS
#undef __always_inline
#define __always_inline inline __attribute__((always_inline))
#define __uint(name,val) int (*name)[val]
#define __type(name,val) val *name
#define SEC(name)
static int bpf_skb_load_bytes_relative(struct __sk_buff *,__u32,void *,__u32,__u32);
static void *bpf_map_lookup_elem(const void *,const void *);
#endif
