# Axiom Pumpkin Plugin

Server-side [Axiom](https://axiom.moulberry.com/) plugin for [PumpkinMC](https://github.com/Pumpkin-MC/Pumpkin) (`0.3.1+26.4.1-26.70`, Minecraft `26.4`–`26.4.1`, Axiom API `v10`).

## Installation

Copy `axiom_pumpkin_plugin.wasm` into your Pumpkin server's `plugins/` directory and restart the server. On first load, the plugin creates `plugins/data/axiom-pumpkin-plugin/config.toml`.

## Building from source

```bash
rustup target add wasm32-wasip3
cargo build --release
```

The compiled plugin is written to `target/wasm32-wasip3/release/axiom_pumpkin_plugin.wasm`.

## Testing

Run the host test suite (protocol codecs, NBT, Zstd dictionary interop with system `zstd`, `PalettedContainer`, tunnel, blueprints, annotations, config, and permissions):

```bash
cargo test --target x86_64-unknown-linux-gnu
```

## Documentation

- [Configuration reference](docs/configuration.md) — all `config.toml` keys, types, and defaults.
- [Protocol and API reference](docs/protocol.md) — supported Axiom channels, commands, and Pumpkin WIT boundaries.

## Licence & attribution

Licensed under the MIT License. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

Protocol definitions and `assets/block_entities_v1.dict` are derived from [Moulberry/AxiomPaperPlugin](https://github.com/Moulberry/AxiomPaperPlugin) (MIT License).
