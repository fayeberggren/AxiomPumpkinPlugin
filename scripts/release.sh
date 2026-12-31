#!/usr/bin/env bash
# Builds a minimally sized, path-scrubbed release `.wasm` component ready for PumpkinMC / Pumpkin Market.
# Output: dist/<name>-v<version>.wasm and dist/<name>-v<version>.wasm.sha256
#
# Time complexity: O(N) in crate compilation and WASM byte length N.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

NAME="$(awk -F '"' '/^name = / { print $2; exit }' Cargo.toml)"
VERSION="$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)"
CRATE_FILE="${NAME//-/_}.wasm"
OUT_DIR="$ROOT/dist"
OUT_WASM="$OUT_DIR/${NAME}-v${VERSION}.wasm"
OUT_SHA="$OUT_WASM.sha256"

if [ "${SKIP_TESTS:-0}" != "1" ]; then
    echo "==> Running host test suite"
    cargo test --target x86_64-unknown-linux-gnu
fi

REMAP="--remap-path-prefix=${HOME}=."
NIGHTLY_READY=0
if command -v rustup >/dev/null 2>&1 \
    && rustup toolchain list 2>/dev/null | grep -q '^nightly' \
    && rustup component list --toolchain nightly --installed 2>/dev/null | grep -q '^rust-src' \
    && rustup target list --toolchain nightly --installed 2>/dev/null | grep -q '^wasm32-wasip3$'; then
    NIGHTLY_READY=1
fi

if [ "$NIGHTLY_READY" = "1" ] && [ "${FORCE_STABLE:-0}" != "1" ]; then
    echo "==> Building release WASM with nightly -Z build-std (minimal size)"
    RUSTFLAGS="-Z unstable-options -Z location-detail=none -Z fmt-debug=none -C panic=immediate-abort ${REMAP}" \
        cargo +nightly build --release \
        -Z build-std=std,panic_abort \
        -Z build-std-features=optimize_for_size \
        --target wasm32-wasip3
else
    echo "==> Building release WASM with stable toolchain"
    RUSTFLAGS="${REMAP}" cargo build --release --target wasm32-wasip3
fi

BUILT_WASM="$ROOT/target/wasm32-wasip3/release/${CRATE_FILE}"
mkdir -p "$OUT_DIR"

if command -v wasm-tools >/dev/null 2>&1; then
    echo "==> Stripping debug custom sections with wasm-tools"
    wasm-tools strip -d "$BUILT_WASM" -o "$OUT_WASM"
elif command -v lua >/dev/null 2>&1; then
    echo "==> Stripping component-name/producers custom sections"
    lua - "$BUILT_WASM" "$OUT_WASM" <<'LUA'
-- Strips only top-level `component-name` and `producers` custom sections from a WASM component.
-- Time complexity: O(N) in file byte length N.
local in_path, out_path = arg[1], arg[2]
local f = assert(io.open(in_path, "rb"))
local data = f:read("*a")
f:close()
assert(#data >= 8 and data:sub(1, 4) == "\0asm", "not a valid WASM binary")

local function read_uleb(buf, pos)
    local val, shift = 0, 0
    while true do
        local b = buf:byte(pos)
        assert(b, "truncated ULEB128")
        pos = pos + 1
        val = val + (b & 0x7f) * (1 << shift)
        if (b & 0x80) == 0 then
            return val, pos
        end
        shift = shift + 7
    end
end

local out = { data:sub(1, 8) }
local pos = 9
while pos <= #data do
    local start = pos
    local sid = data:byte(pos)
    pos = pos + 1
    local sz, body_start = read_uleb(data, pos)
    local next_pos = body_start + sz
    assert(next_pos - 1 <= #data, "truncated WASM section")

    local keep = true
    if sid == 0 then
        local nlen, nstart = read_uleb(data, body_start)
        local cname = data:sub(nstart, nstart + nlen - 1)
        if cname == "component-name" or cname == "producers" then
            keep = false
        end
    end
    if keep then
        out[#out + 1] = data:sub(start, next_pos - 1)
    end
    pos = next_pos
end

local of = assert(io.open(out_path, "wb"))
of:write(table.concat(out))
of:close()
LUA
else
    cp "$BUILT_WASM" "$OUT_WASM"
fi

if grep -qaF "$HOME" "$OUT_WASM"; then
    echo "error: built WASM still contains local home path ($HOME)" >&2
    exit 1
fi

(cd "$OUT_DIR" && sha256sum "$(basename "$OUT_WASM")" > "$(basename "$OUT_SHA")")

BYTES="$(stat -c '%s' "$OUT_WASM")"
KIB="$(awk "BEGIN { printf \"%.1f\", $BYTES / 1024 }")"
echo "==> Release artifact ready:"
echo "    File:   $OUT_WASM"
echo "    Size:   ${BYTES} bytes (${KIB} KiB)"
echo "    SHA256: $(cut -d' ' -f1 "$OUT_SHA")"
