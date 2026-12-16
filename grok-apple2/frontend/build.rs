const WINDOWS_STACK_SIZE: usize = 8 * 1024 * 1024;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-env=GROK_APPLE2_WINDOWS_STACK_SIZE={WINDOWS_STACK_SIZE}");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").expect("Cargo must provide the target OS");
    if target_os != "windows" {
        return;
    }

    // Windows defaults to 1 MiB, which is too small for inline emulator buffer construction.
    let target_env =
        std::env::var("CARGO_CFG_TARGET_ENV").expect("Cargo must provide the target environment");
    let stack_arg = match target_env.as_str() {
        "msvc" => format!("/STACK:{WINDOWS_STACK_SIZE}"),
        "gnu" => format!("-Wl,--stack,{WINDOWS_STACK_SIZE}"),
        other => panic!("Unsupported Windows target environment: {other}"),
    };
    println!("cargo::rustc-link-arg-bin=grok-apple2={stack_arg}");
}
