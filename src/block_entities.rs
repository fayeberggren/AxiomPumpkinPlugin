/// Total biome count in Minecraft 26.4 / Pumpkin 0.3.0+26.4-26.70.
pub const BIOME_COUNT: usize = 68;

/// Ordered table of Minecraft 26.4 biome registry paths whose index matches Pumpkin's `Biome.id` (0..67).
pub const BIOME_REGISTRY_PATHS: [&str; BIOME_COUNT] = [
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
        .binary_search(&path)
        .ok()
        .map(|idx| idx as u8)
}

/// Maps a vanilla block registry name (with or without `"minecraft:"`) to its block entity ID
/// supported by Pumpkin's `World::set_block_entity_nbt`.
///
/// Time complexity: O(1).
pub fn block_entity_id_for_block(block_name: &str) -> Option<&'static str> {
    let name = block_name.strip_prefix("minecraft:").unwrap_or(block_name);
    match name {
        "barrel" => Some("minecraft:barrel"),
        "beacon" => Some("minecraft:beacon"),
        "beehive" | "bee_nest" => Some("minecraft:beehive"),
        "bell" => Some("minecraft:bell"),
        "blast_furnace" => Some("minecraft:blast_furnace"),
        "brewing_stand" => Some("minecraft:brewing_stand"),
        "suspicious_sand" | "suspicious_gravel" => Some("minecraft:brushable_block"),
        "calibrated_sculk_sensor" => Some("minecraft:calibrated_sculk_sensor"),
        "campfire" | "soul_campfire" => Some("minecraft:campfire"),
        "chest" => Some("minecraft:chest"),
        "chiseled_bookshelf" => Some("minecraft:chiseled_bookshelf"),
        "command_block" | "repeating_command_block" | "chain_command_block" => {
            Some("minecraft:command_block")
        }
        "comparator" => Some("minecraft:comparator"),
        "conduit" => Some("minecraft:conduit"),
        "crafter" => Some("minecraft:crafter"),
        "creaking_heart" => Some("minecraft:creaking_heart"),
        "daylight_detector" => Some("minecraft:daylight_detector"),
        "decorated_pot" => Some("minecraft:decorated_pot"),
        "dispenser" => Some("minecraft:dispenser"),
        "dropper" => Some("minecraft:dropper"),
        "enchanting_table" => Some("minecraft:enchanting_table"),
        "end_gateway" => Some("minecraft:end_gateway"),
        "end_portal" => Some("minecraft:end_portal"),
        "ender_chest" => Some("minecraft:ender_chest"),
        "furnace" => Some("minecraft:furnace"),
        "hopper" => Some("minecraft:hopper"),
        "jigsaw" => Some("minecraft:jigsaw"),
        "jukebox" => Some("minecraft:jukebox"),
        "lectern" => Some("minecraft:lectern"),
        "spawner" => Some("minecraft:mob_spawner"),
        "moving_piston" => Some("minecraft:piston"),
        "sculk_catalyst" => Some("minecraft:sculk_catalyst"),
        "sculk_sensor" => Some("minecraft:sculk_sensor"),
        "sculk_shrieker" => Some("minecraft:sculk_shrieker"),
        "smoker" => Some("minecraft:smoker"),
        "structure_block" => Some("minecraft:structure_block"),
        "test_block" => Some("minecraft:test_block"),
        "test_instance_block" => Some("minecraft:test_instance_block"),
        "trapped_chest" => Some("minecraft:trapped_chest"),
        "trial_spawner" => Some("minecraft:trial_spawner"),
        "vault" => Some("minecraft:vault"),
        "potent_sulfur" => Some("minecraft:potent_sulfur"),
        _ if name.ends_with("_bed") => Some("minecraft:bed"),
        _ if name.ends_with("_banner") => Some("minecraft:banner"),
        _ if name == "shulker_box" || name.ends_with("_shulker_box") => {
            Some("minecraft:shulker_box")
        }
        _ if name.ends_with("_hanging_sign") => Some("minecraft:hanging_sign"),
        _ if name.ends_with("_sign") => Some("minecraft:sign"),
        _ if name.ends_with("_skull") || name.ends_with("_head") => Some("minecraft:skull"),
        _ if name.ends_with("_shelf") || name == "shelf" => Some("minecraft:shelf"),
        _ if name.contains("copper_golem_statue") => Some("minecraft:copper_golem_statue"),
        _ => None,
    }
}
