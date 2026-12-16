# Axiom Pumpkin Plugin

Server-side [Axiom](https://axiom.moulberry.com/) support plugin for [PumpkinMC](https://github.com/Pumpkin-MC/Pumpkin) written in Rust (`wasm32-wasip3`, `pumpkin-plugin-api` 0.3, Minecraft 26.4 / protocol 778, Axiom API v10).

## Features

| Subsystem | Channels / Commands | Notes |
| --- | --- | --- |
| Handshake & Enable | `axiom:hello`, `axiom:goodbye`, `axiom:enable` | Axiom API v10, MC protocol 778 (26.4) |
| Multipart Tunnel | `axiom:tunnel` | Fragment reassembly + pure-Rust Zstd decompression (`ruzstd`) |
| Permissions & Restrictions | `axiom:restrictions` | Full 96-node Axiom permission hierarchy + OP fallback + `infinite_reach_limit` |
| Dispatch Rate Limiter | `axiom:update_available_dispatch_sends` | 1-tick token bucket refill (`block_buffer_rate_limit` sections/s) |
| Single & Builder-Tool Edits | `axiom:set_block` | Optional neighbour updates + protocol-778 `CAcknowledgeBlockChange` ack |
| Bulk Block & NBT Edits | `axiom:set_buffer` (`BlockBuffer`) | MC 26.4 `PalettedContainer` + Zstd dictionary `block_entities_v1.dict` |
| Live Biome Painting | `axiom:set_buffer` (`BiomeBuffer`) | Writes per-block biomes + pushes protocol-778 `CChunksBiomes` to world players |
| Chunk & Block-Entity Readback | `axiom:request_chunk_data` / `axiom:response_chunk_data` | Multipart responses split under 1 MiB with compressed block-entity NBT |
| Player & World Utilities | `axiom:set_gamemode`, `axiom:set_fly_speed`, `axiom:teleport`, `axiom:set_world_time` | Same-world and cross-world teleport, time & `AdvanceTime` gamerule |
| World Properties UI | `axiom:register_world_properties`, `axiom:set_world_property`, `axiom:ack_world_properties` | Time, Pause Weather, and Weather Type (Clear / Rain / Thunder) |
| 3D Annotations | `axiom:annotation_update` | All 6 annotation types, persisted per world in `data/annotations/` |
| Server Blueprints | `axiom:blueprint_manifest`, `axiom:upload_blueprint`, `axiom:request_blueprint`, `axiom:response_blueprint` | Axiom `.bp` v2 gzip-NBT format stored in `data/blueprints/` |
| Server Heightmaps | `axiom:add_server_heightmap` | Serves image files `<= 2 MB` from `data/heightmaps/` on enable |
| Entity Operations | `axiom:spawn_entity`, `axiom:manipulate_entity`, `axiom:delete_entity`, `axiom:request_entity_data` | Delete, move/rotate, passengers, generic flags, tags, and display/interaction entities |
| Diagnostics | `/axiomdebug` (`/axiompumpkindebug`) | Reports protocol version, active sessions, and config toggles |

## Known Pumpkin 0.3.0+26.4-26.70 API Boundaries

- **Entity & Marker Raw NBT:** Pumpkin's WIT interface does not expose arbitrary entity NBT (`get_entity_nbt`/`set_entity_nbt`/`spawn_entity_nbt`) or `MarkerEntity.data`. Entity operations cover generic flags, tags, passengers, transforms, and display/interaction entity properties, and `request_entity_data` synthesises NBT from those typed fields so the client never stalls.
- **Block/Fluid Ticking & Physical Triggers:** Pumpkin WIT does not expose scheduled fluid ticks or pressure-plate/tripwire suppression. `axiom:tick_blocks` re-triggers neighbour updates via `NOTIFY_NEIGHBORS | FORCE_STATE`, and `axiom:set_no_physical_trigger` stores per-session state only.
- **Bulk Edit Lighting:** By default (`relight_buffer_edits = false`), `axiom:set_buffer` uses synchronous `Chunk::set_block_state` for speed and no-update semantics, which skips Pumpkin's lighting pass. Set `relight_buffer_edits = true` in `config.toml` to route bulk edits through `World::set_block_state` for automatic lighting updates.
- **Client-Side Multiplayer Whitelist:** Axiom's multiplayer whitelist / commercial-licence check is enforced client-side by the Axiom mod against `axiom.moulberry.com`; this server plugin does not participate in or bypass it.

## Build & Install

```bash
rustup target add wasm32-wasip3
cargo build --release
```

Copy `target/wasm32-wasip3/release/axiom_pumpkin_plugin.wasm` into your Pumpkin server's `plugins/` folder.

## Configuration

On first load, the plugin creates `plugins/data/axiom-pumpkin-plugin/config.toml` with defaults:

| Key | Default | Meaning |
| --- | --- | --- |
| `block_buffer_rate_limit` | `1024` | Allowed chunk sections/second for `axiom:set_buffer` |
| `infinite_reach_limit` | `256` | Infinite-reach distance limit sent to clients (`-1` = unlimited) |
| `max_chunk_load_distance` | `8` | Max chunk radius for loading unloaded chunks (`0` = loaded only) |
| `tunnel_split_size` | `31000` | Max bytes per `axiom:tunnel` fragment |
| `maximum_tunnel_packet_size` | `2097152` | Max uncompressed bytes for a tunneled packet |
| `allow_large_payload_for_all_packets` | `false` | Raises collection/NBT limits for huge edits |
| `allow_annotations` | `true` | Enables server-side 3D annotations |
| `blueprint_sharing` | `true` | Enables server blueprint manifest, upload, and download |
| `server_heightmaps` | `true` | Serves heightmap images from `heightmaps/` |
| `world_properties` | `true` | Enables World Properties UI (time/weather) |
| `relight_buffer_edits` | `false` | Routes `set_buffer` through `World::set_block_state` to update light |
| `log_large_block_buffer_changes` | `true` | Logs large block/buffer edits |
| `disable_entity_sanitization` | `false` | Disables entity NBT key allowlist filtering |
| `whitelist_world_regex` / `blacklist_world_regex` | `[]` | Regex filters for editable worlds |
| `whitelist_entities` / `blacklist_entities` | `[]` | Entity type allow/deny filters |
| `disallowed_blocks` | `[]` | Block IDs blocked from placement via Axiom |

## Tests

Pure protocol, NBT, Zstd dictionary interoperability (against system `zstd`), `PalettedContainer`, tunnel, blueprint, annotation, and permission tests run natively on the host target:

```bash
cargo test --target x86_64-unknown-linux-gnu
```

## Licence & Attribution

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

Protocol definitions and `assets/block_entities_v1.dict` are derived from [Moulberry/AxiomPaperPlugin](https://github.com/Moulberry/AxiomPaperPlugin) (MIT License).
