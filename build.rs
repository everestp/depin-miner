fn main() -> Result<(), Box<dyn std::error::Error>> {
    tonic_build::configure()
        .build_server(false)
        .build_client(true)
        .out_dir("src/generated")
        .compile(&["proto/miner.proto"], &["proto"])?;

    println!("cargo:rerun-if-changed=proto/miner.proto");

    Ok(())
}
