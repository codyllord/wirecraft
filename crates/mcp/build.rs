//! Stamp the build with the git commit, for provenance receipts.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    let commit = std::env::var("WIRECRAFT_COMMIT").ok().or_else(|| {
        let hash = git(&["rev-parse", "--short=12", "HEAD"])?;
        let dirty =
            git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
        Some(if dirty { format!("{hash}-dirty") } else { hash })
    });
    println!(
        "cargo:rustc-env=WIRECRAFT_COMMIT={}",
        commit.unwrap_or_else(|| "commit unknown".into())
    );
    println!("cargo:rerun-if-env-changed=WIRECRAFT_COMMIT");
    // a new commit or a checkout moves HEAD or the ref it names
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={dir}/HEAD");
        println!("cargo:rerun-if-changed={dir}/index");
        if let Some(r) = git(&["symbolic-ref", "-q", "HEAD"]) {
            if let Some(common) = git(&["rev-parse", "--git-common-dir"]) {
                let common = std::path::Path::new(&common);
                let common = if common.is_absolute() {
                    common.to_path_buf()
                } else {
                    std::env::current_dir().unwrap_or_default().join(common)
                };
                println!("cargo:rerun-if-changed={}", common.join(r).display());
            }
        }
    }
}
