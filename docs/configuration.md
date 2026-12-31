# Configuration reference

On first load, the plugin writes defaults to `plugins/data/axiom-pumpkin-plugin/config.toml`.

## Keys

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `block_buffer_rate_limit` | integer | `1024` | Allowed chunk sections per second for `axiom:set_buffer`. Values `<= 0` fall back to `1024`. |
| `infinite_reach_limit` | integer | `256` | Infinite-reach distance limit sent to clients. Set `-1` for unlimited. |
| `max_chunk_load_distance` | integer | `8` | Maximum chunk radius for loading unloaded chunks during edits and readbacks. Set `0` for loaded chunks only. |
| `tunnel_split_size` | integer | `31000` | Maximum bytes per `axiom:tunnel` fragment. |
| `maximum_tunnel_packet_size` | integer | `2097152` | Maximum uncompressed bytes accepted for a single tunnelled packet. |
| `allow_large_payload_for_all_packets` | boolean | `false` | Raises collection read limits (`1024` to `32767`) and NBT byte limits (`131072` to `16777216`). |
| `allow_annotations` | boolean | `true` | Enables server-side 3D annotations stored under `data/annotations/`. |
| `blueprint_sharing` | boolean | `true` | Enables server blueprint manifest, upload, and download under `data/blueprints/`. |
| `server_heightmaps` | boolean | `true` | Serves heightmap images (`<= 2 MB`) from `data/heightmaps/` on enable. |
| `world_properties` | boolean | `true` | Enables the World Properties UI for time and weather. |
| `relight_buffer_edits` | boolean | `false` | Routes `axiom:set_buffer` through `World::set_block_state` so Pumpkin updates lighting. When `false`, uses synchronous `Chunk::set_block_state` without lighting updates. |
| `log_large_block_buffer_changes` | boolean | `true` | Logs bulk edits above 64 single blocks or 8 chunk sections. |
| `disable_entity_sanitization` | boolean | `false` | Disables the entity NBT key allowlist filter. |
| `unsupported_axiom_version` | string | `"warn"` | Action when a client sends an Axiom API version other than `10`: `"warn"`, `"kick"`, or `"ignore"`. |
| `incompatible_data_version` | string | `"warn"` | Action when a client sends a Minecraft protocol version outside `778`–`779`: `"warn"`, `"kick"`, or `"ignore"`. |
| `whitelist_world_regex` | string array | `[]` | Regular expressions for worlds where Axiom edits are permitted. Empty permits all worlds. |
| `blacklist_world_regex` | string array | `[]` | Regular expressions for worlds where Axiom edits are forbidden. |
| `whitelist_entities` | string array | `[]` | Entity type IDs permitted for spawn, manipulate, and delete. Empty permits all non-player entities except blacklisted ones. |
| `blacklist_entities` | string array | `[]` | Entity type IDs forbidden for spawn, manipulate, and delete. |
| `disallowed_blocks` | string array | `[]` | Block IDs forbidden from placement through Axiom (for example `"minecraft:command_block"`). |

World regex filters use the built-in Thompson NFA regular expression engine (standard regex syntax with anchors `^`/`$`, alternation `|`, groups `(...)`/`(?:...)`, inline flags `(?i)`/`(?s)`/`(?m)`, character classes `[a-z]`/`[^...]`, shorthands `\d`/`\w`/`\s`, and quantifiers `*`/`+`/`?`/`{m,n}`).
