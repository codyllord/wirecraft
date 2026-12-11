//! Stamp the build with the git commit, and "-dirty" if tracked files differ from it, for
//! provenance receipts.

use std::path::Path;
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
    // any source edit, staged or not, may change the dirty mark: watch every crate's tree
    println!("cargo:rerun-if-changed=..");
    // a commit or checkout moves HEAD or the ref it names (loose or packed)
    let paths = ["HEAD", "index", "packed-refs"]
        .map(String::from)
        .into_iter()
        .chain(git(&["symbolic-ref", "-q", "HEAD"]));
    for p in paths {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", &p]) {
            if Path::new(&path).exists() {
                println!("cargo:rerun-if-changed={path}");
            }
        }
    }
}
