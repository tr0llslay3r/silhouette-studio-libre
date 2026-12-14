fn main() {
    // Image tracing uses the system's potrace library (GPL-2.0+), the same
    // algorithm Inkscape uses.
    println!("cargo:rustc-link-lib=potrace");
}
