//! Embeds build version, commit, and dirty-state metadata.

use std::{env, error::Error, io, process::Command};

fn git(args: &[&str]) -> Result<String, Box<dyn Error>> {
    let output = Command::new("git").args(args).output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr)).into());
    }
    return Ok(String::from_utf8(output.stdout)?.trim().to_owned());
}

fn env_var_optional(name: &str) -> Result<Option<String>, Box<dyn Error>> {
    match env::var(name) {
        Ok(value) => return Ok(Some(value)),
        Err(env::VarError::NotPresent) => return Ok(None),
        Err(err) => return Err(err.into()),
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    for name in [
        "RSTMUX_BUILD_VERSION",
        "RSTMUX_BUILD_COMMIT",
        "RSTMUX_BUILD_DIRTY",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }

    let version = env_var_optional("RSTMUX_BUILD_VERSION")?.map_or_else(
        || {
            return git(&["describe", "--tags", "--dirty", "--always"])
                .or_else(|_| return env::var("CARGO_PKG_VERSION").map_err(Box::<dyn Error>::from));
        },
        Ok,
    )?;
    let commit = env_var_optional("RSTMUX_BUILD_COMMIT")?.unwrap_or_else(|| {
        return git(&["rev-parse", "--short", "HEAD"])
            .unwrap_or_else(|_| return "unknown".to_owned());
    });
    let dirty = env_var_optional("RSTMUX_BUILD_DIRTY")?.map_or_else(
        || {
            return Ok(
                git(&["diff", "--name-only", "HEAD"]).is_ok_and(|output| return !output.is_empty())
            );
        },
        |value| return value.parse::<bool>(),
    )?;
    if let Ok(root) = git(&["rev-parse", "--show-toplevel"]) {
        if let Ok(files) = git(&["-C", &root, "ls-files"]) {
            for path in files.lines() {
                println!("cargo:rerun-if-changed={root}/{path}");
            }
        }

        for name in ["HEAD", "index", "refs", "packed-refs"] {
            if let Ok(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name]) {
                println!("cargo:rerun-if-changed={path}");
            }
        }
    } else {
        println!("cargo:rerun-if-changed=Cargo.toml");
    }

    let suffix = if dirty { ", dirty" } else { "" };
    println!("cargo:rustc-env=RSTMUX_BUILD_VERSION={version}");
    println!("cargo:rustc-env=RSTMUX_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=RSTMUX_BUILD_DIRTY_SUFFIX={suffix}");
    return Ok(());
}
