# AxiomPumpkinPlugin

Server-side [Axiom](https://axiom.moulberry.com/) plugin for [PumpkinMC](https://github.com/Pumpkin-MC/Pumpkin) (`0.3.1+26.4.1-26.70`, Minecraft `26.4`–`26.4.1`, Axiom API `v10`).

## Installation

Copy `axiom-pumpkin-plugin-v<version>.wasm` into your Pumpkin server's `plugins/` directory and restart the server. On first load, the plugin creates `plugins/data/axiom-pumpkin-plugin/config.toml`.

## Building from source

```bash
rustup target add wasm32-wasip3
cargo release
```

The versioned release binary is written to `target/release/axiom-pumpkin-plugin-v<version>.wasm`. If the `nightly` toolchain with `rust-src` and `wasm32-wasip3` is installed (`rustup toolchain install nightly -c rust-src -t wasm32-wasip3`), `cargo release` automatically rebuilds `std` for size with immediate-abort panics; otherwise it falls back to the active stable toolchain. You can also run `cargo build --release` directly for the raw unstripped component at `target/wasm32-wasip3/release/axiom_pumpkin_plugin.wasm`.

## Testing

Run the host test suite (protocol codecs, NBT, Zstd dictionary interop with system `zstd`, `PalettedContainer`, tunnel, blueprints, annotations, config, and permissions):

```bash
cargo test --target host-tuple
```

## Documentation

- [Configuration reference](docs/configuration.md) — all `config.toml` keys, types, and defaults.
- [Protocol and API reference](docs/protocol.md) — supported Axiom channels, commands, and Pumpkin WIT boundaries.

## Licence & attribution

Licensed under the MIT License. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

Protocol definitions and `assets/block_entities_v1.dict` are derived from [Moulberry/AxiomPaperPlugin](https://github.com/Moulberry/AxiomPaperPlugin) (MIT License).
