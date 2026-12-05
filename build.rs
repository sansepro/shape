fn main() {
    println!("cargo:rerun-if-changed=protocol/shape.proto");
    // The RPC is named Connect. The channel is constructed in managed.rs,
    // so do not generate the conflicting convenience constructor.
    tonic_build::configure()
        .build_server(false)
        .build_transport(false)
        .type_attribute(".shape.v1.Direction", "#[derive(serde::Serialize)]")
        .type_attribute(".shape.v1.AccountRow", "#[derive(serde::Serialize)]")
        .compile_protos(&["protocol/shape.proto"], &["protocol"])
        .unwrap();
}
