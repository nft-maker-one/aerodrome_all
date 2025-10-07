use std::env;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    println!("cargo:rerun-if-changed=proto/aerodrome.proto");
    println!("cargo:rerun-if-changed=build.rs");

    // 使用prost编译proto文件到Rust代码
    prost_build::Config::new()
        .out_dir(&out_dir)
        .compile_protos(
            &["proto/aerodrome.proto"],
            &["proto/"]
        )?;

    Ok(())
}