//! The version notvm gives: the package's, and the commit it was built from when git can say, as in
//! "0.5.0 (763dbe1abcde)". `NOTVM_COMMIT` says the commit for builds from a copy without git.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=NOTVM_COMMIT");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let given = std::env::var("NOTVM_COMMIT").ok().map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    match given.or_else(checked_out) {
        Some(commit) => println!("cargo:rustc-env=NOTVM_VERSION={version} ({commit})"),
        None => println!("cargo:rustc-env=NOTVM_VERSION={version}"),
    }
    watch();
}

/// What git says in this crate's folder. None without git or outside a checkout.
fn git(args: &[&str]) -> Option<String> {
    // Without the lock `status` takes to keep its index fresh, which a commit made meanwhile would find held.
    let out = Command::new("git").arg("--no-optional-locks").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The commit checked out, with "-dirty" when files git tracks have changed.
fn checked_out() -> Option<String> {
    let commit = git(&["rev-parse", "--short=12", "HEAD"]).filter(|c| !c.is_empty())?;
    let changed = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    Some(if changed { format!("{commit}-dirty") } else { commit })
}

/// Build again when the answer could change: another commit, or files changed or changed back.
fn watch() {
    // The log of HEAD grows with every commit, also while the branch is only listed in packed-refs.
    let branch = git(&["symbolic-ref", "-q", "HEAD"]);
    let refs = ["HEAD", "logs/HEAD", "packed-refs"].into_iter().chain(branch.as_deref());
    let git_files = refs.filter_map(|name| git(&["rev-parse", "--git-path", name]));
    for path in git_files.chain(["../../crates".into(), "../../Cargo.toml".into()]) {
        // One that is not there would have cargo run this every time.
        if Path::new(&path).exists() {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}
