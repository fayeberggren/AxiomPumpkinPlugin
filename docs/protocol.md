# Protocol and API reference

Target versions:

- PumpkinMC: `0.3.1+26.4.1-26.70` (`pumpkin-plugin-api` v0.2 WIT world, `wasm32-wasip3`)
- Minecraft Java Edition: `26.4` and `26.4.1` (protocols `778` and `779`, data version `5141`)
- Axiom network API: `v10`

## Channels and commands

| Subsystem | Channels or commands | Behaviour |
| --- | --- | --- |
| Handshake and enable | `axiom:hello`, `axiom:goodbye`, `axiom:enable` | Validates Axiom API v10 and Minecraft protocols `778`–`779`. |
| Multipart tunnel | `axiom:tunnel` | Reassembles fragments and decompresses Zstd payloads with `ruzstd`. |
| Permissions and restrictions | `axiom:restrictions` | Full 96-node Axiom permission hierarchy, OP fallback, and `infinite_reach_limit`. |
| Dispatch rate limiter | `axiom:update_available_dispatch_sends` | 1-tick token bucket refill (`block_buffer_rate_limit` sections per second). |
| Single and builder-tool edits | `axiom:set_block` | Optional neighbour updates and raw `CAcknowledgeBlockChange` (packet ID `5`). |
| Bulk block and NBT edits | `axiom:set_buffer` (`BlockBuffer`) | MC 26.4–26.4.1 `PalettedContainer` and `block_entities_v1.dict` Zstd dictionary. |
| Live biome painting | `axiom:set_buffer` (`BiomeBuffer`) | Writes per-block biomes and pushes raw `CChunksBiomes` (packet ID `14`) to world players. |
| Chunk and block-entity readback | `axiom:request_chunk_data`, `axiom:response_chunk_data` | Multipart responses split under 1 MiB with compressed block-entity NBT. |
| Player and world utilities | `axiom:set_gamemode`, `axiom:set_fly_speed`, `axiom:teleport`, `axiom:set_world_time` | Same-world and cross-world teleport, time, and `AdvanceTime` gamerule. |
| World Properties UI | `axiom:register_world_properties`, `axiom:set_world_property`, `axiom:ack_world_properties` | Time, Pause Weather, and Weather Type (`Clear`, `Rain`, `Thunder`). |
| 3D annotations | `axiom:annotation_update` | All 6 annotation types, stored per world in `data/annotations/`. |
| Server blueprints | `axiom:blueprint_manifest`, `axiom:upload_blueprint`, `axiom:request_blueprint`, `axiom:response_blueprint` | Axiom `.bp` v2 gzip-NBT format stored in `data/blueprints/`. |
| Server heightmaps | `axiom:add_server_heightmap` | Serves image files `<= 2 MB` from `data/heightmaps/` on enable. |
| Entity operations | `axiom:spawn_entity`, `axiom:manipulate_entity`, `axiom:delete_entity`, `axiom:request_entity_data` | Delete, move, rotate, passengers, flags, tags, and display or interaction entities. |
| Diagnostics | `/axiomdebug` (`/axiompumpkindebug`) | Prints protocol version, active sessions, and config toggles (`axiom.debug`). |

## Pumpkin `0.3.1+26.4.1-26.70` API boundaries

- **Entity and marker raw NBT:** Pumpkin's WIT interface does not expose arbitrary entity NBT (`get_entity_nbt`, `set_entity_nbt`, `spawn_entity_nbt`) or `MarkerEntity.data`. Entity handlers bridge typed flags, tags, passengers, transforms, and display or interaction properties, and `axiom:request_entity_data` synthesises NBT from those fields so the client does not stall.
- **Block ticking and physical triggers:** Pumpkin WIT does not expose scheduled fluid ticks or pressure-plate suppression. `axiom:tick_blocks` triggers neighbour updates with `NOTIFY_NEIGHBORS | NOTIFY_LISTENERS | FORCE_STATE`, and `axiom:set_no_physical_trigger` records per-session state only.
- **Bulk edit lighting:** By default (`relight_buffer_edits = false`), `axiom:set_buffer` uses synchronous `Chunk::set_block_state` without running Pumpkin's lighting pass. Set `relight_buffer_edits = true` in `config.toml` to route edits through `World::set_block_state`.
