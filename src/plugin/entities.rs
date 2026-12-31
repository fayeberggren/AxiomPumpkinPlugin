use pumpkin_plugin_api::{
    BillboardMode, BlockDisplayEntity, DisplayEntity, DisplayTransformation, Entity, EntityType,
    InteractionEntity, ItemDisplayEntity, ItemDisplayMode, Quaternionf, TextAlignment,
    TextComponent, TextDisplayEntity, Vector3f,
};

use crate::plugin::state::resolve_block_state_any;
use crate::protocol::nbt::{NbtCompound, NbtTag};

macro_rules! define_entity_types {
    ($($name:literal => $variant:ident,)*) => {
        /// Strictly sorted bare Minecraft registry keys matching Pumpkin's `EntityType` enum order.
        const ENTITY_NAMES: crate::PackedStrTable = crate::packed_str_table![$($name),*];
        const ENTITY_VARIANTS: &[EntityType] = &[$(EntityType::$variant),*];
    };
}

define_entity_types! {
    "acacia_boat" => AcaciaBoat,
    "acacia_chest_boat" => AcaciaChestBoat,
    "allay" => Allay,
    "area_effect_cloud" => AreaEffectCloud,
    "armadillo" => Armadillo,
    "armor_stand" => ArmorStand,
    "arrow" => Arrow,
    "axolotl" => Axolotl,
    "bamboo_chest_raft" => BambooChestRaft,
    "bamboo_raft" => BambooRaft,
    "bat" => Bat,
    "bee" => Bee,
    "birch_boat" => BirchBoat,
    "birch_chest_boat" => BirchChestBoat,
    "blaze" => Blaze,
    "block_display" => BlockDisplay,
    "bogged" => Bogged,
    "breeze" => Breeze,
    "breeze_wind_charge" => BreezeWindCharge,
    "camel" => Camel,
    "camel_husk" => CamelHusk,
    "cat" => Cat,
    "cave_spider" => CaveSpider,
    "cherry_boat" => CherryBoat,
    "cherry_chest_boat" => CherryChestBoat,
    "chest_minecart" => ChestMinecart,
    "chicken" => Chicken,
    "cod" => Cod,
    "command_block_minecart" => CommandBlockMinecart,
    "copper_golem" => CopperGolem,
    "cow" => Cow,
    "creaking" => Creaking,
    "creeper" => Creeper,
    "cushion" => Cushion,
    "dark_oak_boat" => DarkOakBoat,
    "dark_oak_chest_boat" => DarkOakChestBoat,
    "dolphin" => Dolphin,
    "donkey" => Donkey,
    "dragon_fireball" => DragonFireball,
    "drowned" => Drowned,
    "egg" => Egg,
    "elder_guardian" => ElderGuardian,
    "end_crystal" => EndCrystal,
    "ender_dragon" => EnderDragon,
    "ender_pearl" => EnderPearl,
    "enderman" => Enderman,
    "endermite" => Endermite,
    "evoker" => Evoker,
    "evoker_fangs" => EvokerFangs,
    "experience_bottle" => ExperienceBottle,
    "experience_orb" => ExperienceOrb,
    "eye_of_ender" => EyeOfEnder,
    "falling_block" => FallingBlock,
    "fireball" => Fireball,
    "firework_rocket" => FireworkRocket,
    "fishing_bobber" => FishingBobber,
    "fox" => Fox,
    "frog" => Frog,
    "frostbite" => Frostbite,
    "furnace_minecart" => FurnaceMinecart,
    "ghast" => Ghast,
    "giant" => Giant,
    "glow_item_frame" => GlowItemFrame,
    "glow_squid" => GlowSquid,
    "goat" => Goat,
    "guardian" => Guardian,
    "happy_ghast" => HappyGhast,
    "hoglin" => Hoglin,
    "hopper_minecart" => HopperMinecart,
    "horse" => Horse,
    "husk" => Husk,
    "ice_ball" => IceBall,
    "illusioner" => Illusioner,
    "interaction" => Interaction,
    "iron_golem" => IronGolem,
    "item" => Item,
    "item_display" => ItemDisplay,
    "item_frame" => ItemFrame,
    "jungle_boat" => JungleBoat,
    "jungle_chest_boat" => JungleChestBoat,
    "leash_knot" => LeashKnot,
    "lightning_bolt" => LightningBolt,
    "lingering_potion" => LingeringPotion,
    "llama" => Llama,
    "llama_spit" => LlamaSpit,
    "magma_cube" => MagmaCube,
    "mangrove_boat" => MangroveBoat,
    "mangrove_chest_boat" => MangroveChestBoat,
    "mannequin" => Mannequin,
    "marker" => Marker,
    "minecart" => Minecart,
    "mooshroom" => Mooshroom,
    "mule" => Mule,
    "nautilus" => Nautilus,
    "oak_boat" => OakBoat,
    "oak_chest_boat" => OakChestBoat,
    "ocelot" => Ocelot,
    "ominous_item_spawner" => OminousItemSpawner,
    "painting" => Painting,
    "pale_oak_boat" => PaleOakBoat,
    "pale_oak_chest_boat" => PaleOakChestBoat,
    "panda" => Panda,
    "parched" => Parched,
    "parrot" => Parrot,
    "phantom" => Phantom,
    "pig" => Pig,
    "piglin" => Piglin,
    "piglin_brute" => PiglinBrute,
    "pillager" => Pillager,
    "player" => Player,
    "polar_bear" => PolarBear,
    "poplar_boat" => PoplarBoat,
    "poplar_chest_boat" => PoplarChestBoat,
    "pufferfish" => Pufferfish,
    "rabbit" => Rabbit,
    "ravager" => Ravager,
    "salmon" => Salmon,
    "sheep" => Sheep,
    "shulker" => Shulker,
    "shulker_bullet" => ShulkerBullet,
    "silverfish" => Silverfish,
    "skeleton" => Skeleton,
    "skeleton_horse" => SkeletonHorse,
    "slime" => Slime,
    "small_fireball" => SmallFireball,
    "sniffer" => Sniffer,
    "snow_golem" => SnowGolem,
    "snowball" => Snowball,
    "spawner_minecart" => SpawnerMinecart,
    "spectral_arrow" => SpectralArrow,
    "spider" => Spider,
    "splash_potion" => SplashPotion,
    "spruce_boat" => SpruceBoat,
    "spruce_chest_boat" => SpruceChestBoat,
    "squid" => Squid,
    "stray" => Stray,
    "strider" => Strider,
    "sulfur_cube" => SulfurCube,
    "tadpole" => Tadpole,
    "text_display" => TextDisplay,
    "tnt" => Tnt,
    "tnt_minecart" => TntMinecart,
    "trader_llama" => TraderLlama,
    "trident" => Trident,
    "tropical_fish" => TropicalFish,
    "turtle" => Turtle,
    "vex" => Vex,
    "villager" => Villager,
    "vindicator" => Vindicator,
    "wandering_trader" => WanderingTrader,
    "warden" => Warden,
    "wind_charge" => WindCharge,
    "witch" => Witch,
    "wither" => Wither,
    "wither_skeleton" => WitherSkeleton,
    "wither_skull" => WitherSkull,
    "wolf" => Wolf,
    "zoglin" => Zoglin,
    "zombie" => Zombie,
    "zombie_horse" => ZombieHorse,
    "zombie_nautilus" => ZombieNautilus,
    "zombie_villager" => ZombieVillager,
    "zombified_piglin" => ZombifiedPiglin,
}

/// Parses a Minecraft entity identifier (`"minecraft:block_display"` or `"block_display"`) into a
/// non-player Pumpkin [`EntityType`].
///
/// Time complexity: O(log E) via binary search over `ENTITY_NAMES` (`E = 163`).
pub fn parse_entity_type(id: &str) -> Option<EntityType> {
    let key = id.strip_prefix("minecraft:").unwrap_or(id);
    let idx = ENTITY_NAMES.binary_search(key).ok()?;
    let variant = ENTITY_VARIANTS[idx];
    (variant != EntityType::Player).then_some(variant)
}

/// Returns the bare Minecraft registry key (`"block_display"`, `"player"`, …) for `et`.
///
/// Time complexity: O(1) direct index into `ENTITY_NAMES`.
pub fn entity_type_key(et: EntityType) -> &'static str {
    ENTITY_NAMES.get(et as usize).unwrap_or("unknown")
}

/// Converts a Pumpkin [`EntityType`] back to its `"minecraft:..."` identifier.
///
/// Time complexity: O(1).
pub fn entity_type_to_id(et: EntityType) -> String {
    let key = entity_type_key(et);
    let mut out = String::with_capacity("minecraft:".len() + key.len());
    out.push_str("minecraft:");
    out.push_str(key);
    out
}

/// Applies supported entity and display-entity NBT fields to a Pumpkin [`Entity`].
///
/// Uses the already-known `entity_type` to skip irrelevant display/interaction WIT conversions
/// on every manipulation packet.
///
/// Time complexity: O(k) in the number of NBT entries `k`.
pub fn apply_nbt_to_entity(entity: &Entity, entity_type: EntityType, nbt: &NbtCompound) {
    if nbt.is_empty() {
        return;
    }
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

    match entity_type {
        EntityType::BlockDisplay | EntityType::TextDisplay | EntityType::ItemDisplay => {
            if let Some(display) = DisplayEntity::from_entity(entity) {
                apply_display_nbt(&display, nbt);
            }
            match entity_type {
                EntityType::BlockDisplay => {
                    if let Some(bs) = nbt.get_compound("block_state")
                        && let Some(name) = bs.get_str("Name")
                        && let Some(block_display) = BlockDisplayEntity::from_entity(entity)
                    {
                        let props: Vec<(String, String)> = bs
                            .get_compound("Properties")
                            .map(|c| {
                                c.iter()
                                    .filter_map(|(k, v)| {
                                        v.as_str().map(|s| (k.to_owned(), s.to_owned()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if let Some(state_id) = resolve_block_state_any(name, &props) {
                            block_display.set_block_state_id(state_id);
                        }
                    }
                }
                EntityType::TextDisplay => {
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
                            text_display.set_alignment(match align {
                                "left" => TextAlignment::Left,
                                "right" => TextAlignment::Right,
                                _ => TextAlignment::Center,
                            });
                        }
                    }
                }
                EntityType::ItemDisplay => {
                    if let Some(mode_str) = nbt.get_str("item_display")
                        && let Some(item_display) = ItemDisplayEntity::from_entity(entity)
                    {
                        item_display.set_item_display_mode(match mode_str {
                            "thirdperson_lefthand" => ItemDisplayMode::ThirdpersonLefthand,
                            "thirdperson_righthand" => ItemDisplayMode::ThirdpersonRighthand,
                            "firstperson_lefthand" => ItemDisplayMode::FirstpersonLefthand,
                            "firstperson_righthand" => ItemDisplayMode::FirstpersonRighthand,
                            "head" => ItemDisplayMode::Head,
                            "gui" => ItemDisplayMode::Gui,
                            "ground" => ItemDisplayMode::Ground,
                            "fixed" => ItemDisplayMode::Fixed,
                            _ => ItemDisplayMode::None,
                        });
                    }
                }
                _ => {}
            }
        }
        EntityType::Interaction => {
            if let Some(interaction) = InteractionEntity::from_entity(entity) {
                if let Some(w) = nbt.get_f32("width").filter(|v| v.is_finite()) {
                    interaction.set_width(w);
                }
                if let Some(h) = nbt.get_f32("height").filter(|v| v.is_finite()) {
                    interaction.set_height(h);
                }
                if let Some(r) = nbt.get_bool("response") {
                    interaction.set_response(r);
                }
            }
        }
        _ => {}
    }
}

fn apply_display_nbt(display: &DisplayEntity, nbt: &NbtCompound) {
    if let Some(tx) = nbt.get_compound("transformation") {
        let tr = read_f32_arr::<3>(tx, "translation");
        let sc = read_f32_arr::<3>(tx, "scale");
        let lr = read_f32_arr::<4>(tx, "left_rotation");
        let rr = read_f32_arr::<4>(tx, "right_rotation");
        // Skip the host `get_transformation()` WIT read when all 4 components are supplied.
        let next = if let (
            Some([tx, ty, tz]),
            Some([sx, sy, sz]),
            Some([lx, ly, lz, lw]),
            Some([rx, ry, rz, rw]),
        ) = (tr, sc, lr, rr)
        {
            DisplayTransformation {
                translation: Vector3f {
                    x: tx,
                    y: ty,
                    z: tz,
                },
                scale: Vector3f {
                    x: sx,
                    y: sy,
                    z: sz,
                },
                left_rotation: Quaternionf {
                    x: lx,
                    y: ly,
                    z: lz,
                    w: lw,
                },
                right_rotation: Quaternionf {
                    x: rx,
                    y: ry,
                    z: rz,
                    w: rw,
                },
            }
        } else {
            let mut current = display.get_transformation();
            if let Some([x, y, z]) = tr {
                current.translation = Vector3f { x, y, z };
            }
            if let Some([x, y, z]) = sc {
                current.scale = Vector3f { x, y, z };
            }
            if let Some([x, y, z, w]) = lr {
                current.left_rotation = Quaternionf { x, y, z, w };
            }
            if let Some([x, y, z, w]) = rr {
                current.right_rotation = Quaternionf { x, y, z, w };
            }
            current
        };
        display.set_transformation(next);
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
        display.set_billboard(match bb {
            "vertical" => BillboardMode::Vertical,
            "horizontal" => BillboardMode::Horizontal,
            "center" => BillboardMode::Center,
            _ => BillboardMode::Fixed,
        });
    }
    if let Some(v) = nbt.get_f32("view_range").filter(|v| v.is_finite()) {
        display.set_view_range(v);
    }
    if let Some(v) = nbt.get_f32("shadow_radius").filter(|v| v.is_finite()) {
        display.set_shadow_radius(v);
    }
    if let Some(v) = nbt.get_f32("shadow_strength").filter(|v| v.is_finite()) {
        display.set_shadow_strength(v);
    }
    if let Some(v) = nbt.get_f32("width").filter(|v| v.is_finite()) {
        display.set_display_width(v);
    }
    if let Some(v) = nbt.get_f32("height").filter(|v| v.is_finite()) {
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

fn read_f32_arr<const N: usize>(c: &NbtCompound, key: &str) -> Option<[f32; N]> {
    let list = c.get_list(key)?;
    if list.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (slot, tag) in out.iter_mut().zip(list) {
        let v = tag.as_f32()?;
        if !v.is_finite() {
            return None;
        }
        *slot = v;
    }
    Some(out)
}

fn f32_list(vals: &[f32]) -> NbtTag {
    NbtTag::List(vals.iter().copied().map(NbtTag::Float).collect())
}

fn insert_bool(nbt: &mut NbtCompound, key: &str, value: bool) {
    nbt.insert(key, NbtTag::Byte(i8::from(value)));
}

/// Synthesizes an [`NbtCompound`] snapshot of an [`Entity`] from Pumpkin's typed WIT getters so
/// `axiom:request_entity_data` returns usable entity/display metadata and never stalls the client.
///
/// Time complexity: O(t) in the number of scoreboard tags `t`.
pub fn synthesize_entity_nbt(entity: &Entity, entity_type: EntityType) -> NbtCompound {
    let mut nbt = NbtCompound::new();
    nbt.insert("id", NbtTag::String(entity_type_to_id(entity_type)));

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
        f32_list(&[entity.get_yaw(), entity.get_pitch()]),
    );
    insert_bool(&mut nbt, "Invulnerable", entity.is_invulnerable());
    insert_bool(&mut nbt, "Silent", entity.is_silent());
    insert_bool(&mut nbt, "NoGravity", !entity.has_gravity());
    insert_bool(&mut nbt, "Glowing", entity.is_glowing());
    insert_bool(&mut nbt, "Invisible", entity.is_invisible());
    insert_bool(
        &mut nbt,
        "CustomNameVisible",
        entity.is_custom_name_visible(),
    );

    let tags = entity.get_scoreboard_tags();
    if !tags.is_empty() {
        nbt.insert(
            "Tags",
            NbtTag::List(tags.into_iter().map(NbtTag::String).collect()),
        );
    }

    if matches!(
        entity_type,
        EntityType::BlockDisplay | EntityType::TextDisplay | EntityType::ItemDisplay
    ) && let Some(display) = DisplayEntity::from_entity(entity)
    {
        let DisplayTransformation {
            translation: t,
            scale: s,
            left_rotation: lr,
            right_rotation: rr,
        } = display.get_transformation();
        let mut tx = NbtCompound::new();
        tx.insert("translation", f32_list(&[t.x, t.y, t.z]));
        tx.insert("scale", f32_list(&[s.x, s.y, s.z]));
        tx.insert("left_rotation", f32_list(&[lr.x, lr.y, lr.z, lr.w]));
        tx.insert("right_rotation", f32_list(&[rr.x, rr.y, rr.z, rr.w]));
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

    if entity_type == EntityType::Interaction
        && let Some(interaction) = InteractionEntity::from_entity(entity)
    {
        nbt.insert("width", NbtTag::Float(interaction.get_width()));
        nbt.insert("height", NbtTag::Float(interaction.get_height()));
        insert_bool(&mut nbt, "response", interaction.get_response());
    }

    nbt
}
