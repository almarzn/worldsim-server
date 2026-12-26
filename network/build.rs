use std::error::Error;

const SCHEMAS: [&str; 2] = [
    "proto/worldsim/network/v1/client.proto",
    "proto/worldsim/network/v1/zone.proto",
];

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=proto");
    let schema = protox::compile(SCHEMAS, ["proto"])?;
    prost_build::Config::new().compile_fds(schema)?;
    Ok(())
}
