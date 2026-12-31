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

/// Strips top-level `component-name` and `producers` custom sections emitted by
/// `wasm-component-ld` without altering any functional WASM section.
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
        let mut keep = true;
        if section_id == 0 {
            let mut name_pos = pos;
            let name_len = read_uleb(data, &mut name_pos)?;
            if let Some(name) = data.get(name_pos..name_pos.saturating_add(name_len))
                && (name == b"component-name" || name == b"producers")
            {
                keep = false;
            }
        }
        if keep {
            out.extend_from_slice(&data[start..end]);
        }
        pos = end;
    }
    Ok(out)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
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

    let mut rustflags = env::var("RUSTFLAGS").unwrap_or_default();
    if !home.is_empty() {
        if !rustflags.is_empty() {
            rustflags.push(' ');
        }
        rustflags.push_str(&format!("--remap-path-prefix={home}=."));
    }

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root)
        .args(["build", "--release", "--target", "wasm32-wasip3"]);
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
