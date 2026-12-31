pub mod biomes;
pub mod entities;
pub mod handlers;
pub mod state;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use pumpkin_plugin_api::{
    Context, Event, EventPriority, EventType, PluginMetadata, Server, TextComponent,
    command::{Command, CommandError, CommandSender, CommandSuggestions, ConsumedArgs, SuggestionRequest},
    common::NamedColor,
    gametest::{
        AsyncTestCallbackId, BlockPermutation, BlockPredicateCallbackId, EntityPredicateCallbackId,
        Test, TestCallbackId, VoidCallbackId,
    },
    host::{
        ipc::{IpcMessage, PluginId},
        permission::{Permission, PermissionChild, PermissionDefault, PermissionLevel},
        scheduler as host_scheduler, uuid,
        world::{ChunkBuffer, Entity, GenerationPhase},
    },
    logging::{self, LogLevel},
    permissions, wit,
};

use crate::permissions::AxiomPermission;
use crate::plugin::handlers::handle_custom_payload;
use crate::plugin::state::{
    PluginState, compute_player_restrictions, player_has_axiom_perm, send_payload,
    send_restrictions, send_world_properties, uuid_to_wit, wit_to_uuid,
};
use crate::protocol::{
    API_VERSION, PROTOCOL_VERSION,
    packets::{
        encode_s2c_disable, encode_s2c_goodbye, encode_s2c_hello, encode_s2c_update_dispatch_sends,
    },
    s2c,
};

const NO_PERM_GOODBYE: &str = "You don't have permission to use Axiom. Give yourself /op or axiom.default (if using a permission plugin)";

const EVT_CUSTOM_PAYLOAD: u32 = 1;
const EVT_PLAYER_LEAVE: u32 = 2;
const EVT_PLAYER_CHANGED_WORLD: u32 = 3;
const CMD_AXIOMDEBUG: u32 = 1;
const TASK_RATE_LIMIT: u32 = 1;
const TASK_HANDSHAKE: u32 = 2;

static STATE: OnceLock<Arc<Mutex<PluginState>>> = OnceLock::new();
static TASKS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn log_info(msg: &str) {
    logging::log(LogLevel::Info, msg);
}

pub fn log_warn(msg: &str) {
    logging::log(LogLevel::Warn, msg);
}

/// Registers every Axiom permission node in Pumpkin's permission registry under the required
/// `axiom-pumpkin-plugin:` plugin namespace.
///
/// Time complexity: O(P^2) in the number of Axiom permission nodes `P` (96).
fn register_all_permissions(context: &Context) {
    for &perm in AxiomPermission::ALL_VARIANTS {
        let children: Vec<PermissionChild> = AxiomPermission::ALL_VARIANTS
            .iter()
            .filter(|&&child| {
                child != perm && (perm == AxiomPermission::All || child.parent() == Some(perm))
            })
            .map(|&child| PermissionChild {
                node: child.pumpkin_node(),
                value: true,
            })
            .collect();
        let node = perm.pumpkin_node();
        if let Err(err) = context.register_permission(&Permission {
            node: node.clone(),
            description: crate::concat_strs(&["Axiom permission ", perm.node()]),
            default: PermissionDefault::Op(PermissionLevel::Two),
            children,
        }) {
            log_warn(&crate::concat_strs(&[
                "Failed to register permission ",
                &node,
                ": ",
                &err,
            ]));
        }
    }

    if let Err(err) = context.register_permission(&Permission {
        node: "axiom-pumpkin-plugin:axiom.debug".into(),
        description: "Allows running /axiomdebug".into(),
        default: PermissionDefault::Op(PermissionLevel::Two),
        children: Vec::new(),
    }) {
        log_warn(&crate::concat_strs(&[
            "Failed to register permission axiom-pumpkin-plugin:axiom.debug: ",
            &err,
        ]));
    }
}

fn next_handshake_id() -> i64 {
    loop {
        let raw = uuid::generate();
        let candidate = (raw.high ^ raw.low) as i64;
        if candidate != 0 {
            return candidate;
        }
    }
}

/// 1-tick task: refills dispatch send buckets for active players and sends incremental updates.
///
/// Returns immediately with zero WIT host calls when no active Axiom sessions need a refill.
///
/// Time complexity: O(S) in tracked session count `S` plus O(U) WIT lookups for refilled sessions `U`.
async fn tick_rate_limits(state: &Arc<Mutex<PluginState>>, server: &Server) {
    let mut due: Vec<(crate::protocol::Uuid, i32, i32)> = Vec::new();
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        for (uuid, session) in &mut st.sessions {
            if session.active
                && let Some((add, max)) = session.rate_limiter.tick()
            {
                due.push((*uuid, add, max));
            }
        }
    }
    if due.is_empty() {
        return;
    }

    for (uuid, add, max) in due {
        if let Some(player) = server.get_player_by_uuid(uuid_to_wit(uuid)) {
            send_payload(
                &player,
                s2c::UPDATE_AVAILABLE_DISPATCH_SENDS,
                encode_s2c_update_dispatch_sends(add, max),
            )
            .await;
        }
    }
}

/// 20-tick (1 s) task: initiates `axiom:hello` handshakes, revokes lost permissions, and syncs
/// `axiom:restrictions` when permissions change.
///
/// Time complexity: O(N * P) in online players `N` and Axiom permission count `P`.
async fn tick_handshakes_and_restrictions(state: &Arc<Mutex<PluginState>>, server: &Server) {
    let players = server.get_all_players();
    if players.is_empty() {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions.clear();
        return;
    }

    let mut online_uuids: Vec<crate::protocol::Uuid> =
        players.iter().map(|p| wit_to_uuid(p.get_id())).collect();
    crate::sort_slice(&mut online_uuids);

    let (rate_limit, infinite_reach) = {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions
            .retain(|(id, _)| online_uuids.binary_search(id).is_ok());
        (
            st.config.effective_rate_limit(),
            st.config.raw.infinite_reach_limit,
        )
    };

    for player in players {
        if player.as_java().is_none() {
            continue;
        }
        let uuid = wit_to_uuid(player.get_id());
        let has_use = player_has_axiom_perm(&player, AxiomPermission::Use).await;
        let is_active = {
            let st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.session(&uuid).is_some_and(|s| s.active)
        };
        let snapshot = if is_active && has_use {
            Some(compute_player_restrictions(&player, infinite_reach).await)
        } else {
            None
        };

        if server.get_player_by_uuid(uuid_to_wit(uuid)).is_none() {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.remove_session(&uuid);
            continue;
        }

        enum Action {
            None,
            SendHello(i64),
            SendNoPermGoodbye,
            SendDisable,
            SendRestrictions(crate::permissions::RestrictionSnapshot),
        }

        let action = {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            let session = st.session_or_insert(uuid, rate_limit);

            if session.active {
                if !has_use {
                    session.active = false;
                    session.pending_handshake_id = None;
                    session.last_restrictions = None;
                    session.tunnel.reset();
                    Action::SendDisable
                } else if let Some(snapshot) = snapshot
                    && session.last_restrictions.as_ref() != Some(&snapshot)
                {
                    session.last_restrictions = Some(snapshot.clone());
                    Action::SendRestrictions(snapshot)
                } else {
                    Action::None
                }
            } else if has_use {
                if !session.handshake_rejected && session.pending_handshake_id.is_none() {
                    let id = next_handshake_id();
                    session.pending_handshake_id = Some(id);
                    session.sent_no_permission_goodbye = false;
                    Action::SendHello(id)
                } else {
                    Action::None
                }
            } else {
                session.pending_handshake_id = None;
                if !session.sent_no_permission_goodbye {
                    session.sent_no_permission_goodbye = true;
                    Action::SendNoPermGoodbye
                } else {
                    Action::None
                }
            }
        };

        match action {
            Action::None => {}
            Action::SendHello(id) => {
                send_payload(&player, s2c::HELLO, encode_s2c_hello(id)).await;
            }
            Action::SendNoPermGoodbye => {
                send_payload(&player, s2c::GOODBYE, encode_s2c_goodbye(NO_PERM_GOODBYE)).await;
            }
            Action::SendDisable => {
                send_payload(&player, s2c::ENABLE, encode_s2c_disable()).await;
            }
            Action::SendRestrictions(snapshot) => {
                send_restrictions(&player, &snapshot).await;
            }
        }
    }
}

struct AxiomComponent;

impl wit::Guest for AxiomComponent {
    fn init_plugin() {}

    async fn on_load(context: Context) -> Result<(), String> {
        let data_folder = PathBuf::from(context.get_data_folder());
        let state = Arc::new(Mutex::new(PluginState::init(data_folder)));
        let _ = STATE.set(state);

        register_all_permissions(&context);

        context.register_event(
            EVT_CUSTOM_PAYLOAD,
            EventType::PlayerCustomPayload,
            EventPriority::Normal,
            false,
        );
        context.register_event(
            EVT_PLAYER_LEAVE,
            EventType::PlayerLeave,
            EventPriority::Normal,
            false,
        );
        context.register_event(
            EVT_PLAYER_CHANGED_WORLD,
            EventType::PlayerChangedWorld,
            EventPriority::Normal,
            false,
        );

        let debug_cmd = Command::new(
            &["axiomdebug".to_owned(), "axiompumpkindebug".to_owned()],
            "Shows AxiomPumpkinPlugin status and configuration.",
        )
        .execute_with_handler_id(CMD_AXIOMDEBUG);
        context
            .register_command(debug_cmd, "axiom.debug".into())
            .await;

        let t1 = host_scheduler::schedule_repeating_task(TASK_RATE_LIMIT, 1, 1);
        let t2 = host_scheduler::schedule_repeating_task(TASK_HANDSHAKE, 20, 20);
        {
            let mut tasks = TASKS.lock().unwrap_or_else(|e| e.into_inner());
            tasks.push(t1);
            tasks.push(t2);
        }

        let mut loaded = String::from("AxiomPumpkinPlugin v");
        loaded.push_str(env!("CARGO_PKG_VERSION"));
        loaded.push_str(" loaded (Axiom API v");
        crate::push_i64(&mut loaded, i64::from(API_VERSION));
        loaded.push_str(", MC protocol ");
        crate::push_i64(&mut loaded, i64::from(PROTOCOL_VERSION));
        loaded.push_str(", accepts 778-779)");
        log_info(&loaded);
        Ok(())
    }

    async fn on_unload(_context: Context) -> Result<(), String> {
        let ids: Vec<u32> = {
            let mut tasks = TASKS.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *tasks)
        };
        for id in ids {
            host_scheduler::cancel_task(id);
        }
        log_info("AxiomPumpkinPlugin unloaded");
        Ok(())
    }

    async fn handle_event(event_id: u32, server: Server, event: &Event) {
        let Some(state) = STATE.get() else {
            return;
        };
        match event_id {
            EVT_CUSTOM_PAYLOAD => {
                if let Ok(ev) = event.get_player_custom_payload() {
                    handle_custom_payload(state, &server, &ev.player, &ev.channel, &ev.data).await;
                }
            }
            EVT_PLAYER_LEAVE => {
                if let Ok(ev) = event.get_player_leave() {
                    let uuid = wit_to_uuid(ev.player.get_id());
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.remove_session(&uuid);
                }
            }
            EVT_PLAYER_CHANGED_WORLD => {
                let Ok(ev) = event.get_player_changed_world() else {
                    return;
                };
                let uuid = wit_to_uuid(ev.player.get_id());
                let world_name = ev.to_world.get_name();
                let (active, world_props_enabled, annotations_enabled, sync_bytes) = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    let active = st.session(&uuid).is_some_and(|s| s.active);
                    let world_allowed = st.config.is_world_allowed(&world_name);
                    let world_props = st.config.raw.world_properties && world_allowed;
                    let ann = st.config.raw.allow_annotations && world_allowed;
                    let sync = if active && ann {
                        Some(st.get_or_load_annotations(&world_name).encode_full_sync())
                    } else {
                        None
                    };
                    (active, world_props, ann, sync)
                };
                if !active {
                    return;
                }
                send_world_properties(&ev.player, &ev.to_world, world_props_enabled).await;
                if annotations_enabled && let Some(bytes) = sync_bytes {
                    send_payload(&ev.player, s2c::ANNOTATION_UPDATE, bytes).await;
                }
            }
            _ => {}
        }
    }

    async fn handle_command(
        command_id: u32,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        if command_id != CMD_AXIOMDEBUG {
            return Ok(0);
        }
        let Some(state) = STATE.get() else {
            return Ok(0);
        };
        let summary = {
            let st = state.lock().unwrap_or_else(|e| e.into_inner());
            let active_count = st.sessions.iter().filter(|(_, s)| s.active).count();
            let total_sessions = st.sessions.len();
            let mut s = String::with_capacity(200);
            s.push_str("AxiomPumpkinPlugin v");
            s.push_str(env!("CARGO_PKG_VERSION"));
            s.push_str(" | API v");
            crate::push_i64(&mut s, i64::from(API_VERSION));
            s.push_str(" | MC protocol ");
            crate::push_i64(&mut s, i64::from(PROTOCOL_VERSION));
            s.push_str(" (accepts 778-779) | active players: ");
            crate::push_u64(&mut s, active_count as u64);
            s.push('/');
            crate::push_u64(&mut s, total_sessions as u64);
            s.push_str(" | rate limit: ");
            crate::push_i64(&mut s, i64::from(st.config.effective_rate_limit()));
            s.push_str(" sections/s | annotations: ");
            crate::push_bool(&mut s, st.config.raw.allow_annotations);
            s.push_str(" | blueprints: ");
            crate::push_bool(&mut s, st.config.raw.blueprint_sharing);
            s.push_str(" | world properties: ");
            crate::push_bool(&mut s, st.config.raw.world_properties);
            s.push_str(" | relight buffer edits: ");
            crate::push_bool(&mut s, st.config.raw.relight_buffer_edits);
            s
        };
        sender.send_message(TextComponent::text(&summary).color_named(NamedColor::Aqua));
        Ok(1)
    }

    async fn handle_command_suggestion(
        _handler_id: u32,
        _sender: CommandSender,
        _server: Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        CommandSuggestions {
            start: request.start,
            length: 0,
            values: Vec::new(),
        }
    }

    async fn handle_task(handler_id: u32, server: Server) {
        let Some(state) = STATE.get() else {
            return;
        };
        match handler_id {
            TASK_RATE_LIMIT => tick_rate_limits(state, &server).await,
            TASK_HANDSHAKE => tick_handshakes_and_restrictions(state, &server).await,
            _ => {}
        }
    }

    async fn handle_ipc_message(
        _sender: PluginId,
        _message: IpcMessage,
    ) -> Result<IpcMessage, String> {
        Err("this plugin cannot receive messages".into())
    }

    async fn handle_ai_goal_can_start(_goal_id: u32, _server: Server, _entity: Entity) -> bool {
        false
    }

    async fn handle_ai_goal_should_continue(
        _goal_id: u32,
        _server: Server,
        _entity: Entity,
    ) -> bool {
        false
    }

    async fn handle_ai_goal_start(_goal_id: u32, _server: Server, _entity: Entity) {}

    async fn handle_ai_goal_tick(_goal_id: u32, _server: Server, _entity: Entity) {}

    async fn handle_ai_goal_stop(_goal_id: u32, _server: Server, _entity: Entity) {}

    async fn handle_generate_phase(
        _generator_id: u32,
        _phase: GenerationPhase,
        _chunk: ChunkBuffer,
    ) {
    }
}

impl wit::exports::pumpkin::plugin::metadata::Guest for AxiomComponent {
    fn get_metadata() -> PluginMetadata {
        PluginMetadata {
            name: "axiom-pumpkin-plugin".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            authors: vec!["Faye Berggren".into()],
            description: env!("CARGO_PKG_DESCRIPTION").into(),
            dependencies: Vec::new(),
            permissions: vec![
                permissions::FS_READ_DATA.into(),
                permissions::FS_WRITE_DATA.into(),
            ],
        }
    }
}

impl wit::exports::pumpkin::plugin::gametest_callbacks::Guest for AxiomComponent {
    fn invoke_void(_callback: VoidCallbackId) {}
    fn invoke_test(_callback: TestCallbackId, _test: Test) {}
    async fn invoke_async_test(_callback: AsyncTestCallbackId, _test: Test) {}
    fn invoke_block_predicate(
        _callback: BlockPredicateCallbackId,
        _permutation: BlockPermutation,
    ) -> bool {
        false
    }
    fn invoke_entity_predicate(
        _callback: EntityPredicateCallbackId,
        _entity: &Entity,
    ) -> bool {
        false
    }
}

wit::export!(AxiomComponent with_types_in wit);
