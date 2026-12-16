use std::collections::HashMap;

/// Complete Axiom permission tree matching `Moulberry/AxiomPaperPlugin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AxiomPermission {
    All,

    // Non-default permissions
    Entity,
    EntitySpawn,
    EntityManipulate,
    EntityDelete,
    EntityRequestData,

    Blueprint,
    BlueprintUpload,
    BlueprintRequest,
    BlueprintManifest,

    Annotation,
    AnnotationCreate,
    AnnotationClearAll,

    BuildDangerous,
    BuildDangerousTick,

    // Default permissions
    Default,

    Use,
    AllowCopyingOtherPlots,
    CanImportBlocks,
    CanExportBlocks,

    Chunk,
    ChunkRequest,
    ChunkRequestBlockEntity,

    Build,
    BuildPlace,
    BuildSection,
    BuildNbt,

    Editor,
    EditorUse,
    EditorViews,

    Player,
    PlayerBypassMovementRestrictions,
    PlayerSpeed,
    PlayerTeleport,
    PlayerGamemode,
    PlayerGamemodeSurvival,
    PlayerGamemodeCreative,
    PlayerGamemodeSpectator,
    PlayerGamemodeAdventure,
    PlayerHotbar,
    PlayerSetNoPhysicalTrigger,

    World,
    WorldTime,
    WorldProperty,

    Capability,
    Bulldozer,
    ReplaceMode,
    ForcePlace,
    NoUpdates,
    Tinker,
    InfiniteReach,
    FastPlace,
    AngelPlacement,
    NoClip,
    Phantom,

    Tool,
    ToolMagicSelect,
    ToolBoxSelect,
    ToolFreehandSelect,
    ToolLassoSelect,
    ToolRuler,
    ToolAnnotation,
    ToolPainter,
    ToolNoisePainter,
    ToolBiomePainter,
    ToolGradientPainter,
    ToolScriptBrush,
    ToolFreehandDraw,
    ToolSculptDraw,
    ToolRock,
    ToolWeld,
    ToolMelt,
    ToolStamp,
    ToolText,
    ToolShape,
    ToolPath,
    ToolModelling,
    ToolFloodfill,
    ToolFluidball,
    ToolElevation,
    ToolSlope,
    ToolSmooth,
    ToolDistort,
    ToolRoughen,
    ToolShatter,
    ToolExtrude,
    ToolModify,

    BuilderTool,
    BuilderToolMove,
    BuilderToolClone,
    BuilderToolStack,
    BuilderToolSmear,
    BuilderToolExtrude,
    BuilderToolErase,
    BuilderToolSetupSymmetry,
}

impl AxiomPermission {
    pub const ALL_VARIANTS: &'static [Self] = &[
        Self::All,
        Self::Entity,
        Self::EntitySpawn,
        Self::EntityManipulate,
        Self::EntityDelete,
        Self::EntityRequestData,
        Self::Blueprint,
        Self::BlueprintUpload,
        Self::BlueprintRequest,
        Self::BlueprintManifest,
        Self::Annotation,
        Self::AnnotationCreate,
        Self::AnnotationClearAll,
        Self::BuildDangerous,
        Self::BuildDangerousTick,
        Self::Default,
        Self::Use,
        Self::AllowCopyingOtherPlots,
        Self::CanImportBlocks,
        Self::CanExportBlocks,
        Self::Chunk,
        Self::ChunkRequest,
        Self::ChunkRequestBlockEntity,
        Self::Build,
        Self::BuildPlace,
        Self::BuildSection,
        Self::BuildNbt,
        Self::Editor,
        Self::EditorUse,
        Self::EditorViews,
        Self::Player,
        Self::PlayerBypassMovementRestrictions,
        Self::PlayerSpeed,
        Self::PlayerTeleport,
        Self::PlayerGamemode,
        Self::PlayerGamemodeSurvival,
        Self::PlayerGamemodeCreative,
        Self::PlayerGamemodeSpectator,
        Self::PlayerGamemodeAdventure,
        Self::PlayerHotbar,
        Self::PlayerSetNoPhysicalTrigger,
        Self::World,
        Self::WorldTime,
        Self::WorldProperty,
        Self::Capability,
        Self::Bulldozer,
        Self::ReplaceMode,
        Self::ForcePlace,
        Self::NoUpdates,
        Self::Tinker,
        Self::InfiniteReach,
        Self::FastPlace,
        Self::AngelPlacement,
        Self::NoClip,
        Self::Phantom,
        Self::Tool,
        Self::ToolMagicSelect,
        Self::ToolBoxSelect,
        Self::ToolFreehandSelect,
        Self::ToolLassoSelect,
        Self::ToolRuler,
        Self::ToolAnnotation,
        Self::ToolPainter,
        Self::ToolNoisePainter,
        Self::ToolBiomePainter,
        Self::ToolGradientPainter,
        Self::ToolScriptBrush,
        Self::ToolFreehandDraw,
        Self::ToolSculptDraw,
        Self::ToolRock,
        Self::ToolWeld,
        Self::ToolMelt,
        Self::ToolStamp,
        Self::ToolText,
        Self::ToolShape,
        Self::ToolPath,
        Self::ToolModelling,
        Self::ToolFloodfill,
        Self::ToolFluidball,
        Self::ToolElevation,
        Self::ToolSlope,
        Self::ToolSmooth,
        Self::ToolDistort,
        Self::ToolRoughen,
        Self::ToolShatter,
        Self::ToolExtrude,
        Self::ToolModify,
        Self::BuilderTool,
        Self::BuilderToolMove,
        Self::BuilderToolClone,
        Self::BuilderToolStack,
        Self::BuilderToolSmear,
        Self::BuilderToolExtrude,
        Self::BuilderToolErase,
        Self::BuilderToolSetupSymmetry,
    ];

    pub const fn parent(self) -> Option<Self> {
        use AxiomPermission::*;
        match self {
            All | Entity | Blueprint | Annotation | BuildDangerous | Default => None,
            EntitySpawn | EntityManipulate | EntityDelete | EntityRequestData => Some(Entity),
            BlueprintUpload | BlueprintRequest | BlueprintManifest => Some(Blueprint),
            AnnotationCreate | AnnotationClearAll => Some(Annotation),
            BuildDangerousTick => Some(BuildDangerous),
            Use
            | AllowCopyingOtherPlots
            | CanImportBlocks
            | CanExportBlocks
            | Chunk
            | Build
            | Editor
            | Player
            | World
            | Capability
            | Tool
            | BuilderTool => Some(Default),
            ChunkRequest | ChunkRequestBlockEntity => Some(Chunk),
            BuildPlace | BuildSection | BuildNbt => Some(Build),
            EditorUse | EditorViews => Some(Editor),
            PlayerBypassMovementRestrictions
            | PlayerSpeed
            | PlayerTeleport
            | PlayerGamemode
            | PlayerHotbar
            | PlayerSetNoPhysicalTrigger => Some(Player),
            PlayerGamemodeSurvival
            | PlayerGamemodeCreative
            | PlayerGamemodeSpectator
            | PlayerGamemodeAdventure => Some(PlayerGamemode),
            WorldTime | WorldProperty => Some(World),
            Bulldozer | ReplaceMode | ForcePlace | NoUpdates | Tinker | InfiniteReach
            | FastPlace | AngelPlacement | NoClip | Phantom => Some(Capability),
            ToolMagicSelect | ToolBoxSelect | ToolFreehandSelect | ToolLassoSelect | ToolRuler
            | ToolAnnotation | ToolPainter | ToolNoisePainter | ToolBiomePainter
            | ToolGradientPainter | ToolScriptBrush | ToolFreehandDraw | ToolSculptDraw
            | ToolRock | ToolWeld | ToolMelt | ToolStamp | ToolText | ToolShape | ToolPath
            | ToolModelling | ToolFloodfill | ToolFluidball | ToolElevation | ToolSlope
            | ToolSmooth | ToolDistort | ToolRoughen | ToolShatter | ToolExtrude | ToolModify => {
                Some(Tool)
            }
            BuilderToolMove
            | BuilderToolClone
            | BuilderToolStack
            | BuilderToolSmear
            | BuilderToolExtrude
            | BuilderToolErase
            | BuilderToolSetupSymmetry => Some(BuilderTool),
        }
    }

    pub const fn node(self) -> &'static str {
        use AxiomPermission::*;
        match self {
            All => "axiom.all",
            Entity => "axiom.entity.*",
            EntitySpawn => "axiom.entity.spawn",
            EntityManipulate => "axiom.entity.manipulate",
            EntityDelete => "axiom.entity.delete",
            EntityRequestData => "axiom.entity.request_data",
            Blueprint => "axiom.blueprint.*",
            BlueprintUpload => "axiom.blueprint.upload",
            BlueprintRequest => "axiom.blueprint.request",
            BlueprintManifest => "axiom.blueprint.manifest",
            Annotation => "axiom.annotation.*",
            AnnotationCreate => "axiom.annotation.create",
            AnnotationClearAll => "axiom.annotation.clear_all",
            BuildDangerous => "axiom.build_dangerous.*",
            BuildDangerousTick => "axiom.build_dangerous.tick",
            Default => "axiom.default",
            Use => "axiom.use",
            AllowCopyingOtherPlots => "axiom.allow_copying_other_plots",
            CanImportBlocks => "axiom.can_import_blocks",
            CanExportBlocks => "axiom.can_export_blocks",
            Chunk => "axiom.chunk.*",
            ChunkRequest => "axiom.chunk.request",
            ChunkRequestBlockEntity => "axiom.chunk.request_block_entity",
            Build => "axiom.build.*",
            BuildPlace => "axiom.build.place",
            BuildSection => "axiom.build.section",
            BuildNbt => "axiom.build.nbt",
            Editor => "axiom.editor.*",
            EditorUse => "axiom.editor.use",
            EditorViews => "axiom.editor.views",
            Player => "axiom.player.*",
            PlayerBypassMovementRestrictions => "axiom.player.bypass_movement_restrictions",
            PlayerSpeed => "axiom.player.speed",
            PlayerTeleport => "axiom.player.teleport",
            PlayerGamemode => "axiom.player.gamemode.*",
            PlayerGamemodeSurvival => "axiom.player.gamemode.survival",
            PlayerGamemodeCreative => "axiom.player.gamemode.creative",
            PlayerGamemodeSpectator => "axiom.player.gamemode.spectator",
            PlayerGamemodeAdventure => "axiom.player.gamemode.adventure",
            PlayerHotbar => "axiom.player.hotbar",
            PlayerSetNoPhysicalTrigger => "axiom.player.set_no_physical_trigger",
            World => "axiom.world.*",
            WorldTime => "axiom.world.time",
            WorldProperty => "axiom.world.property",
            Capability => "axiom.capability.*",
            Bulldozer => "axiom.capability.bulldozer",
            ReplaceMode => "axiom.capability.replace_mode",
            ForcePlace => "axiom.capability.force_place",
            NoUpdates => "axiom.capability.no_updates",
            Tinker => "axiom.capability.tinker",
            InfiniteReach => "axiom.capability.infinite_reach",
            FastPlace => "axiom.capability.fast_place",
            AngelPlacement => "axiom.capability.angel_placement",
            NoClip => "axiom.capability.no_clip",
            Phantom => "axiom.capability.phantom",
            Tool => "axiom.tool.*",
            ToolMagicSelect => "axiom.tool.magic_select",
            ToolBoxSelect => "axiom.tool.box_select",
            ToolFreehandSelect => "axiom.tool.freehand_select",
            ToolLassoSelect => "axiom.tool.lasso_select",
            ToolRuler => "axiom.tool.ruler",
            ToolAnnotation => "axiom.tool.annotation",
            ToolPainter => "axiom.tool.painter",
            ToolNoisePainter => "axiom.tool.noise_painter",
            ToolBiomePainter => "axiom.tool.biome_painter",
            ToolGradientPainter => "axiom.tool.gradient_painter",
            ToolScriptBrush => "axiom.tool.script_brush",
            ToolFreehandDraw => "axiom.tool.freehand_draw",
            ToolSculptDraw => "axiom.tool.sculpt_draw",
            ToolRock => "axiom.tool.rock",
            ToolWeld => "axiom.tool.weld",
            ToolMelt => "axiom.tool.melt",
            ToolStamp => "axiom.tool.stamp",
            ToolText => "axiom.tool.text",
            ToolShape => "axiom.tool.shape",
            ToolPath => "axiom.tool.path",
            ToolModelling => "axiom.tool.modelling",
            ToolFloodfill => "axiom.tool.floodfill",
            ToolFluidball => "axiom.tool.fluidball",
            ToolElevation => "axiom.tool.elevation",
            ToolSlope => "axiom.tool.slope",
            ToolSmooth => "axiom.tool.smooth",
            ToolDistort => "axiom.tool.distort",
            ToolRoughen => "axiom.tool.roughen",
            ToolShatter => "axiom.tool.shatter",
            ToolExtrude => "axiom.tool.extrude",
            ToolModify => "axiom.tool.modify",
            BuilderTool => "axiom.builder_tool.*",
            BuilderToolMove => "axiom.builder_tool.move",
            BuilderToolClone => "axiom.builder_tool.clone",
            BuilderToolStack => "axiom.builder_tool.stack",
            BuilderToolSmear => "axiom.builder_tool.smear",
            BuilderToolExtrude => "axiom.builder_tool.extrude",
            BuilderToolErase => "axiom.builder_tool.erase",
            BuilderToolSetupSymmetry => "axiom.builder_tool.setup_symmetry",
        }
    }

    /// Pumpkin plugin-namespaced permission node (`"axiom-pumpkin-plugin:<node>"`), required by
    /// Pumpkin's `Context::register_permission`.
    pub fn pumpkin_node(self) -> String {
        format!("axiom-pumpkin-plugin:{}", self.node())
    }

    /// Name sent to the Axiom client inside `axiom:restrictions` (`DEFAULT` serialises as `"axiom.*"`).
    pub const fn wire_name(self) -> &'static str {
        if matches!(self, Self::Default) {
            "axiom.*"
        } else {
            self.node()
        }
    }

    /// Whether `self` is covered by `axiom.default`.
    pub const fn is_under_default(self) -> bool {
        let mut cur = Some(self);
        while let Some(p) = cur {
            if matches!(p, Self::Default) {
                return true;
            }
            cur = p.parent();
        }
        false
    }
}

/// Evaluates whether a player has `perm` given explicit permission-node overrides and OP status.
///
/// Walks from `perm` up through its parent chain, falling back to `axiom.all` and then OP status
/// (operators receive `axiom.all` by default).
///
/// Time complexity: O(d) in permission tree depth `d <= 4`.
pub fn evaluate_permission(
    perm: AxiomPermission,
    explicit: &HashMap<AxiomPermission, bool>,
    is_op: bool,
) -> bool {
    let mut cur = Some(perm);
    while let Some(p) = cur {
        if let Some(&val) = explicit.get(&p) {
            return val;
        }
        cur = p.parent();
    }
    if let Some(&all) = explicit.get(&AxiomPermission::All) {
        return all;
    }
    is_op
}

/// Computed `axiom:restrictions` permission sets for a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestrictionSnapshot {
    pub allowed: Vec<String>,
    pub denied: Vec<String>,
    pub infinite_reach_limit: i32,
}

/// Builds the `allowed` / `denied` permission wire lists sent in `axiom:restrictions`.
///
/// Emits `axiom.all` / `axiom.*` when granted, plus any individual overrides that differ from
/// their inherited state so the wire list stays minimal and exact.
///
/// Time complexity: O(P) in the number of Axiom permissions `P` (96).
pub fn build_restriction_snapshot(
    explicit: &HashMap<AxiomPermission, bool>,
    is_op: bool,
    infinite_reach_limit: i32,
) -> RestrictionSnapshot {
    let mut allowed = Vec::new();
    let mut denied = Vec::new();

    let has_all = evaluate_permission(AxiomPermission::All, explicit, is_op);
    if has_all {
        allowed.push(AxiomPermission::All.wire_name().to_owned());
        for &perm in AxiomPermission::ALL_VARIANTS {
            if perm == AxiomPermission::All {
                continue;
            }
            if !evaluate_permission(perm, explicit, is_op) {
                denied.push(perm.wire_name().to_owned());
            }
        }
    } else {
        for &perm in AxiomPermission::ALL_VARIANTS {
            if perm == AxiomPermission::All {
                continue;
            }
            let effective = evaluate_permission(perm, explicit, is_op);
            let parent_effective = perm
                .parent()
                .is_some_and(|parent| evaluate_permission(parent, explicit, is_op));
            if effective && !parent_effective {
                allowed.push(perm.wire_name().to_owned());
            } else if !effective && parent_effective {
                denied.push(perm.wire_name().to_owned());
            }
        }
    }

    RestrictionSnapshot {
        allowed,
        denied,
        infinite_reach_limit,
    }
}
