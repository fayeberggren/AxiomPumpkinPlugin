pub mod biomes;
pub mod entities;
pub mod handlers;
pub mod state;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use pumpkin_plugin_api::{
    Context, EventHandler, EventPriority, EventRef, Plugin, PluginMetadata, Result, Server,
    TextComponent,
    command::{Command, CommandError, CommandSender, ConsumedArgs},
    commands::CommandHandler,
    common::NamedColor,
    events::{PlayerChangedWorldEvent, PlayerCustomPayloadEvent, PlayerLeaveEvent},
    host::permission::{Permission, PermissionChild, PermissionDefault, PermissionLevel},
    host::uuid,
    permissions, register_plugin, scheduler,
};

use crate::permissions::AxiomPermission;
use crate::plugin::handlers::handle_custom_payload;
use crate::plugin::state::{
    PlayerSession, PluginState, compute_player_restrictions, player_has_axiom_perm, send_payload,
    send_restrictions, send_world_properties, wit_to_uuid,
};
use crate::protocol::{
    API_VERSION, PROTOCOL_VERSION,
    packets::{
        encode_s2c_disable, encode_s2c_goodbye, encode_s2c_hello, encode_s2c_update_dispatch_sends,
    },
    s2c,
};

const NO_PERM_GOODBYE: &str = "You don't have permission to use Axiom. Give yourself /op or axiom.default (if using a permission plugin)";

pub struct AxiomPlugin {
    state: OnceLock<Arc<Mutex<PluginState>>>,
    tasks: Mutex<Vec<u32>>,
}

struct CustomPayloadHandler {
    state: Arc<Mutex<PluginState>>,
}

impl EventHandler<PlayerCustomPayloadEvent> for CustomPayloadHandler {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerCustomPayloadEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        handle_custom_payload(&self.state, &server, &ev.player, &ev.channel, &ev.data).await;
    }
}

struct PlayerLeaveHandler {
    state: Arc<Mutex<PluginState>>,
}

impl EventHandler<PlayerLeaveEvent> for PlayerLeaveHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let uuid = wit_to_uuid(ev.player.get_id());
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions.remove(&uuid);
    }
}

struct PlayerChangedWorldHandler {
    state: Arc<Mutex<PluginState>>,
}

impl EventHandler<PlayerChangedWorldEvent> for PlayerChangedWorldHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerChangedWorldEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let uuid = wit_to_uuid(ev.player.get_id());
        let world_name = ev.to_world.get_name();
        let (active, world_props_enabled, annotations_enabled, sync_bytes) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let active = st.sessions.get(&uuid).is_some_and(|s| s.active);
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
}

struct AxiomDebugCommand {
    state: Arc<Mutex<PluginState>>,
}

impl CommandHandler for AxiomDebugCommand {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let summary = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let active_count = st.sessions.values().filter(|s| s.active).count();
            let total_sessions = st.sessions.len();
            format!(
                "Axiom Pumpkin Plugin v{} | API v{API_VERSION} | MC protocol {PROTOCOL_VERSION} (accepts 778-779) | active players: {active_count}/{total_sessions} | rate limit: {} sections/s | annotations: {} | blueprints: {} | world properties: {} | relight buffer edits: {}",
                env!("CARGO_PKG_VERSION"),
                st.config.effective_rate_limit(),
                st.config.raw.allow_annotations,
                st.config.raw.blueprint_sharing,
                st.config.raw.world_properties,
                st.config.raw.relight_buffer_edits,
            )
        };
        sender.send_message(TextComponent::text(&summary).color_named(NamedColor::Aqua));
        Ok(1)
    }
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
            description: format!("Axiom permission {}", perm.node()),
            default: PermissionDefault::Op(PermissionLevel::Two),
            children,
        }) {
            tracing::warn!("Failed to register permission {node}: {err}");
        }
    }

    if let Err(err) = context.register_permission(&Permission {
        node: "axiom-pumpkin-plugin:axiom.debug".into(),
        description: "Allows running /axiomdebug".into(),
        default: PermissionDefault::Op(PermissionLevel::Two),
        children: Vec::new(),
    }) {
        tracing::warn!("Failed to register permission axiom-pumpkin-plugin:axiom.debug: {err}");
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
/// Time complexity: O(N) in the number of online players `N`.
async fn tick_rate_limits(state: &Arc<Mutex<PluginState>>, server: &Server) {
    let players = server.get_all_players();
    if players.is_empty() {
        return;
    }

    let mut updates: Vec<(pumpkin_plugin_api::Player, i32, i32)> = Vec::new();
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        for player in players {
            let uuid = wit_to_uuid(player.get_id());
            if let Some(session) = st.sessions.get_mut(&uuid)
                && session.active
                && let Some((add, max)) = session.rate_limiter.tick()
            {
                updates.push((player, add, max));
            }
        }
    }

    for (player, add, max) in updates {
        send_payload(
            &player,
            s2c::UPDATE_AVAILABLE_DISPATCH_SENDS,
            encode_s2c_update_dispatch_sends(add, max),
        )
        .await;
    }
}

/// 20-tick (1 s) task: initiates `axiom:hello` handshakes, revokes lost permissions, and syncs
/// `axiom:restrictions` when permissions change.
///
/// Time complexity: O(N * P) in online players `N` and Axiom permission count `P`.
async fn tick_handshakes_and_restrictions(state: &Arc<Mutex<PluginState>>, server: &Server) {
    let players = server.get_all_players();
    let online_uuids: HashSet<crate::protocol::Uuid> =
        players.iter().map(|p| wit_to_uuid(p.get_id())).collect();

    let (rate_limit, infinite_reach) = {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions.retain(|id, _| online_uuids.contains(id));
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
            st.sessions.get(&uuid).is_some_and(|s| s.active)
        };
        let snapshot = if is_active && has_use {
            Some(compute_player_restrictions(&player, infinite_reach).await)
        } else {
            None
        };

        // Re-check player presence after `.await` so disconnected players do not leak sessions.
        let still_online = server
            .get_all_players()
            .iter()
            .any(|p| wit_to_uuid(p.get_id()) == uuid);
        if !still_online {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.sessions.remove(&uuid);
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
            let session = st
                .sessions
                .entry(uuid)
                .or_insert_with(|| PlayerSession::new(rate_limit));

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

impl Plugin for AxiomPlugin {
    fn new() -> Self {
        Self {
            state: OnceLock::new(),
            tasks: Mutex::new(Vec::new()),
        }
    }

    fn metadata(&self) -> PluginMetadata {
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

    async fn on_load(&self, context: Context) -> Result<()> {
        let data_folder = PathBuf::from(context.get_data_folder());
        let state = Arc::new(Mutex::new(PluginState::init(data_folder)));
        let _ = self.state.set(Arc::clone(&state));

        register_all_permissions(&context);

        context.register_event_handler(
            CustomPayloadHandler {
                state: Arc::clone(&state),
            },
            EventPriority::Normal,
            false,
        );
        context.register_event_handler(
            PlayerLeaveHandler {
                state: Arc::clone(&state),
            },
            EventPriority::Normal,
            false,
        );
        context.register_event_handler(
            PlayerChangedWorldHandler {
                state: Arc::clone(&state),
            },
            EventPriority::Normal,
            false,
        );

        let debug_cmd = Command::new(
            &["axiomdebug".to_owned(), "axiompumpkindebug".to_owned()],
            "Shows Axiom Pumpkin Plugin status and configuration.",
        )
        .execute(AxiomDebugCommand {
            state: Arc::clone(&state),
        });
        context
            .register_command(debug_cmd, "axiom.debug".into())
            .await;

        let state_1t = Arc::clone(&state);
        let t1 = scheduler::schedule_repeating_task(1, 1, move |server| {
            let st = Arc::clone(&state_1t);
            async move {
                tick_rate_limits(&st, &server).await;
            }
        });

        let state_20t = Arc::clone(&state);
        let t2 = scheduler::schedule_repeating_task(20, 20, move |server| {
            let st = Arc::clone(&state_20t);
            async move {
                tick_handshakes_and_restrictions(&st, &server).await;
            }
        });

        {
            let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            tasks.push(t1);
            tasks.push(t2);
        }

        tracing::info!(
            "Axiom Pumpkin Plugin v{} loaded (Axiom API v{API_VERSION}, MC protocol {PROTOCOL_VERSION}, accepts 778-779)",
            env!("CARGO_PKG_VERSION")
        );
        Ok(())
    }

    async fn on_unload(&self, _context: Context) -> Result<()> {
        let ids: Vec<u32> = {
            let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *tasks)
        };
        for id in ids {
            scheduler::cancel_task(id);
        }
        tracing::info!("Axiom Pumpkin Plugin unloaded");
        Ok(())
    }
}

register_plugin!(AxiomPlugin);
