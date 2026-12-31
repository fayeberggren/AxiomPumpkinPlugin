use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn read_toml_string(manifest: &str, key: &str) -> Option<String> {
    let prefix = format!("{key} = \"");
    manifest.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(&prefix)?;
        let end = rest.find('"')?;
        Some(rest[..end].to_owned())
    })
}

/// Reads an unsigned LEB128 integer from `data` starting at `*pos`.
///
/// Time complexity: O(1) (at most 5 bytes for WASM u32 section lengths).
fn read_uleb(data: &[u8], pos: &mut usize) -> Result<usize, &'static str> {
    let mut val = 0usize;
    let mut shift = 0u32;
    for _ in 0..5 {
        let byte = *data.get(*pos).ok_or("truncated ULEB128")?;
        *pos += 1;
        val |= usize::from(byte & 0x7F) << shift;
        if (byte & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
    }
    Err("ULEB128 overflow")
}

/// Encodes `val` as unsigned LEB128 into `out`.
///
/// Time complexity: O(1) (at most 5 bytes for WASM u32 section lengths).
fn write_uleb(out: &mut Vec<u8>, mut val: usize) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

/// Strips non-functional `producers` custom sections from an embedded core WASM module.
///
/// Time complexity: O(n) in `module.len()`.
fn strip_core_module_metadata(module: &[u8]) -> Result<Vec<u8>, &'static str> {
    if module.len() < 8 || &module[0..4] != b"\0asm" {
        return Err("invalid embedded core WASM module");
    }
    let mut out = Vec::with_capacity(module.len());
    out.extend_from_slice(&module[0..8]);
    let mut pos = 8usize;
    while pos < module.len() {
        let start = pos;
        let section_id = module[pos];
        pos += 1;
        let size = read_uleb(module, &mut pos)?;
        let end = pos.checked_add(size).ok_or("core section length overflow")?;
        if end > module.len() {
            return Err("truncated core WASM section");
        }
        let mut keep = true;
        if section_id == 0 {
            let mut name_pos = pos;
            let name_len = read_uleb(module, &mut name_pos)?;
            if let Some(name) = module.get(name_pos..name_pos.saturating_add(name_len))
                && name == b"producers"
            {
                keep = false;
            }
        }
        if keep {
            out.extend_from_slice(&module[start..end]);
        }
        pos = end;
    }
    Ok(out)
}

/// Strips top-level `component-name` / `producers` sections and nested core-module `producers`
/// sections emitted by `wasm-component-ld` without altering any functional WASM section.
///
/// Time complexity: O(n) in `data.len()`.
fn strip_component_metadata(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    if data.len() < 8 || &data[0..4] != b"\0asm" {
        return Err("not a valid WebAssembly binary");
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[0..8]);
    let mut pos = 8usize;
    while pos < data.len() {
        let start = pos;
        let section_id = data[pos];
        pos += 1;
        let size = read_uleb(data, &mut pos)?;
        let end = pos.checked_add(size).ok_or("section length overflow")?;
        if end > data.len() {
            return Err("truncated WASM section");
        }
        if section_id == 0 {
            let mut name_pos = pos;
            let name_len = read_uleb(data, &mut name_pos)?;
            if let Some(name) = data.get(name_pos..name_pos.saturating_add(name_len))
                && (name == b"component-name" || name == b"producers")
            {
                pos = end;
                continue;
            }
            out.extend_from_slice(&data[start..end]);
        } else if section_id == 1 {
            let core_stripped = strip_core_module_metadata(&data[pos..end])?;
            out.push(section_id);
            write_uleb(&mut out, core_stripped.len());
            out.extend_from_slice(&core_stripped);
        } else {
            out.extend_from_slice(&data[start..end]);
        }
        pos = end;
    }
    Ok(out)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn has_nightly_build_std() -> bool {
    let Ok(output) = Command::new("rustup")
        .args(["component", "list", "--installed", "--toolchain", "nightly"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let list = String::from_utf8_lossy(&output.stdout);
    list.lines().any(|l| l.starts_with("rust-src"))
        && list.lines().any(|l| l.starts_with("rust-std-wasm32-wasip3"))
}

fn run() -> Result<(), String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir
        .parent()
        .ok_or("could not locate workspace root")?;

    let manifest = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| format!("failed to read Cargo.toml: {e}"))?;
    let pkg_name = read_toml_string(&manifest, "name").ok_or("missing package.name")?;
    let version = read_toml_string(&manifest, "version").ok_or("missing package.version")?;
    let crate_file = format!("{}.wasm", pkg_name.replace('-', "_"));

    let home = env::var("HOME")
        .or_else(|_| env::var("USERPROFILE"))
        .unwrap_or_default();

    let use_nightly = has_nightly_build_std();
    let mut rustflags = env::var("RUSTFLAGS").unwrap_or_default();
    let append_flag = |flags: &mut String, flag: &str| {
        if !flags.is_empty() {
            flags.push(' ');
        }
        flags.push_str(flag);
    };
    append_flag(
        &mut rustflags,
        "-C target-feature=+bulk-memory,+sign-ext,+nontrapping-fptoint,+mutable-globals,+reference-types,+multivalue,+tail-call,+simd128",
    );
    if use_nightly {
        append_flag(
            &mut rustflags,
            "-Z unstable-options -C panic=immediate-abort -Z location-detail=none -Z fmt-debug=none -Z mir-opt-level=4",
        );
    }
    if !home.is_empty() {
        append_flag(&mut rustflags, &format!("--remap-path-prefix={home}=."));
    }

    let mut cmd = if use_nightly {
        let mut c = Command::new("rustup");
        c.args([
            "run",
            "nightly",
            "cargo",
            "build",
            "--release",
            "--target",
            "wasm32-wasip3",
            "-Z",
            "build-std=std,panic_abort",
            "-Z",
            "build-std-features=optimize_for_size",
        ]);
        c
    } else {
        eprintln!(
            "note: building with stable toolchain (install `rustup toolchain install nightly -c rust-src` for smaller `-Z build-std` release binaries)"
        );
        let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let mut c = Command::new(cargo);
        c.args(["build", "--release", "--target", "wasm32-wasip3"]);
        c
    };
    cmd.current_dir(root);
    if !rustflags.is_empty() {
        cmd.env("RUSTFLAGS", &rustflags);
    }
    let status = cmd
        .status()
        .map_err(|e| format!("failed to invoke cargo: {e}"))?;
    if !status.success() {
        return Err("cargo build --release failed".into());
    }

    let built_path = root
        .join("target")
        .join("wasm32-wasip3")
        .join("release")
        .join(&crate_file);
    let raw = fs::read(&built_path)
        .map_err(|e| format!("failed to read {}: {e}", built_path.display()))?;
    let stripped = strip_component_metadata(&raw).map_err(str::to_owned)?;

    if !home.is_empty() && contains_subslice(&stripped, home.as_bytes()) {
        return Err(format!(
            "built binary still contains local home path ({home})"
        ));
    }

    let out_dir: PathBuf = root.join("target").join("release");
    fs::create_dir_all(&out_dir).map_err(|e| format!("failed to create target/release: {e}"))?;
    let out_path = out_dir.join(format!("{pkg_name}-v{version}.wasm"));
    fs::write(&out_path, &stripped)
        .map_err(|e| format!("failed to write {}: {e}", out_path.display()))?;

    println!(
        "Built {} ({} bytes / {:.1} KiB)",
        out_path.display(),
        stripped.len(),
        stripped.len() as f64 / 1024.0
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
