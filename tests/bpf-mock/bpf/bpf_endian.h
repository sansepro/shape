#ifndef SHAPE_TEST_BPF_ENDIAN
#define SHAPE_TEST_BPF_ENDIAN
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
#define bpf_htons(x) __builtin_bswap16(x)
#else
#define bpf_htons(x) (x)
#endif
#endif
