use crate::PackedStrTable;

/// Total biome count in Minecraft 26.4 / Pumpkin 0.3.0+26.4-26.70.
pub const BIOME_COUNT: usize = 68;

/// Ordered table of Minecraft 26.4 biome registry paths whose index matches Pumpkin's `Biome.id` (0..67).
pub const BIOME_REGISTRY_PATHS: PackedStrTable = crate::packed_str_table![
    "badlands",
    "bamboo_jungle",
    "basalt_deltas",
    "beach",
    "birch_forest",
    "cherry_grove",
    "cold_ocean",
    "crimson_forest",
    "dappled_forest",
    "dark_forest",
    "deep_cold_ocean",
    "deep_dark",
    "deep_frozen_ocean",
    "deep_lukewarm_ocean",
    "deep_ocean",
    "desert",
    "dripstone_caves",
    "end_barrens",
    "end_highlands",
    "end_midlands",
    "eroded_badlands",
    "flower_forest",
    "forest",
    "frozen_ocean",
    "frozen_peaks",
    "frozen_river",
    "grove",
    "ice_caves",
    "ice_spikes",
    "jagged_peaks",
    "jungle",
    "lukewarm_ocean",
    "lush_caves",
    "mangrove_swamp",
    "meadow",
    "mushroom_fields",
    "nether_wastes",
    "ocean",
    "old_growth_birch_forest",
    "old_growth_pine_taiga",
    "old_growth_spruce_taiga",
    "pale_garden",
    "plains",
    "river",
    "savanna",
    "savanna_plateau",
    "small_end_islands",
    "snowy_beach",
    "snowy_plains",
    "snowy_slopes",
    "snowy_taiga",
    "soul_sand_valley",
    "sparse_jungle",
    "stony_peaks",
    "stony_shore",
    "sulfur_caves",
    "sunflower_plains",
    "swamp",
    "taiga",
    "the_end",
    "the_void",
    "warm_ocean",
    "warped_forest",
    "windswept_forest",
    "windswept_gravelly_hills",
    "windswept_hills",
    "windswept_savanna",
    "wooded_badlands",
];

/// Resolves a biome identifier (e.g. `"minecraft:plains"` or `"plains"`) to its Pumpkin protocol ID (0..67).
///
/// Time complexity: O(log B) via binary search over `BIOME_REGISTRY_PATHS` (`B = 68`).
pub fn biome_id_from_identifier(identifier: &str) -> Option<u8> {
    let path = identifier.strip_prefix("minecraft:").unwrap_or(identifier);
    BIOME_REGISTRY_PATHS
        .binary_search(path)
        .ok()
        .map(|idx| idx as u8)
}

/// Strictly sorted self-named block entity IDs where block name `"<id>"` maps to `"minecraft:<id>"`.
const SELF_NAMED_BLOCK_ENTITIES: PackedStrTable = crate::packed_str_table![
    "minecraft:barrel",
    "minecraft:beacon",
    "minecraft:bell",
    "minecraft:blast_furnace",
    "minecraft:brewing_stand",
    "minecraft:calibrated_sculk_sensor",
    "minecraft:chest",
    "minecraft:chiseled_bookshelf",
    "minecraft:comparator",
    "minecraft:conduit",
    "minecraft:crafter",
    "minecraft:creaking_heart",
    "minecraft:daylight_detector",
    "minecraft:decorated_pot",
    "minecraft:dispenser",
    "minecraft:dropper",
    "minecraft:enchanting_table",
    "minecraft:end_gateway",
    "minecraft:end_portal",
    "minecraft:ender_chest",
    "minecraft:furnace",
    "minecraft:hopper",
    "minecraft:jigsaw",
    "minecraft:jukebox",
    "minecraft:lectern",
    "minecraft:potent_sulfur",
    "minecraft:sculk_catalyst",
    "minecraft:sculk_sensor",
    "minecraft:sculk_shrieker",
    "minecraft:smoker",
    "minecraft:structure_block",
    "minecraft:test_block",
    "minecraft:test_instance_block",
    "minecraft:trapped_chest",
    "minecraft:trial_spawner",
    "minecraft:vault",
];

/// Maps a vanilla block registry name (with or without `"minecraft:"`) to its block entity ID
/// supported by Pumpkin's `World::set_block_entity_nbt`.
///
/// Time complexity: O(log K) via binary search over `SELF_NAMED_BLOCK_ENTITIES` (`K = 36`).
pub fn block_entity_id_for_block(block_name: &str) -> Option<&'static str> {
    let name = block_name.strip_prefix("minecraft:").unwrap_or(block_name);
    let mut stack = [0u8; 64];
    let full = if block_name.starts_with("minecraft:") {
        Some(block_name)
    } else if "minecraft:".len() + name.len() <= stack.len() {
        stack[.."minecraft:".len()].copy_from_slice(b"minecraft:");
        stack["minecraft:".len().."minecraft:".len() + name.len()]
            .copy_from_slice(name.as_bytes());
        // SAFETY: both `"minecraft:"` and `name` are valid UTF-8.
        Some(unsafe { core::str::from_utf8_unchecked(&stack[.."minecraft:".len() + name.len()]) })
    } else {
        None
    };
    if let Some(key) = full
        && let Ok(idx) = SELF_NAMED_BLOCK_ENTITIES.binary_search(key)
    {
        return SELF_NAMED_BLOCK_ENTITIES.get(idx);
    }
    match name {
        "beehive" | "bee_nest" => Some("minecraft:beehive"),
        "suspicious_sand" | "suspicious_gravel" => Some("minecraft:brushable_block"),
        "campfire" | "soul_campfire" => Some("minecraft:campfire"),
        "command_block" | "repeating_command_block" | "chain_command_block" => {
            Some("minecraft:command_block")
        }
        "spawner" => Some("minecraft:mob_spawner"),
        "moving_piston" => Some("minecraft:piston"),
        "piston_head" => None,
        _ if name == "copper_chest" || name.ends_with("_copper_chest") => Some("minecraft:chest"),
        _ if name.ends_with("_bed") => Some("minecraft:bed"),
        _ if name.ends_with("_banner") => Some("minecraft:banner"),
        _ if name == "shulker_box" || name.ends_with("_shulker_box") => {
            Some("minecraft:shulker_box")
        }
        _ if name.ends_with("_hanging_sign") => Some("minecraft:hanging_sign"),
        _ if name.ends_with("_sign") => Some("minecraft:sign"),
        _ if name.ends_with("_skull") || name.ends_with("_head") => Some("minecraft:skull"),
        _ if name.ends_with("_shelf") || name == "shelf" => Some("minecraft:shelf"),
        _ if name == "copper_golem_statue" || name.ends_with("_copper_golem_statue") => {
            Some("minecraft:copper_golem_statue")
        }
        _ => None,
    }
}
