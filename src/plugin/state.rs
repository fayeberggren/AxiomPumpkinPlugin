use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Reads an entire file using a plain `File::read` loop (avoids `std::io::default_read_to_end`
/// and `io::Error::new` custom-error vtables).
///
/// Time complexity: O(n) in file length `n`.
pub fn read_file_bytes(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok(out),
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Writes `data` to `path` using a plain `File::write` loop (avoids `Write::write_all` pulling
/// in `Box<dyn Error>` / `strerror` formatting tables).
///
/// Time complexity: O(n) in `data.len()`.
pub fn write_file_bytes(path: &Path, mut data: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    while !data.is_empty() {
        match file.write(data) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub const MAX_BLUEPRINT_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ANNOTATION_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_BLUEPRINT_SCAN_DEPTH: usize = 16;

use pumpkin_plugin_api::{
    GameRule, GameRuleValue, Player, Server, World,
    host::uuid::Uuid as WitUuid,
    host::world::{get_block_state_count, resolve_block_state},
};

use crate::annotations::WorldAnnotations;
use crate::blueprints::{
    BlueprintHeader, encode_s2c_blueprint_manifest, read_bp_manifest_from_reader,
};
use crate::config::{AxiomConfig, CompiledConfig};
use crate::permissions::{
    AxiomPermission, PermissionOverrides, RestrictionSnapshot, build_restriction_snapshot,
};
use crate::plugin::log_warn;
use crate::protocol::{
    BufWriter, MAX_HEIGHTMAP_BYTES, Uuid, c2s,
    packets::{
        WorldPropertyCategorySpec, WorldPropertySpec, WorldPropertyWidget,
        encode_s2c_add_server_heightmap, encode_s2c_empty_varint,
        encode_s2c_register_world_properties, encode_s2c_restrictions,
    },
    s2c,
};
use crate::rate_limit::DispatchRateLimiter;
use crate::tunnel::TunnelAssembler;

pub fn wit_to_uuid(id: WitUuid) -> Uuid {
    Uuid::from_u64_pair(id.high, id.low)
}

pub fn uuid_to_wit(id: Uuid) -> WitUuid {
    let (high, low) = id.to_u64_pair();
    WitUuid { high, low }
}

/// Per-player Axiom session state.
#[derive(Debug)]
pub struct PlayerSession {
    pub pending_handshake_id: Option<i64>,
    pub handshake_rejected: bool,
    pub active: bool,
    pub sent_no_permission_goodbye: bool,
    pub tunnel: TunnelAssembler,
    pub rate_limiter: DispatchRateLimiter,
    pub last_restrictions: Option<RestrictionSnapshot>,
    pub no_physical_trigger: bool,
}

impl PlayerSession {
    pub fn new(rate_limit: i32) -> Self {
        Self {
            pending_handshake_id: None,
            handshake_rejected: false,
            active: false,
            sent_no_permission_goodbye: false,
            tunnel: TunnelAssembler::new(),
            rate_limiter: DispatchRateLimiter::new(rate_limit),
            last_restrictions: None,
            no_physical_trigger: false,
        }
    }
}

/// Shared mutable plugin state protected by a short-lived `Mutex` (never held across `.await`).
pub struct PluginState {
    pub config: CompiledConfig,
    pub data_folder: PathBuf,
    pub sessions: Vec<(Uuid, PlayerSession)>,
    pub annotations: Vec<(String, WorldAnnotations)>,
    pub void_air_state_id: u32,
    pub structure_void_state_id: u32,
    pub max_block_state_id: usize,
}

pub fn resolve_block_state_any(name: &str, props: &[(String, String)]) -> Option<u16> {
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    resolve_block_state(bare, props).or_else(|| resolve_block_state(name, props))
}

impl PluginState {
    pub fn init(data_folder: PathBuf) -> Self {
        let config = load_or_create_config(&data_folder);
        let void_air_state_id = resolve_block_state_any("void_air", &[])
            .map(u32::from)
            .unwrap_or(0);
        let structure_void_state_id = resolve_block_state_any("structure_void", &[])
            .map(u32::from)
            .unwrap_or(void_air_state_id);
        let max_block_state_id = (get_block_state_count() as usize).max(1);

        Self {
            config,
            data_folder,
            sessions: Vec::new(),
            annotations: Vec::new(),
            void_air_state_id,
            structure_void_state_id,
            max_block_state_id,
        }
    }

    /// Looks up a player session by `uuid` (sessions are kept sorted by `Uuid`).
    ///
    /// Time complexity: O(log N) in online session count `N`.
    pub fn session(&self, uuid: &Uuid) -> Option<&PlayerSession> {
        self.sessions
            .binary_search_by_key(uuid, |&(id, _)| id)
            .ok()
            .map(|i| &self.sessions[i].1)
    }

    /// Looks up a mutable player session by `uuid`.
    ///
    /// Time complexity: O(log N) in online session count `N`.
    pub fn session_mut(&mut self, uuid: &Uuid) -> Option<&mut PlayerSession> {
        self.sessions
            .binary_search_by_key(uuid, |&(id, _)| id)
            .ok()
            .map(|i| &mut self.sessions[i].1)
    }

    /// Looks up or inserts a player session keeping `sessions` sorted by `Uuid`.
    ///
    /// Time complexity: O(log N) lookup, O(N) on new player insert.
    pub fn session_or_insert(&mut self, uuid: Uuid, rate_limit: i32) -> &mut PlayerSession {
        match self.sessions.binary_search_by_key(&uuid, |&(id, _)| id) {
            Ok(i) => &mut self.sessions[i].1,
            Err(i) => {
                self.sessions.insert(i, (uuid, PlayerSession::new(rate_limit)));
                &mut self.sessions[i].1
            }
        }
    }

    /// Removes a player session by `uuid`.
    ///
    /// Time complexity: O(N) in online session count `N`.
    pub fn remove_session(&mut self, uuid: &Uuid) {
        if let Ok(i) = self.sessions.binary_search_by_key(uuid, |&(id, _)| id) {
            self.sessions.remove(i);
        }
    }

    pub fn supported_serverbound_channels(&self) -> Vec<&'static str> {
        let mut channels = vec![
            c2s::TUNNEL,
            c2s::HELLO,
            c2s::SET_GAMEMODE,
            c2s::SET_FLY_SPEED,
            c2s::TELEPORT,
            c2s::SET_WORLD_TIME,
            c2s::SET_NO_PHYSICAL_TRIGGER,
            c2s::SET_WORLD_PROPERTY,
            c2s::REQUEST_CHUNK_DATA,
            c2s::REQUEST_ENTITY_DATA,
            c2s::SPAWN_ENTITY,
            c2s::MANIPULATE_ENTITY,
            c2s::DELETE_ENTITY,
            c2s::MARKER_NBT_REQUEST,
            c2s::SET_BLOCK,
            c2s::SET_BUFFER,
            c2s::TICK_BLOCKS,
        ];
        if self.config.raw.blueprint_sharing {
            channels.push(c2s::UPLOAD_BLUEPRINT);
            channels.push(c2s::REQUEST_BLUEPRINT);
        }
        if self.config.raw.allow_annotations {
            channels.push(c2s::ANNOTATION_UPDATE);
        }
        channels
    }

    pub fn get_or_load_annotations(&mut self, world_name: &str) -> &mut WorldAnnotations {
        if let Some(pos) = self.annotations.iter().position(|(k, _)| k == world_name) {
            return &mut self.annotations[pos].1;
        }
        let loaded = load_world_annotations(&self.data_folder, world_name);
        self.annotations.push((world_name.to_owned(), loaded));
        &mut self.annotations.last_mut().unwrap().1
    }
}

pub fn load_or_create_config(data_folder: &Path) -> CompiledConfig {
    let config_path = data_folder.join("config.toml");
    match read_file_bytes(&config_path) {
        Ok(raw_bytes) => match std::str::from_utf8(&raw_bytes) {
            Ok(content) => match CompiledConfig::from_toml(content) {
                Ok(cfg) => return cfg,
                Err(err) => {
                    log_warn(&crate::concat_strs(&[
                        "Failed to parse config.toml: ",
                        err.0,
                        "; using defaults without overwriting file",
                    ]));
                    return CompiledConfig::compile(AxiomConfig::default());
                }
            },
            Err(_) => {
                log_warn(
                    "Failed to read config.toml: invalid utf-8; using defaults without overwriting file",
                );
                return CompiledConfig::compile(AxiomConfig::default());
            }
        },
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            log_warn(&crate::concat_strs(&[
                "Failed to read config.toml: ",
                crate::io_error_str(&err),
                "; using defaults",
            ]));
            return CompiledConfig::compile(AxiomConfig::default());
        }
        Err(_) => {}
    }

    let compiled = CompiledConfig::compile(AxiomConfig::default());
    let _ = fs::create_dir_all(data_folder);
    if let Ok(rendered) = compiled.to_toml_pretty()
        && let Err(err) = write_file_bytes(&config_path, rendered.as_bytes())
    {
        log_warn(&crate::concat_strs(&[
            "Could not write default config.toml: ",
            crate::io_error_str(&err),
        ]));
    }
    compiled
}

fn annotations_file_path(data_folder: &Path, world_name: &str) -> PathBuf {
    let mut safe: String = world_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    safe.push_str(".bin");
    data_folder.join("annotations").join(safe)
}

fn load_world_annotations(data_folder: &Path, world_name: &str) -> WorldAnnotations {
    let path = annotations_file_path(data_folder, world_name);
    let Ok(meta) = fs::metadata(&path) else {
        return WorldAnnotations::new();
    };
    if meta.len() > MAX_ANNOTATION_FILE_BYTES {
        let mut msg = crate::concat_strs(&["Skipping oversized annotation file for ", world_name, " ("]);
        crate::push_u64(&mut msg, meta.len());
        msg.push_str(" bytes)");
        log_warn(&msg);
        return WorldAnnotations::new();
    }
    let Ok(bytes) = read_file_bytes(&path) else {
        return WorldAnnotations::new();
    };
    match WorldAnnotations::load_bytes(&bytes) {
        Ok(store) => store,
        Err(err) => {
            let mut msg = crate::concat_strs(&["Failed to load annotations for ", world_name, ": "]);
            err.write_message(&mut msg);
            log_warn(&msg);
            WorldAnnotations::new()
        }
    }
}

pub fn save_world_annotations_bytes(data_folder: &Path, world_name: &str, bytes: &[u8]) {
    let path = annotations_file_path(data_folder, world_name);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(err) = write_file_bytes(&path, bytes) {
        log_warn(&crate::concat_strs(&[
            "Failed to save annotations for ",
            world_name,
            ": ",
            crate::io_error_str(&err),
        ]));
    }
}

/// Sends an S2C custom payload to a Java player (no-op for Bedrock players).
pub async fn send_payload(player: &Player, channel: &str, data: Vec<u8>) {
    if let Some(java) = player.as_java() {
        java.send_custom_payload(channel.to_owned(), data).await;
    }
}

fn explicit_perm_with_buf(
    player: &Player,
    perm: AxiomPermission,
    node_buf: &mut String,
) -> Option<bool> {
    let namespaced = perm.pumpkin_node_into(node_buf);
    player
        .has_permission_set(namespaced)
        .or_else(|| player.has_permission_set(perm.node()))
}

/// Evaluates whether a player has a given [`AxiomPermission`] via Pumpkin's permission system.
///
/// Checks explicit attachments on both the plugin-namespaced node (`axiom-pumpkin-plugin:<node>`)
/// and bare `<node>` up the parent chain, then delegates to `player.has_permission` so external
/// permission-plugin hooks (`PlayerPermissionCheckEvent`) and OP defaults are both respected.
///
/// Time complexity: O(d) in permission hierarchy depth `d <= 4`.
pub async fn player_has_axiom_perm(player: &Player, perm: AxiomPermission) -> bool {
    let mut node_buf = String::with_capacity(64);
    let mut cur = Some(perm);
    while let Some(p) = cur {
        if let Some(explicit) = explicit_perm_with_buf(player, p, &mut node_buf) {
            return explicit;
        }
        cur = p.parent();
    }
    if let Some(all) = explicit_perm_with_buf(player, AxiomPermission::All, &mut node_buf) {
        return all;
    }
    let namespaced = perm.pumpkin_node_into(&mut node_buf).to_owned();
    player.has_permission(namespaced).await
}

/// Computes the player's current [`RestrictionSnapshot`] via Pumpkin's permission system
/// (explicit overrides, external permission-plugin hooks, and OP defaults).
///
/// Memoises explicit permission checks once per node across all 96 permissions while reusing a
/// single `String` scratch buffer to eliminate repeated parent-chain WIT crossings and allocations.
///
/// Time complexity: O(P) in the number of Axiom permissions `P` (96).
pub async fn compute_player_restrictions(
    player: &Player,
    infinite_reach_limit: i32,
) -> RestrictionSnapshot {
    let mut node_buf = String::with_capacity(64);
    let mut explicit_cache: [Option<bool>; AxiomPermission::COUNT] =
        [None; AxiomPermission::COUNT];
    for &perm in AxiomPermission::ALL_VARIANTS {
        explicit_cache[perm as usize] = explicit_perm_with_buf(player, perm, &mut node_buf);
    }

    let explicit_all = explicit_cache[AxiomPermission::All as usize];
    let mut effective = PermissionOverrides::new();
    for &perm in AxiomPermission::ALL_VARIANTS {
        let mut resolved = None;
        let mut cur = Some(perm);
        while let Some(p) = cur {
            if let Some(val) = explicit_cache[p as usize] {
                resolved = Some(val);
                break;
            }
            cur = p.parent();
        }
        let val = match resolved.or(explicit_all) {
            Some(v) => v,
            None => {
                let namespaced = perm.pumpkin_node_into(&mut node_buf).to_owned();
                player.has_permission(namespaced).await
            }
        };
        effective.insert(perm, val);
    }
    build_restriction_snapshot(&effective, false, infinite_reach_limit)
}

/// Builds the default Time + Weather world property categories for `world`.
pub fn build_default_world_properties(world: &World) -> Vec<WorldPropertyCategorySpec> {
    let pause_weather = match world.get_game_rule(GameRule::AdvanceWeather) {
        GameRuleValue::Bool(advance) => !advance,
        GameRuleValue::Int(v) => v == 0,
    };

    let mut zero_varint = BufWriter::with_capacity(1);
    zero_varint.write_varint(0);
    let zero_bytes = zero_varint.into_bytes();

    vec![
        WorldPropertyCategorySpec {
            name: "axiom.editorui.window.world_properties.time".into(),
            localize_name: true,
            properties: vec![WorldPropertySpec {
                id: "axiom:time".into(),
                name: "axiom.editorui.window.world_properties.time".into(),
                localize_name: true,
                widget: WorldPropertyWidget::Time,
                serialized_value: zero_bytes.clone(),
            }],
        },
        WorldPropertyCategorySpec {
            name: "axiom.editorui.window.world_properties.weather".into(),
            localize_name: true,
            properties: vec![
                WorldPropertySpec {
                    id: "axiom:pause_weather".into(),
                    name: "axiom.editorui.window.world_properties.pause_weather".into(),
                    localize_name: true,
                    widget: WorldPropertyWidget::Checkbox,
                    serialized_value: vec![u8::from(pause_weather)],
                },
                WorldPropertySpec {
                    id: "axiom:weather_type".into(),
                    name: "axiom.editorui.window.world_properties.clear_weather".into(),
                    localize_name: true,
                    widget: WorldPropertyWidget::ButtonArray {
                        other_buttons: vec![
                            "axiom.editorui.window.world_properties.rain_weather".into(),
                            "axiom.editorui.window.world_properties.thunder_weather".into(),
                        ],
                    },
                    serialized_value: zero_bytes,
                },
            ],
        },
    ]
}

/// Sends S2C `axiom:register_world_properties` for `world` (or clears if disabled).
pub async fn send_world_properties(player: &Player, world: &World, enabled: bool) {
    let payload = if enabled {
        encode_s2c_register_world_properties(&build_default_world_properties(world))
    } else {
        encode_s2c_empty_varint()
    };
    send_payload(player, s2c::REGISTER_WORLD_PROPERTIES, payload).await;
}

/// Sends S2C `axiom:restrictions` for `snapshot`.
pub async fn send_restrictions(player: &Player, snapshot: &RestrictionSnapshot) {
    let payload = encode_s2c_restrictions(
        &snapshot.allowed,
        &snapshot.denied,
        snapshot.infinite_reach_limit,
        &[],
    );
    send_payload(player, s2c::RESTRICTIONS, payload).await;
}

/// Scans `data_folder/blueprints` recursively and returns `(manifest_key, header, thumbnail)` tuples.
///
/// Time complexity: O(F) in the number of `.bp` files `F`.
pub fn scan_blueprint_manifest(
    data_folder: &Path,
    max_nbt_bytes: usize,
) -> Vec<(String, BlueprintHeader, Vec<u8>)> {
    let root = data_folder.join("blueprints");
    let mut entries = Vec::new();
    collect_blueprints(&root, "", 0, max_nbt_bytes, &mut entries);
    crate::sort_by(&mut entries, |a, b| a.0.cmp(&b.0));
    entries
}

fn collect_blueprints(
    dir: &Path,
    rel_prefix: &str,
    depth: usize,
    max_nbt_bytes: usize,
    out: &mut Vec<(String, BlueprintHeader, Vec<u8>)>,
) {
    if depth >= MAX_BLUEPRINT_SCAN_DEPTH {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let os_name = entry.file_name();
        let Some(name) = os_name.to_str() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            let next_prefix = crate::concat_strs(&[rel_prefix, "/", name]);
            collect_blueprints(&path, &next_prefix, depth + 1, max_nbt_bytes, out);
        } else if file_type.is_file()
            && let Some(stem) = name.strip_suffix(".bp")
            && !stem.is_empty()
        {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() > MAX_BLUEPRINT_FILE_BYTES {
                continue;
            }
            let key = crate::concat_strs(&[rel_prefix, "/", stem]);
            if let Ok(mut file) = fs::File::open(&path)
                && let Ok((header, thumb)) = read_bp_manifest_from_reader(
                    &mut file,
                    max_nbt_bytes,
                    MAX_BLUEPRINT_FILE_BYTES as usize,
                )
            {
                out.push((key, header, thumb));
            }
        }
    }
}

/// Scans `data_folder/blueprints` once and encodes the multipart S2C manifest packets.
pub fn build_blueprint_manifest_packets(data_folder: &Path, max_nbt_bytes: usize) -> Vec<Vec<u8>> {
    let entries = scan_blueprint_manifest(data_folder, max_nbt_bytes);
    encode_s2c_blueprint_manifest(&entries)
}

/// Sends the blueprint manifest packets to `player`.
pub async fn send_blueprint_manifest(player: &Player, data_folder: &Path, max_nbt_bytes: usize) {
    for pkt in build_blueprint_manifest_packets(data_folder, max_nbt_bytes) {
        send_payload(player, s2c::BLUEPRINT_MANIFEST, pkt).await;
    }
}

/// Sends all valid server heightmaps (`<= 2 MB`) from `data_folder/heightmaps/`.
///
/// Time complexity: O(H) in heightmap file count `H` and total image bytes.
pub async fn send_server_heightmaps(player: &Player, data_folder: &Path) {
    let dir = data_folder.join("heightmaps");
    let Ok(read_dir) = fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() == 0 || meta.len() > MAX_HEIGHTMAP_BYTES as u64 {
            continue;
        }
        let os_name = entry.file_name();
        let Some(name) = os_name.to_str() else {
            continue;
        };
        let path = entry.path();
        if let Ok(bytes) = read_file_bytes(&path)
            && !bytes.is_empty()
            && bytes.len() <= MAX_HEIGHTMAP_BYTES
        {
            files.push((name.to_owned(), bytes));
        }
    }
    crate::sort_by(&mut files, |a, b| a.0.cmp(&b.0));
    for (name, bytes) in files {
        send_payload(
            player,
            s2c::ADD_SERVER_HEIGHTMAP,
            encode_s2c_add_server_heightmap(&name, &bytes),
        )
        .await;
    }
}

/// Resolves a Minecraft dimension string (e.g. `"minecraft:overworld"`, `"minecraft:the_nether"`,
/// `"minecraft:the_end"`, or a custom world name) to a loaded Pumpkin [`World`], preferring the
/// player's current world whenever its dimension or name matches (essential on multi-world
/// servers where many plot/island worlds all share `minecraft:overworld`).
///
/// Avoids `server.get_all_worlds()` unless both the player's current world and direct
/// `server.get_world_by_name` lookup miss.
///
/// Time complexity: O(1) on current-world or direct-name hit, O(W) fallback in world count `W`.
pub fn find_world_by_dimension(
    player: &Player,
    server: &Server,
    dimension_key: &str,
) -> Option<World> {
    let norm = dimension_key
        .strip_prefix("minecraft:")
        .unwrap_or(dimension_key);
    let matches_world = |w: &World| {
        let w_dim = w.get_dimension();
        let w_dim_norm = w_dim.strip_prefix("minecraft:").unwrap_or(&w_dim);
        if w_dim == dimension_key || w_dim_norm == norm {
            return true;
        }
        let w_name = w.get_name();
        w_name == dimension_key || w_name == norm
    };
    let current = player.get_world();
    if matches_world(&current) {
        return Some(current);
    }
    if let Some(w) = server
        .get_world_by_name(dimension_key)
        .or_else(|| (norm != dimension_key).then(|| server.get_world_by_name(norm)).flatten())
    {
        return Some(w);
    }
    server.get_all_worlds().into_iter().find(matches_world)
}
