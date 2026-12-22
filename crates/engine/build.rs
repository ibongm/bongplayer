fn main() {
    println!("cargo::rerun-if-changed=cpp");
    cc::Build::new()
        .cpp(true)
        .std("c++14")
        .file("cpp/stretch.cpp")
        .include("cpp/vendor")
        .include("cpp/vendor/signalsmith-stretch")
        .flag_if_supported("/EHsc")
        .warnings(false)
        .opt_level(3)
        .compile("bp_stretch");
}
