fn main() {
    if std::env::var_os("CARGO_FEATURE_LOCAL_MT").is_some() {
        build_voxnexus();
    }
    tauri_build::build()
}

/// Builds the vendored voxnexus-mt engine and the llama.cpp/ggml core it
/// needs as static libraries, always optimized (a debug ggml is far too slow
/// to translate with).
fn build_voxnexus() {
    let vendor = std::path::Path::new("vendor/voxnexus-mt.cpp");
    if !vendor.join("tools/voxnexus-mt/voxnexus-mt.h").exists() {
        panic!(
            "vendor/voxnexus-mt.cpp is missing. Run `git submodule update --init --depth 1` \
             or build without the default `local-mt` feature."
        );
    }
    println!("cargo:rerun-if-changed=native/voxnexus/CMakeLists.txt");
    println!("cargo:rerun-if-changed=vendor/voxnexus-mt.cpp/tools/voxnexus-mt/voxnexus-mt.cpp");
    println!("cargo:rerun-if-changed=vendor/voxnexus-mt.cpp/tools/voxnexus-mt/voxnexus-mt.h");

    // ggml uses std::filesystem, which Apple's libc++ only offers from macOS
    // 10.15. The cmake/cc crates otherwise default x86_64 to 10.13, so raise
    // the floor (matches bundle.macOS.minimumSystemVersion in tauri.conf.json).
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    let mut config = cmake::Config::new("native/voxnexus");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let current = std::env::var("MACOSX_DEPLOYMENT_TARGET").ok();
        if current.as_deref().is_none_or(macos_version_below_10_15) {
            // SAFETY: build scripts are single-threaded at this point; the
            // value is read by the cc crate when it composes compiler flags.
            unsafe { std::env::set_var("MACOSX_DEPLOYMENT_TARGET", "10.15") };
            config.define("CMAKE_OSX_DEPLOYMENT_TARGET", "10.15");
        }
    }
    let out = config
        .profile("Release")
        .build_target("sagar_voxnexus")
        .build();
    let build = out.join("build");

    // Static libraries land in generator-specific folders (Release/ with
    // MSVC); link-search every folder that holds one.
    let mut dirs = std::collections::BTreeSet::new();
    collect_lib_dirs(&build, &mut dirs);
    for dir in &dirs {
        println!("cargo:rustc-link-search=native={}", dir.display());
    }
    for lib in ["voxnexus-mt", "llama", "ggml", "ggml-cpu", "ggml-base"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    match target.as_str() {
        "macos" | "ios" => {
            println!("cargo:rustc-link-lib=c++");
            println!("cargo:rustc-link-lib=framework=Accelerate");
        }
        "linux" | "android" => {
            println!("cargo:rustc-link-lib=stdc++");
            println!("cargo:rustc-link-lib=dl");
            println!("cargo:rustc-link-lib=pthread");
            println!("cargo:rustc-link-lib=m");
        }
        _ => {}
    }
}

fn macos_version_below_10_15(version: &str) -> bool {
    let mut parts = version
        .trim()
        .split('.')
        .map(|p| p.parse::<u32>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    major < 10 || (major == 10 && minor < 15)
}

fn collect_lib_dirs(
    dir: &std::path::Path,
    found: &mut std::collections::BTreeSet<std::path::PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_lib_dirs(&path, found);
        } else if path
            .extension()
            .is_some_and(|ext| ext == "a" || ext == "lib")
        {
            found.insert(dir.to_path_buf());
        }
    }
}
