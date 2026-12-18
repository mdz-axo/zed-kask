#[cfg(target_os = "macos")]
#[path = "shots/mod.rs"]
mod mac;

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
