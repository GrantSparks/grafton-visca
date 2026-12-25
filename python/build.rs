//! Record the version of the linked path dependency and the exact checkout.
//! Watch both HEAD and the symbolic branch for incremental builds in worktrees.

use std::{env, error::Error, fs, path::PathBuf, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing Cargo output directory")?);
    for license in ["LICENSE-MIT", "LICENSE-APACHE"] {
        println!("cargo:rerun-if-changed=../{license}");
        fs::copy(format!("../{license}"), out.join(license))?;
    }
    println!("cargo:rerun-if-changed=../Cargo.toml");
    let manifest = fs::read_to_string("../Cargo.toml")?.parse::<toml::Table>()?;
    let version = manifest["workspace"]["package"]["version"]
        .as_str()
        .ok_or("missing Rust package version")?;
    println!("cargo:rustc-env=VISCA_CRATE_VERSION={version}");

    let compiler = Command::new(env::var_os("RUSTC").ok_or("missing compiler")?)
        .arg("--version")
        .output()?;
    println!(
        "cargo:rustc-env=VISCA_RUSTC={}",
        String::from_utf8(compiler.stdout)?.trim()
    );
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={head}");
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"]) {
        if let Some(path) = git(&["rev-parse", "--git-path", &reference]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let revision = git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unversioned".into());
    println!("cargo:rustc-env=VISCA_REVISION={revision}");
    Ok(())
}
