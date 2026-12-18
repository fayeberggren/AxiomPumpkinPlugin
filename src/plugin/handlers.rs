use std::collections::HashSet;
use std::fs;
use std::sync::{Arc, Mutex};

use pumpkin_plugin_api::{
    EntityType, GameRule, GameRuleValue, Player, Server, TextComponent, World,
    common::{BlockPos as WitBlockPos, GameMode, NamedColor},
    host::world::{BlockFlags, block_state_to_info, resolve_block_state},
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
use crate::plugin::biomes::{biome_from_id, biome_to_id};
use crate::plugin::entities::{
    apply_nbt_to_entity, entity_type_to_id, parse_entity_type, synthesize_entity_nbt,
};
use crate::plugin::state::{
    PlayerSession, PluginState, compute_player_restrictions, find_world_by_dimension,
    player_has_axiom_perm, send_blueprint_manifest, send_payload, send_restrictions,
    send_server_heightmaps, send_world_properties, uuid_to_wit, wit_to_uuid,
};
use crate::protocol::{
    API_VERSION, BlockPos, BufReader, BufWriter, MAX_S2C_CHUNK_RESPONSE_BYTES,
    MAX_S2C_ENTITY_RESPONSE_BYTES, PACKET_ID_BLOCK_CHANGED_ACK, PACKET_ID_CHUNKS_BIOMES, c2s,
    is_supported_protocol_version,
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
    if channel == c2s::TUNNEL {
        handle_tunnel(state, server, player, data).await;
        return;
    }
    dispatch_channel(state, server, player, channel, data, false).await;
}

async fn handle_tunnel(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    fragment: &[u8],
) {
    let player_uuid = wit_to_uuid(player.get_id());
    let (active, max_size, result) = {
        let mut st = state.lock().unwrap();
        let max_size = st.config.raw.maximum_tunnel_packet_size.max(1024) as usize;
        let rate_limit = st.config.effective_rate_limit();
        let session = st
            .sessions
            .entry(player_uuid)
            .or_insert_with(|| PlayerSession::new(rate_limit));
        if !session.active {
            (false, max_size, Ok(None))
        } else {
            let res = session.tunnel.push_fragment(fragment, max_size);
            (true, max_size, res)
        }
    };
    let _ = max_size;

    if !active {
        return;
    }

    match result {
        Ok(Some(inner)) => {
            if inner.channel == c2s::TUNNEL || inner.channel == c2s::HELLO {
                kick_java(player, "Invalid nested Axiom tunnel packet").await;
                return;
            }
            dispatch_channel(state, server, player, &inner.channel, &inner.payload, true).await;
        }
        Ok(None) => {}
        Err(err) => {
            tracing::warn!("Axiom tunnel error from {}: {err}", player.get_name());
            kick_java(player, &format!("Invalid Axiom tunnel packet: {err}")).await;
        }
    }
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
    let is_active = {
        let st = state.lock().unwrap();
        st.sessions.get(&player_uuid).is_some_and(|s| s.active)
    };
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
        c2s::SET_BLOCK => {
            // `SET_BLOCK` is capped at 1.024 entries (~12 KiB) and never needs `axiom:tunnel`;
            // rejecting tunnelled `SET_BLOCK` prevents bypassing outer `PlayerCustomPayloadEvent`
            // plugin guards (e.g. GenSlop).
            if from_tunnel {
                Err("axiom:set_block is not permitted inside axiom:tunnel".to_owned())
            } else {
                handle_set_block(state, player, &mut reader).await
            }
        }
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
        tracing::warn!(
            "Error handling Axiom packet {channel} from {}: {err}",
            player.get_name()
        );
        if from_tunnel {
            kick_java(
                player,
                &format!("Malformed Axiom packet ({channel}): {err}"),
            )
            .await;
        }
        return;
    }

    if from_tunnel && let Err(err) = reader.ensure_fully_read() {
        tracing::warn!(
            "Axiom tunneled packet {channel} from {} had unread bytes: {err}",
            player.get_name()
        );
        kick_java(player, &format!("Unread bytes in Axiom packet ({channel})")).await;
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
        let mut st = state.lock().unwrap();
        let expected = st
            .sessions
            .get_mut(&player_uuid)
            .and_then(|s| s.pending_handshake_id.take());
        (
            expected,
            st.config.raw.unsupported_axiom_version,
            st.config.raw.incompatible_data_version,
        )
    };

    if hello.api_version != API_VERSION {
        {
            let mut st = state.lock().unwrap();
            if let Some(session) = st.sessions.get_mut(&player_uuid) {
                session.handshake_rejected = true;
            }
        }
        let msg = format!(
            "Unsupported Axiom API version: client sent {}, server requires {API_VERSION}",
            hello.api_version
        );
        send_payload(player, s2c::GOODBYE, encode_s2c_goodbye(&msg)).await;
        match unsupported_action {
            MismatchAction::Kick => kick_java(player, &msg).await,
            MismatchAction::Warn => {
                player.send_system_message(
                    TextComponent::text(&msg).color_named(NamedColor::Red),
                    false,
                );
            }
            MismatchAction::Ignore => {}
        }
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
        {
            let mut st = state.lock().unwrap();
            if let Some(session) = st.sessions.get_mut(&player_uuid) {
                session.handshake_rejected = true;
            }
        }
        let msg = format!(
            "Incompatible Minecraft protocol version: client {}, server supports 778-779 (MC 26.4-26.4.1)",
            hello.protocol_version
        );
        send_payload(player, s2c::GOODBYE, encode_s2c_goodbye(&msg)).await;
        match incompatible_action {
            MismatchAction::Kick => kick_java(player, &msg).await,
            MismatchAction::Warn => {
                player.send_system_message(
                    TextComponent::text(&msg).color_named(NamedColor::Red),
                    false,
                );
            }
            MismatchAction::Ignore => {}
        }
        return;
    }

    // Activate Axiom for this player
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
    ) = {
        let mut st = state.lock().unwrap();
        let rate_limit = st.config.effective_rate_limit();
        let split = st.config.raw.tunnel_split_size;
        let max_pkt = st.config.raw.maximum_tunnel_packet_size;
        let channels = st.supported_serverbound_channels();
        let enable_payload = encode_s2c_enable(split, max_pkt, &channels);
        let session = st
            .sessions
            .entry(player_uuid)
            .or_insert_with(|| PlayerSession::new(rate_limit));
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

    tracing::info!("Axiom enabled for player {}", player.get_name());
    send_payload(player, s2c::ENABLE, enable_payload).await;
    send_payload(
        player,
        s2c::UPDATE_AVAILABLE_DISPATCH_SENDS,
        encode_s2c_update_dispatch_sends(rate_limit, rate_limit),
    )
    .await;

    let restrictions = compute_player_restrictions(player, infinite_reach);
    send_restrictions(player, &restrictions).await;
    {
        let mut st = state.lock().unwrap();
        if let Some(session) = st.sessions.get_mut(&player_uuid) {
            session.last_restrictions = Some(restrictions);
        }
    }

    let world = player.get_world();
    send_world_properties(player, &world, world_props_enabled).await;

    if annotations_enabled {
        let sync_bytes = {
            let mut st = state.lock().unwrap();
            st.get_or_load_annotations(&world.get_name())
                .encode_full_sync()
        };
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

async fn handle_set_gamemode(player: &Player, reader: &mut BufReader<'_>) -> Result<(), String> {
    let pkt = C2sSetGamemode::read(reader).map_err(|e| e.to_string())?;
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
        other => return Err(format!("invalid gamemode id: {other}")),
    };
    if !player_has_axiom_perm(player, perm).await {
        return Ok(());
    }
    player.set_gamemode(mode).await;
    Ok(())
}

async fn handle_set_fly_speed(player: &Player, reader: &mut BufReader<'_>) -> Result<(), String> {
    let pkt = C2sSetFlySpeed::read(reader).map_err(|e| e.to_string())?;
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
) -> Result<(), String> {
    let pkt = C2sTeleport::read(reader).map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::PlayerTeleport).await {
        return Ok(());
    }
    if !(pkt.x.is_finite()
        && pkt.y.is_finite()
        && pkt.z.is_finite()
        && pkt.yaw.is_finite()
        && pkt.pitch.is_finite())
    {
        return Ok(());
    }
    let worlds = server.get_all_worlds();
    let Some(target_world) = find_world_by_dimension(player, worlds, &pkt.dimension) else {
        return Ok(());
    };
    let allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&target_world.get_name())
    };
    if !allowed {
        return Ok(());
    }

    let cur_world = player.get_world();
    if cur_world.get_name() == target_world.get_name() {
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
) -> Result<(), String> {
    let pkt = C2sSetWorldTime::read(reader).map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::WorldTime).await {
        return Ok(());
    }
    let worlds = server.get_all_worlds();
    let Some(world) = find_world_by_dimension(player, worlds, &pkt.dimension) else {
        return Ok(());
    };
    let allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world.get_name())
    };
    if !allowed {
        return Ok(());
    }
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
) -> Result<(), String> {
    let pkt = C2sSetNoPhysicalTrigger::read(reader).map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::PlayerSetNoPhysicalTrigger).await {
        return Ok(());
    }
    let player_uuid = wit_to_uuid(player.get_id());
    let mut st = state.lock().unwrap();
    if let Some(session) = st.sessions.get_mut(&player_uuid) {
        session.no_physical_trigger = pkt.enabled;
    }
    Ok(())
}

async fn handle_set_world_property(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), String> {
    let pkt = C2sSetWorldProperty::read(reader).map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::WorldProperty).await {
        return Ok(());
    }

    let world = player.get_world();
    let allowed = {
        let st = state.lock().unwrap();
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
) -> Result<(), String> {
    let collection_limit = {
        let st = state.lock().unwrap();
        st.config.collection_read_limit()
    };
    let pkt = C2sSetBlock::read(reader, collection_limit).map_err(|e| e.to_string())?;

    if !player_has_axiom_perm(player, AxiomPermission::BuildPlace).await {
        return Ok(());
    }

    let world = player.get_world();
    let (world_allowed, log_large, max_block_state_id) = {
        let st = state.lock().unwrap();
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
        tracing::info!(
            "Player {} modified {} individual blocks with Axiom",
            player.get_name(),
            pkt.blocks.len()
        );
    }

    let min_y = world.get_min_y();
    let max_y = world.get_max_y();
    let prevent_set: HashSet<BlockPos> = pkt.prevent_updates_at.into_iter().collect();

    for (pos, state_id_u32) in pkt.blocks {
        if pos.y < min_y || pos.y >= max_y || (state_id_u32 as usize) >= max_block_state_id {
            continue;
        }
        let Ok(state_id) = u16::try_from(state_id_u32) else {
            continue;
        };
        if is_state_disallowed(state, state_id) {
            continue;
        }

        let wit_pos = WitBlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        };
        let do_neighbors = pkt.update_neighbors && !prevent_set.contains(&pos);
        if do_neighbors {
            let flags = BlockFlags::NOTIFY_NEIGHBORS
                | BlockFlags::NOTIFY_LISTENERS
                | BlockFlags::SKIP_DROPS;
            world.set_block_state(wit_pos, state_id, flags).await;
        } else if let Some(chunk) = world.get_chunk(pos.x >> 4, pos.z >> 4) {
            chunk.set_block_state(
                WitBlockPos {
                    x: pos.x & 15,
                    y: pos.y,
                    z: pos.z & 15,
                },
                state_id,
            );
        } else {
            let flags = BlockFlags::NOTIFY_LISTENERS
                | BlockFlags::FORCE_STATE
                | BlockFlags::SKIP_DROPS
                | BlockFlags::MOVED;
            world.set_block_state(wit_pos, state_id, flags).await;
        }
    }

    Ok(())
}

async fn handle_set_buffer(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), String> {
    let (max_block_state_id, max_nbt_bytes) = {
        let st = state.lock().unwrap();
        (st.max_block_state_id, st.config.nbt_accounter_limit())
    };
    let pkt = C2sSetBuffer::read(reader, max_block_state_id, max_nbt_bytes.max(1024 * 1024))
        .map_err(|e| e.to_string())?;

    if !player_has_axiom_perm(player, AxiomPermission::BuildSection).await {
        return Ok(());
    }

    let worlds = server.get_all_worlds();
    let Some(world) = find_world_by_dimension(player, worlds, &pkt.dimension) else {
        return Ok(());
    };
    let player_uuid = wit_to_uuid(player.get_id());

    let section_count = match &pkt.payload {
        BufferPayload::Blocks(secs) => secs.len(),
        BufferPayload::Biomes { sections, .. } => sections.len(),
    };

    let (world_allowed, rate_ok, void_air_id, relight, max_load_dist, log_large) = {
        let mut st = state.lock().unwrap();
        let world_allowed = st.config.is_world_allowed(&world.get_name());
        let void_air_id = st.void_air_state_id;
        let relight = st.config.raw.relight_buffer_edits;
        let max_load_dist = st.config.raw.max_chunk_load_distance;
        let log_large = st.config.raw.log_large_block_buffer_changes;
        let rate_ok = st
            .sessions
            .get_mut(&player_uuid)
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
                tracing::info!(
                    "Player {} modified {} chunk sections (blocks) with Axiom",
                    player.get_name(),
                    sections.len()
                );
            }
            for sec in sections {
                let base_x = sec.section_pos.x << 4;
                let base_y = sec.section_pos.y << 4;
                let base_z = sec.section_pos.z << 4;
                if base_y + 15 < min_y || base_y >= max_y {
                    continue;
                }

                let chunk = match get_or_load_chunk(
                    &world,
                    sec.section_pos.x,
                    sec.section_pos.z,
                    player_cx,
                    player_cz,
                    max_load_dist,
                )
                .await
                {
                    Some(c) => c,
                    None => continue,
                };

                if !sec.states.is_all(void_air_id) {
                    for y in 0..16usize {
                        let abs_y = base_y + y as i32;
                        if abs_y < min_y || abs_y >= max_y {
                            continue;
                        }
                        for z in 0..16usize {
                            for x in 0..16usize {
                                let idx = block_section_index(x, y, z);
                                let state_id_u32 = sec.states.get(idx);
                                if state_id_u32 == void_air_id
                                    || (state_id_u32 as usize) >= max_block_state_id
                                {
                                    continue;
                                }
                                let Ok(state_id) = u16::try_from(state_id_u32) else {
                                    continue;
                                };
                                if is_state_disallowed(state, state_id) {
                                    continue;
                                }

                                if relight {
                                    let flags = BlockFlags::NOTIFY_LISTENERS
                                        | BlockFlags::FORCE_STATE
                                        | BlockFlags::SKIP_DROPS
                                        | BlockFlags::MOVED;
                                    world
                                        .set_block_state(
                                            WitBlockPos {
                                                x: base_x + x as i32,
                                                y: abs_y,
                                                z: base_z + z as i32,
                                            },
                                            state_id,
                                            flags,
                                        )
                                        .await;
                                } else {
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
                        let Some(info) = block_state_to_info(state_id) else {
                            continue;
                        };
                        let Some(be_id) = block_entity_id_for_block(&info.name) else {
                            continue;
                        };
                        let Ok(mut nbt) = compressed_be.decompress(max_nbt_bytes) else {
                            continue;
                        };
                        nbt.insert("id", NbtTag::String(be_id.to_owned()));
                        nbt.insert("x", NbtTag::Int(abs_x));
                        nbt.insert("y", NbtTag::Int(abs_y));
                        nbt.insert("z", NbtTag::Int(abs_z));

                        let mut w = BufWriter::new();
                        write_unnamed_compound(&mut w, Some(&nbt));
                        let _ = world.set_block_entity_nbt(
                            WitBlockPos {
                                x: abs_x,
                                y: abs_y,
                                z: abs_z,
                            },
                            &w.into_bytes(),
                        );
                    }
                }
            }
        }
        BufferPayload::Biomes {
            palette,
            default_value: _,
            sections,
        } => {
            if log_large && sections.len() > 8 {
                tracing::info!(
                    "Player {} modified {} chunk sections (biomes) with Axiom",
                    player.get_name(),
                    sections.len()
                );
            }
            let resolved_palette: Vec<Option<pumpkin_plugin_api::host::biomes::Biome>> = palette
                .iter()
                .map(|key| biome_id_from_identifier(key).and_then(biome_from_id))
                .collect();

            let mut touched_chunks: HashSet<(i32, i32)> = HashSet::new();

            for sec in sections {
                let base_y = sec.section_pos.y << 4;
                if base_y + 15 < min_y || base_y >= max_y {
                    continue;
                }
                let Some(chunk) = get_or_load_chunk(
                    &world,
                    sec.section_pos.x,
                    sec.section_pos.z,
                    player_cx,
                    player_cz,
                    max_load_dist,
                )
                .await
                else {
                    continue;
                };

                let mut modified = false;
                for z in 0..16usize {
                    for y in 0..16usize {
                        let abs_y = base_y + y as i32;
                        if abs_y < min_y || abs_y >= max_y {
                            continue;
                        }
                        for x in 0..16usize {
                            let val = sec.values[x + y * 16 + z * 256];
                            if val == 0 {
                                continue;
                            }
                            if let Some(Some(biome)) = resolved_palette.get(usize::from(val - 1)) {
                                chunk.set_biome(
                                    WitBlockPos {
                                        x: x as i32,
                                        y: abs_y,
                                        z: z as i32,
                                    },
                                    *biome,
                                );
                                modified = true;
                            }
                        }
                    }
                }
                if modified {
                    touched_chunks.insert((sec.section_pos.x, sec.section_pos.z));
                }
            }

            if !touched_chunks.is_empty() {
                broadcast_chunk_biomes(world, &touched_chunks);
            }
        }
    }

    Ok(())
}

/// Pushes protocol-778 `CChunksBiomes` (packet ID 14) to all Java players in `world` for
/// every chunk in `touched_chunks` so clients see biome edits immediately.
///
/// Time complexity: O(c * s * 4096) in touched chunks `c` and vertical sections `s`.
fn broadcast_chunk_biomes(world: World, touched_chunks: &HashSet<(i32, i32)>) {
    let min_y = world.get_min_y();
    let max_y = world.get_max_y();
    let section_count = ((max_y - min_y) >> 4).max(0) as usize;
    let mut entries: Vec<(i32, i32, Vec<PalettedSection>)> =
        Vec::with_capacity(touched_chunks.len());

    for &(cx, cz) in touched_chunks {
        let Some(chunk) = world.get_chunk(cx, cz) else {
            continue;
        };
        let mut sections = Vec::with_capacity(section_count);
        for sec_idx in 0..section_count {
            let base_y = min_y + (sec_idx as i32) * 16;
            let mut ids = Vec::with_capacity(BLOCK_SECTION_SIZE);
            for y in 0..16i32 {
                for z in 0..16i32 {
                    for x in 0..16i32 {
                        let b = chunk.get_biome(WitBlockPos {
                            x,
                            y: base_y + y,
                            z,
                        });
                        ids.push(u32::from(biome_to_id(b)));
                    }
                }
            }
            sections.push(PalettedSection::from_dense(ids));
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
) -> Result<(), String> {
    let (collection_limit, max_block_state_id, max_nbt_bytes, max_load_dist) = {
        let st = state.lock().unwrap();
        (
            st.config.collection_read_limit(),
            st.max_block_state_id,
            st.config.nbt_accounter_limit(),
            st.config.raw.max_chunk_load_distance,
        )
    };
    let pkt = C2sRequestChunkData::read(reader, collection_limit).map_err(|e| e.to_string())?;

    let can_req_chunk = player_has_axiom_perm(player, AxiomPermission::ChunkRequest).await;
    let can_req_be = player_has_axiom_perm(player, AxiomPermission::ChunkRequestBlockEntity).await;
    if !can_req_chunk && !can_req_be {
        send_payload(
            player,
            s2c::RESPONSE_CHUNK_DATA,
            encode_s2c_empty_chunk_response(pkt.request_id),
        )
        .await;
        return Ok(());
    }

    let worlds = server.get_all_worlds();
    let Some(world) = find_world_by_dimension(player, worlds, &pkt.dimension) else {
        send_payload(
            player,
            s2c::RESPONSE_CHUNK_DATA,
            encode_s2c_empty_chunk_response(pkt.request_id),
        )
        .await;
        return Ok(());
    };
    let world_allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world.get_name())
    };
    if !world_allowed {
        send_payload(
            player,
            s2c::RESPONSE_CHUNK_DATA,
            encode_s2c_empty_chunk_response(pkt.request_id),
        )
        .await;
        return Ok(());
    }

    let min_y = world.get_min_y();
    let max_y = world.get_max_y();
    let (px, _, pz) = player.get_position();
    let player_cx = (px.floor() as i32) >> 4;
    let player_cz = (pz.floor() as i32) >> 4;

    let mut out_bes: Vec<(BlockPos, CompressedBlockEntity)> = Vec::new();
    let mut seen_bes: HashSet<BlockPos> = HashSet::new();

    if can_req_be {
        for pos in &pkt.block_entities {
            if pos.y < min_y || pos.y >= max_y || !seen_bes.insert(*pos) {
                continue;
            }
            if let Some(be) = read_compressed_be(&world, *pos, max_nbt_bytes) {
                out_bes.push((*pos, be));
            }
        }
    }

    let mut out_sections: Vec<(BlockPos, Option<PalettedSection>)> = Vec::new();
    if can_req_chunk {
        for sec_pos in &pkt.sections {
            let base_x = sec_pos.x << 4;
            let base_y = sec_pos.y << 4;
            let base_z = sec_pos.z << 4;
            if base_y + 15 < min_y || base_y >= max_y {
                out_sections.push((*sec_pos, None));
                continue;
            }
            let Some(chunk) = get_or_load_chunk(
                &world,
                sec_pos.x,
                sec_pos.z,
                player_cx,
                player_cz,
                max_load_dist,
            )
            .await
            else {
                out_sections.push((*sec_pos, None));
                continue;
            };

            let mut entries = Vec::with_capacity(BLOCK_SECTION_SIZE);
            let mut any_non_air = false;
            for y in 0..16i32 {
                let abs_y = base_y + y;
                for z in 0..16i32 {
                    for x in 0..16i32 {
                        let id = chunk.get_block_state_id(WitBlockPos { x, y: abs_y, z });
                        if id != 0 {
                            any_non_air = true;
                        }
                        entries.push(u32::from(id));

                        if pkt.send_block_entities_in_chunks && can_req_be {
                            let abs_pos = BlockPos::new(base_x + x, abs_y, base_z + z);
                            if chunk
                                .get_block_entity(WitBlockPos { x, y: abs_y, z })
                                .is_some()
                                && seen_bes.insert(abs_pos)
                                && let Some(be) = read_compressed_be(&world, abs_pos, max_nbt_bytes)
                            {
                                out_bes.push((abs_pos, be));
                            }
                        }
                    }
                }
            }

            if any_non_air {
                out_sections.push((*sec_pos, Some(PalettedSection::from_dense(entries))));
            } else {
                out_sections.push((*sec_pos, None));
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
    let raw_nbt = world.get_block_entity_nbt(WitBlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    })?;
    let mut r = BufReader::new(&raw_nbt);
    let mut compound = read_unnamed_compound(&mut r, max_nbt_bytes).ok()??;
    compound.remove("x");
    compound.remove("y");
    compound.remove("z");
    compound.remove("id");
    Some(CompressedBlockEntity::compress(&compound))
}

async fn handle_tick_blocks(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), String> {
    let collection_limit = {
        let st = state.lock().unwrap();
        st.config.collection_read_limit()
    };
    let pkt = C2sTickBlocks::read(reader, collection_limit).map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::BuildDangerousTick).await {
        return Ok(());
    }
    let worlds = server.get_all_worlds();
    let Some(world) = find_world_by_dimension(player, worlds, &pkt.dimension) else {
        return Ok(());
    };
    let allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world.get_name())
    };
    if !allowed {
        return Ok(());
    }

    // Pumpkin WIT does not expose direct fluid/scheduled tick methods; re-setting with
    // NOTIFY_NEIGHBORS | FORCE_STATE triggers Pumpkin's neighbour shape & update callbacks.
    let flags =
        BlockFlags::NOTIFY_NEIGHBORS | BlockFlags::NOTIFY_LISTENERS | BlockFlags::FORCE_STATE;
    let min_y = world.get_min_y();
    let max_y = world.get_max_y();

    match pkt.selection {
        TickBlocksSelection::PositionSet(chunks) => {
            for (sec_pos, masks) in chunks {
                let cx = sec_pos.x * 16;
                let cy = sec_pos.y * 16;
                let cz = sec_pos.z * 16;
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
            let y1 = min.y.max(max.y).min(max_y - 1);
            let z0 = min.z.min(max.z);
            let z1 = min.z.max(max.z);
            let volume = (i64::from(x1 - x0) + 1)
                .saturating_mul(i64::from(y1 - y0) + 1)
                .saturating_mul(i64::from(z1 - z0) + 1);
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
) -> Result<(), String> {
    let collection_limit = {
        let st = state.lock().unwrap();
        st.config.collection_read_limit()
    };
    let pkt = C2sRequestEntityData::read(reader, collection_limit).map_err(|e| e.to_string())?;

    if !player_has_axiom_perm(player, AxiomPermission::EntityRequestData).await {
        for raw in encode_s2c_entity_responses(pkt.request_id, &[], MAX_S2C_ENTITY_RESPONSE_BYTES) {
            send_payload(player, s2c::RESPONSE_ENTITY_DATA, raw).await;
        }
        return Ok(());
    }

    let world = player.get_world();
    let world_allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world.get_name())
    };
    if !world_allowed {
        for raw in encode_s2c_entity_responses(pkt.request_id, &[], MAX_S2C_ENTITY_RESPONSE_BYTES) {
            send_payload(player, s2c::RESPONSE_ENTITY_DATA, raw).await;
        }
        return Ok(());
    }
    let mut results = Vec::new();
    for uuid in pkt.uuids {
        let Some(entity) = world.get_entity_by_uuid(uuid_to_wit(uuid)) else {
            continue;
        };
        if entity.get_type() == EntityType::Player {
            continue;
        }
        let type_id = entity_type_to_id(entity.get_type());
        let allowed = {
            let st = state.lock().unwrap();
            st.config.is_entity_allowed(&type_id)
        };
        if !allowed {
            continue;
        }
        results.push((uuid, synthesize_entity_nbt(&entity)));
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
) -> Result<(), String> {
    let (collection_limit, max_nbt_bytes, disable_sanitization) = {
        let st = state.lock().unwrap();
        (
            st.config.collection_read_limit(),
            st.config.nbt_accounter_limit(),
            st.config.raw.disable_entity_sanitization,
        )
    };
    let pkt =
        C2sSpawnEntity::read(reader, collection_limit, max_nbt_bytes).map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::EntitySpawn).await {
        return Ok(());
    }

    let world = player.get_world();
    let world_allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world.get_name())
    };
    if !world_allowed {
        return Ok(());
    }

    for entry in pkt.entries {
        if !(entry.x.is_finite()
            && entry.y.is_finite()
            && entry.z.is_finite()
            && entry.yaw.is_finite()
            && entry.pitch.is_finite())
        {
            continue;
        }
        let mut tag = entry.tag.unwrap_or_default();
        if !disable_sanitization {
            sanitize_entity_nbt(&mut tag);
        }

        let entity_type = if let Some(id_str) = tag.get_str("id") {
            parse_entity_type(id_str)
        } else if let Some(copy_uuid) = entry.copy_from {
            world
                .get_entity_by_uuid(uuid_to_wit(copy_uuid))
                .map(|e| e.get_type())
        } else {
            None
        };

        let Some(entity_type) = entity_type else {
            continue;
        };
        if entity_type == EntityType::Player {
            continue;
        }

        let type_id = entity_type_to_id(entity_type);
        let allowed = {
            let st = state.lock().unwrap();
            st.config.is_entity_allowed(&type_id)
        };
        if !allowed {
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
            if let Some(copy_uuid) = entry.copy_from
                && let Some(source) = world.get_entity_by_uuid(uuid_to_wit(copy_uuid))
            {
                let mut merged = synthesize_entity_nbt(&source);
                crate::protocol::nbt::merge_axiom_nbt(&mut merged, &tag);
                apply_nbt_to_entity(&spawned, &merged);
                continue;
            }
            apply_nbt_to_entity(&spawned, &tag);
        }
    }
    Ok(())
}

async fn handle_manipulate_entity(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), String> {
    let (collection_limit, max_nbt_bytes, disable_sanitization) = {
        let st = state.lock().unwrap();
        (
            st.config.collection_read_limit(),
            st.config.nbt_accounter_limit(),
            st.config.raw.disable_entity_sanitization,
        )
    };
    let pkt = C2sManipulateEntity::read(reader, collection_limit, max_nbt_bytes)
        .map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::EntityManipulate).await {
        return Ok(());
    }

    let world = player.get_world();
    let world_allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world.get_name())
    };
    if !world_allowed {
        return Ok(());
    }

    for entry in pkt.entries {
        let Some(entity) = world.get_entity_by_uuid(uuid_to_wit(entry.uuid)) else {
            continue;
        };
        if entity.get_type() == EntityType::Player {
            continue;
        }
        let type_id = entity_type_to_id(entity.get_type());
        let allowed = {
            let st = state.lock().unwrap();
            st.config.is_entity_allowed(&type_id)
        };
        if !allowed {
            continue;
        }

        if let Some(upd) = entry.position_update {
            if !(upd.x.is_finite()
                && upd.y.is_finite()
                && upd.z.is_finite()
                && upd.yaw.is_finite()
                && upd.pitch.is_finite())
            {
                continue;
            }
            let (cur_x, cur_y, cur_z) = entity.get_position();
            let cur_yaw = entity.get_yaw();
            let cur_pitch = entity.get_pitch();
            let flags = upd.relative_flags;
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
                cur_yaw + upd.yaw
            } else {
                upd.yaw
            };
            let new_pitch = if (flags & 0x10) != 0 {
                cur_pitch + upd.pitch
            } else {
                upd.pitch
            };
            if new_x.is_finite()
                && new_y.is_finite()
                && new_z.is_finite()
                && new_yaw.is_finite()
                && new_pitch.is_finite()
            {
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
            apply_nbt_to_entity(&entity, &delta);
        }

        match entry.passengers {
            PassengerManipulation::None => {}
            PassengerManipulation::RemoveAll => {
                entity.eject_passengers().await;
            }
            PassengerManipulation::AddList(ids) => {
                for pid in ids {
                    if pid == entry.uuid {
                        continue;
                    }
                    if let Some(p) = world.get_entity_by_uuid(uuid_to_wit(pid))
                        && p.get_type() != EntityType::Player
                    {
                        let p_type = entity_type_to_id(p.get_type());
                        let p_allowed = {
                            let st = state.lock().unwrap();
                            st.config.is_entity_allowed(&p_type)
                        };
                        if p_allowed {
                            entity.add_passenger(p).await;
                        }
                    }
                }
            }
            PassengerManipulation::RemoveList(ids) => {
                for pid in ids {
                    if pid == entry.uuid {
                        continue;
                    }
                    if let Some(p) = world.get_entity_by_uuid(uuid_to_wit(pid))
                        && p.get_type() != EntityType::Player
                    {
                        let p_type = entity_type_to_id(p.get_type());
                        let p_allowed = {
                            let st = state.lock().unwrap();
                            st.config.is_entity_allowed(&p_type)
                        };
                        if p_allowed {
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
) -> Result<(), String> {
    let collection_limit = {
        let st = state.lock().unwrap();
        st.config.collection_read_limit()
    };
    let pkt = C2sDeleteEntity::read(reader, collection_limit).map_err(|e| e.to_string())?;
    if !player_has_axiom_perm(player, AxiomPermission::EntityDelete).await {
        return Ok(());
    }

    let world = player.get_world();
    let world_allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world.get_name())
    };
    if !world_allowed {
        return Ok(());
    }

    for uuid in pkt.uuids {
        let Some(entity) = world.get_entity_by_uuid(uuid_to_wit(uuid)) else {
            continue;
        };
        if entity.get_type() == EntityType::Player {
            continue;
        }
        let type_id = entity_type_to_id(entity.get_type());
        let allowed = {
            let st = state.lock().unwrap();
            st.config.is_entity_allowed(&type_id)
        };
        if allowed {
            entity.remove();
        }
    }
    Ok(())
}

async fn handle_marker_nbt_request(
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), String> {
    let pkt = C2sMarkerNbtRequest::read(reader).map_err(|e| e.to_string())?;
    // Pumpkin 0.3.0+26.4-26.70 does not expose MarkerEntity.data NBT; return an empty compound so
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
) -> Result<(), String> {
    let (enabled, collection_limit, max_pkt_size) = {
        let st = state.lock().unwrap();
        (
            st.config.raw.allow_annotations,
            st.config.collection_read_limit(),
            st.config.raw.maximum_tunnel_packet_size.max(65_536) as usize,
        )
    };
    let actions = decode_annotation_updates(reader, collection_limit, max_pkt_size)
        .map_err(|e| e.to_string())?;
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
    let allowed = {
        let st = state.lock().unwrap();
        st.config.is_world_allowed(&world_name)
    };
    if !allowed {
        return Ok(());
    }

    let active_uuids: HashSet<crate::protocol::Uuid> = {
        let mut st = state.lock().unwrap();
        let dirty = st.get_or_load_annotations(&world_name).apply(&actions);
        if dirty {
            st.save_world_annotations(&world_name);
        }
        st.sessions
            .iter()
            .filter_map(|(id, s)| s.active.then_some(*id))
            .collect()
    };

    let broadcast = encode_annotation_updates(&actions);
    for p in get_world_players(world) {
        if active_uuids.contains(&wit_to_uuid(p.get_id())) {
            send_payload(&p, s2c::ANNOTATION_UPDATE, broadcast.clone()).await;
        }
    }
    Ok(())
}

async fn handle_upload_blueprint(
    state: &Arc<Mutex<PluginState>>,
    server: &Server,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), String> {
    let (enabled, max_block_state_id, max_bytes, data_folder) = {
        let st = state.lock().unwrap();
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

    let path_str = reader.read_string(32_767).map_err(|e| e.to_string())?;
    let bp = RawBlueprint::read_wire(reader, max_block_state_id, max_bytes)
        .map_err(|e| e.to_string())?;

    if !enabled || !player_has_axiom_perm(player, AxiomPermission::BlueprintUpload).await {
        return Ok(());
    }
    let Some(rel_path) = sanitize_blueprint_relative_path(&path_str, true) else {
        return Err(format!("invalid blueprint upload path: {path_str}"));
    };

    let max_nbt = {
        let st = state.lock().unwrap();
        st.config.nbt_accounter_limit()
    };
    let encoded = encode_bp_file(
        &bp,
        |state_id| {
            if (state_id as usize) >= max_block_state_id {
                return BlockStateDesc {
                    name: "minecraft:void_air".into(),
                    properties: Vec::new(),
                };
            }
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
        },
        max_nbt,
    )
    .map_err(|e| e.to_string())?;

    let target_file = data_folder.join("blueprints").join(&rel_path);
    if let Some(parent) = target_file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&target_file, encoded).map_err(|e| format!("failed to write blueprint: {e}"))?;

    // Refresh manifest for all active Axiom players with manifest permission
    let active_uuids: HashSet<crate::protocol::Uuid> = {
        let st = state.lock().unwrap();
        st.sessions
            .iter()
            .filter_map(|(id, s)| s.active.then_some(*id))
            .collect()
    };
    for p in server.get_all_players() {
        if active_uuids.contains(&wit_to_uuid(p.get_id()))
            && player_has_axiom_perm(&p, AxiomPermission::BlueprintManifest).await
        {
            send_blueprint_manifest(&p, &data_folder, max_nbt).await;
        }
    }
    Ok(())
}

async fn handle_request_blueprint(
    state: &Arc<Mutex<PluginState>>,
    player: &Player,
    reader: &mut BufReader<'_>,
) -> Result<(), String> {
    let path_str = reader.read_string(32_767).map_err(|e| e.to_string())?;
    let (enabled, data_folder, void_air_id, structure_void_id, max_block_state_id, max_nbt) = {
        let st = state.lock().unwrap();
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
    let Ok(bytes) = fs::read(&file_path) else {
        return Ok(());
    };

    let bp = decode_bp_file(
        &bytes,
        |name, props| {
            let bare = name.strip_prefix("minecraft:").unwrap_or(name);
            resolve_block_state(bare, props)
                .or_else(|| resolve_block_state(name, props))
                .map(u32::from)
        },
        void_air_id,
        structure_void_id,
        max_nbt,
    )
    .map_err(|e| e.to_string())?;

    let payload = encode_s2c_response_blueprint(&path_str, &bp, max_block_state_id);
    send_payload(player, s2c::RESPONSE_BLUEPRINT, payload).await;
    Ok(())
}

fn is_state_disallowed(state: &Arc<Mutex<PluginState>>, state_id: u16) -> bool {
    let st = state.lock().unwrap();
    if st.config.raw.disallowed_blocks.is_empty() {
        return false;
    }
    block_state_to_info(state_id).is_some_and(|info| st.config.is_block_disallowed(&info.name))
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
    let dx = (cx - player_cx).abs();
    let dz = (cz - player_cz).abs();
    if dx.max(dz) > max_load_dist {
        return None;
    }
    world.load_chunk(cx, cz, false).await
}
