use pumpkin_plugin_api::{
    BillboardMode, BlockDisplayEntity, DisplayEntity, DisplayTransformation, Entity, EntityType,
    InteractionEntity, ItemDisplayEntity, ItemDisplayMode, Quaternionf, TextAlignment,
    TextComponent, TextDisplayEntity, Vector3f, host::world::resolve_block_state,
};

use crate::protocol::nbt::{NbtCompound, NbtTag};

/// Parses a Minecraft entity identifier (`"minecraft:block_display"` or `"block_display"`) into a
/// Pumpkin [`EntityType`].
///
/// Time complexity: O(1).
pub fn parse_entity_type(id: &str) -> Option<EntityType> {
    let key = id.strip_prefix("minecraft:").unwrap_or(id);
    Some(match key {
        "acacia_boat" => EntityType::AcaciaBoat,
        "acacia_chest_boat" => EntityType::AcaciaChestBoat,
        "allay" => EntityType::Allay,
        "area_effect_cloud" => EntityType::AreaEffectCloud,
        "armadillo" => EntityType::Armadillo,
        "armor_stand" => EntityType::ArmorStand,
        "arrow" => EntityType::Arrow,
        "axolotl" => EntityType::Axolotl,
        "bamboo_chest_raft" => EntityType::BambooChestRaft,
        "bamboo_raft" => EntityType::BambooRaft,
        "bat" => EntityType::Bat,
        "bee" => EntityType::Bee,
        "birch_boat" => EntityType::BirchBoat,
        "birch_chest_boat" => EntityType::BirchChestBoat,
        "blaze" => EntityType::Blaze,
        "block_display" => EntityType::BlockDisplay,
        "bogged" => EntityType::Bogged,
        "breeze" => EntityType::Breeze,
        "breeze_wind_charge" => EntityType::BreezeWindCharge,
        "camel" => EntityType::Camel,
        "camel_husk" => EntityType::CamelHusk,
        "cat" => EntityType::Cat,
        "cave_spider" => EntityType::CaveSpider,
        "cherry_boat" => EntityType::CherryBoat,
        "cherry_chest_boat" => EntityType::CherryChestBoat,
        "chest_minecart" => EntityType::ChestMinecart,
        "chicken" => EntityType::Chicken,
        "cod" => EntityType::Cod,
        "command_block_minecart" => EntityType::CommandBlockMinecart,
        "copper_golem" => EntityType::CopperGolem,
        "cow" => EntityType::Cow,
        "creaking" => EntityType::Creaking,
        "creeper" => EntityType::Creeper,
        "cushion" => EntityType::Cushion,
        "dark_oak_boat" => EntityType::DarkOakBoat,
        "dark_oak_chest_boat" => EntityType::DarkOakChestBoat,
        "dolphin" => EntityType::Dolphin,
        "donkey" => EntityType::Donkey,
        "dragon_fireball" => EntityType::DragonFireball,
        "drowned" => EntityType::Drowned,
        "egg" => EntityType::Egg,
        "elder_guardian" => EntityType::ElderGuardian,
        "end_crystal" => EntityType::EndCrystal,
        "ender_dragon" => EntityType::EnderDragon,
        "ender_pearl" => EntityType::EnderPearl,
        "enderman" => EntityType::Enderman,
        "endermite" => EntityType::Endermite,
        "evoker" => EntityType::Evoker,
        "evoker_fangs" => EntityType::EvokerFangs,
        "experience_bottle" => EntityType::ExperienceBottle,
        "experience_orb" => EntityType::ExperienceOrb,
        "eye_of_ender" => EntityType::EyeOfEnder,
        "falling_block" => EntityType::FallingBlock,
        "fireball" => EntityType::Fireball,
        "firework_rocket" => EntityType::FireworkRocket,
        "fishing_bobber" => EntityType::FishingBobber,
        "fox" => EntityType::Fox,
        "frog" => EntityType::Frog,
        "frostbite" => EntityType::Frostbite,
        "furnace_minecart" => EntityType::FurnaceMinecart,
        "ghast" => EntityType::Ghast,
        "giant" => EntityType::Giant,
        "glow_item_frame" => EntityType::GlowItemFrame,
        "glow_squid" => EntityType::GlowSquid,
        "goat" => EntityType::Goat,
        "guardian" => EntityType::Guardian,
        "happy_ghast" => EntityType::HappyGhast,
        "hoglin" => EntityType::Hoglin,
        "hopper_minecart" => EntityType::HopperMinecart,
        "horse" => EntityType::Horse,
        "husk" => EntityType::Husk,
        "ice_ball" => EntityType::IceBall,
        "illusioner" => EntityType::Illusioner,
        "interaction" => EntityType::Interaction,
        "iron_golem" => EntityType::IronGolem,
        "item" => EntityType::Item,
        "item_display" => EntityType::ItemDisplay,
        "item_frame" => EntityType::ItemFrame,
        "jungle_boat" => EntityType::JungleBoat,
        "jungle_chest_boat" => EntityType::JungleChestBoat,
        "leash_knot" => EntityType::LeashKnot,
        "lightning_bolt" => EntityType::LightningBolt,
        "lingering_potion" => EntityType::LingeringPotion,
        "llama" => EntityType::Llama,
        "llama_spit" => EntityType::LlamaSpit,
        "magma_cube" => EntityType::MagmaCube,
        "mangrove_boat" => EntityType::MangroveBoat,
        "mangrove_chest_boat" => EntityType::MangroveChestBoat,
        "mannequin" => EntityType::Mannequin,
        "marker" => EntityType::Marker,
        "minecart" => EntityType::Minecart,
        "mooshroom" => EntityType::Mooshroom,
        "mule" => EntityType::Mule,
        "nautilus" => EntityType::Nautilus,
        "oak_boat" => EntityType::OakBoat,
        "oak_chest_boat" => EntityType::OakChestBoat,
        "ocelot" => EntityType::Ocelot,
        "ominous_item_spawner" => EntityType::OminousItemSpawner,
        "painting" => EntityType::Painting,
        "pale_oak_boat" => EntityType::PaleOakBoat,
        "pale_oak_chest_boat" => EntityType::PaleOakChestBoat,
        "panda" => EntityType::Panda,
        "parched" => EntityType::Parched,
        "parrot" => EntityType::Parrot,
        "phantom" => EntityType::Phantom,
        "pig" => EntityType::Pig,
        "piglin" => EntityType::Piglin,
        "piglin_brute" => EntityType::PiglinBrute,
        "pillager" => EntityType::Pillager,
        "polar_bear" => EntityType::PolarBear,
        "poplar_boat" => EntityType::PoplarBoat,
        "poplar_chest_boat" => EntityType::PoplarChestBoat,
        "pufferfish" => EntityType::Pufferfish,
        "rabbit" => EntityType::Rabbit,
        "ravager" => EntityType::Ravager,
        "salmon" => EntityType::Salmon,
        "sheep" => EntityType::Sheep,
        "shulker" => EntityType::Shulker,
        "shulker_bullet" => EntityType::ShulkerBullet,
        "silverfish" => EntityType::Silverfish,
        "skeleton" => EntityType::Skeleton,
        "skeleton_horse" => EntityType::SkeletonHorse,
        "slime" => EntityType::Slime,
        "small_fireball" => EntityType::SmallFireball,
        "sniffer" => EntityType::Sniffer,
        "snow_golem" => EntityType::SnowGolem,
        "snowball" => EntityType::Snowball,
        "spawner_minecart" => EntityType::SpawnerMinecart,
        "spectral_arrow" => EntityType::SpectralArrow,
        "spider" => EntityType::Spider,
        "splash_potion" => EntityType::SplashPotion,
        "spruce_boat" => EntityType::SpruceBoat,
        "spruce_chest_boat" => EntityType::SpruceChestBoat,
        "squid" => EntityType::Squid,
        "stray" => EntityType::Stray,
        "strider" => EntityType::Strider,
        "sulfur_cube" => EntityType::SulfurCube,
        "tadpole" => EntityType::Tadpole,
        "text_display" => EntityType::TextDisplay,
        "tnt" => EntityType::Tnt,
        "tnt_minecart" => EntityType::TntMinecart,
        "trader_llama" => EntityType::TraderLlama,
        "trident" => EntityType::Trident,
        "tropical_fish" => EntityType::TropicalFish,
        "turtle" => EntityType::Turtle,
        "vex" => EntityType::Vex,
        "villager" => EntityType::Villager,
        "vindicator" => EntityType::Vindicator,
        "wandering_trader" => EntityType::WanderingTrader,
        "warden" => EntityType::Warden,
        "wind_charge" => EntityType::WindCharge,
        "witch" => EntityType::Witch,
        "wither" => EntityType::Wither,
        "wither_skeleton" => EntityType::WitherSkeleton,
        "wither_skull" => EntityType::WitherSkull,
        "wolf" => EntityType::Wolf,
        "zoglin" => EntityType::Zoglin,
        "zombie" => EntityType::Zombie,
        "zombie_horse" => EntityType::ZombieHorse,
        "zombie_nautilus" => EntityType::ZombieNautilus,
        "zombie_villager" => EntityType::ZombieVillager,
        "zombified_piglin" => EntityType::ZombifiedPiglin,
        _ => return None,
    })
}

/// Applies supported entity and display-entity NBT fields to a Pumpkin [`Entity`].
///
/// Pumpkin 0.3.0+26.4-26.70 does not expose raw entity NBT mutation in WIT; this bridges all
/// generic flags, tags, and display/interaction entity fields that WIT supports.
///
/// Time complexity: O(k) in the number of NBT entries `k`.
pub fn apply_nbt_to_entity(entity: &Entity, nbt: &NbtCompound) {
    if let Some(v) = nbt.get_bool("Invulnerable") {
        entity.set_invulnerable(v);
    }
    if let Some(v) = nbt.get_bool("Silent") {
        entity.set_silent(v);
    }
    if let Some(v) = nbt.get_bool("NoGravity") {
        entity.set_has_gravity(!v);
    }
    if let Some(v) = nbt.get_bool("Glowing") {
        entity.set_glowing(v);
    }
    if let Some(v) = nbt.get_bool("Invisible") {
        entity.set_invisible(v);
    }
    if let Some(v) = nbt.get_bool("CustomNameVisible") {
        entity.set_custom_name_visible(v);
    }
    if let Some(name) = nbt.get_str("CustomName") {
        if name.is_empty() {
            entity.clear_custom_name();
        } else {
            entity.set_custom_name(TextComponent::text(name));
        }
    }
    if let Some(tags) = nbt.get_list("Tags") {
        for existing in entity.get_scoreboard_tags() {
            entity.remove_scoreboard_tag(&existing);
        }
        for tag in tags {
            if let Some(s) = tag.as_str() {
                entity.add_scoreboard_tag(s);
            }
        }
    }

    if let Some(display) = DisplayEntity::from_entity(entity) {
        apply_display_nbt(&display, nbt);
    }
    if let Some(block_display) = BlockDisplayEntity::from_entity(entity)
        && let Some(bs) = nbt.get_compound("block_state")
        && let Some(name) = bs.get_str("Name")
    {
        let mut props = Vec::new();
        if let Some(prop_comp) = bs.get_compound("Properties") {
            for (k, v) in prop_comp.iter() {
                if let Some(s) = v.as_str() {
                    props.push((k.to_owned(), s.to_owned()));
                }
            }
        }
        let bare = name.strip_prefix("minecraft:").unwrap_or(name);
        if let Some(state_id) =
            resolve_block_state(bare, &props).or_else(|| resolve_block_state(name, &props))
        {
            block_display.set_block_state_id(state_id);
        }
    }
    if let Some(text_display) = TextDisplayEntity::from_entity(entity) {
        if let Some(text) = nbt.get_str("text") {
            text_display.set_text(TextComponent::text(text));
        }
        if let Some(lw) = nbt.get_i32("line_width") {
            text_display.set_line_width(lw);
        }
        if let Some(bg) = nbt.get_i32("background") {
            text_display.set_background(bg);
        }
        if let Some(op) = nbt.get("text_opacity").and_then(NbtTag::as_i8) {
            text_display.set_text_opacity(op);
        }
        if let Some(v) = nbt.get_bool("shadow") {
            text_display.set_shadow(v);
        }
        if let Some(v) = nbt.get_bool("see_through") {
            text_display.set_see_through(v);
        }
        if let Some(v) = nbt.get_bool("default_background") {
            text_display.set_default_background(v);
        }
        if let Some(align) = nbt.get_str("alignment") {
            let mode = match align {
                "left" => TextAlignment::Left,
                "right" => TextAlignment::Right,
                _ => TextAlignment::Center,
            };
            text_display.set_alignment(mode);
        }
    }
    if let Some(item_display) = ItemDisplayEntity::from_entity(entity)
        && let Some(mode_str) = nbt.get_str("item_display")
    {
        let mode = match mode_str {
            "thirdperson_lefthand" => ItemDisplayMode::ThirdpersonLefthand,
            "thirdperson_righthand" => ItemDisplayMode::ThirdpersonRighthand,
            "firstperson_lefthand" => ItemDisplayMode::FirstpersonLefthand,
            "firstperson_righthand" => ItemDisplayMode::FirstpersonRighthand,
            "head" => ItemDisplayMode::Head,
            "gui" => ItemDisplayMode::Gui,
            "ground" => ItemDisplayMode::Ground,
            "fixed" => ItemDisplayMode::Fixed,
            _ => ItemDisplayMode::None,
        };
        item_display.set_item_display_mode(mode);
    }
    if let Some(interaction) = InteractionEntity::from_entity(entity) {
        if let Some(w) = nbt.get_f32("width") {
            interaction.set_width(w);
        }
        if let Some(h) = nbt.get_f32("height") {
            interaction.set_height(h);
        }
        if let Some(r) = nbt.get_bool("response") {
            interaction.set_response(r);
        }
    }
}

fn apply_display_nbt(display: &DisplayEntity, nbt: &NbtCompound) {
    if let Some(tx) = nbt.get_compound("transformation") {
        let mut current = display.get_transformation();
        if let Some(t) = read_vec3f(tx, "translation") {
            current.translation = t;
        }
        if let Some(s) = read_vec3f(tx, "scale") {
            current.scale = s;
        }
        if let Some(q) = read_quatf(tx, "left_rotation") {
            current.left_rotation = q;
        }
        if let Some(q) = read_quatf(tx, "right_rotation") {
            current.right_rotation = q;
        }
        display.set_transformation(current);
    }
    if let Some(v) = nbt.get_i32("interpolation_duration") {
        display.set_interpolation_duration(v);
    }
    if let Some(v) = nbt.get_i32("start_interpolation") {
        display.set_interpolation_start(v);
    }
    if let Some(v) = nbt.get_i32("teleport_duration") {
        display.set_teleport_duration(v);
    }
    if let Some(bb) = nbt.get_str("billboard") {
        let mode = match bb {
            "vertical" => BillboardMode::Vertical,
            "horizontal" => BillboardMode::Horizontal,
            "center" => BillboardMode::Center,
            _ => BillboardMode::Fixed,
        };
        display.set_billboard(mode);
    }
    if let Some(v) = nbt.get_f32("view_range") {
        display.set_view_range(v);
    }
    if let Some(v) = nbt.get_f32("shadow_radius") {
        display.set_shadow_radius(v);
    }
    if let Some(v) = nbt.get_f32("shadow_strength") {
        display.set_shadow_strength(v);
    }
    if let Some(v) = nbt.get_f32("width") {
        display.set_display_width(v);
    }
    if let Some(v) = nbt.get_f32("height") {
        display.set_display_height(v);
    }
    if let Some(v) = nbt.get_i32("glow_color_override") {
        display.set_glow_color_override(v);
    }
    if let Some(br) = nbt.get_compound("brightness") {
        let block = br.get_i32("block").unwrap_or(0).clamp(0, 15);
        let sky = br.get_i32("sky").unwrap_or(0).clamp(0, 15);
        display.set_brightness((block << 4) | (sky << 20));
    }
}

fn read_vec3f(c: &NbtCompound, key: &str) -> Option<Vector3f> {
    let list = c.get_list(key)?;
    if list.len() != 3 {
        return None;
    }
    Some(Vector3f {
        x: list[0].as_f32()?,
        y: list[1].as_f32()?,
        z: list[2].as_f32()?,
    })
}

fn read_quatf(c: &NbtCompound, key: &str) -> Option<Quaternionf> {
    let list = c.get_list(key)?;
    if list.len() != 4 {
        return None;
    }
    Some(Quaternionf {
        x: list[0].as_f32()?,
        y: list[1].as_f32()?,
        z: list[2].as_f32()?,
        w: list[3].as_f32()?,
    })
}

/// Converts a Pumpkin [`EntityType`] back to its `"minecraft:..."` identifier.
///
/// Time complexity: O(1).
pub fn entity_type_to_id(et: EntityType) -> String {
    let dbg = format!("{et:?}");
    let mut snake = String::with_capacity(dbg.len() + 14);
    snake.push_str("minecraft:");
    for (idx, ch) in dbg.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                snake.push('_');
            }
            snake.push(ch.to_ascii_lowercase());
        } else {
            snake.push(ch);
        }
    }
    snake
}

/// Synthesizes an [`NbtCompound`] snapshot of an [`Entity`] from Pumpkin's typed WIT getters so
/// `axiom:request_entity_data` returns usable entity/display metadata and never stalls the client.
///
/// Time complexity: O(t) in the number of scoreboard tags `t`.
pub fn synthesize_entity_nbt(entity: &Entity) -> NbtCompound {
    let mut nbt = NbtCompound::new();
    nbt.insert("id", NbtTag::String(entity_type_to_id(entity.get_type())));

    let (x, y, z) = entity.get_position();
    nbt.insert(
        "Pos",
        NbtTag::List(vec![
            NbtTag::Double(x),
            NbtTag::Double(y),
            NbtTag::Double(z),
        ]),
    );
    nbt.insert(
        "Rotation",
        NbtTag::List(vec![
            NbtTag::Float(entity.get_yaw()),
            NbtTag::Float(entity.get_pitch()),
        ]),
    );
    nbt.insert(
        "Invulnerable",
        NbtTag::Byte(i8::from(entity.is_invulnerable())),
    );
    nbt.insert("Silent", NbtTag::Byte(i8::from(entity.is_silent())));
    nbt.insert("NoGravity", NbtTag::Byte(i8::from(!entity.has_gravity())));
    nbt.insert("Glowing", NbtTag::Byte(i8::from(entity.is_glowing())));
    nbt.insert("Invisible", NbtTag::Byte(i8::from(entity.is_invisible())));
    nbt.insert(
        "CustomNameVisible",
        NbtTag::Byte(i8::from(entity.is_custom_name_visible())),
    );

    let tags = entity.get_scoreboard_tags();
    if !tags.is_empty() {
        nbt.insert(
            "Tags",
            NbtTag::List(tags.into_iter().map(NbtTag::String).collect()),
        );
    }

    if let Some(display) = DisplayEntity::from_entity(entity) {
        let DisplayTransformation {
            translation,
            scale,
            left_rotation,
            right_rotation,
        } = display.get_transformation();
        let mut tx = NbtCompound::new();
        tx.insert(
            "translation",
            NbtTag::List(vec![
                NbtTag::Float(translation.x),
                NbtTag::Float(translation.y),
                NbtTag::Float(translation.z),
            ]),
        );
        tx.insert(
            "scale",
            NbtTag::List(vec![
                NbtTag::Float(scale.x),
                NbtTag::Float(scale.y),
                NbtTag::Float(scale.z),
            ]),
        );
        tx.insert(
            "left_rotation",
            NbtTag::List(vec![
                NbtTag::Float(left_rotation.x),
                NbtTag::Float(left_rotation.y),
                NbtTag::Float(left_rotation.z),
                NbtTag::Float(left_rotation.w),
            ]),
        );
        tx.insert(
            "right_rotation",
            NbtTag::List(vec![
                NbtTag::Float(right_rotation.x),
                NbtTag::Float(right_rotation.y),
                NbtTag::Float(right_rotation.z),
                NbtTag::Float(right_rotation.w),
            ]),
        );
        nbt.insert("transformation", NbtTag::Compound(tx));
        nbt.insert(
            "interpolation_duration",
            NbtTag::Int(display.get_interpolation_duration()),
        );
        nbt.insert(
            "start_interpolation",
            NbtTag::Int(display.get_interpolation_start()),
        );
        nbt.insert(
            "teleport_duration",
            NbtTag::Int(display.get_teleport_duration()),
        );
        let bb = match display.get_billboard() {
            BillboardMode::Fixed => "fixed",
            BillboardMode::Vertical => "vertical",
            BillboardMode::Horizontal => "horizontal",
            BillboardMode::Center => "center",
        };
        nbt.insert("billboard", NbtTag::String(bb.to_owned()));
        nbt.insert("view_range", NbtTag::Float(display.get_view_range()));
        nbt.insert("shadow_radius", NbtTag::Float(display.get_shadow_radius()));
        nbt.insert(
            "shadow_strength",
            NbtTag::Float(display.get_shadow_strength()),
        );
        nbt.insert("width", NbtTag::Float(display.get_display_width()));
        nbt.insert("height", NbtTag::Float(display.get_display_height()));
        nbt.insert(
            "glow_color_override",
            NbtTag::Int(display.get_glow_color_override()),
        );
        let packed_br = display.get_brightness();
        if packed_br >= 0 {
            let mut br = NbtCompound::new();
            br.insert("block", NbtTag::Int((packed_br >> 4) & 0x0F));
            br.insert("sky", NbtTag::Int((packed_br >> 20) & 0x0F));
            nbt.insert("brightness", NbtTag::Compound(br));
        }
    }

    if let Some(interaction) = InteractionEntity::from_entity(entity) {
        nbt.insert("width", NbtTag::Float(interaction.get_width()));
        nbt.insert("height", NbtTag::Float(interaction.get_height()));
        nbt.insert(
            "response",
            NbtTag::Byte(i8::from(interaction.get_response())),
        );
    }

    nbt
}
