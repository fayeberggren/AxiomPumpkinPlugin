use std::collections::HashSet;

use regex_lite::Regex;
use serde::{Deserialize, Serialize};

use crate::protocol::{
    DEFAULT_COLLECTION_READ_LIMIT, DEFAULT_MAX_TUNNEL_PACKET_SIZE, DEFAULT_NBT_ACCOUNTER_LIMIT,
    DEFAULT_TUNNEL_SPLIT_SIZE, LARGE_COLLECTION_READ_LIMIT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MismatchAction {
    Warn,
    Kick,
    Ignore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AxiomConfig {
    /// Allowed chunk sections per second in `axiom:set_buffer` (0 uses default 1024).
    pub block_buffer_rate_limit: i32,
    /// Maximum reach distance reported to the client (-1 for unlimited).
    pub infinite_reach_limit: i32,
    /// Maximum distance (in chunks) that `request_chunk_data` may load unloaded chunks (0 disables).
    pub max_chunk_load_distance: i32,
    /// Maximum bytes per `axiom:tunnel` fragment.
    pub tunnel_split_size: i32,
    /// Maximum uncompressed bytes of a single tunneled packet.
    pub maximum_tunnel_packet_size: i32,
    /// Raises collection and NBT read caps for very large operations.
    pub allow_large_payload_for_all_packets: bool,
    /// Enable server-side 3D annotations (`axiom:annotation_update`).
    pub allow_annotations: bool,
    /// Enable server-side blueprint sharing (`axiom:upload_blueprint`, `axiom:request_blueprint`).
    pub blueprint_sharing: bool,
    /// Enable server-side heightmaps loaded from `heightmaps/`.
    pub server_heightmaps: bool,
    /// Enable World Properties UI (time and weather controls).
    pub world_properties: bool,
    /// If true, bulk `set_buffer` edits call `World::set_block_state` so Pumpkin updates lighting
    /// (slower on huge brushes). If false, uses synchronous `Chunk::set_block_state` (fast, skips
    /// neighbour updates and lighting).
    pub relight_buffer_edits: bool,
    /// Log large block/buffer edits to server logs.
    pub log_large_block_buffer_changes: bool,
    /// Disable entity NBT key sanitization (allows arbitrary keys through).
    pub disable_entity_sanitization: bool,
    /// Action when client Axiom API version != 10.
    pub unsupported_axiom_version: MismatchAction,
    /// Action when client MC protocol version is not supported (778-779).
    pub incompatible_data_version: MismatchAction,
    /// Optional regex list of worlds where Axiom edits are permitted (empty = all worlds).
    pub whitelist_world_regex: Vec<String>,
    /// Optional regex list of worlds where Axiom edits are forbidden.
    pub blacklist_world_regex: Vec<String>,
    /// Optional entity type IDs allowed for spawn/manipulate/delete (empty = all except blacklisted).
    pub whitelist_entities: Vec<String>,
    /// Entity type IDs forbidden for spawn/manipulate/delete.
    pub blacklist_entities: Vec<String>,
    /// Block IDs (e.g. `"minecraft:command_block"`) forbidden from placement via Axiom.
    pub disallowed_blocks: Vec<String>,
}

impl Default for AxiomConfig {
    fn default() -> Self {
        Self {
            block_buffer_rate_limit: 1024,
            infinite_reach_limit: 256,
            max_chunk_load_distance: 8,
            tunnel_split_size: DEFAULT_TUNNEL_SPLIT_SIZE,
            maximum_tunnel_packet_size: DEFAULT_MAX_TUNNEL_PACKET_SIZE,
            allow_large_payload_for_all_packets: false,
            allow_annotations: true,
            blueprint_sharing: true,
            server_heightmaps: true,
            world_properties: true,
            relight_buffer_edits: false,
            log_large_block_buffer_changes: true,
            disable_entity_sanitization: false,
            unsupported_axiom_version: MismatchAction::Warn,
            incompatible_data_version: MismatchAction::Warn,
            whitelist_world_regex: Vec::new(),
            blacklist_world_regex: Vec::new(),
            whitelist_entities: Vec::new(),
            blacklist_entities: Vec::new(),
            disallowed_blocks: Vec::new(),
        }
    }
}

/// Pre-compiled matchers derived from [`AxiomConfig`].
#[derive(Debug)]
pub struct CompiledConfig {
    pub raw: AxiomConfig,
    has_whitelist: bool,
    invalid_blacklist: bool,
    whitelist_worlds: Vec<Regex>,
    blacklist_worlds: Vec<Regex>,
    whitelist_entities: HashSet<String>,
    blacklist_entities: HashSet<String>,
    disallowed_blocks: HashSet<String>,
}

impl CompiledConfig {
    /// Compiles regexes and normalised lookup sets from `raw`.
    ///
    /// Invalid regex entries fail closed: a non-empty `whitelist_world_regex` with no valid
    /// patterns rejects all worlds, and any invalid `blacklist_world_regex` blocks all worlds.
    ///
    /// Time complexity: O(w + e + b) in world regexes `w`, entity filters `e`, and disallowed blocks `b`.
    pub fn compile(raw: AxiomConfig) -> Self {
        let mut whitelist_worlds = Vec::with_capacity(raw.whitelist_world_regex.len());
        for pattern in &raw.whitelist_world_regex {
            if let Ok(re) = Regex::new(pattern) {
                whitelist_worlds.push(re);
            }
        }
        let mut blacklist_worlds = Vec::with_capacity(raw.blacklist_world_regex.len());
        let mut invalid_blacklist = false;
        for pattern in &raw.blacklist_world_regex {
            match Regex::new(pattern) {
                Ok(re) => blacklist_worlds.push(re),
                Err(_) => invalid_blacklist = true,
            }
        }
        let collect_ids = |ids: &[String]| -> HashSet<String> {
            ids.iter().map(|s| normalize_namespaced(s)).collect()
        };

        let has_whitelist = !raw.whitelist_world_regex.is_empty();
        let whitelist_entities = collect_ids(&raw.whitelist_entities);
        let blacklist_entities = collect_ids(&raw.blacklist_entities);
        let disallowed_blocks = collect_ids(&raw.disallowed_blocks);

        Self {
            raw,
            has_whitelist,
            invalid_blacklist,
            whitelist_worlds,
            blacklist_worlds,
            whitelist_entities,
            blacklist_entities,
            disallowed_blocks,
        }
    }

    pub fn from_toml(toml_str: &str) -> Result<Self, basic_toml::Error> {
        let parsed: AxiomConfig = basic_toml::from_str(toml_str)?;
        Ok(Self::compile(parsed))
    }

    pub fn to_toml_pretty(&self) -> Result<String, basic_toml::Error> {
        basic_toml::to_string(&self.raw)
    }

    pub const fn effective_tunnel_split_size(&self) -> i32 {
        let s = self.raw.tunnel_split_size;
        if s < 1024 {
            1024
        } else if s > 1_000_000 {
            1_000_000
        } else {
            s
        }
    }

    pub const fn effective_max_tunnel_packet_size(&self) -> i32 {
        if self.raw.maximum_tunnel_packet_size < 1024 {
            1024
        } else {
            self.raw.maximum_tunnel_packet_size
        }
    }

    pub const fn collection_read_limit(&self) -> usize {
        if self.raw.allow_large_payload_for_all_packets {
            LARGE_COLLECTION_READ_LIMIT
        } else {
            DEFAULT_COLLECTION_READ_LIMIT
        }
    }

    pub const fn nbt_accounter_limit(&self) -> usize {
        if self.raw.allow_large_payload_for_all_packets {
            16 * 1024 * 1024
        } else {
            DEFAULT_NBT_ACCOUNTER_LIMIT
        }
    }

    pub const fn effective_rate_limit(&self) -> i32 {
        if self.raw.block_buffer_rate_limit <= 0 {
            1024
        } else {
            self.raw.block_buffer_rate_limit
        }
    }

    /// Returns whether edits are permitted in `world_name`.
    ///
    /// Time complexity: O(w * m) in regex count `w` and world name length `m`.
    pub fn is_world_allowed(&self, world_name: &str) -> bool {
        if self.invalid_blacklist {
            return false;
        }
        if self.has_whitelist && !self.whitelist_worlds.iter().any(|r| r.is_match(world_name)) {
            return false;
        }
        !self.blacklist_worlds.iter().any(|r| r.is_match(world_name))
    }

    /// Returns whether `entity_type` (with or without `"minecraft:"`) is allowed.
    ///
    /// Time complexity: O(1) average hash lookup.
    pub fn is_entity_allowed(&self, entity_type: &str) -> bool {
        let norm = normalize_namespaced(entity_type);
        if !self.whitelist_entities.is_empty() && !self.whitelist_entities.contains(&norm) {
            return false;
        }
        !self.blacklist_entities.contains(&norm)
    }

    /// Returns whether `block_name` (with or without `"minecraft:"`) is disallowed.
    ///
    /// Time complexity: O(1) average hash lookup.
    pub fn is_block_disallowed(&self, block_name: &str) -> bool {
        if self.disallowed_blocks.is_empty() {
            return false;
        }
        self.disallowed_blocks
            .contains(&normalize_namespaced(block_name))
    }
}

pub fn normalize_namespaced(id: &str) -> String {
    let lower = id.trim().to_ascii_lowercase();
    if lower.contains(':') {
        lower
    } else {
        format!("minecraft:{lower}")
    }
}
