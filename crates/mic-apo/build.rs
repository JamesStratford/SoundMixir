//! COM entry points must be exported PRIVATE (not in the import library), which needs a
//! module-definition file.
fn main() {
    let def_file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("exports.def");
    println!("cargo:rerun-if-changed={}", def_file.display());
    println!("cargo:rustc-cdylib-link-arg=/DEF:{}", def_file.display());
}
