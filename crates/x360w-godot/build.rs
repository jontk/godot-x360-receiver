// Give the dylib a relocatable install name instead of the absolute path of the
// build directory, so the committed binary carries no machine-specific path.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libx360w_godot.dylib");
    }
}
