//! XAML islands need a program whose manifest says which Windows it was tested on.
fn main() {
    let m = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("host.manifest");
    println!("cargo:rerun-if-changed=host.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", m.display());
}
