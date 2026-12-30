fn main() {
    // The macro reads the files without telling cargo
    println!("cargo:rerun-if-changed=../locales");
}
