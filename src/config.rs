use std::fmt;

use crate::regex::Regex;

use crate::protocol::{
    DEFAULT_COLLECTION_READ_LIMIT, DEFAULT_MAX_TUNNEL_PACKET_SIZE, DEFAULT_NBT_ACCOUNTER_LIMIT,
    DEFAULT_TUNNEL_SPLIT_SIZE, LARGE_COLLECTION_READ_LIMIT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigError(pub &'static str);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MismatchAction {
    Warn,
    Kick,
    Ignore,
}

impl MismatchAction {
    fn parse(s: &str) -> Result<Self, ConfigError> {
        match s {
            "warn" => Ok(Self::Warn),
            "kick" => Ok(Self::Kick),
            "ignore" => Ok(Self::Ignore),
            _ => Err(ConfigError("invalid mismatch action")),
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Kick => "kick",
            Self::Ignore => "ignore",
        }
    }
}

#[derive(Debug, Clone)]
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
    whitelist_entities: Vec<String>,
    blacklist_entities: Vec<String>,
    disallowed_blocks: Vec<String>,
}

impl CompiledConfig {
    /// Compiles regexes and normalised lookup sets from `raw`.
    ///
    /// Invalid regex entries fail closed: a non-empty `whitelist_world_regex` with no valid
    /// patterns rejects all worlds, and any invalid `blacklist_world_regex` blocks all worlds.
    ///
    /// Time complexity: O(w + e log e + b log b) in world regexes `w`, entity filters `e`, and
    /// disallowed blocks `b`.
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
        let collect_ids = |ids: &[String]| -> Vec<String> {
            let mut out: Vec<String> = ids.iter().map(|s| normalize_namespaced(s)).collect();
            crate::sort_slice(&mut out);
            out.dedup();
            out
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

    /// Parses a flat `config.toml` document into a [`CompiledConfig`].
    ///
    /// Time complexity: O(n) in `toml_str.len()`.
    pub fn from_toml(toml_str: &str) -> Result<Self, ConfigError> {
        let parsed = parse_config_toml(toml_str)?;
        Ok(Self::compile(parsed))
    }

    /// Formats `self.raw` as a clean flat TOML document.
    ///
    /// Time complexity: O(k) in total config characters `k`.
    pub fn to_toml_pretty(&self) -> Result<String, ConfigError> {
        Ok(format_config_toml(&self.raw))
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
    /// Time complexity: O(log e) via binary search over sorted filter lists (zero-alloc on
    /// normalised lowercase IDs).
    pub fn is_entity_allowed(&self, entity_type: &str) -> bool {
        if self.whitelist_entities.is_empty() && self.blacklist_entities.is_empty() {
            return true;
        }
        if !self.whitelist_entities.is_empty()
            && !sorted_contains_namespaced(&self.whitelist_entities, entity_type)
        {
            return false;
        }
        !sorted_contains_namespaced(&self.blacklist_entities, entity_type)
    }

    /// Returns whether `block_name` (with or without `"minecraft:"`) is disallowed.
    ///
    /// Time complexity: O(log b) via binary search over sorted disallowed block IDs (zero-alloc on
    /// normalised lowercase IDs).
    pub fn is_block_disallowed(&self, block_name: &str) -> bool {
        if self.disallowed_blocks.is_empty() {
            return false;
        }
        sorted_contains_namespaced(&self.disallowed_blocks, block_name)
    }
}

/// Checks membership of `id` in a sorted, normalised `"namespace:path"` list without allocating
/// when `id` is already trimmed lowercase with a namespace (or bare lowercase ASCII).
///
/// Time complexity: O(log n) in `sorted.len()`.
fn sorted_contains_namespaced(sorted: &[String], id: &str) -> bool {
    let trimmed = id.trim();
    if !trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
        if trimmed.contains(':') {
            return sorted.binary_search_by(|entry| entry.as_str().cmp(trimmed)).is_ok();
        }
        return sorted
            .binary_search_by(|entry| {
                let Some(rest) = entry.strip_prefix("minecraft:") else {
                    return entry.as_str().cmp("minecraft:");
                };
                rest.cmp(trimmed)
            })
            .is_ok();
    }
    let norm = normalize_namespaced(trimmed);
    sorted.binary_search(&norm).is_ok()
}

pub fn normalize_namespaced(id: &str) -> String {
    let lower = id.trim().to_ascii_lowercase();
    if lower.contains(':') {
        lower
    } else {
        let mut out = String::with_capacity("minecraft:".len() + lower.len());
        out.push_str("minecraft:");
        out.push_str(&lower);
        out
    }
}

// ---------------------------------------------------------------------------
// Minimal flat TOML parser & writer for AxiomConfig (avoids basic-toml + serde)
// ---------------------------------------------------------------------------

struct TomlCursor<'a> {
    text: &'a str,
    src: &'a [u8],
    pos: usize,
}

impl<'a> TomlCursor<'a> {
    const fn new(s: &'a str) -> Self {
        Self {
            text: s,
            src: s.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn skip_ws_and_comments(&mut self, allow_newlines: bool) {
        while let Some(b) = self.peek() {
            match b {
                b' ' | b'\t' => self.pos += 1,
                b'\r' | b'\n' if allow_newlines => self.pos += 1,
                b'#' => {
                    while let Some(c) = self.peek() {
                        if c == b'\n' {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn expect_line_end(&mut self) -> Result<(), ConfigError> {
        self.skip_ws_and_comments(false);
        match self.peek() {
            None | Some(b'\r' | b'\n') => Ok(()),
            Some(_) => Err(ConfigError("unexpected trailing tokens on line")),
        }
    }

    fn read_key(&mut self) -> Result<&'a str, ConfigError> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(ConfigError("expected TOML key"));
        }
        Ok(&self.text[start..self.pos])
    }

    fn read_string(&mut self) -> Result<String, ConfigError> {
        match self.peek() {
            Some(b'"') => self.read_basic_string(),
            Some(b'\'') => self.read_literal_string(),
            _ => Err(ConfigError("expected quoted string")),
        }
    }

    fn read_literal_string(&mut self) -> Result<String, ConfigError> {
        self.pos += 1; // opening '\''
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b == b'\'' {
                let s = self.text[start..self.pos].to_owned();
                self.pos += 1;
                return Ok(s);
            }
            if b == b'\n' || b == b'\r' {
                return Err(ConfigError("unterminated literal string"));
            }
            self.pos += 1;
        }
        Err(ConfigError("unterminated literal string"))
    }

    fn read_basic_string(&mut self) -> Result<String, ConfigError> {
        self.pos += 1; // opening '"'
        let mut out = String::new();
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\n' | b'\r' => return Err(ConfigError("unterminated basic string")),
                b'\\' => {
                    self.pos += 1;
                    let esc = self.peek().ok_or(ConfigError("unterminated escape"))?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'u' | b'U' => {
                            let digits = if esc == b'u' { 4 } else { 8 };
                            let end = self.pos + digits;
                            let hex = self
                                .text
                                .get(self.pos..end)
                                .ok_or(ConfigError("truncated unicode escape"))?;
                            let cp = u32::from_str_radix(hex, 16)
                                .map_err(|_| ConfigError("invalid unicode escape"))?;
                            let ch = char::from_u32(cp)
                                .ok_or(ConfigError("invalid unicode scalar"))?;
                            out.push(ch);
                            self.pos = end;
                        }
                        _ => return Err(ConfigError("unknown escape sequence")),
                    }
                }
                _ => {
                    let ch = self.text[self.pos..].chars().next().unwrap();
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Err(ConfigError("unterminated basic string"))
    }

    fn read_bool(&mut self) -> Result<bool, ConfigError> {
        let rest = &self.src[self.pos..];
        if rest.starts_with(b"true") {
            self.pos += 4;
            Ok(true)
        } else if rest.starts_with(b"false") {
            self.pos += 5;
            Ok(false)
        } else {
            Err(ConfigError("expected boolean"))
        }
    }

    fn read_i32(&mut self) -> Result<i32, ConfigError> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let raw = &self.text[start..self.pos];
        if raw.contains('_') {
            let clean: String = raw.chars().filter(|&c| c != '_').collect();
            clean
                .parse::<i32>()
                .map_err(|_| ConfigError("invalid integer"))
        } else {
            raw.parse::<i32>()
                .map_err(|_| ConfigError("invalid integer"))
        }
    }

    fn read_string_array(&mut self) -> Result<Vec<String>, ConfigError> {
        if self.peek() != Some(b'[') {
            return Err(ConfigError("expected '['"));
        }
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments(true);
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(items);
            }
            items.push(self.read_string()?);
            self.skip_ws_and_comments(true);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(items);
                }
                _ => return Err(ConfigError("expected ',' or ']' in array")),
            }
        }
    }

    fn skip_unknown_value(&mut self) -> Result<(), ConfigError> {
        match self.peek() {
            Some(b'"' | b'\'') => {
                let _ = self.read_string()?;
                Ok(())
            }
            Some(b'[') => {
                let mut depth = 0usize;
                while let Some(b) = self.peek() {
                    match b {
                        b'"' | b'\'' => {
                            let _ = self.read_string()?;
                        }
                        b'#' => self.skip_ws_and_comments(false),
                        b'[' => {
                            depth += 1;
                            self.pos += 1;
                        }
                        b']' => {
                            depth -= 1;
                            self.pos += 1;
                            if depth == 0 {
                                return Ok(());
                            }
                        }
                        _ => self.pos += 1,
                    }
                }
                Err(ConfigError("unterminated array in unknown key"))
            }
            Some(_) => {
                while let Some(b) = self.peek() {
                    if matches!(b, b'\r' | b'\n' | b'#') {
                        break;
                    }
                    self.pos += 1;
                }
                Ok(())
            }
            None => Err(ConfigError("missing value")),
        }
    }
}

/// Parses flat `key = value` pairs into [`AxiomConfig`].
///
/// Time complexity: O(n) in `toml_str.len()`.
fn parse_config_toml(toml_str: &str) -> Result<AxiomConfig, ConfigError> {
    let mut cfg = AxiomConfig::default();
    let mut cur = TomlCursor::new(toml_str.strip_prefix('\u{FEFF}').unwrap_or(toml_str));

    loop {
        cur.skip_ws_and_comments(true);
        if cur.peek().is_none() {
            return Ok(cfg);
        }
        let key = cur.read_key()?;
        cur.skip_ws_and_comments(false);
        if cur.peek() != Some(b'=') {
            return Err(ConfigError("expected '=' after key"));
        }
        cur.pos += 1;
        cur.skip_ws_and_comments(false);

        match key {
            "block_buffer_rate_limit" => cfg.block_buffer_rate_limit = cur.read_i32()?,
            "infinite_reach_limit" => cfg.infinite_reach_limit = cur.read_i32()?,
            "max_chunk_load_distance" => cfg.max_chunk_load_distance = cur.read_i32()?,
            "tunnel_split_size" => cfg.tunnel_split_size = cur.read_i32()?,
            "maximum_tunnel_packet_size" => cfg.maximum_tunnel_packet_size = cur.read_i32()?,
            "allow_large_payload_for_all_packets" => {
                cfg.allow_large_payload_for_all_packets = cur.read_bool()?
            }
            "allow_annotations" => cfg.allow_annotations = cur.read_bool()?,
            "blueprint_sharing" => cfg.blueprint_sharing = cur.read_bool()?,
            "server_heightmaps" => cfg.server_heightmaps = cur.read_bool()?,
            "world_properties" => cfg.world_properties = cur.read_bool()?,
            "relight_buffer_edits" => cfg.relight_buffer_edits = cur.read_bool()?,
            "log_large_block_buffer_changes" => {
                cfg.log_large_block_buffer_changes = cur.read_bool()?
            }
            "disable_entity_sanitization" => cfg.disable_entity_sanitization = cur.read_bool()?,
            "unsupported_axiom_version" => {
                cfg.unsupported_axiom_version = MismatchAction::parse(&cur.read_string()?)?
            }
            "incompatible_data_version" => {
                cfg.incompatible_data_version = MismatchAction::parse(&cur.read_string()?)?
            }
            "whitelist_world_regex" => cfg.whitelist_world_regex = cur.read_string_array()?,
            "blacklist_world_regex" => cfg.blacklist_world_regex = cur.read_string_array()?,
            "whitelist_entities" => cfg.whitelist_entities = cur.read_string_array()?,
            "blacklist_entities" => cfg.blacklist_entities = cur.read_string_array()?,
            "disallowed_blocks" => cfg.disallowed_blocks = cur.read_string_array()?,
            _ => cur.skip_unknown_value()?,
        }
        cur.expect_line_end()?;
    }
}

fn push_escaped_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str("\\u");
                crate::push_hex4(out, c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_str_array(out: &mut String, key: &str, items: &[String]) {
    out.push_str(key);
    out.push_str(" = [");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_escaped_str(out, item);
    }
    out.push_str("]\n");
}

fn push_i32_kv(out: &mut String, key: &str, val: i32) {
    out.push_str(key);
    out.push_str(" = ");
    crate::push_i64(out, i64::from(val));
    out.push('\n');
}

fn push_bool_kv(out: &mut String, key: &str, val: bool) {
    out.push_str(key);
    out.push_str(" = ");
    crate::push_bool(out, val);
    out.push('\n');
}

fn push_str_kv(out: &mut String, key: &str, val: &str) {
    out.push_str(key);
    out.push_str(" = \"");
    out.push_str(val);
    out.push_str("\"\n");
}

fn format_config_toml(cfg: &AxiomConfig) -> String {
    let mut out = String::with_capacity(640);
    push_i32_kv(&mut out, "block_buffer_rate_limit", cfg.block_buffer_rate_limit);
    push_i32_kv(&mut out, "infinite_reach_limit", cfg.infinite_reach_limit);
    push_i32_kv(&mut out, "max_chunk_load_distance", cfg.max_chunk_load_distance);
    push_i32_kv(&mut out, "tunnel_split_size", cfg.tunnel_split_size);
    push_i32_kv(&mut out, "maximum_tunnel_packet_size", cfg.maximum_tunnel_packet_size);
    push_bool_kv(
        &mut out,
        "allow_large_payload_for_all_packets",
        cfg.allow_large_payload_for_all_packets,
    );
    push_bool_kv(&mut out, "allow_annotations", cfg.allow_annotations);
    push_bool_kv(&mut out, "blueprint_sharing", cfg.blueprint_sharing);
    push_bool_kv(&mut out, "server_heightmaps", cfg.server_heightmaps);
    push_bool_kv(&mut out, "world_properties", cfg.world_properties);
    push_bool_kv(&mut out, "relight_buffer_edits", cfg.relight_buffer_edits);
    push_bool_kv(
        &mut out,
        "log_large_block_buffer_changes",
        cfg.log_large_block_buffer_changes,
    );
    push_bool_kv(
        &mut out,
        "disable_entity_sanitization",
        cfg.disable_entity_sanitization,
    );
    push_str_kv(
        &mut out,
        "unsupported_axiom_version",
        cfg.unsupported_axiom_version.as_str(),
    );
    push_str_kv(
        &mut out,
        "incompatible_data_version",
        cfg.incompatible_data_version.as_str(),
    );
    push_str_array(&mut out, "whitelist_world_regex", &cfg.whitelist_world_regex);
    push_str_array(&mut out, "blacklist_world_regex", &cfg.blacklist_world_regex);
    push_str_array(&mut out, "whitelist_entities", &cfg.whitelist_entities);
    push_str_array(&mut out, "blacklist_entities", &cfg.blacklist_entities);
    push_str_array(&mut out, "disallowed_blocks", &cfg.disallowed_blocks);
    out
}
