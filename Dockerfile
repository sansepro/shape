FROM rust:1.90-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends clang libbpf-dev linux-libc-dev gcc libc6-dev pkg-config && rm -rf /var/lib/apt/lists/*
ENV CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback
WORKDIR /src
COPY Cargo.* ./
COPY src ./src
COPY bpf ./bpf
RUN clang -O2 -g -target bpf -I/usr/include/$(gcc -dumpmachine) -c bpf/classifier.c -o /tmp/classifier.o
RUN if [ ! -f Cargo.lock ]; then cargo generate-lockfile; fi \
    && cargo test --locked --release -- --skip diag::tests::live \
    && cargo build --locked --release

FROM debian:bookworm-slim
LABEL org.opencontainers.image.title="shape"
RUN apt-get update && apt-get install -y --no-install-recommends iproute2 ca-certificates libbpf1 && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/shape /usr/local/bin/shape
COPY --from=build /tmp/classifier.o /usr/local/lib/shape/classifier.o
ENTRYPOINT ["/usr/local/bin/shape"]
