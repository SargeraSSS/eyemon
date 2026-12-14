//! Compiles `proto/eyemon.proto` with protox (pure Rust), so building eyemon
//! does not need `protoc`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto/eyemon.proto");
    let fds = protox::compile(["proto/eyemon.proto"], ["proto"])?;
    tonic_prost_build::configure().compile_fds(fds)?;
    Ok(())
}
