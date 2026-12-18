use std::process::Command;

fn main() {
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output();
    let hash = match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => String::from("unknown"),
    };
    let dirty = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no"])
        .output()
        .map(|o| o.status.success() && !o.stdout.is_empty())
        .unwrap_or(false);
    let tag = if dirty {
        format!("{}-dirty", hash)
    } else {
        hash
    };
    println!("cargo:rustc-env=NHOT_GIT_COMMIT={}", tag);
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs");
}
