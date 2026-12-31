use std::fs;
use std::sync::{Arc, Mutex};

use pumpkin_plugin_api::{
    EntityType, GameRule, GameRuleValue, Player, Server, TextComponent, World,
    common::{BlockPos as WitBlockPos, GameMode, NamedColor},
    host::world::{BlockFlags, block_state_to_info},
    player::{JavaKickOptions, SocketTeardownPolicy, get_world_players},
};

use crate::annotations::{
    AnnotationUpdateAction, decode_annotation_updates, encode_annotation_updates,
};
use crate::block_entities::{BIOME_COUNT, biome_id_from_identifier, block_entity_id_for_block};
use crate::blueprints::{
    BlockStateDesc, RawBlueprint, decode_bp_file, encode_bp_file, encode_s2c_response_blueprint,
    sanitize_blueprint_relative_path,
};
use crate::config::MismatchAction;
use crate::permissions::AxiomPermission;
use crate::plugin::biomes::biome_from_id;
use crate::plugin::entities::{
    apply_nbt_to_entity, entity_type_key, parse_entity_type, synthesize_entity_nbt,
};
use crate::plugin::{log_info, log_warn};
use crate::plugin::state::{
    MAX_BLUEPRINT_FILE_BYTES, PluginState, build_blueprint_manifest_packets,
    compute_player_restrictions, find_world_by_dimension, player_has_axiom_perm, read_file_bytes,
    resolve_block_state_any, save_world_annotations_bytes, send_blueprint_manifest, send_payload,
    send_restrictions, send_server_heightmaps, send_world_properties, uuid_to_wit, wit_to_uuid,
    write_file_bytes,
};
use crate::protocol::{
    API_VERSION, BlockPos, BufReader, BufWriter, MAX_S2C_CHUNK_RESPONSE_BYTES,
    MAX_S2C_ENTITY_RESPONSE_BYTES, PACKET_ID_BLOCK_CHANGED_ACK, PACKET_ID_CHUNKS_BIOMES,
    ProtocolError, Uuid, c2s, is_supported_protocol_version,
    nbt::{
        NbtCompound, NbtTag, read_unnamed_compound, sanitize_entity_nbt, write_unnamed_compound,
    },
    packets::{
        BufferPayload, C2sDeleteEntity, C2sHello, C2sManipulateEntity, C2sMarkerNbtRequest,
        C2sRequestChunkData, C2sRequestEntityData, C2sSetBlock, C2sSetBuffer, C2sSetFlySpeed,
        C2sSetGamemode, C2sSetNoPhysicalTrigger, C2sSetWorldProperty, C2sSetWorldTime,
        C2sSpawnEntity, C2sTeleport, C2sTickBlocks, CompressedBlockEntity, PassengerManipulation,
        TickBlocksSelection, encode_raw_block_changed_ack, encode_raw_chunks_biomes,
        encode_s2c_ack_world_properties, encode_s2c_chunk_responses,
        encode_s2c_empty_chunk_response, encode_s2c_empty_varint, encode_s2c_enable,
        encode_s2c_entity_responses, encode_s2c_goodbye, encode_s2c_marker_nbt_response,
        encode_s2c_update_dispatch_sends,
    },
    palette::{BLOCK_SECTION_SIZE, PalettedSection, block_section_index},
    s2c,
};

fn flags_neighbor_place() -> BlockFlags {
    BlockFlags::NOTIFY_NEIGHBORS | BlockFlags::NOTIFY_LISTENERS | BlockFlags::SKIP_DROPS
}

fn flags_silent_place() -> BlockFlags {
    BlockFlags::NOTIFY_LISTENERS
        | BlockFlags::FORCE_STATE
        | BlockFlags::SKIP_DROPS
        | BlockFlags::MOVED
}

#[inline]
const fn wit_pos(p: BlockPos) -> WitBlockPos {
    WitBlockPos {
        x: p.x,
        y: p.y,
        z: p.z,
    }
}

#[inline]
fn is_pose_finite(x: f64, y: f64, z: f64, yaw: f32, pitch: f32) -> bool {
    x.is_finite() && y.is_finite() && z.is_finite() && yaw.is_finite() && pitch.is_finite()
}

fn lock_state(state: &Arc<Mutex<PluginState>>) -> std::sync::MutexGuard<'_, PluginState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_world_allowed(state: &Arc<Mutex<PluginState>>, world: &World) -> bool {
    lock_state(state).config.is_world_allowed(&world.get_name())
}

fn resolve_allowed_world(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    dimension: &str,
) -> Option<World> {
    let world = find_world_by_dimension(player, server, dimension)?;
    is_world_allowed(state, &world).then_some(world)
}

fn is_entity_editable(state: &Arc<Mutex<PluginState>>, et: EntityType) -> bool {
    et != EntityType::Player
        && lock_state(state)
            .config
            .is_entity_allowed(entity_type_key(et))
}

#[inline]
const fn pack_chunk_xz(cx: i32, cz: i32) -> i64 {
    ((cx as i64) << 32) | ((cz as u32) as i64)
}

#[inline]
const fn unpack_chunk_xz(packed: i64) -> (i32, i32) {
    ((packed >> 32) as i32, packed as i32)
}

fn active_session_uuids(state: &Arc<Mutex<PluginState>>) -> Vec<Uuid> {
    lock_state(state)
        .sessions
        .iter()
        .filter_map(|(id, s)| s.active.then_some(*id))
        .collect()
}

/// Tiny sorted `Vec<(u16, bool)>` lookup cache (avoids `HashMap`/`BTreeMap` monomorphisation).
struct StateBoolCache(Vec<(u16, bool)>);

impl StateBoolCache {
    const fn new() -> Self {
        Self(Vec::new())
    }

    /// Time complexity: O(log n) lookup, O(n) on cache miss.
    fn get_or_insert_with(&mut self, key: u16, f: impl FnOnce() -> bool) -> bool {
        match self.0.binary_search_by_key(&key, |&(k, _)| k) {
            Ok(i) => self.0[i].1,
            Err(i) => {
                let val = f();
                self.0.insert(i, (key, val));
                val
            }
        }
    }
}

/// Tiny sorted `Vec<(u16, Option<&'static str>)>` cache mapping block state ID to block entity ID.
struct StateBeIdCache(Vec<(u16, Option<&'static str>)>);

impl StateBeIdCache {
    const fn new() -> Self {
        Self(Vec::new())
    }

    /// Time complexity: O(log n) lookup, O(n) on cache miss.
    fn get_or_insert(&mut self, state_id: u16) -> Option<&'static str> {
        match self.0.binary_search_by_key(&state_id, |&(k, _)| k) {
            Ok(i) => self.0[i].1,
            Err(i) => {
                let val = block_state_to_info(state_id)
                    .and_then(|info| block_entity_id_for_block(&info.name));
                self.0.insert(i, (state_id, val));
                val
            }
        }
    }
}

/// Per-packet cache for `disallowed_blocks` so bulk block loops avoid per-block mutex locks and
/// repeated WIT `block_state_to_info` calls.
struct DisallowedBlockCache {
    enabled: bool,
    cache: StateBoolCache,
}

impl DisallowedBlockCache {
    fn new(state: &Arc<Mutex<PluginState>>) -> Self {
        let enabled = !lock_state(state).config.raw.disallowed_blocks.is_empty();
        Self {
            enabled,
            cache: StateBoolCache::new(),
        }
    }

    /// Returns whether `state_id` is blocked by `disallowed_blocks`.
    ///
    /// Time complexity: O(1) when `disallowed_blocks` is empty, O(log K) on cached lookup.
    fn is_disallowed(&mut self, state: &Arc<Mutex<PluginState>>, state_id: u16) -> bool {
        if !self.enabled {
            return false;
        }
        self.cache.get_or_insert_with(state_id, || {
            let st = lock_state(state);
            block_state_to_info(state_id)
                .is_some_and(|info| st.config.is_block_disallowed(&info.name))
        })
    }
}

async fn kick_java(player: &Player, reason: &str) {
    if let Some(java) = player.as_java() {
        java.kick(JavaKickOptions {
            reason: TextComponent::text(reason).color_named(NamedColor::Red),
            log_to_console: true,
            teardown_policy: SocketTeardownPolicy::Graceful,
        })
        .await;
    }
}

enum HandlerError {
    Proto(ProtocolError),
    Owned(String),
}

impl From<ProtocolError> for HandlerError {
    fn from(err: ProtocolError) -> Self {
        Self::Proto(err)
    }
}

impl HandlerError {
    fn write_to(&self, out: &mut String) {
        match self {
            Self::Proto(err) => err.write_message(out),
            Self::Owned(msg) => out.push_str(msg),
        }
    }
}

fn log_large_edit(player_name: &str, count: usize, kind: &str) {
    let mut msg = crate::concat_strs(&["Player ", player_name, " modified "]);
    crate::push_u64(&mut msg, count as u64);
    msg.push_str(kind);
    log_info(&msg);
}

/// Top-level dispatcher for incoming `axiom:*` Play custom payload messages.
pub async fn handle_custom_payload(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    channel: &str,
    data: &[u8],
) {
    if !channel.starts_with("axiom:") {
        return;
    }
    let tunneled = if channel == c2s::TUNNEL {
        let player_uuid = wit_to_uuid(player.get_id());
        let (active, result) = {
            let mut st = lock_state(state);
            let max_size = st.config.effective_max_tunnel_packet_size() as usize;
            match st.session_mut(&player_uuid) {
                Some(session) if session.active => {
                    (true, session.tunnel.push_fragment(data, max_size))
                }
                _ => (false, Ok(None)),
            }
        };
        if !active {
            return;
        }
        match result {
            Ok(Some(inner)) => {
                if inner.channel == c2s::TUNNEL || inner.channel == c2s::HELLO {
                    kick_java(player, "Invalid nested Axiom tunnel packet").await;
                    return;
                }
                Some(inner)
            }
            Ok(None) => return,
            Err(err) => {
                let mut warn_msg =
                    crate::concat_strs(&["Axiom tunnel error from ", &player.get_name(), ": "]);
                err.write_message(&mut warn_msg);
                log_warn(&warn_msg);
                let mut kick_msg = String::from("Invalid Axiom tunnel packet: ");
                err.write_message(&mut kick_msg);
                kick_java(player, &kick_msg).await;
                return;
            }
        }
    } else {
        None
    };

    let (ch, payload, from_tunnel) = match &tunneled {
        Some(inner) => (inner.channel.as_str(), inner.payload.as_slice(), true),
        None => (channel, data, false),
    };
    dispatch_channel(state, server, player, ch, payload, from_tunnel).await;
}

async fn dispatch_channel(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    channel: &str,
    data: &[u8],
    from_tunnel: bool,
) {
    if channel == c2s::HELLO {
        handle_hello(state, player, data).await;
        return;
    }

    let player_uuid = wit_to_uuid(player.get_id());
    let is_active = lock_state(state)
        .session(&player_uuid)
        .is_some_and(|s| s.active);
    if !is_active {
        return;
    }

    let mut reader = BufReader::new(data);
    let result = match channel {
        c2s::SET_GAMEMODE => handle_set_gamemode(player, &mut reader).await,
        c2s::SET_FLY_SPEED => handle_set_fly_speed(player, &mut reader).await,
        c2s::TELEPORT => handle_teleport(state, server, player, &mut reader).await,
        c2s::SET_WORLD_TIME => handle_set_world_time(state, server, player, &mut reader).await,
        c2s::SET_NO_PHYSICAL_TRIGGER => {
            handle_set_no_physical_trigger(state, player, &mut reader).await
        }
        c2s::SET_WORLD_PROPERTY => handle_set_world_property(state, player, &mut reader).await,
        c2s::SET_BLOCK => handle_set_block(state, player, &mut reader).await,
        c2s::SET_BUFFER => handle_set_buffer(state, server, player, &mut reader).await,
        c2s::REQUEST_CHUNK_DATA => {
            handle_request_chunk_data(state, server, player, &mut reader).await
        }
        c2s::TICK_BLOCKS => handle_tick_blocks(state, server, player, &mut reader).await,
        c2s::REQUEST_ENTITY_DATA => handle_request_entity_data(state, player, &mut reader).await,
        c2s::SPAWN_ENTITY => handle_spawn_entity(state, player, &mut reader).await,
        c2s::MANIPULATE_ENTITY => handle_manipulate_entity(state, player, &mut reader).await,
        c2s::DELETE_ENTITY => handle_delete_entity(state, player, &mut reader).await,
        c2s::MARKER_NBT_REQUEST => handle_marker_nbt_request(player, &mut reader).await,
        c2s::ANNOTATION_UPDATE => handle_annotation_update(state, player, &mut reader).await,
        c2s::UPLOAD_BLUEPRINT => handle_upload_blueprint(state, server, player, &mut reader).await,
        c2s::REQUEST_BLUEPRINT => handle_request_blueprint(state, player, &mut reader).await,
        _ => Ok(()),
    };

    if let Err(err) = result {
        let mut warn_msg = crate::concat_strs(&[
            "Error handling Axiom packet ",
            channel,
            " from ",
            &player.get_name(),
            ": ",
        ]);
        err.write_to(&mut warn_msg);
        log_warn(&warn_msg);
        if from_tunnel {
            let mut kick_msg = crate::concat_strs(&["Malformed Axiom packet (", channel, "): "]);
            err.write_to(&mut kick_msg);
            kick_java(player, &kick_msg).await;
        }
        return;
    }

    if from_tunnel && let Err(err) = reader.ensure_fully_read() {
        let mut warn_msg = crate::concat_strs(&[
            "Axiom tunneled packet ",
            channel,
            " from ",
            &player.get_name(),
            " had unread bytes: ",
        ]);
        err.write_message(&mut warn_msg);
        log_warn(&warn_msg);
        let kick_msg = crate::concat_strs(&["Unread bytes in Axiom packet (", channel, ")"]);
        kick_java(player, &kick_msg).await;
    }
}

async fn reject_handshake(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    player_uuid: Uuid,
    action: MismatchAction,
    msg: &str,
) {
    if let Some(session) = lock_state(state).session_mut(&player_uuid) {
        session.handshake_rejected = true;
    }
    send_payload(player, s2c::GOODBYE, encode_s2c_goodbye(msg)).await;
    match action {
        MismatchAction::Kick => kick_java(player, msg).await,
        MismatchAction::Warn => {
            player
                .send_system_message(TextComponent::text(msg).color_named(NamedColor::Red), false);
        }
        MismatchAction::Ignore => {}
    }
}

async fn handle_hello(state: &Arc<Mutex<PluginState>>, player: &Player, data: &[u8]) {
    let mut reader = BufReader::new(data);
    let Ok(hello) = C2sHello::read(&mut reader) else {
        send_payload(
            player,
            s2c::GOODBYE,
            encode_s2c_goodbye("Malformed axiom:hello"),
        )
        .await;
        return;
    };

    let player_uuid = wit_to_uuid(player.get_id());
    let (expected_handshake, unsupported_action, incompatible_action) = {
        let mut st = lock_state(state);
        let expected = st
            .session_mut(&player_uuid)
            .and_then(|s| s.pending_handshake_id.take());
        (
            expected,
            st.config.raw.unsupported_axiom_version,
            st.config.raw.incompatible_data_version,
        )
    };

    if hello.api_version != API_VERSION {
        let mut msg = String::from("Unsupported Axiom API version: client sent ");
        crate::push_i64(&mut msg, i64::from(hello.api_version));
        msg.push_str(", server requires ");
        crate::push_i64(&mut msg, i64::from(API_VERSION));
        reject_handshake(state, player, player_uuid, unsupported_action, &msg).await;
        return;
    }

    if expected_handshake != Some(hello.handshake_id) || hello.handshake_id == 0 {
        send_payload(
            player,
            s2c::GOODBYE,
            encode_s2c_goodbye("Invalid handshake ID"),
        )
        .await;
        return;
    }

    if !player_has_axiom_perm(player, AxiomPermission::Use).await {
        send_payload(
            player,
            s2c::GOODBYE,
            encode_s2c_goodbye("Missing axiom.use permission"),
        )
        .await;
        return;
    }

    if !is_supported_protocol_version(hello.protocol_version) {
        let mut msg = String::from("Incompatible Minecraft protocol version: client ");
        crate::push_i64(&mut msg, i64::from(hello.protocol_version));
        msg.push_str(", server supports 778-779 (MC 26.4-26.4.1)");
        reject_handshake(state, player, player_uuid, incompatible_action, &msg).await;
        return;
    }

    // Activate Axiom for this player (only if the session still exists — guards against disconnect during `.await`).
    let activation = {
        let mut st = lock_state(state);
        let rate_limit = st.config.effective_rate_limit();
        let split = st.config.effective_tunnel_split_size();
        let max_pkt = st.config.effective_max_tunnel_packet_size();
        let channels = st.supported_serverbound_channels();
        let enable_payload = encode_s2c_enable(split, max_pkt, &channels);
        let Some(session) = st.session_mut(&player_uuid) else {
            return;
        };
        session.active = true;
        session.sent_no_permission_goodbye = false;
        session.tunnel.reset();
        session.rate_limiter = crate::rate_limit::DispatchRateLimiter::new(rate_limit);

        (
            enable_payload,
            rate_limit,
            st.config.raw.infinite_reach_limit,
            st.config.raw.world_properties,
            st.config.raw.allow_annotations,
            st.config.raw.blueprint_sharing,
            st.config.raw.server_heightmaps,
            st.data_folder.clone(),
            st.config.nbt_accounter_limit(),
        )
    };
    let (
        enable_payload,
        rate_limit,
        infinite_reach,
        world_props_enabled,
        annotations_enabled,
        blueprints_enabled,
        heightmaps_enabled,
        data_folder,
        max_nbt_bytes,
    ) = activation;

    log_info(&crate::concat_strs(&[
        "Axiom enabled for player ",
        &player.get_name(),
    ]));
    send_payload(player, s2c::ENABLE, enable_payload).await;
    send_payload(
        player,
        s2c::UPDATE_AVAILABLE_DISPATCH_SENDS,
        encode_s2c_update_dispatch_sends(rate_limit, rate_limit),
    )
    .await;

    let restrictions = compute_player_restrictions(player, infinite_reach).await;
    send_restrictions(player, &restrictions).await;
    if let Some(session) = lock_state(state).session_mut(&player_uuid) {
        session.last_restrictions = Some(restrictions);
    }

    let world = player.get_world();
    let world_name = world.get_name();
    let world_allowed = lock_state(state).config.is_world_allowed(&world_name);
    send_world_properties(player, &world, world_props_enabled && world_allowed).await;

    if annotations_enabled && world_allowed {
        let sync_bytes = lock_state(state)
            .get_or_load_annotations(&world_name)
            .encode_full_sync();
        send_payload(player, s2c::ANNOTATION_UPDATE, sync_bytes).await;
    }

    if blueprints_enabled && player_has_axiom_perm(player, AxiomPermission::BlueprintManifest).await
    {
        send_blueprint_manifest(player, &data_folder, max_nbt_bytes).await;
    }

    if heightmaps_enabled {
        send_server_heightmaps(player, &data_folder).await;
    }

    // Clear custom blocks & custom items registries on client
    send_payload(player, s2c::CUSTOM_BLOCKS, encode_s2c_empty_varint()).await;
    send_payload(
        player,
        s2c::REGISTER_CUSTOM_ITEMS,
        encode_s2c_empty_varint(),
    )
    .await;
}

async fn handle_set_gamemode(
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let pkt = C2sSetGamemode::read(reader)?;
    let (mode, perm) = match pkt.gamemode_id {
        0 => (GameMode::Survival, AxiomPermission::PlayerGamemodeSurvival),
        1 => (GameMode::Creative, AxiomPermission::PlayerGamemodeCreative),
        2 => (
            GameMode::Adventure,
            AxiomPermission::PlayerGamemodeAdventure,
        ),
        3 => (
            GameMode::Spectator,
            AxiomPermission::PlayerGamemodeSpectator,
        ),
        other => {
            let mut msg = String::from("invalid gamemode id: ");
            crate::push_i64(&mut msg, i64::from(other));
            return Err(HandlerError::Owned(msg));
        }
    };
    if !player_has_axiom_perm(player, perm).await {
        return Ok(());
    }
    player.set_gamemode(mode).await;
    Ok(())
}

async fn handle_set_fly_speed(
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let pkt = C2sSetFlySpeed::read(reader)?;
    if !player_has_axiom_perm(player, AxiomPermission::PlayerSpeed).await {
        return Ok(());
    }
    let clamped = pkt.fly_speed.clamp(-1.0, 1.0);
    if clamped.is_finite() {
        player.set_fly_speed(clamped);
    }
    Ok(())
}

async fn handle_teleport(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let pkt = C2sTeleport::read(reader)?;
    if !player_has_axiom_perm(player, AxiomPermission::PlayerTeleport).await
        || !is_pose_finite(pkt.x, pkt.y, pkt.z, pkt.yaw, pkt.pitch)
    {
        return Ok(());
    }
    let Some(target_world) = resolve_allowed_world(state, server, player, &pkt.dimension) else {
        return Ok(());
    };

    if player.get_world().get_name() == target_world.get_name() {
        player
            .teleport(
                (pkt.x, pkt.y, pkt.z),
                Some(pkt.yaw),
                Some(pkt.pitch),
                target_world,
            )
            .await;
    } else {
        player
            .teleport_world(
                target_world,
                (pkt.x, pkt.y, pkt.z),
                Some(pkt.yaw),
                Some(pkt.pitch),
            )
            .await;
    }
    Ok(())
}

async fn handle_set_world_time(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let pkt = C2sSetWorldTime::read(reader)?;
    if !player_has_axiom_perm(player, AxiomPermission::WorldTime).await {
        return Ok(());
    }
    let Some(world) = resolve_allowed_world(state, server, player, &pkt.dimension) else {
        return Ok(());
    };
    if let Some(time) = pkt.time {
        let normalized = time.rem_euclid(24_000) as u64;
        world.set_time_of_day(normalized);
    }
    if let Some(freeze) = pkt.freeze_time {
        world.set_game_rule(GameRule::AdvanceTime, GameRuleValue::Bool(!freeze));
    }
    Ok(())
}

async fn handle_set_no_physical_trigger(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let pkt = C2sSetNoPhysicalTrigger::read(reader)?;
    if !player_has_axiom_perm(player, AxiomPermission::PlayerSetNoPhysicalTrigger).await {
        return Ok(());
    }
    let player_uuid = wit_to_uuid(player.get_id());
    if let Some(session) = lock_state(state).session_mut(&player_uuid) {
        session.no_physical_trigger = pkt.enabled;
    }
    Ok(())
}

async fn handle_set_world_property(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let pkt = C2sSetWorldProperty::read(reader)?;
    let has_perm = player_has_axiom_perm(player, AxiomPermission::WorldProperty).await;

    let world = player.get_world();
    let allowed = has_perm && {
        let st = lock_state(state);
        st.config.raw.world_properties && st.config.is_world_allowed(&world.get_name())
    };

    if allowed {
        match pkt.property_id.as_str() {
            "axiom:pause_weather" if pkt.data_type_id == 0 && !pkt.data.is_empty() => {
                let pause = pkt.data[0] != 0;
                world.set_game_rule(GameRule::AdvanceWeather, GameRuleValue::Bool(!pause));
            }
            "axiom:weather_type" if pkt.data_type_id == 1 => {
                let mut r = BufReader::new(&pkt.data);
                if let Ok(index) = r.read_varint() {
                    match index {
                        0 => {
                            world.set_raining(false).await;
                            world.set_thundering(false).await;
                            world.set_clear_weather_duration(120_000);
                        }
                        1 => {
                            world.set_clear_weather_duration(0);
                            world.set_weather_duration(12_000);
                            world.set_raining(true).await;
                            world.set_thundering(false).await;
                        }
                        2 => {
                            world.set_clear_weather_duration(0);
                            world.set_weather_duration(12_000);
                            world.set_raining(true).await;
                            world.set_thundering(true).await;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    send_payload(
        player,
        s2c::ACK_WORLD_PROPERTIES,
        encode_s2c_ack_world_properties(pkt.update_id),
    )
    .await;
    Ok(())
}

async fn handle_set_block(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let collection_limit = lock_state(state).config.collection_read_limit();
    let pkt = C2sSetBlock::read(reader, collection_limit)?;

    if !player_has_axiom_perm(player, AxiomPermission::BuildPlace).await {
        return Ok(());
    }

    let world = player.get_world();
    let (world_allowed, log_large, max_block_state_id) = {
        let st = lock_state(state);
        (
            st.config.is_world_allowed(&world.get_name()),
            st.config.raw.log_large_block_buffer_changes,
            st.max_block_state_id,
        )
    };
    if !world_allowed {
        return Ok(());
    }

    if pkt.sequence_id >= 0
        && let Some(java) = player.as_java()
    {
        java.send_raw_packet(
            PACKET_ID_BLOCK_CHANGED_ACK,
            &encode_raw_block_changed_ack(pkt.sequence_id),
        );
    }

    if log_large && pkt.blocks.len() > 64 {
        log_large_edit(
            &player.get_name(),
            pkt.blocks.len(),
            " individual blocks with Axiom",
        );
    }

    let min_y = world.get_min_y();
    let max_y = world.get_max_y();
    let prevent_set: Option<Vec<i64>> = (pkt.update_neighbors
        && !pkt.prevent_updates_at.is_empty())
    .then(|| {
        let mut v: Vec<i64> = pkt
            .prevent_updates_at
            .into_iter()
            .map(BlockPos::as_long)
            .collect();
        crate::sort_slice(&mut v);
        v.dedup();
        v
    });
    let mut disallowed = DisallowedBlockCache::new(state);

    for (pos, state_id_u32) in pkt.blocks {
        if pos.y < min_y || pos.y >= max_y || (state_id_u32 as usize) >= max_block_state_id {
            continue;
        }
        let Ok(state_id) = u16::try_from(state_id_u32) else {
            continue;
        };
        if disallowed.is_disallowed(state, state_id) {
            continue;
        }

        let do_neighbors = pkt.update_neighbors
            && !prevent_set
                .as_ref()
                .is_some_and(|s| s.binary_search(&pos.as_long()).is_ok());
        let flags = if do_neighbors {
            flags_neighbor_place()
        } else {
            flags_silent_place()
        };
        world.set_block_state(wit_pos(pos), state_id, flags).await;
    }

    Ok(())
}

async fn handle_set_buffer(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let (max_block_state_id, max_nbt_bytes) = {
        let st = lock_state(state);
        (st.max_block_state_id, st.config.nbt_accounter_limit())
    };
    let pkt = C2sSetBuffer::read(reader, max_block_state_id, max_nbt_bytes.max(1024 * 1024))?;

    if !player_has_axiom_perm(player, AxiomPermission::BuildSection).await {
        return Ok(());
    }

    let Some(world) = find_world_by_dimension(player, server, &pkt.dimension) else {
        return Ok(());
    };
    let player_uuid = wit_to_uuid(player.get_id());

    let section_count = match &pkt.payload {
        BufferPayload::Blocks(secs) => secs.len(),
        BufferPayload::Biomes { sections, .. } => sections.len(),
    };

    let (world_allowed, rate_ok, void_air_id, relight, max_load_dist, log_large) = {
        let mut st = lock_state(state);
        let world_allowed = st.config.is_world_allowed(&world.get_name());
        let void_air_id = st.void_air_state_id;
        let relight = st.config.raw.relight_buffer_edits;
        let max_load_dist = st.config.raw.max_chunk_load_distance;
        let log_large = st.config.raw.log_large_block_buffer_changes;
        let rate_ok = world_allowed
            && st
                .session_mut(&player_uuid)
                .is_some_and(|s| s.rate_limiter.try_consume(section_count));
        (
            world_allowed,
            rate_ok,
            void_air_id,
            relight,
            max_load_dist,
            log_large,
        )
    };

    if !world_allowed || !rate_ok {
        return Ok(());
    }

    let can_set_nbt = player_has_axiom_perm(player, AxiomPermission::BuildNbt).await;
    let min_y = world.get_min_y();
    let max_y = world.get_max_y();
    let (px, _, pz) = player.get_position();
    let player_cx = (px.floor() as i32) >> 4;
    let player_cz = (pz.floor() as i32) >> 4;

    match pkt.payload {
        BufferPayload::Blocks(sections) => {
            if log_large && sections.len() > 8 {
                log_large_edit(
                    &player.get_name(),
                    sections.len(),
                    " chunk sections (blocks) with Axiom",
                );
            }
            let mut disallowed = DisallowedBlockCache::new(state);
            let mut be_id_cache = StateBeIdCache::new();
            let mut nbt_buf = BufWriter::new();
            let mut cached_chunk: Option<(i32, i32, pumpkin_plugin_api::host::world::Chunk)> = None;
            for sec in sections {
                let base_x = sec.section_pos.x << 4;
                let base_y = sec.section_pos.y << 4;
                let base_z = sec.section_pos.z << 4;
                if base_y + 15 < min_y || base_y >= max_y {
                    continue;
                }
                if matches!(sec.states, PalettedSection::Single { value, .. } if value == void_air_id)
                    && sec.block_entities.is_empty()
                {
                    continue;
                }

                // Reuse the `Chunk` handle across vertical sections in the same (cx, cz) column.
                let cx = sec.section_pos.x;
                let cz = sec.section_pos.z;
                let same_col = matches!(&cached_chunk, Some((ccx, ccz, c)) if *ccx == cx && *ccz == cz && c.is_loaded());
                if !same_col {
                    cached_chunk = get_or_load_chunk(
                        &world,
                        cx,
                        cz,
                        player_cx,
                        player_cz,
                        max_load_dist,
                    )
                    .await
                    .map(|c| (cx, cz, c));
                }
                let Some((_, _, ref chunk)) = cached_chunk else {
                    continue;
                };

                let y_lo = (min_y - base_y).clamp(0, 16) as usize;
                let y_hi = (max_y - base_y).clamp(0, 16) as usize;

                match &sec.states {
                    PalettedSection::Single { value, .. } => {
                        let single = *value;
                        if single != void_air_id
                            && (single as usize) < max_block_state_id
                            && let Ok(state_id) = u16::try_from(single)
                            && !disallowed.is_disallowed(state, state_id)
                        {
                            if relight {
                                for y in y_lo..y_hi {
                                    let abs_y = base_y + y as i32;
                                    for z in 0..16i32 {
                                        for x in 0..16i32 {
                                            world
                                                .set_block_state(
                                                    WitBlockPos {
                                                        x: base_x + x,
                                                        y: abs_y,
                                                        z: base_z + z,
                                                    },
                                                    state_id,
                                                    flags_silent_place(),
                                                )
                                                .await;
                                        }
                                    }
                                }
                            } else if chunk.is_loaded() {
                                for y in y_lo..y_hi {
                                    let abs_y = base_y + y as i32;
                                    for z in 0..16i32 {
                                        for x in 0..16i32 {
                                            chunk.set_block_state(
                                                WitBlockPos { x, y: abs_y, z },
                                                state_id,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                    PalettedSection::Dense(dense) => {
                        if relight {
                            for y in y_lo..y_hi {
                                let abs_y = base_y + y as i32;
                                for z in 0..16usize {
                                    for x in 0..16usize {
                                        let state_id_u32 = dense[block_section_index(x, y, z)];
                                        if state_id_u32 == void_air_id
                                            || (state_id_u32 as usize) >= max_block_state_id
                                        {
                                            continue;
                                        }
                                        let Ok(state_id) = u16::try_from(state_id_u32) else {
                                            continue;
                                        };
                                        if disallowed.is_disallowed(state, state_id) {
                                            continue;
                                        }
                                        world
                                            .set_block_state(
                                                WitBlockPos {
                                                    x: base_x + x as i32,
                                                    y: abs_y,
                                                    z: base_z + z as i32,
                                                },
                                                state_id,
                                                flags_silent_place(),
                                            )
                                            .await;
                                    }
                                }
                            }
                        } else if chunk.is_loaded() {
                            // Synchronous hot loop: zero `.await` yields, single load check per section.
                            let check_disallowed = disallowed.enabled;
                            for y in y_lo..y_hi {
                                let abs_y = base_y + y as i32;
                                for z in 0..16usize {
                                    let row_base = (y << 8) | (z << 4);
                                    for x in 0..16usize {
                                        let state_id_u32 = dense[row_base | x];
                                        if state_id_u32 == void_air_id
                                            || (state_id_u32 as usize) >= max_block_state_id
                                        {
                                            continue;
                                        }
                                        let Ok(state_id) = u16::try_from(state_id_u32) else {
                                            continue;
                                        };
                                        if check_disallowed
                                            && disallowed.is_disallowed(state, state_id)
                                        {
                                            continue;
                                        }
                                        chunk.set_block_state(
                                            WitBlockPos {
                                                x: x as i32,
                                                y: abs_y,
                                                z: z as i32,
                                            },
                                            state_id,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                if can_set_nbt && !sec.block_entities.is_empty() {
                    for (offset, compressed_be) in sec.block_entities {
                        let lx = i32::from(offset & 0x0F);
                        let ly = i32::from((offset >> 4) & 0x0F);
                        let lz = i32::from((offset >> 8) & 0x0F);
                        let abs_x = base_x + lx;
                        let abs_y = base_y + ly;
                        let abs_z = base_z + lz;
                        if abs_y < min_y || abs_y >= max_y {
                            continue;
                        }
                        // Use World::get_block_state_id so relight `.await` yields cannot trap on an unloaded Chunk handle.
                        let state_id = world.get_block_state_id(WitBlockPos {
                            x: abs_x,
                            y: abs_y,
                            z: abs_z,
                        });
                        if disallowed.is_disallowed(state, state_id) {
                            continue;
                        }
                        let Some(be_id) = be_id_cache.get_or_insert(state_id) else {
                            continue;
                        };
                        let Ok(mut nbt) = compressed_be.decompress(max_nbt_bytes) else {
                            continue;
                        };
                        nbt.insert("id", NbtTag::String(be_id.to_owned()));
                        nbt.insert("x", NbtTag::Int(abs_x));
                        nbt.insert("y", NbtTag::Int(abs_y));
                        nbt.insert("z", NbtTag::Int(abs_z));

                        nbt_buf.clear();
                        write_unnamed_compound(&mut nbt_buf, Some(&nbt));
                        let _ = world.set_block_entity_nbt(
                            WitBlockPos {
                                x: abs_x,
                                y: abs_y,
                                z: abs_z,
                            },
                            nbt_buf.as_slice(),
                        );
                    }
                }
            }
        }
        BufferPayload::Biomes {
            palette,
            default_value,
            sections,
        } => {
            if log_large && sections.len() > 8 {
                log_large_edit(
                    &player.get_name(),
                    sections.len(),
                    " chunk sections (biomes) with Axiom",
                );
            }
            let resolved_palette: Vec<Option<pumpkin_plugin_api::host::biomes::Biome>> = palette
                .iter()
                .map(|key| biome_id_from_identifier(key).and_then(biome_from_id))
                .collect();

            let mut touched_chunks: Vec<i64> = Vec::new();
            let mut last_loaded_col: Option<(i32, i32)> = None;

            for sec in sections {
                let base_x = sec.section_pos.x << 4;
                let base_y = sec.section_pos.y << 4;
                let base_z = sec.section_pos.z << 4;
                if base_y + 15 < min_y || base_y >= max_y {
                    continue;
                }
                let col = (sec.section_pos.x, sec.section_pos.z);
                if last_loaded_col != Some(col) {
                    if get_or_load_chunk(
                        &world,
                        col.0,
                        col.1,
                        player_cx,
                        player_cz,
                        max_load_dist,
                    )
                    .await
                    .is_none()
                    {
                        continue;
                    }
                    last_loaded_col = Some(col);
                }

                // Pumpkin stores biomes at 4x4x4 resolution; collapse to 64 cells per section
                // and write through `World::set_biome` (which never traps on concurrent unload).
                let mut cells = [0u8; 64];
                for z in 0..16usize {
                    for y in 0..16usize {
                        let abs_y = base_y + y as i32;
                        if abs_y < min_y || abs_y >= max_y {
                            continue;
                        }
                        for x in 0..16usize {
                            let val = sec.values[x + y * 16 + z * 256];
                            if val != 0 && val != default_value {
                                cells[((y >> 2) << 4) | ((z >> 2) << 2) | (x >> 2)] = val;
                            }
                        }
                    }
                }

                let mut modified = false;
                for cy in 0..4i32 {
                    let abs_y = base_y + cy * 4;
                    if abs_y < min_y || abs_y >= max_y {
                        continue;
                    }
                    for cz in 0..4i32 {
                        for cx in 0..4i32 {
                            let val =
                                cells[((cy as usize) << 4) | ((cz as usize) << 2) | (cx as usize)];
                            if val == 0 {
                                continue;
                            }
                            if let Some(Some(biome)) = resolved_palette.get(usize::from(val - 1)) {
                                world.set_biome(
                                    WitBlockPos {
                                        x: base_x + cx * 4,
                                        y: abs_y,
                                        z: base_z + cz * 4,
                                    },
                                    *biome,
                                );
                                modified = true;
                            }
                        }
                    }
                }
                if modified {
                    touched_chunks.push(pack_chunk_xz(sec.section_pos.x, sec.section_pos.z));
                }
            }

            if !touched_chunks.is_empty() {
                crate::sort_slice(&mut touched_chunks);
                touched_chunks.dedup();
                broadcast_chunk_biomes(world, &touched_chunks);
            }
        }
    }

    Ok(())
}

/// Pushes protocol-778/779 `CChunksBiomes` (packet ID 14) to all Java players in `world` for
/// every chunk in `touched_chunks` so clients see biome edits immediately.
///
/// Time complexity: O(c * s * 64) host biome reads plus O(c * s * 4096) palette expansion in
/// touched chunks `c` and vertical sections `s`.
fn broadcast_chunk_biomes(world: World, touched_chunks: &[i64]) {
    let min_y = world.get_min_y();
    let max_y = world.get_max_y();
    let section_count = ((max_y - min_y) >> 4).max(0) as usize;
    let mut entries: Vec<(i32, i32, Vec<PalettedSection>)> =
        Vec::with_capacity(touched_chunks.len());

    'chunks: for &packed in touched_chunks {
        let (cx, cz) = unpack_chunk_xz(packed);
        let Some(chunk) = world.get_chunk(cx, cz) else {
            continue;
        };
        let mut sections = Vec::with_capacity(section_count);
        for sec_idx in 0..section_count {
            let base_y = min_y + (sec_idx as i32) * 16;
            let mut cells = [0u8; 64];
            for cy in 0..4i32 {
                for cz_cell in 0..4i32 {
                    for cx_cell in 0..4i32 {
                        let Some(raw_id) = chunk.get_biome_raw_id(WitBlockPos {
                            x: cx_cell * 4,
                            y: base_y + cy * 4,
                            z: cz_cell * 4,
                        }) else {
                            continue 'chunks;
                        };
                        cells[((cy as usize) << 4)
                            | ((cz_cell as usize) << 2)
                            | (cx_cell as usize)] = raw_id;
                    }
                }
            }
            let first = cells[0];
            if cells.iter().all(|&b| b == first) {
                sections.push(PalettedSection::filled(
                    BLOCK_SECTION_SIZE,
                    u32::from(first),
                ));
            } else {
                let mut ids = Vec::with_capacity(BLOCK_SECTION_SIZE);
                for y in 0..16usize {
                    for z in 0..16usize {
                        for x in 0..16usize {
                            let id = cells[((y >> 2) << 4) | ((z >> 2) << 2) | (x >> 2)];
                            ids.push(u32::from(id));
                        }
                    }
                }
                sections.push(PalettedSection::Dense(ids));
            }
        }
        entries.push((cx, cz, sections));
    }

    if entries.is_empty() {
        return;
    }

    let payload = encode_raw_chunks_biomes(&entries, BIOME_COUNT);
    for p in get_world_players(world) {
        if let Some(java) = p.as_java() {
            java.send_raw_packet(PACKET_ID_CHUNKS_BIOMES, &payload);
        }
    }
}

async fn handle_request_chunk_data(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let (collection_limit, max_block_state_id, max_nbt_bytes, max_load_dist) = {
        let st = lock_state(state);
        (
            st.config.collection_read_limit(),
            st.max_block_state_id,
            st.config.nbt_accounter_limit(),
            st.config.raw.max_chunk_load_distance,
        )
    };
    let pkt = C2sRequestChunkData::read(reader, collection_limit)?;

    let can_req_chunk = player_has_axiom_perm(player, AxiomPermission::ChunkRequest).await;
    let can_req_be = player_has_axiom_perm(player, AxiomPermission::ChunkRequestBlockEntity).await;
    let world = if can_req_chunk || can_req_be {
        resolve_allowed_world(state, server, player, &pkt.dimension)
    } else {
        None
    };
    let Some(world) = world else {
        send_payload(
            player,
            s2c::RESPONSE_CHUNK_DATA,
            encode_s2c_empty_chunk_response(pkt.request_id),
        )
        .await;
        return Ok(());
    };

    let min_y = world.get_min_y();
    let max_y = world.get_max_y();
    let (px, _, pz) = player.get_position();
    let player_cx = (px.floor() as i32) >> 4;
    let player_cz = (pz.floor() as i32) >> 4;

    let mut out_bes: Vec<(BlockPos, CompressedBlockEntity)> = Vec::new();
    let mut explicit_be_keys: Vec<i64> = Vec::new();

    if can_req_be && !pkt.block_entities.is_empty() {
        explicit_be_keys.reserve(pkt.block_entities.len());
        for pos in &pkt.block_entities {
            if pos.y >= min_y && pos.y < max_y {
                explicit_be_keys.push(pos.as_long());
            }
        }
        crate::sort_slice(&mut explicit_be_keys);
        explicit_be_keys.dedup();
        for &packed in &explicit_be_keys {
            let pos = BlockPos::from_long(packed);
            if let Some(be) = read_compressed_be(&world, pos, max_nbt_bytes) {
                out_bes.push((pos, be));
            }
        }
    }

    let mut out_sections: Vec<(BlockPos, Option<PalettedSection>)> = Vec::new();
    let mut be_state_cache = StateBoolCache::new();
    let mut seen_section_keys: Vec<i64> = Vec::new();
    let mut last_loaded_col: Option<(i32, i32)> = None;
    if can_req_chunk {
        for sec_pos in &pkt.sections {
            let base_x = sec_pos.x << 4;
            let base_y = sec_pos.y << 4;
            let base_z = sec_pos.z << 4;
            if base_y + 15 < min_y || base_y >= max_y {
                out_sections.push((*sec_pos, None));
                continue;
            }
            let col = (sec_pos.x, sec_pos.z);
            if last_loaded_col != Some(col) {
                if get_or_load_chunk(
                    &world,
                    col.0,
                    col.1,
                    player_cx,
                    player_cz,
                    max_load_dist,
                )
                .await
                .is_none()
                {
                    out_sections.push((*sec_pos, None));
                    continue;
                }
                last_loaded_col = Some(col);
            }

            let sec_key = sec_pos.as_long();
            let scan_be_in_section = pkt.send_block_entities_in_chunks
                && can_req_be
                && match seen_section_keys.binary_search(&sec_key) {
                    Ok(_) => false,
                    Err(i) => {
                        seen_section_keys.insert(i, sec_key);
                        true
                    }
                };

            // Defer allocating the 4096-entry Vec until a non-air block is encountered.
            let mut entries: Option<Vec<u32>> = None;
            let mut first_non_air = 0u32;
            let mut all_same = true;
            let mut idx = 0usize;
            for y in 0..16i32 {
                let abs_y = base_y + y;
                for z in 0..16i32 {
                    for x in 0..16i32 {
                        let abs_pos = BlockPos::new(base_x + x, abs_y, base_z + z);
                        // Read through `World` rather than `ChunkHandle` so concurrent unload cannot trap.
                        let id = world.get_block_state_id(wit_pos(abs_pos));
                        if id != 0 {
                            let id_u32 = u32::from(id);
                            if entries.is_none() {
                                let mut v = vec![0u32; BLOCK_SECTION_SIZE];
                                v[idx] = id_u32;
                                entries = Some(v);
                                first_non_air = id_u32;
                                all_same = idx == 0;
                            } else if let Some(ref mut v) = entries {
                                v[idx] = id_u32;
                                if id_u32 != first_non_air {
                                    all_same = false;
                                }
                            }
                            if scan_be_in_section {
                                let is_be = be_state_cache.get_or_insert_with(id, || {
                                    block_state_to_info(id).is_some_and(|info| {
                                        block_entity_id_for_block(&info.name).is_some()
                                    })
                                });
                                if is_be
                                    && explicit_be_keys.binary_search(&abs_pos.as_long()).is_err()
                                    && let Some(be) =
                                        read_compressed_be(&world, abs_pos, max_nbt_bytes)
                                {
                                    out_bes.push((abs_pos, be));
                                }
                            }
                        } else if entries.is_some() {
                            all_same = false;
                        }
                        idx += 1;
                    }
                }
            }

            match entries {
                Some(_) if all_same => {
                    out_sections.push((
                        *sec_pos,
                        Some(PalettedSection::filled(BLOCK_SECTION_SIZE, first_non_air)),
                    ));
                }
                Some(v) => out_sections.push((*sec_pos, Some(PalettedSection::Dense(v)))),
                None => out_sections.push((*sec_pos, None)),
            }
        }
    }

    let packets = encode_s2c_chunk_responses(
        pkt.request_id,
        &out_bes,
        &out_sections,
        max_block_state_id,
        MAX_S2C_CHUNK_RESPONSE_BYTES,
    );
    for raw in packets {
        send_payload(player, s2c::RESPONSE_CHUNK_DATA, raw).await;
    }
    Ok(())
}

fn read_compressed_be(
    world: &World,
    pos: BlockPos,
    max_nbt_bytes: usize,
) -> Option<CompressedBlockEntity> {
    let raw_nbt = world.get_block_entity_nbt(wit_pos(pos))?;
    let mut r = BufReader::new(&raw_nbt);
    let mut compound = read_unnamed_compound(&mut r, max_nbt_bytes).ok()??;
    compound.retain(|k, _| !matches!(k, "x" | "y" | "z" | "id"));
    Some(CompressedBlockEntity::compress(&compound))
}

async fn handle_tick_blocks(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let collection_limit = lock_state(state).config.collection_read_limit();
    let pkt = C2sTickBlocks::read(reader, collection_limit)?;
    if !player_has_axiom_perm(player, AxiomPermission::BuildDangerousTick).await {
        return Ok(());
    }
    let Some(world) = resolve_allowed_world(state, server, player, &pkt.dimension) else {
        return Ok(());
    };

    // Pumpkin WIT does not expose direct fluid/scheduled tick methods; re-setting with
    // NOTIFY_NEIGHBORS | FORCE_STATE triggers Pumpkin's neighbour shape & update callbacks.
    let flags =
        BlockFlags::NOTIFY_NEIGHBORS | BlockFlags::NOTIFY_LISTENERS | BlockFlags::FORCE_STATE;
    let min_y = world.get_min_y();
    let max_y = world.get_max_y();

    match pkt.selection {
        TickBlocksSelection::PositionSet(chunks) => {
            const MAX_TICK_BLOCKS: usize = 262_144;
            let mut ticked = 0usize;
            'sections: for (sec_pos, masks) in chunks {
                if world.get_chunk(sec_pos.x, sec_pos.z).is_none() {
                    continue;
                }
                let cx = sec_pos.x << 4;
                let cy = sec_pos.y << 4;
                let cz = sec_pos.z << 4;
                let mut idx = 0usize;
                for z in 0..16i32 {
                    for y in 0..16i32 {
                        let mask = masks[idx];
                        idx += 1;
                        if mask == 0 {
                            continue;
                        }
                        let abs_y = cy + y;
                        if abs_y < min_y || abs_y >= max_y {
                            continue;
                        }
                        for x in 0..16i32 {
                            if (mask & (1u16 << x)) != 0 {
                                if ticked >= MAX_TICK_BLOCKS {
                                    break 'sections;
                                }
                                ticked += 1;
                                let pos = WitBlockPos {
                                    x: cx + x,
                                    y: abs_y,
                                    z: cz + z,
                                };
                                let id = world.get_block_state_id(pos);
                                world.set_block_state(pos, id, flags).await;
                            }
                        }
                    }
                }
            }
        }
        TickBlocksSelection::Aabb { min, max } => {
            let x0 = min.x.min(max.x);
            let x1 = min.x.max(max.x);
            let y0 = min.y.min(max.y).max(min_y);
            let y1 = min.y.max(max.y).min(max_y.saturating_sub(1));
            let z0 = min.z.min(max.z);
            let z1 = min.z.max(max.z);
            if x0 > x1 || y0 > y1 || z0 > z1 {
                return Ok(());
            }
            let volume = (i64::from(x1) - i64::from(x0) + 1)
                .saturating_mul(i64::from(y1) - i64::from(y0) + 1)
                .saturating_mul(i64::from(z1) - i64::from(z0) + 1);
            if volume > 262_144 {
                return Ok(());
            }
            for y in y0..=y1 {
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        let pos = WitBlockPos { x, y, z };
                        let id = world.get_block_state_id(pos);
                        world.set_block_state(pos, id, flags).await;
                    }
                }
            }
        }
    }

    Ok(())
}

async fn handle_request_entity_data(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let collection_limit = lock_state(state).config.collection_read_limit();
    let pkt = C2sRequestEntityData::read(reader, collection_limit)?;

    let mut results = Vec::new();
    if player_has_axiom_perm(player, AxiomPermission::EntityRequestData).await {
        let world = player.get_world();
        if is_world_allowed(state, &world) {
            for uuid in pkt.uuids {
                let Some(entity) = world.get_entity_by_uuid(uuid_to_wit(uuid)) else {
                    continue;
                };
                let et = entity.get_type();
                if is_entity_editable(state, et) {
                    results.push((uuid, synthesize_entity_nbt(&entity, et)));
                }
            }
        }
    }

    for raw in encode_s2c_entity_responses(pkt.request_id, &results, MAX_S2C_ENTITY_RESPONSE_BYTES)
    {
        send_payload(player, s2c::RESPONSE_ENTITY_DATA, raw).await;
    }
    Ok(())
}

async fn handle_spawn_entity(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let (collection_limit, max_nbt_bytes, disable_sanitization) = {
        let st = lock_state(state);
        (
            st.config.collection_read_limit(),
            st.config.nbt_accounter_limit(),
            st.config.raw.disable_entity_sanitization,
        )
    };
    let pkt = C2sSpawnEntity::read(reader, collection_limit, max_nbt_bytes)?;
    if !player_has_axiom_perm(player, AxiomPermission::EntitySpawn).await {
        return Ok(());
    }

    let world = player.get_world();
    if !is_world_allowed(state, &world) {
        return Ok(());
    }

    for entry in pkt.entries {
        if !is_pose_finite(entry.x, entry.y, entry.z, entry.yaw, entry.pitch) {
            continue;
        }
        let mut tag = entry.tag.unwrap_or_default();
        if !disable_sanitization {
            sanitize_entity_nbt(&mut tag);
        }

        let copy_source = entry
            .copy_from
            .and_then(|u| world.get_entity_by_uuid(uuid_to_wit(u)))
            .and_then(|e| {
                let et = e.get_type();
                is_entity_editable(state, et).then_some((e, et))
            });
        let entity_type = tag
            .get_str("id")
            .and_then(parse_entity_type)
            .or_else(|| copy_source.as_ref().map(|&(_, et)| et));

        let Some(entity_type) = entity_type else {
            continue;
        };
        if !is_entity_editable(state, entity_type) {
            continue;
        }

        if let Some(spawned) = world
            .spawn_entity_with_uuid(
                entity_type,
                (entry.x, entry.y, entry.z),
                uuid_to_wit(entry.new_uuid),
                entry.yaw,
                entry.pitch,
            )
            .await
        {
            if let Some((source, source_type)) = copy_source {
                let mut merged = synthesize_entity_nbt(&source, source_type);
                crate::protocol::nbt::merge_axiom_nbt(&mut merged, &tag);
                apply_nbt_to_entity(&spawned, entity_type, &merged);
            } else {
                apply_nbt_to_entity(&spawned, entity_type, &tag);
            }
        }
    }
    Ok(())
}

async fn handle_manipulate_entity(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let (collection_limit, max_nbt_bytes, disable_sanitization) = {
        let st = lock_state(state);
        (
            st.config.collection_read_limit(),
            st.config.nbt_accounter_limit(),
            st.config.raw.disable_entity_sanitization,
        )
    };
    let pkt = C2sManipulateEntity::read(reader, collection_limit, max_nbt_bytes)?;
    if !player_has_axiom_perm(player, AxiomPermission::EntityManipulate).await {
        return Ok(());
    }

    let world = player.get_world();
    if !is_world_allowed(state, &world) {
        return Ok(());
    }

    for entry in pkt.entries {
        let Some(entity) = world.get_entity_by_uuid(uuid_to_wit(entry.uuid)) else {
            continue;
        };
        let entity_type = entity.get_type();
        if !is_entity_editable(state, entity_type) {
            continue;
        }

        if let Some(upd) = entry.position_update {
            if !is_pose_finite(upd.x, upd.y, upd.z, upd.yaw, upd.pitch) {
                continue;
            }
            let flags = upd.relative_flags;
            let (cur_x, cur_y, cur_z) = if (flags & 0x07) != 0 {
                entity.get_position()
            } else {
                (0.0, 0.0, 0.0)
            };
            let new_x = if (flags & 0x01) != 0 {
                cur_x + upd.x
            } else {
                upd.x
            };
            let new_y = if (flags & 0x02) != 0 {
                cur_y + upd.y
            } else {
                upd.y
            };
            let new_z = if (flags & 0x04) != 0 {
                cur_z + upd.z
            } else {
                upd.z
            };
            let new_yaw = if (flags & 0x08) != 0 {
                entity.get_yaw() + upd.yaw
            } else {
                upd.yaw
            };
            let new_pitch = if (flags & 0x10) != 0 {
                entity.get_pitch() + upd.pitch
            } else {
                upd.pitch
            };
            if is_pose_finite(new_x, new_y, new_z, new_yaw, new_pitch) {
                // Always pass `entity.get_world()` so a player dimension change mid-loop cannot trap.
                let ent_world = entity.get_world();
                entity
                    .teleport_with_rotation((new_x, new_y, new_z), new_yaw, new_pitch, ent_world)
                    .await;
            }
        }

        if let Some(mut delta) = entry.merge_nbt {
            if !disable_sanitization {
                sanitize_entity_nbt(&mut delta);
            }
            apply_nbt_to_entity(&entity, entity_type, &delta);
        }

        match &entry.passengers {
            PassengerManipulation::None => {}
            PassengerManipulation::RemoveAll => entity.eject_passengers().await,
            PassengerManipulation::AddList(ids) | PassengerManipulation::RemoveList(ids) => {
                let is_add = matches!(entry.passengers, PassengerManipulation::AddList(_));
                for &pid in ids {
                    if pid == entry.uuid {
                        continue;
                    }
                    if let Some(p) = world.get_entity_by_uuid(uuid_to_wit(pid))
                        && is_entity_editable(state, p.get_type())
                    {
                        if is_add {
                            entity.add_passenger(p).await;
                        } else {
                            entity.remove_passenger(p).await;
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

async fn handle_delete_entity(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let collection_limit = lock_state(state).config.collection_read_limit();
    let pkt = C2sDeleteEntity::read(reader, collection_limit)?;
    if !player_has_axiom_perm(player, AxiomPermission::EntityDelete).await {
        return Ok(());
    }

    let world = player.get_world();
    if !is_world_allowed(state, &world) {
        return Ok(());
    }

    for uuid in pkt.uuids {
        if let Some(entity) = world.get_entity_by_uuid(uuid_to_wit(uuid))
            && is_entity_editable(state, entity.get_type())
        {
            entity.remove();
        }
    }
    Ok(())
}

async fn handle_marker_nbt_request(
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let pkt = C2sMarkerNbtRequest::read(reader)?;
    // Pumpkin 0.3.1+26.4.1-26.70 does not expose MarkerEntity.data NBT; return an empty compound so
    // the client never stalls if a marker request is issued.
    send_payload(
        player,
        s2c::MARKER_NBT_RESPONSE,
        encode_s2c_marker_nbt_response(pkt.uuid, &NbtCompound::new()),
    )
    .await;
    Ok(())
}

async fn handle_annotation_update(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let (enabled, collection_limit, max_pkt_size) = {
        let st = lock_state(state);
        (
            st.config.raw.allow_annotations,
            st.config.collection_read_limit(),
            st.config.raw.maximum_tunnel_packet_size.max(65_536) as usize,
        )
    };
    let actions = decode_annotation_updates(reader, collection_limit, max_pkt_size)?;
    if !enabled || !player_has_axiom_perm(player, AxiomPermission::AnnotationCreate).await {
        return Ok(());
    }
    if actions
        .iter()
        .any(|a| matches!(a, AnnotationUpdateAction::ClearAll))
        && !player_has_axiom_perm(player, AxiomPermission::AnnotationClearAll).await
    {
        return Ok(());
    }

    let world = player.get_world();
    let world_name = world.get_name();
    if !is_world_allowed(state, &world) {
        return Ok(());
    }

    let (active_uuids, save_snapshot) = {
        let mut st = lock_state(state);
        let save_bytes = {
            let store = st.get_or_load_annotations(&world_name);
            store.apply(&actions).then(|| store.save_bytes())
        };
        let snapshot = save_bytes.map(|bytes| (st.data_folder.clone(), bytes));
        let uuids = st
            .sessions
            .iter()
            .filter_map(|(id, s)| s.active.then_some(*id))
            .collect::<Vec<_>>();
        (uuids, snapshot)
    };
    if let Some((data_folder, bytes)) = save_snapshot {
        save_world_annotations_bytes(&data_folder, &world_name, &bytes);
    }

    let recipients: Vec<Player> = get_world_players(world)
        .into_iter()
        .filter(|p| active_uuids.binary_search(&wit_to_uuid(p.get_id())).is_ok())
        .collect();
    if !recipients.is_empty() {
        let mut broadcast = Some(encode_annotation_updates(&actions));
        let last = recipients.len() - 1;
        for (i, p) in recipients.into_iter().enumerate() {
            let payload = if i == last {
                broadcast.take().unwrap_or_default()
            } else {
                broadcast.as_ref().cloned().unwrap_or_default()
            };
            send_payload(&p, s2c::ANNOTATION_UPDATE, payload).await;
        }
    }
    Ok(())
}

async fn handle_upload_blueprint(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let (enabled, max_block_state_id, max_bytes, data_folder) = {
        let st = lock_state(state);
        (
            st.config.raw.blueprint_sharing,
            st.max_block_state_id,
            st.config
                .raw
                .maximum_tunnel_packet_size
                .max(2 * 1024 * 1024) as usize,
            st.data_folder.clone(),
        )
    };

    let path_str = reader.read_string(32_767)?;
    let bp = RawBlueprint::read_wire(reader, max_block_state_id, max_bytes)?;

    if !enabled || !player_has_axiom_perm(player, AxiomPermission::BlueprintUpload).await {
        return Ok(());
    }
    let Some(rel_path) = sanitize_blueprint_relative_path(&path_str, true) else {
        return Err(HandlerError::Owned(crate::concat_strs(&[
            "invalid blueprint upload path: ",
            &path_str,
        ])));
    };

    let max_nbt = lock_state(state).config.nbt_accounter_limit();
    let mut desc_cache: Vec<(u32, BlockStateDesc)> = Vec::new();
    let encoded = encode_bp_file(
        &bp,
        |state_id| {
            if let Ok(i) = desc_cache.binary_search_by_key(&state_id, |&(k, _)| k) {
                let d = &desc_cache[i].1;
                return BlockStateDesc {
                    name: d.name.clone(),
                    properties: d.properties.clone(),
                };
            }
            let desc = if (state_id as usize) >= max_block_state_id {
                BlockStateDesc {
                    name: "minecraft:void_air".into(),
                    properties: Vec::new(),
                }
            } else {
                match u16::try_from(state_id).ok().and_then(block_state_to_info) {
                    Some(info) => BlockStateDesc {
                        name: info.name,
                        properties: info.properties,
                    },
                    None => BlockStateDesc {
                        name: "minecraft:void_air".into(),
                        properties: Vec::new(),
                    },
                }
            };
            let ret = BlockStateDesc {
                name: desc.name.clone(),
                properties: desc.properties.clone(),
            };
            if let Err(ins) = desc_cache.binary_search_by_key(&state_id, |&(k, _)| k) {
                desc_cache.insert(ins, (state_id, desc));
            }
            ret
        },
        max_nbt,
    )?;

    let target_file = data_folder.join("blueprints").join(&rel_path);
    if let Some(parent) = target_file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    write_file_bytes(&target_file, &encoded).map_err(|e| {
        HandlerError::Owned(crate::concat_strs(&[
            "failed to write blueprint: ",
            crate::io_error_str(&e),
        ]))
    })?;

    // Scan once and broadcast the refreshed manifest to all active Axiom players with permission
    let active_uuids = active_session_uuids(state);
    let manifest_packets = build_blueprint_manifest_packets(&data_folder, max_nbt);
    for p in server.get_all_players() {
        if active_uuids.binary_search(&wit_to_uuid(p.get_id())).is_ok()
            && player_has_axiom_perm(&p, AxiomPermission::BlueprintManifest).await
        {
            for pkt in &manifest_packets {
                send_payload(&p, s2c::BLUEPRINT_MANIFEST, pkt.clone()).await;
            }
        }
    }
    Ok(())
}

async fn handle_request_blueprint(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), HandlerError> {
    let path_str = reader.read_string(32_767)?;
    let (enabled, data_folder, void_air_id, structure_void_id, max_block_state_id, max_nbt) = {
        let st = lock_state(state);
        (
            st.config.raw.blueprint_sharing,
            st.data_folder.clone(),
            st.void_air_state_id,
            st.structure_void_state_id,
            st.max_block_state_id,
            st.config.nbt_accounter_limit(),
        )
    };
    if !enabled || !player_has_axiom_perm(player, AxiomPermission::BlueprintRequest).await {
        return Ok(());
    }

    let Some(rel_path) = sanitize_blueprint_relative_path(&path_str, false) else {
        return Ok(());
    };
    let file_path = data_folder.join("blueprints").join(&rel_path);
    let Ok(meta) = fs::metadata(&file_path) else {
        return Ok(());
    };
    if meta.len() > MAX_BLUEPRINT_FILE_BYTES {
        return Ok(());
    }
    let Ok(bytes) = read_file_bytes(&file_path) else {
        return Ok(());
    };

    let mut resolve_cache: Vec<(BlockStateDesc, Option<u32>)> = Vec::new();
    let bp = decode_bp_file(
        &bytes,
        |name, props| {
            if let Some((_, cached)) = resolve_cache
                .iter()
                .find(|(d, _)| d.name == name && d.properties.as_slice() == props)
            {
                return *cached;
            }
            let resolved = resolve_block_state_any(name, props).map(u32::from);
            if resolve_cache.len() < 256 {
                resolve_cache.push((
                    BlockStateDesc {
                        name: name.to_owned(),
                        properties: props.to_vec(),
                    },
                    resolved,
                ));
            }
            resolved
        },
        void_air_id,
        structure_void_id,
        max_nbt,
    )?;

    let payload = encode_s2c_response_blueprint(&path_str, &bp, max_block_state_id);
    send_payload(player, s2c::RESPONSE_BLUEPRINT, payload).await;
    Ok(())
}

async fn get_or_load_chunk(
    world: &World,
    cx: i32,
    cz: i32,
    player_cx: i32,
    player_cz: i32,
    max_load_dist: i32,
) -> Option<pumpkin_plugin_api::host::world::Chunk> {
    if let Some(chunk) = world.get_chunk(cx, cz) {
        return Some(chunk);
    }
    if max_load_dist <= 0 {
        return None;
    }
    let dx = (i64::from(cx) - i64::from(player_cx)).abs();
    let dz = (i64::from(cz) - i64::from(player_cz)).abs();
    if dx.max(dz) > i64::from(max_load_dist) {
        return None;
    }
    world.load_chunk(cx, cz, false).await
}
