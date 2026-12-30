fn main() {
    // The macro for the translations reads the files without telling cargo
    println!("cargo:rerun-if-changed=locales");
}
