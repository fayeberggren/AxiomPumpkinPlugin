macro_rules! define_permissions {
    ($($variant:ident => $parent:expr, $node:literal;)*) => {
        /// Complete Axiom permission tree matching `Moulberry/AxiomPaperPlugin`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum AxiomPermission {
            $($variant,)*
        }

        impl AxiomPermission {
            pub const ALL_VARIANTS: &'static [Self] = &[$(Self::$variant),*];
            pub const COUNT: usize = Self::ALL_VARIANTS.len();
            const PARENTS: &'static [Option<Self>] = &[$($parent),*];
            const NODES: crate::PackedStrTable = crate::packed_str_table![$($node),*];

            pub const fn parent(self) -> Option<Self> {
                Self::PARENTS[self as usize]
            }

            pub fn node(self) -> &'static str {
                Self::NODES.get(self as usize).unwrap_or("")
            }
        }
    };
}

use AxiomPermission as P;

define_permissions! {
    All => None, "axiom.all";

    // Non-default permissions
    Entity => None, "axiom.entity.*";
    EntitySpawn => Some(P::Entity), "axiom.entity.spawn";
    EntityManipulate => Some(P::Entity), "axiom.entity.manipulate";
    EntityDelete => Some(P::Entity), "axiom.entity.delete";
    EntityRequestData => Some(P::Entity), "axiom.entity.request_data";

    Blueprint => None, "axiom.blueprint.*";
    BlueprintUpload => Some(P::Blueprint), "axiom.blueprint.upload";
    BlueprintRequest => Some(P::Blueprint), "axiom.blueprint.request";
    BlueprintManifest => Some(P::Blueprint), "axiom.blueprint.manifest";

    Annotation => None, "axiom.annotation.*";
    AnnotationCreate => Some(P::Annotation), "axiom.annotation.create";
    AnnotationClearAll => Some(P::Annotation), "axiom.annotation.clear_all";

    BuildDangerous => None, "axiom.build_dangerous.*";
    BuildDangerousTick => Some(P::BuildDangerous), "axiom.build_dangerous.tick";

    // Default permissions
    Default => None, "axiom.default";

    Use => Some(P::Default), "axiom.use";
    AllowCopyingOtherPlots => Some(P::Default), "axiom.allow_copying_other_plots";
    CanImportBlocks => Some(P::Default), "axiom.can_import_blocks";
    CanExportBlocks => Some(P::Default), "axiom.can_export_blocks";

    Chunk => Some(P::Default), "axiom.chunk.*";
    ChunkRequest => Some(P::Chunk), "axiom.chunk.request";
    ChunkRequestBlockEntity => Some(P::Chunk), "axiom.chunk.request_block_entity";

    Build => Some(P::Default), "axiom.build.*";
    BuildPlace => Some(P::Build), "axiom.build.place";
    BuildSection => Some(P::Build), "axiom.build.section";
    BuildNbt => Some(P::Build), "axiom.build.nbt";

    Editor => Some(P::Default), "axiom.editor.*";
    EditorUse => Some(P::Editor), "axiom.editor.use";
    EditorViews => Some(P::Editor), "axiom.editor.views";

    Player => Some(P::Default), "axiom.player.*";
    PlayerBypassMovementRestrictions => Some(P::Player), "axiom.player.bypass_movement_restrictions";
    PlayerSpeed => Some(P::Player), "axiom.player.speed";
    PlayerTeleport => Some(P::Player), "axiom.player.teleport";
    PlayerGamemode => Some(P::Player), "axiom.player.gamemode.*";
    PlayerGamemodeSurvival => Some(P::PlayerGamemode), "axiom.player.gamemode.survival";
    PlayerGamemodeCreative => Some(P::PlayerGamemode), "axiom.player.gamemode.creative";
    PlayerGamemodeSpectator => Some(P::PlayerGamemode), "axiom.player.gamemode.spectator";
    PlayerGamemodeAdventure => Some(P::PlayerGamemode), "axiom.player.gamemode.adventure";
    PlayerHotbar => Some(P::Player), "axiom.player.hotbar";
    PlayerSetNoPhysicalTrigger => Some(P::Player), "axiom.player.set_no_physical_trigger";

    World => Some(P::Default), "axiom.world.*";
    WorldTime => Some(P::World), "axiom.world.time";
    WorldProperty => Some(P::World), "axiom.world.property";

    Capability => Some(P::Default), "axiom.capability.*";
    Bulldozer => Some(P::Capability), "axiom.capability.bulldozer";
    ReplaceMode => Some(P::Capability), "axiom.capability.replace_mode";
    ForcePlace => Some(P::Capability), "axiom.capability.force_place";
    NoUpdates => Some(P::Capability), "axiom.capability.no_updates";
    Tinker => Some(P::Capability), "axiom.capability.tinker";
    InfiniteReach => Some(P::Capability), "axiom.capability.infinite_reach";
    FastPlace => Some(P::Capability), "axiom.capability.fast_place";
    AngelPlacement => Some(P::Capability), "axiom.capability.angel_placement";
    NoClip => Some(P::Capability), "axiom.capability.no_clip";
    Phantom => Some(P::Capability), "axiom.capability.phantom";

    Tool => Some(P::Default), "axiom.tool.*";
    ToolMagicSelect => Some(P::Tool), "axiom.tool.magic_select";
    ToolBoxSelect => Some(P::Tool), "axiom.tool.box_select";
    ToolFreehandSelect => Some(P::Tool), "axiom.tool.freehand_select";
    ToolLassoSelect => Some(P::Tool), "axiom.tool.lasso_select";
    ToolRuler => Some(P::Tool), "axiom.tool.ruler";
    ToolAnnotation => Some(P::Tool), "axiom.tool.annotation";
    ToolPainter => Some(P::Tool), "axiom.tool.painter";
    ToolNoisePainter => Some(P::Tool), "axiom.tool.noise_painter";
    ToolBiomePainter => Some(P::Tool), "axiom.tool.biome_painter";
    ToolGradientPainter => Some(P::Tool), "axiom.tool.gradient_painter";
    ToolScriptBrush => Some(P::Tool), "axiom.tool.script_brush";
    ToolFreehandDraw => Some(P::Tool), "axiom.tool.freehand_draw";
    ToolSculptDraw => Some(P::Tool), "axiom.tool.sculpt_draw";
    ToolRock => Some(P::Tool), "axiom.tool.rock";
    ToolWeld => Some(P::Tool), "axiom.tool.weld";
    ToolMelt => Some(P::Tool), "axiom.tool.melt";
    ToolStamp => Some(P::Tool), "axiom.tool.stamp";
    ToolText => Some(P::Tool), "axiom.tool.text";
    ToolShape => Some(P::Tool), "axiom.tool.shape";
    ToolPath => Some(P::Tool), "axiom.tool.path";
    ToolModelling => Some(P::Tool), "axiom.tool.modelling";
    ToolFloodfill => Some(P::Tool), "axiom.tool.floodfill";
    ToolFluidball => Some(P::Tool), "axiom.tool.fluidball";
    ToolElevation => Some(P::Tool), "axiom.tool.elevation";
    ToolSlope => Some(P::Tool), "axiom.tool.slope";
    ToolSmooth => Some(P::Tool), "axiom.tool.smooth";
    ToolDistort => Some(P::Tool), "axiom.tool.distort";
    ToolRoughen => Some(P::Tool), "axiom.tool.roughen";
    ToolShatter => Some(P::Tool), "axiom.tool.shatter";
    ToolExtrude => Some(P::Tool), "axiom.tool.extrude";
    ToolModify => Some(P::Tool), "axiom.tool.modify";

    BuilderTool => Some(P::Default), "axiom.builder_tool.*";
    BuilderToolMove => Some(P::BuilderTool), "axiom.builder_tool.move";
    BuilderToolClone => Some(P::BuilderTool), "axiom.builder_tool.clone";
    BuilderToolStack => Some(P::BuilderTool), "axiom.builder_tool.stack";
    BuilderToolSmear => Some(P::BuilderTool), "axiom.builder_tool.smear";
    BuilderToolExtrude => Some(P::BuilderTool), "axiom.builder_tool.extrude";
    BuilderToolErase => Some(P::BuilderTool), "axiom.builder_tool.erase";
    BuilderToolSetupSymmetry => Some(P::BuilderTool), "axiom.builder_tool.setup_symmetry";
}

impl AxiomPermission {
    /// Writes `"axiom-pumpkin-plugin:<node>"` into `buf` without extra heap allocations.
    pub fn pumpkin_node_into(self, buf: &mut String) -> &str {
        const PREFIX: &str = "axiom-pumpkin-plugin:";
        buf.clear();
        buf.push_str(PREFIX);
        buf.push_str(self.node());
        buf.as_str()
    }

    /// Pumpkin plugin-namespaced permission node (`"axiom-pumpkin-plugin:<node>"`), required by
    /// Pumpkin's `Context::register_permission`.
    pub fn pumpkin_node(self) -> String {
        let mut out = String::with_capacity("axiom-pumpkin-plugin:".len() + self.node().len());
        self.pumpkin_node_into(&mut out);
        out
    }

    /// Name sent to the Axiom client inside `axiom:restrictions` (`DEFAULT` serialises as `"axiom.*"`).
    pub fn wire_name(self) -> &'static str {
        if matches!(self, Self::Default) {
            "axiom.*"
        } else {
            self.node()
        }
    }

    /// Whether `self` is covered by `axiom.default`.
    ///
    /// Time complexity: O(d) in permission tree depth `d <= 4`.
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

/// Fixed-size override table indexed by [`AxiomPermission`] (stack-allocated, O(1)).
#[derive(Debug, Clone, Copy)]
pub struct PermissionOverrides([Option<bool>; AxiomPermission::COUNT]);

impl Default for PermissionOverrides {
    fn default() -> Self {
        Self::new()
    }
}

impl PermissionOverrides {
    pub const fn new() -> Self {
        Self([None; AxiomPermission::COUNT])
    }

    pub fn insert(&mut self, perm: AxiomPermission, val: bool) {
        self.0[perm as usize] = Some(val);
    }

    pub const fn get(&self, perm: AxiomPermission) -> Option<bool> {
        self.0[perm as usize]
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
    explicit: &PermissionOverrides,
    is_op: bool,
) -> bool {
    let mut cur = Some(perm);
    while let Some(p) = cur {
        if let Some(val) = explicit.get(p) {
            return val;
        }
        cur = p.parent();
    }
    if let Some(all) = explicit.get(AxiomPermission::All) {
        return all;
    }
    is_op
}

/// Computed `axiom:restrictions` permission sets for a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestrictionSnapshot {
    pub allowed: Vec<&'static str>,
    pub denied: Vec<&'static str>,
    pub infinite_reach_limit: i32,
}

/// Builds the `allowed` / `denied` permission wire lists sent in `axiom:restrictions`.
///
/// Emits `axiom.all` / `axiom.*` when granted, plus any individual overrides that differ from
/// their inherited state so the wire list stays minimal and exact.
///
/// Time complexity: O(P) in the number of Axiom permissions `P` (96).
pub fn build_restriction_snapshot(
    explicit: &PermissionOverrides,
    is_op: bool,
    infinite_reach_limit: i32,
) -> RestrictionSnapshot {
    let mut allowed = Vec::new();
    let mut denied = Vec::new();

    let has_all = evaluate_permission(AxiomPermission::All, explicit, is_op);
    if has_all {
        allowed.push(AxiomPermission::All.wire_name());
    }
    for &perm in AxiomPermission::ALL_VARIANTS {
        if perm == AxiomPermission::All {
            continue;
        }
        let effective = evaluate_permission(perm, explicit, is_op);
        let parent_effective = perm.parent().map_or(has_all, |parent| {
            evaluate_permission(parent, explicit, is_op)
        });
        if effective && !parent_effective {
            allowed.push(perm.wire_name());
        } else if !effective && parent_effective {
            denied.push(perm.wire_name());
        }
    }

    RestrictionSnapshot {
        allowed,
        denied,
        infinite_reach_limit,
    }
}
