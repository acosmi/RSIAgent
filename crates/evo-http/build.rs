//! Pure offline read-only git SHA resolution for `GET /v1/health`.
//! Never invokes network I/O and never fails builds when `.git` is absent.

use std::fs;
use std::path::{Path, PathBuf};

fn is_valid_sha40(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn find_git_dir(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(dir) = current {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file()
            && let Ok(content) = fs::read_to_string(&dot_git)
            && let Some(raw) = content.trim().strip_prefix("gitdir:")
        {
            let target = PathBuf::from(raw.trim());
            let resolved = if target.is_absolute() {
                target
            } else {
                dir.join(target)
            };
            if resolved.is_dir() {
                return Some(resolved);
            }
        }
        current = dir.parent();
    }
    None
}

fn resolve_ref(git_dir: &Path, ref_name: &str) -> Option<String> {
    // Check worktree/local git dir first, then commondir (for git worktrees).
    let mut candidates = vec![git_dir.to_path_buf()];
    if let Ok(common) = fs::read_to_string(git_dir.join("commondir")) {
        let common_path = PathBuf::from(common.trim());
        let resolved = if common_path.is_absolute() {
            common_path
        } else {
            git_dir.join(common_path)
        };
        if resolved.is_dir() {
            candidates.push(resolved);
        }
    }
    for base in &candidates {
        let loose = base.join(ref_name);
        if loose.is_file() {
            println!("cargo:rerun-if-changed={}", loose.display());
            if let Ok(raw) = fs::read_to_string(&loose) {
                let sha = raw.trim().to_ascii_lowercase();
                if is_valid_sha40(&sha) {
                    return Some(sha);
                }
            }
        }
        let packed = base.join("packed-refs");
        if packed.is_file() {
            println!("cargo:rerun-if-changed={}", packed.display());
            if let Ok(raw) = fs::read_to_string(&packed) {
                for line in raw.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('^') {
                        continue;
                    }
                    let mut parts = trimmed.split_whitespace();
                    if let (Some(sha), Some(name)) = (parts.next(), parts.next())
                        && name == ref_name
                    {
                        let lower = sha.to_ascii_lowercase();
                        if is_valid_sha40(&lower) {
                            return Some(lower);
                        }
                    }
                }
            }
        }
    }
    None
}

fn resolve_git_sha() -> String {
    println!("cargo:rerun-if-env-changed=RSIA_GIT_SHA");
    if let Ok(env_sha) = std::env::var("RSIA_GIT_SHA") {
        let lower = env_sha.trim().to_ascii_lowercase();
        if is_valid_sha40(&lower) {
            return lower;
        }
    }
    let manifest_dir = match std::env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => return "unknown".into(),
    };
    let Some(git_dir) = find_git_dir(&manifest_dir) else {
        return "unknown".into();
    };
    let head_path = git_dir.join("HEAD");
    if !head_path.is_file() {
        return "unknown".into();
    }
    println!("cargo:rerun-if-changed={}", head_path.display());
    let Ok(head_raw) = fs::read_to_string(&head_path) else {
        return "unknown".into();
    };
    let head = head_raw.trim();
    if let Some(ref_name) = head.strip_prefix("ref:") {
        return resolve_ref(&git_dir, ref_name.trim()).unwrap_or_else(|| "unknown".into());
    }
    let lower = head.to_ascii_lowercase();
    if is_valid_sha40(&lower) {
        lower
    } else {
        "unknown".into()
    }
}

fn main() {
    let sha = resolve_git_sha();
    println!("cargo:rustc-env=RSIA_BUILD_GIT_SHA={sha}");
}
