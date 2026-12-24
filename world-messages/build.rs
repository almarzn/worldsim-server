use std::error::Error;

const SCHEMA: &str = "proto/worldsim/world/v1/world.proto";

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=proto");
    let schema = protox::compile([SCHEMA], ["proto"])?;
    prost_build::Config::new().compile_fds(schema)?;
    Ok(())
}
