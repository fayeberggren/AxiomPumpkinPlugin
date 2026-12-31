use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};

use axiom_pumpkin_plugin::{
    annotations::{
        AnnotationData, AnnotationUpdateAction, WorldAnnotations, decode_annotation_updates,
        encode_annotation_updates,
    },
    block_entities::{
        BIOME_COUNT, BIOME_REGISTRY_PATHS, biome_id_from_identifier, block_entity_id_for_block,
    },
    blueprints::{
        BlockStateDesc, BlueprintHeader, RawBlueprint, decode_bp_file, encode_bp_file,
        encode_s2c_blueprint_manifest, read_bp_manifest_entry, sanitize_blueprint_relative_path,
    },
    config::{AxiomConfig, CompiledConfig},
    permissions::{AxiomPermission, build_restriction_snapshot, evaluate_permission},
    protocol::{
        API_VERSION, BlockPos, BufReader, BufWriter, MIN_POSITION_LONG, PROTOCOL_VERSION,
        TUNNEL_BUFFER_FLAG_FIRST, TUNNEL_BUFFER_FLAG_LAST, TUNNEL_PACKET_FLAG_ZSTD_COMPRESSED,
        Uuid, c2s,
        nbt::{
            NbtCompound, NbtTag, merge_axiom_nbt, read_named_compound, read_unnamed_compound,
            sanitize_entity_nbt, write_named_compound, write_unnamed_compound,
        },
        packets::{
            BufferPayload, C2sHello, C2sManipulateEntity, C2sRequestChunkData, C2sSetBlock,
            C2sSetBuffer, C2sSpawnEntity, C2sTickBlocks, CompressedBlockEntity,
            PassengerManipulation, TickBlocksSelection, encode_raw_block_changed_ack,
            encode_raw_chunks_biomes, encode_s2c_chunk_responses, encode_s2c_enable,
            encode_s2c_entity_responses, encode_s2c_restrictions,
        },
        palette::{BLOCK_SECTION_SIZE, PalettedSection, block_section_index},
    },
    rate_limit::DispatchRateLimiter,
    tunnel::TunnelAssembler,
};

#[test]
fn block_pos_packing_matches_minecraft_and_sentinel() {
    assert_eq!(
        BlockPos::new(-33_554_432, -2048, -33_554_432).as_long(),
        MIN_POSITION_LONG
    );
    for pos in [
        BlockPos::new(0, 0, 0),
        BlockPos::new(12345, -64, -98765),
        BlockPos::new(-33_554_431, 2047, 33_554_431),
        BlockPos::new(33_554_431, -2047, -33_554_431),
        BlockPos::new(-1, -1, -1),
    ] {
        assert_eq!(BlockPos::from_long(pos.as_long()), pos);
    }
}

#[test]
fn varint_and_wire_primitives_roundtrip_and_reject_trailing() {
    let mut w = BufWriter::new();
    for v in [0, 1, 127, 128, 16383, 16384, -1, i32::MIN, i32::MAX] {
        w.write_varint(v);
    }
    w.write_string("axiom:set_buffer");
    let id = Uuid::from_u64_pair(0x0123_4567_89ab_cdef, 0xfedc_ba98_7654_3210);
    w.write_uuid(id);
    w.write_u8(42); // trailing byte

    let bytes = w.into_bytes();
    let mut r = BufReader::new(&bytes);
    for expected in [0, 1, 127, 128, 16383, 16384, -1, i32::MIN, i32::MAX] {
        assert_eq!(r.read_varint().unwrap(), expected);
    }
    assert_eq!(r.read_string(64).unwrap(), "axiom:set_buffer");
    assert_eq!(r.read_uuid().unwrap(), id);
    assert!(r.ensure_fully_read().is_err());
    assert_eq!(r.read_u8().unwrap(), 42);
    assert!(r.ensure_fully_read().is_ok());
}

#[test]
fn nbt_named_unnamed_merge_and_sanitization() {
    let mut inner = NbtCompound::new();
    inner.insert("keep", NbtTag::Int(7));
    inner.insert("remove_me", NbtTag::String("bye".into()));

    let mut root = NbtCompound::new();
    root.insert("id", NbtTag::String("minecraft:armor_stand".into()));
    root.insert("Byte", NbtTag::Byte(-5));
    root.insert("Short", NbtTag::Short(1234));
    root.insert("Long", NbtTag::Long(-987_654_321_000));
    root.insert("Float", NbtTag::Float(1.5));
    root.insert("Double", NbtTag::Double(-2.25));
    root.insert("ByteArr", NbtTag::ByteArray(vec![1, -2, 3]));
    root.insert("IntArr", NbtTag::IntArray(vec![10, -20]));
    root.insert("LongArr", NbtTag::LongArray(vec![100, -200]));
    root.insert("Sub", NbtTag::Compound(inner));
    root.insert(
        "Tags",
        NbtTag::List(vec![NbtTag::String("a".into()), NbtTag::String("b".into())]),
    );

    // Named round-trip
    let mut w = BufWriter::new();
    write_named_compound(&mut w, &root);
    let named_bytes = w.into_bytes();
    let mut r = BufReader::new(&named_bytes);
    assert_eq!(read_named_compound(&mut r, 1024 * 1024).unwrap(), root);
    assert!(r.ensure_fully_read().is_ok());

    // Unnamed round-trip
    let mut w2 = BufWriter::new();
    write_unnamed_compound(&mut w2, Some(&root));
    let unnamed_bytes = w2.into_bytes();
    let mut r2 = BufReader::new(&unnamed_bytes);
    assert_eq!(
        read_unnamed_compound(&mut r2, 1024 * 1024).unwrap(),
        Some(root.clone())
    );
    assert!(r2.ensure_fully_read().is_ok());

    // Axiom merge semantics: empty compound deletes key, "axiom:modify" replaces compound
    let mut delta = NbtCompound::new();
    delta.insert("Byte", NbtTag::Compound(NbtCompound::new())); // delete
    let mut replacement = NbtCompound::new();
    replacement.insert("axiom:modify", NbtTag::Byte(1));
    replacement.insert("fresh", NbtTag::Int(99));
    delta.insert("Sub", NbtTag::Compound(replacement));
    let mut merged = root.clone();
    merge_axiom_nbt(&mut merged, &delta);
    assert!(!merged.contains("Byte"));
    let sub = merged.get_compound("Sub").unwrap();
    assert!(!sub.contains("keep"));
    assert!(!sub.contains("axiom:modify"));
    assert_eq!(sub.get_i32("fresh"), Some(99));

    // Sanitization retains allowed keys & strips unknown keys recursively through Passengers
    let mut passenger = NbtCompound::new();
    passenger.insert("id", NbtTag::String("minecraft:text_display".into()));
    passenger.insert("Command", NbtTag::String("/op evil".into()));
    passenger.insert("text", NbtTag::String("hello".into()));
    let mut ent = NbtCompound::new();
    ent.insert("id", NbtTag::String("minecraft:armor_stand".into()));
    ent.insert("Command", NbtTag::String("/stop".into()));
    ent.insert("Silent", NbtTag::Byte(1));
    ent.insert(
        "Passengers",
        NbtTag::List(vec![NbtTag::Compound(passenger)]),
    );
    sanitize_entity_nbt(&mut ent);
    assert!(ent.contains("id"));
    assert!(ent.contains("Silent"));
    assert!(!ent.contains("Command"));
    let p = ent.get_list("Passengers").unwrap()[0]
        .as_compound()
        .unwrap();
    assert!(p.contains("text"));
    assert!(!p.contains("Command"));
}

#[test]
fn zstd_block_entity_interop_with_reference_zstd_cli() {
    let mut sign = NbtCompound::new();
    sign.insert("is_waxed", NbtTag::Byte(1));
    sign.insert("CustomName", NbtTag::String("Test Sign".into()));
    let mut items = Vec::new();
    for slot in 0..27i8 {
        let mut item = NbtCompound::new();
        item.insert("Slot", NbtTag::Byte(slot));
        item.insert("id", NbtTag::String("minecraft:stone".into()));
        item.insert("count", NbtTag::Int(64));
        items.push(NbtTag::Compound(item));
    }
    sign.insert("Items", NbtTag::List(items));

    // 1. Our encoder -> our decoder
    let compressed = CompressedBlockEntity::compress(&sign);
    assert_eq!(compressed.compression_dict, 0);
    let roundtrip = compressed.decompress(1024 * 1024).unwrap();
    assert_eq!(roundtrip, sign);

    // 2. Our encoder -> real C `/usr/bin/zstd -d -D assets/block_entities_v1.dict`
    let dict_path = format!(
        "{}/assets/block_entities_v1.dict",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut child = Command::new("zstd")
        .args(["-d", "-c", "-D", &dict_path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("system zstd CLI required for interop test");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(&compressed.compressed)
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "zstd CLI failed to decode our frame: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout.len(), compressed.original_size as usize);
    let mut r = BufReader::new(&out.stdout);
    assert_eq!(read_named_compound(&mut r, 1024 * 1024).unwrap(), sign);

    // 3. Real C `/usr/bin/zstd -D assets/block_entities_v1.dict` -> our decoder
    let mut raw_nbt = BufWriter::new();
    write_named_compound(&mut raw_nbt, &sign);
    let raw_bytes = raw_nbt.into_bytes();

    let mut enc = Command::new("zstd")
        .args(["-c", "-D", &dict_path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    enc.stdin.as_mut().unwrap().write_all(&raw_bytes).unwrap();
    let enc_out = enc.wait_with_output().unwrap();
    assert!(enc_out.status.success());

    let from_cli = CompressedBlockEntity {
        original_size: raw_bytes.len() as i32,
        compression_dict: 0,
        compressed: enc_out.stdout,
    };
    assert_eq!(from_cli.decompress(1024 * 1024).unwrap(), sign);
}

#[test]
fn tunnel_multipart_and_zstd_decompression_with_real_zstd() {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut payload = Vec::with_capacity(40_000);
    for _ in 0..40_000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        payload.push((state >> 56) as u8);
    }
    let mut enc = Command::new("zstd")
        .args(["-c"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    enc.stdin.as_mut().unwrap().write_all(&payload).unwrap();
    let compressed = enc.wait_with_output().unwrap().stdout;

    let mut inner = BufWriter::new();
    inner.write_string(c2s::SET_BUFFER);
    inner.write_i32(payload.len() as i32);
    inner.write_u8(TUNNEL_PACKET_FLAG_ZSTD_COMPRESSED);
    inner.write_bytes(&compressed);
    let inner_bytes = inner.into_bytes();

    let mut assembler = TunnelAssembler::new();
    let split = 100usize;
    let chunks: Vec<&[u8]> = inner_bytes.chunks(split).collect();
    assert!(chunks.len() >= 2);

    let mut result = None;
    for (i, chunk) in chunks.iter().enumerate() {
        let mut flags = 0u8;
        if i == 0 {
            flags |= TUNNEL_BUFFER_FLAG_FIRST;
        }
        if i + 1 == chunks.len() {
            flags |= TUNNEL_BUFFER_FLAG_LAST;
        }
        let mut frag = Vec::with_capacity(1 + chunk.len());
        frag.push(flags);
        frag.extend_from_slice(chunk);
        result = assembler.push_fragment(&frag, 2 * 1024 * 1024).unwrap();
    }

    let pkt = result.expect("tunnel should finish on LAST");
    assert_eq!(pkt.channel, c2s::SET_BUFFER);
    assert_eq!(pkt.payload, payload);

    // Continuation without FIRST must fail
    let mut bad = TunnelAssembler::new();
    assert!(bad.push_fragment(&[0, 1, 2, 3], 1024).is_err());
}

#[test]
fn paletted_section_all_modes_and_section_biomes() {
    let max_states = 30_000usize;

    // Single-value
    let single = PalettedSection::filled(BLOCK_SECTION_SIZE, 42);
    let mut w = BufWriter::new();
    single.write_blocks(&mut w, max_states);
    let b = w.into_bytes();
    assert_eq!(b[0], 0); // bits_per_entry == 0
    let mut r = BufReader::new(&b);
    assert_eq!(
        PalettedSection::read_blocks(&mut r, max_states).unwrap(),
        single
    );
    assert!(r.ensure_fully_read().is_ok());

    // Indirect 4-bit (3 distinct values)
    let mut ind4 = PalettedSection::filled(BLOCK_SECTION_SIZE, 0);
    ind4.make_dense_mut()[block_section_index(3, 5, 7)] = 1;
    ind4.make_dense_mut()[block_section_index(15, 15, 15)] = 999;
    let mut w = BufWriter::new();
    ind4.write_blocks(&mut w, max_states);
    let b = w.into_bytes();
    assert_eq!(b[0], 4);
    let mut r = BufReader::new(&b);
    assert_eq!(
        PalettedSection::read_blocks(&mut r, max_states).unwrap(),
        ind4
    );
    assert!(r.ensure_fully_read().is_ok());

    // Direct (>256 distinct values)
    let direct =
        PalettedSection::from_dense((0..BLOCK_SECTION_SIZE).map(|i| (i % 400) as u32).collect());
    let mut w = BufWriter::new();
    direct.write_blocks(&mut w, max_states);
    let b = w.into_bytes();
    assert_eq!(b[0], 15); // ceil(log2(30000)) = 15
    let mut r = BufReader::new(&b);
    assert_eq!(
        PalettedSection::read_blocks(&mut r, max_states).unwrap(),
        direct
    );
    assert!(r.ensure_fully_read().is_ok());

    // Out-of-range block state ID is rejected (prevents WASM host trap)
    let mut bad_w = BufWriter::new();
    bad_w.write_u8(0);
    bad_w.write_varint(max_states as i32);
    let bad_b = bad_w.into_bytes();
    assert!(PalettedSection::read_blocks(&mut BufReader::new(&bad_b), max_states).is_err());

    // 16x16x16 SectionBiomePalette inside CChunksBiomes (ChunkPos.asLong = (z << 32) | (x as u32))
    let mut biome_sec = PalettedSection::filled(BLOCK_SECTION_SIZE, 42); // plains
    biome_sec.make_dense_mut()[0] = 15; // desert
    let raw = encode_raw_chunks_biomes(&[(3, -2, vec![biome_sec.clone()])], BIOME_COUNT);
    let mut r = BufReader::new(&raw);
    assert_eq!(r.read_varint().unwrap(), 1);
    let chunk_key = r.read_i64().unwrap();
    assert_eq!(chunk_key as i32, 3);
    assert_eq!((chunk_key >> 32) as i32, -2);
    let data = r.read_byte_array(1024 * 1024).unwrap();
    assert!(r.ensure_fully_read().is_ok());
    let mut dr = BufReader::new(&data);
    let decoded_biomes = PalettedSection::read_blocks(&mut dr, BIOME_COUNT).unwrap();
    assert_eq!(decoded_biomes, biome_sec);
    assert!(dr.ensure_fully_read().is_ok());
}

#[test]
fn c2s_and_s2c_packet_codecs_roundtrip() {
    // Hello
    let mut w = BufWriter::new();
    w.write_varint(API_VERSION);
    w.write_varint(5141);
    w.write_varint(PROTOCOL_VERSION);
    w.write_i64(0x1122_3344_5566_7788);
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let h = C2sHello::read(&mut r).unwrap();
    assert_eq!(h.api_version, API_VERSION);
    assert_eq!(h.protocol_version, PROTOCOL_VERSION);
    assert_eq!(h.handshake_id, 0x1122_3344_5566_7788);
    assert!(r.ensure_fully_read().is_ok());
    assert!(axiom_pumpkin_plugin::protocol::is_supported_protocol_version(778));
    assert!(axiom_pumpkin_plugin::protocol::is_supported_protocol_version(779));
    assert!(!axiom_pumpkin_plugin::protocol::is_supported_protocol_version(777));
    assert!(!axiom_pumpkin_plugin::protocol::is_supported_protocol_version(780));

    // Enable
    let enable = encode_s2c_enable(31_000, 2_097_152, &[c2s::TUNNEL, c2s::SET_BUFFER]);
    let mut r = BufReader::new(&enable);
    assert!(r.read_bool().unwrap());
    assert_eq!(r.read_u8().unwrap(), 0);
    assert_eq!(r.read_varint().unwrap(), 2);
    assert_eq!(r.read_i32().unwrap(), 31_000);
    assert_eq!(r.read_i32().unwrap(), 2_097_152);
    assert_eq!(r.read_varint().unwrap(), 0);
    assert_eq!(r.read_varint().unwrap(), 0);
    let chs = r.read_list(64, |b| b.read_string(64)).unwrap();
    assert_eq!(chs, vec![c2s::TUNNEL, c2s::SET_BUFFER]);
    assert!(r.ensure_fully_read().is_ok());

    // SetBlock + raw ack
    let mut w = BufWriter::new();
    w.write_varint(1);
    w.write_block_pos(BlockPos::new(10, 64, -20));
    w.write_varint(5);
    w.write_bool(true);
    w.write_varint(1);
    w.write_block_pos(BlockPos::new(10, 64, -20));
    w.write_varint(1);
    w.write_bool(false);
    w.write_block_pos(BlockPos::new(10, 63, -20));
    w.write_varint(1);
    w.write_f32(0.5);
    w.write_f32(1.0);
    w.write_f32(0.5);
    w.write_bool(false);
    w.write_bool(false);
    w.write_varint(0);
    w.write_varint(77);
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let sb = C2sSetBlock::read(&mut r, 1024).unwrap();
    assert_eq!(sb.blocks, vec![(BlockPos::new(10, 64, -20), 5)]);
    assert_eq!(sb.sequence_id, 77);
    assert!(r.ensure_fully_read().is_ok());
    assert_eq!(encode_raw_block_changed_ack(77), vec![77]);

    // SetBuffer (BlockBuffer + BiomeBuffer)
    let sec = PalettedSection::filled(BLOCK_SECTION_SIZE, 1);
    let mut w = BufWriter::new();
    w.write_string("minecraft:overworld");
    w.write_uuid(Uuid([1; 16]));
    w.write_u8(0); // BlockBuffer
    w.write_block_pos(BlockPos::new(0, 4, 0));
    sec.write_blocks(&mut w, 30_000);
    w.write_varint(0); // 0 block entities
    w.write_i64(MIN_POSITION_LONG);
    w.write_varint(100);
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let buf = C2sSetBuffer::read(&mut r, 30_000, 1024 * 1024).unwrap();
    assert_eq!(buf.client_available_dispatch_sends, 100);
    assert!(matches!(buf.payload, BufferPayload::Blocks(ref s) if s.len() == 1));
    assert!(r.ensure_fully_read().is_ok());

    let mut w = BufWriter::new();
    w.write_string("minecraft:overworld");
    w.write_uuid(Uuid([2; 16]));
    w.write_u8(1); // BiomeBuffer
    w.write_u8(1);
    w.write_string("minecraft:desert");
    w.write_u8(0);
    w.write_block_pos(BlockPos::new(0, 4, 0));
    w.write_bytes(&[1u8; 4096]);
    w.write_i64(MIN_POSITION_LONG);
    w.write_varint(50);
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let bbuf = C2sSetBuffer::read(&mut r, 30_000, 1024 * 1024).unwrap();
    assert!(
        matches!(bbuf.payload, BufferPayload::Biomes { ref palette, ref sections, .. } if palette == &["minecraft:desert"] && sections.len() == 1)
    );
    assert!(r.ensure_fully_read().is_ok());

    // Multipart chunk response splitting
    let s1 = (BlockPos::new(0, 0, 0), Some(sec.clone()));
    let s2 = (BlockPos::new(1, 0, 0), Some(sec));
    let pkts = encode_s2c_chunk_responses(999, &[], &[s1, s2], 30_000, 30);
    assert_eq!(pkts.len(), 2);
    assert_eq!(*pkts[0].last().unwrap(), 0); // finished = false
    assert_eq!(*pkts[1].last().unwrap(), 1); // finished = true

    // RequestChunkData
    let mut w = BufWriter::new();
    w.write_i64(42);
    w.write_string("minecraft:overworld");
    w.write_bool(true);
    w.write_varint(1);
    w.write_block_pos(BlockPos::new(1, 2, 3));
    w.write_varint(1);
    w.write_block_pos(BlockPos::new(0, 4, 0));
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let req = C2sRequestChunkData::read(&mut r, 1024).unwrap();
    assert_eq!(req.request_id, 42);
    assert_eq!(req.sections, vec![BlockPos::new(0, 4, 0)]);
    assert!(r.ensure_fully_read().is_ok());

    // TickBlocks AABB
    let mut w = BufWriter::new();
    w.write_string("minecraft:overworld");
    w.write_u8(1);
    w.write_block_pos(BlockPos::new(0, 64, 0));
    w.write_block_pos(BlockPos::new(2, 65, 2));
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let tb = C2sTickBlocks::read(&mut r, 1024).unwrap();
    assert!(matches!(tb.selection, TickBlocksSelection::Aabb { .. }));
    assert!(r.ensure_fully_read().is_ok());

    // SpawnEntity, ManipulateEntity, ResponseEntityData
    let mut w = BufWriter::new();
    w.write_varint(1);
    w.write_uuid(Uuid([9; 16]));
    w.write_f64(1.0);
    w.write_f64(2.0);
    w.write_f64(3.0);
    w.write_f32(90.0);
    w.write_f32(0.0);
    w.write_bool(false);
    let mut tag = NbtCompound::new();
    tag.insert("id", NbtTag::String("minecraft:block_display".into()));
    write_unnamed_compound(&mut w, Some(&tag));
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let se = C2sSpawnEntity::read(&mut r, 1024, 1024 * 1024).unwrap();
    assert_eq!(se.entries.len(), 1);
    assert!(r.ensure_fully_read().is_ok());

    let mut w = BufWriter::new();
    w.write_varint(1);
    w.write_uuid(Uuid([9; 16]));
    w.write_i8(-1);
    write_unnamed_compound(&mut w, None);
    w.write_varint(1); // RemoveAll
    let b = w.into_bytes();
    let mut r = BufReader::new(&b);
    let me = C2sManipulateEntity::read(&mut r, 1024, 1024 * 1024).unwrap();
    assert_eq!(me.entries[0].passengers, PassengerManipulation::RemoveAll);
    assert!(r.ensure_fully_read().is_ok());

    let ent_pkts = encode_s2c_entity_responses(55, &[(Uuid([9; 16]), tag)], 1024);
    assert_eq!(ent_pkts.len(), 1);
}

#[test]
fn annotations_all_variants_and_persistence() {
    let mut store = WorldAnnotations::new();
    let id1 = Uuid([1; 16]);
    let id2 = Uuid([2; 16]);
    let id3 = Uuid([3; 16]);
    let actions = vec![
        AnnotationUpdateAction::Create {
            uuid: id1,
            data: AnnotationData::Text {
                text: "Bridge".into(),
                pos: [1.0, 2.0, 3.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                direction: 1,
                fallback_yaw: 0.0,
                scale: 1.5,
                billboard_mode: 0,
                colour: -1,
                shadow: true,
            },
        },
        AnnotationUpdateAction::Create {
            uuid: id2,
            data: AnnotationData::BoxOutline {
                from_x: 0,
                from_y: 64,
                from_z: 0,
                to_x: 10,
                to_y: 74,
                to_z: 10,
                colour: 0x00FF_0000,
            },
        },
        AnnotationUpdateAction::Create {
            uuid: id3,
            data: AnnotationData::Line {
                x: 1,
                y: 2,
                z: 3,
                line_width: 2.0,
                colour: 0x0000_FF00,
                offsets: vec![1, 2, 3],
            },
        },
        AnnotationUpdateAction::Move {
            uuid: id1,
            to: [4.0, 5.0, 6.0],
        },
        AnnotationUpdateAction::Rotate {
            uuid: id1,
            to: [0.0, 1.0, 0.0, 0.0],
        },
    ];

    let wire = encode_annotation_updates(&actions);
    let mut r = BufReader::new(&wire);
    let decoded = decode_annotation_updates(&mut r, 1024, 1024 * 1024).unwrap();
    assert!(r.ensure_fully_read().is_ok());

    assert!(store.apply(&decoded));
    assert_eq!(store.len(), 3);

    let saved = store.save_bytes();
    let reloaded = WorldAnnotations::load_bytes(&saved).unwrap();
    assert_eq!(reloaded.len(), 3);

    let sync = reloaded.encode_full_sync();
    let mut sr = BufReader::new(&sync);
    let sync_actions = decode_annotation_updates(&mut sr, 1024, 1024 * 1024).unwrap();
    assert_eq!(sync_actions.len(), 4); // ClearAll + 3 Create
    assert!(matches!(sync_actions[0], AnnotationUpdateAction::ClearAll));
}

#[test]
fn blueprint_bp_v2_roundtrip_manifest_and_path_sanitization() {
    assert_eq!(
        sanitize_blueprint_relative_path("/builds/house.bp", true).as_deref(),
        Some("builds/house.bp")
    );
    assert_eq!(
        sanitize_blueprint_relative_path("/builds/house", false).as_deref(),
        Some("builds/house.bp")
    );
    assert!(sanitize_blueprint_relative_path("/../etc/passwd.bp", true).is_none());
    assert!(sanitize_blueprint_relative_path("no_leading_slash.bp", true).is_none());
    assert!(sanitize_blueprint_relative_path("/bad\\path.bp", true).is_none());

    let mut sec = PalettedSection::filled(BLOCK_SECTION_SIZE, 0); // 0 = void_air
    sec.make_dense_mut()[block_section_index(1, 2, 3)] = 1; // 1 = chest

    let mut chest_nbt = NbtCompound::new();
    chest_nbt.insert("CustomName", NbtTag::String("Loot".into()));
    let bp = RawBlueprint {
        header: BlueprintHeader {
            version: 2,
            name: "Starter Hut".into(),
            author: "Faye".into(),
            tags: vec!["medieval".into()],
            thumbnail_yaw: 135.0,
            thumbnail_pitch: 30.0,
            locked_thumbnail: false,
            block_count: 1,
            contains_air: false,
        },
        thumbnail: vec![0x89, b'P', b'N', b'G'],
        sections: vec![(BlockPos::new(0, 0, 0), sec)],
        block_entities: vec![(
            BlockPos::new(1, 2, 3),
            CompressedBlockEntity::compress(&chest_nbt),
        )],
        entities: Vec::new(),
    };

    let file_bytes = encode_bp_file(
        &bp,
        |id| match id {
            1 => BlockStateDesc {
                name: "minecraft:chest".into(),
                properties: vec![("facing".into(), "north".into())],
            },
            _ => BlockStateDesc {
                name: "minecraft:void_air".into(),
                properties: Vec::new(),
            },
        },
        1024 * 1024,
    )
    .unwrap();

    let (hdr, thumb) = read_bp_manifest_entry(&file_bytes, 1024 * 1024).unwrap();
    assert_eq!(hdr.name, "Starter Hut");
    assert_eq!(thumb, vec![0x89, b'P', b'N', b'G']);

    let decoded = decode_bp_file(
        &file_bytes,
        |name, _props| match name {
            "minecraft:chest" => Some(1),
            _ => Some(0),
        },
        0,
        2,
        1024 * 1024,
    )
    .unwrap();
    assert_eq!(decoded.sections, bp.sections);
    assert_eq!(decoded.block_entities.len(), 1);
    assert_eq!(
        decoded.block_entities[0].1.decompress(1024 * 1024).unwrap(),
        chest_nbt
    );

    let manifest_pkts = encode_s2c_blueprint_manifest(&[("/Starter Hut".into(), hdr, thumb)]);
    assert_eq!(manifest_pkts.len(), 1);
}

#[test]
fn permissions_restrictions_config_rate_limit_and_biomes() {
    // OP gets axiom.all unless explicitly denied
    let mut explicit = HashMap::new();
    explicit.insert(AxiomPermission::EntityDelete, false);
    assert!(evaluate_permission(AxiomPermission::Use, &explicit, true));
    assert!(!evaluate_permission(
        AxiomPermission::EntityDelete,
        &explicit,
        true
    ));
    let snap = build_restriction_snapshot(&explicit, true, 256);
    assert_eq!(snap.allowed, vec!["axiom.all"]);
    assert_eq!(snap.denied, vec!["axiom.entity.delete"]);

    // Non-OP with axiom.default serialises wire name as "axiom.*"
    let mut non_op = HashMap::new();
    non_op.insert(AxiomPermission::Default, true);
    let snap2 = build_restriction_snapshot(&non_op, false, 128);
    assert_eq!(snap2.allowed, vec!["axiom.*"]);
    assert!(snap2.denied.is_empty());
    let wire = encode_s2c_restrictions(&snap2.allowed, &snap2.denied, 128, &[]);
    assert!(!wire.is_empty());

    // Config TOML round-trip + filters
    let cfg = AxiomConfig {
        whitelist_world_regex: vec!["^build_.*$".into()],
        blacklist_entities: vec!["ender_dragon".into()],
        disallowed_blocks: vec!["minecraft:bedrock".into()],
        ..Default::default()
    };
    let compiled = CompiledConfig::compile(cfg);
    let toml_text = compiled.to_toml_pretty().unwrap();
    let reparsed = CompiledConfig::from_toml(&toml_text).unwrap();
    assert!(reparsed.is_world_allowed("build_main"));
    assert!(!reparsed.is_world_allowed("survival"));
    assert!(!reparsed.is_entity_allowed("minecraft:ender_dragon"));
    assert!(reparsed.is_entity_allowed("minecraft:block_display"));
    assert!(reparsed.is_block_disallowed("bedrock"));

    // Rate limiter
    let mut rl = DispatchRateLimiter::new(20);
    assert_eq!(rl.available_sections(), 20);
    assert!(rl.try_consume(15));
    assert_eq!(rl.available_sections(), 5);
    assert_eq!(rl.tick(), Some((1, 20)));
    assert!(!rl.try_consume(100));

    // Biome table is strictly sorted & every biome resolves to its exact ID
    for (idx, name) in BIOME_REGISTRY_PATHS.iter().enumerate() {
        assert_eq!(biome_id_from_identifier(name), Some(idx as u8));
        assert_eq!(
            biome_id_from_identifier(&format!("minecraft:{name}")),
            Some(idx as u8)
        );
    }
    assert_eq!(
        block_entity_id_for_block("minecraft:oak_wall_sign"),
        Some("minecraft:sign")
    );
    assert_eq!(
        block_entity_id_for_block("minecraft:spawner"),
        Some("minecraft:mob_spawner")
    );
    assert_eq!(block_entity_id_for_block("minecraft:stone"), None);
    assert_eq!(block_entity_id_for_block("minecraft:piston_head"), None);
    assert_eq!(
        block_entity_id_for_block("minecraft:copper_chest"),
        Some("minecraft:chest")
    );
    assert_eq!(
        block_entity_id_for_block("minecraft:oxidized_copper_chest"),
        Some("minecraft:chest")
    );
    assert_eq!(
        block_entity_id_for_block("minecraft:vault"),
        Some("minecraft:vault")
    );
}

#[test]
fn safety_limits_and_regression_guards() {
    use axiom_pumpkin_plugin::{blueprints::BLUEPRINT_MAGIC, protocol::ProtocolError};
    use flate2::{Compression, write::GzEncoder};

    // 1. Gzip bomb in .bp file is rejected instead of exhausting memory
    let mut header_buf = BufWriter::new();
    let header_nbt = BlueprintHeader {
        version: 2,
        name: "bomb".into(),
        author: "test".into(),
        tags: Vec::new(),
        thumbnail_yaw: 0.0,
        thumbnail_pitch: 0.0,
        locked_thumbnail: false,
        block_count: 0,
        contains_air: false,
    }
    .to_nbt();
    write_named_compound(&mut header_buf, &header_nbt);
    let header_bytes = header_buf.into_bytes();

    let mut gz = GzEncoder::new(Vec::new(), Compression::best());
    let chunk = vec![0u8; 1024 * 1024];
    for _ in 0..17 {
        gz.write_all(&chunk).unwrap();
    }
    let bomb_body = gz.finish().unwrap();

    let mut bp_file = BufWriter::new();
    bp_file.write_i32(BLUEPRINT_MAGIC);
    bp_file.write_i32(header_bytes.len() as i32);
    bp_file.write_bytes(&header_bytes);
    bp_file.write_i32(0); // empty thumbnail
    bp_file.write_i32(bomb_body.len() as i32);
    bp_file.write_bytes(&bomb_body);
    let err = decode_bp_file(bp_file.as_slice(), |_, _| Some(0), 0, 0, 131_072).unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::LimitExceeded {
            what: "blueprint_body_gzip",
            ..
        }
    ));

    // 2. Huge NBT array length (0x4000_0000) is rejected cleanly without overflow wrap
    let mut evil_nbt = BufWriter::new();
    evil_nbt.write_u8(10); // root compound
    evil_nbt.write_u8(11); // TAG_IntArray
    evil_nbt.write_u16(1);
    evil_nbt.write_bytes(b"x");
    evil_nbt.write_i32(0x4000_0000);
    let mut r = BufReader::new(evil_nbt.as_slice());
    assert!(matches!(
        read_unnamed_compound(&mut r, 131_072),
        Err(ProtocolError::LimitExceeded {
            what: "nbt_bytes",
            ..
        })
    ));

    // 3. write_nbt_string truncates on UTF-8 char boundary (> 65535 bytes with 4-byte emoji)
    let mut long_str = "a".repeat(65_534);
    long_str.push('🦀');
    let mut c = NbtCompound::new();
    c.insert("s", NbtTag::String(long_str));
    let mut w = BufWriter::new();
    write_unnamed_compound(&mut w, Some(&c));
    let mut r = BufReader::new(w.as_slice());
    let decoded = read_unnamed_compound(&mut r, 256 * 1024).unwrap().unwrap();
    assert_eq!(decoded.get_str("s").unwrap().len(), 65_534);

    // 4. Invalid regexes fail closed for both whitelist and blacklist
    let bad_wl = CompiledConfig::compile(AxiomConfig {
        whitelist_world_regex: vec!["[unclosed".into()],
        ..Default::default()
    });
    assert!(!bad_wl.is_world_allowed("overworld"));
    let bad_bl = CompiledConfig::compile(AxiomConfig {
        blacklist_world_regex: vec!["(unclosed".into()],
        ..Default::default()
    });
    assert!(!bad_bl.is_world_allowed("overworld"));

    // 5. Re-allowed child under denied parent when OP/has_all is true
    let mut explicit = HashMap::new();
    explicit.insert(AxiomPermission::Entity, false);
    explicit.insert(AxiomPermission::EntitySpawn, true);
    let snap = build_restriction_snapshot(&explicit, true, 256);
    assert!(snap.allowed.contains(&"axiom.all".to_owned()));
    assert!(snap.allowed.contains(&"axiom.entity.spawn".to_owned()));
    assert!(snap.denied.contains(&"axiom.entity.*".to_owned()));

    // 6. Rate limiter handles extreme usize values without wrap/panic
    let mut rl = DispatchRateLimiter::new(10);
    assert!(!rl.try_consume(usize::MAX));
    assert_eq!(rl.available_sections(), 10);

    // 7. Tunnel overflow reports combined length rather than just last fragment length
    let mut ta = TunnelAssembler::new();
    let mut frag1 = vec![TUNNEL_BUFFER_FLAG_FIRST];
    frag1.extend_from_slice(&[0u8; 3000]);
    assert!(ta.push_fragment(&frag1, 1024).unwrap().is_none());
    let mut frag2 = vec![TUNNEL_BUFFER_FLAG_LAST];
    frag2.extend_from_slice(&[0u8; 3000]);
    let err = ta.push_fragment(&frag2, 1024).unwrap_err();
    assert!(matches!(
        err,
        ProtocolError::LimitExceeded {
            what: "tunnel_buffer",
            count: 6000,
            ..
        }
    ));

    // 8. WorldAnnotations sync budget prevents exceeding 1 MiB S2C payload limit
    let mut store = WorldAnnotations::new();
    let big_offsets = vec![0u8; 200_000];
    let actions: Vec<_> = (0u64..10)
        .map(|i| AnnotationUpdateAction::Create {
            uuid: Uuid::from_u64_pair(0, i + 1),
            data: AnnotationData::Line {
                x: 0,
                y: 0,
                z: 0,
                line_width: 1.0,
                colour: 0x00FF_0000,
                offsets: big_offsets.clone(),
            },
        })
        .collect();
    assert!(store.apply(&actions));
    assert!(store.encode_full_sync().len() <= 900_000);
    assert!(store.len() < 10);
}
