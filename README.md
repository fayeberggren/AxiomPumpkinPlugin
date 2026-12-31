# Axiom Pumpkin Plugin

Server-side [Axiom](https://axiom.moulberry.com/) plugin for [PumpkinMC](https://github.com/Pumpkin-MC/Pumpkin) (`0.3.1+26.4.1-26.70`, Minecraft `26.4`–`26.4.1`, Axiom API `v10`).

## Install

Copy `axiom-pumpkin-plugin-v<version>.wasm` into your Pumpkin server's `plugins/` directory and restart the server. On first load, the plugin creates `plugins/data/axiom-pumpkin-plugin/config.toml`.

## Build a release

To produce a minimally sized `.wasm` binary ready for PumpkinMC or Pumpkin Market, run:

```bash
./scripts/release.sh
```

The script runs the host test suite, compiles the `wasm32-wasip3` release component, strips debug custom sections and local file paths, and writes `dist/axiom-pumpkin-plugin-v<version>.wasm` alongside a `.sha256` checksum. If the `nightly` toolchain with `rust-src` and `wasm32-wasip3` is installed, it uses `-Z build-std` and `panic=immediate-abort` for the smallest output; otherwise it falls back to `stable`.

For a plain Cargo build on `stable`:

```bash
rustup target add wasm32-wasip3
cargo build --release
```

## Run tests

Pure protocol, NBT, Zstd dictionary interoperability (against system `zstd`), `PalettedContainer`, tunnel, blueprint, annotation, and permission tests run natively on the host target:

```bash
cargo test --target x86_64-unknown-linux-gnu
```

## Documentation

- [Configuration reference](docs/configuration.md) — all `config.toml` keys, types, and defaults.
- [Protocol and API reference](docs/protocol.md) — supported Axiom channels, commands, and Pumpkin WIT boundaries.

## Licence & attribution

Licensed under the MIT License. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

Protocol definitions and `assets/block_entities_v1.dict` are derived from [Moulberry/AxiomPaperPlugin](https://github.com/Moulberry/AxiomPaperPlugin) (MIT License).
