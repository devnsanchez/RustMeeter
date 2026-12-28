fn main() {
    println!("cargo:rerun-if-changed=assets/RustMeeter.ico");
    println!("cargo:rerun-if-changed=assets/RustMeeter.rc");
    println!("cargo:rerun-if-changed=assets/RustMeeter.manifest");
    let version = env!("CARGO_PKG_VERSION");
    embed_resource::compile_for(
        "assets/RustMeeter.rc",
        ["rustmeeter"],
        &[
            format!("APP_VERSION={},0", version.replace('.', ",")),
            format!("APP_VERSION_STR=\"{version}\""),
        ],
    )
    .manifest_required()
    .expect("Ressources Windows de RustMeeter");
}
