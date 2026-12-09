fn main() {
    let vendor = std::path::Path::new("vendor");
    let mut build = cc::Build::new();
    build.std("c11").include(vendor).warnings(false);
    #[cfg(target_env = "msvc")]
    build.flag("-utf-8");
    for file in ["parser.c", "scanner.c"] {
        let path = vendor.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("tree-sitter-julia");
}
