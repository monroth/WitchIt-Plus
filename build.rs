// The Windows exe's icon (user 12-11): assets/icon/witchit-plus.res (made by assets/icon/make_icon.py) linked into
// the launcher, where Explorer and the taskbar take an exe's icon from.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon/witchit-plus.res");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let res = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icon/witchit-plus.res");
        println!("cargo:rustc-link-arg-bin=witchit-plus={}", res.display());
    }
}
