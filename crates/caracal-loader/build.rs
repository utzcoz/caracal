fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    if target_os == "linux" || target_os == "android" {
        let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR must be set");
        let ver_script = std::path::Path::new(&out_dir).join("loader.map");
        std::fs::write(&ver_script, "{\n  global: _start;\n  local: *;\n};\n")
            .expect("write version script");

        println!("cargo:rustc-link-arg-bin=caracal-loader=-nostdlib");
        println!("cargo:rustc-link-arg-bin=caracal-loader=-static-pie");
        println!("cargo:rustc-link-arg-bin=caracal-loader=-Wl,-e,_start");
        println!("cargo:rustc-link-arg-bin=caracal-loader=-Wl,-z,noexecstack");
        println!("cargo:rustc-link-arg-bin=caracal-loader=-Wl,-Bsymbolic");
        println!(
            "cargo:rustc-link-arg-bin=caracal-loader=-Wl,--version-script={}",
            ver_script.display()
        );
    }

    if target_os == "android" || target.contains("android") {
        println!("cargo:rustc-link-arg-bin=caracal-loader=-Wl,-z,max-page-size=16384");
    }
}
