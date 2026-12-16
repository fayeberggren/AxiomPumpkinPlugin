use super::{
    BLUEPRINT_VERSION, BlockHitResult, BlockPos, BufReader, BufWriter, MIN_POSITION_LONG,
    ProtoResult, ProtocolError, SERVER_CONFIG_VERSION, Uuid,
    nbt::{
        NbtCompound, read_named_compound, read_unnamed_compound, write_named_compound,
        write_unnamed_compound,
    },
    palette::PalettedSection,
    zstd_codec::{decompress_block_entity, encode_block_entity_frame},
};

/// Zstd-compressed block entity NBT (named root tag, dictionary `0` = `block_entities_v1.dict`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedBlockEntity {
    pub original_size: i32,
    pub compression_dict: u8,
    pub compressed: Vec<u8>,
}

impl CompressedBlockEntity {
    pub fn read(reader: &mut BufReader<'_>, max_compressed_bytes: usize) -> ProtoResult<Self> {
        let original_size = reader.read_varint()?;
        if original_size < 0 {
            return Err(ProtocolError::InvalidData(format!(
                "negative compressed block entity original_size: {original_size}"
            )));
        }
        let compression_dict = reader.read_u8()?;
        let compressed = reader.read_byte_array(max_compressed_bytes)?;
        Ok(Self {
            original_size,
            compression_dict,
            compressed,
        })
    }

    pub fn write(&self, writer: &mut BufWriter) {
        writer.write_varint(self.original_size);
        writer.write_u8(self.compression_dict);
        writer.write_byte_array(&self.compressed);
    }

    /// Decompresses the Zstd payload and parses its named root NBT compound.
    ///
    /// Time complexity: O(n) in `original_size`.
    pub fn decompress(&self, max_nbt_bytes: usize) -> ProtoResult<NbtCompound> {
        if self.compression_dict != 0 {
            return Err(ProtocolError::InvalidData(format!(
                "unsupported block entity compression dict: {}",
                self.compression_dict
            )));
        }
        let expected = self.original_size as usize;
        let raw = decompress_block_entity(&self.compressed, expected, max_nbt_bytes)?;
        let mut reader = BufReader::new(&raw);
        read_named_compound(&mut reader, max_nbt_bytes)
    }

    /// Serializes `tag` as named root NBT and wraps it in a Zstd frame referencing `block_entities_v1.dict`.
    ///
    /// Time complexity: O(n) in the serialized NBT size `n`.
    pub fn compress(tag: &NbtCompound) -> Self {
        let mut writer = BufWriter::new();
        write_named_compound(&mut writer, tag);
        let uncompressed = writer.into_bytes();
        let compressed = encode_block_entity_frame(&uncompressed);
        Self {
            original_size: uncompressed.len() as i32,
            compression_dict: 0,
            compressed,
        }
    }
}

// ---------------------------------------------------------------------------
// Handshake & Control (C2S + S2C)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sHello {
    pub api_version: i32,
    pub data_version: i32,
    pub protocol_version: i32,
    pub handshake_id: i64,
}

impl C2sHello {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        Ok(Self {
            api_version: reader.read_varint()?,
            data_version: reader.read_varint()?,
            protocol_version: reader.read_varint()?,
            handshake_id: reader.read_i64()?,
        })
    }
}

pub fn encode_s2c_hello(handshake_id: i64) -> Vec<u8> {
    let mut w = BufWriter::with_capacity(8);
    w.write_i64(handshake_id);
    w.into_bytes()
}

pub fn encode_s2c_goodbye(reason: &str) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_string(reason);
    w.into_bytes()
}

pub fn encode_s2c_disable() -> Vec<u8> {
    vec![0u8]
}

/// Encodes S2C `axiom:enable` with `enabled = true`.
///
/// Time complexity: O(p) in the number of supported serverbound channels `p`.
pub fn encode_s2c_enable(
    tunnel_split_size: i32,
    max_tunnel_packet_size: i32,
    supported_serverbound_packets: &[&str],
) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_bool(true);
    w.write_u8(SERVER_CONFIG_VERSION);
    w.write_varint(BLUEPRINT_VERSION);
    w.write_i32(tunnel_split_size);
    w.write_i32(max_tunnel_packet_size);
    w.write_varint(0); // blocks with custom data count
    w.write_varint(0); // ignore rotation set count
    w.write_list(supported_serverbound_packets, |buf, ch| {
        buf.write_string(ch)
    });
    w.into_bytes()
}

pub fn encode_s2c_update_dispatch_sends(add: i32, max: i32) -> Vec<u8> {
    let mut w = BufWriter::with_capacity(10);
    w.write_varint(add);
    w.write_varint(max);
    w.into_bytes()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundsBox {
    pub min: BlockPos,
    pub max: BlockPos,
}

/// Encodes S2C `axiom:restrictions`.
///
/// Time complexity: O(a + d + b) in allowed perms `a`, denied perms `d`, and bounds `b`.
pub fn encode_s2c_restrictions(
    allowed: &[String],
    denied: &[String],
    infinite_reach_limit: i32,
    bounds: &[BoundsBox],
) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_list(allowed, |buf, s| buf.write_string(s));
    w.write_list(denied, |buf, s| buf.write_string(s));
    w.write_i32(infinite_reach_limit);
    w.write_list(bounds, |buf, b| {
        buf.write_block_pos(b.min.clamped_for_bounds());
        buf.write_block_pos(b.max.clamped_for_bounds());
    });
    w.into_bytes()
}

pub fn encode_s2c_empty_varint() -> Vec<u8> {
    vec![0u8]
}

pub fn encode_s2c_add_server_heightmap(filename: &str, image_bytes: &[u8]) -> Vec<u8> {
    let mut w = BufWriter::with_capacity(filename.len() + image_bytes.len() + 10);
    w.write_string(filename);
    w.write_byte_array(image_bytes);
    w.into_bytes()
}

// ---------------------------------------------------------------------------
// Player & Time Utilities (C2S)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct C2sSetGamemode {
    pub gamemode_id: u8,
}

impl C2sSetGamemode {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        Ok(Self {
            gamemode_id: reader.read_u8()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct C2sSetFlySpeed {
    pub fly_speed: f32,
}

impl C2sSetFlySpeed {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        Ok(Self {
            fly_speed: reader.read_f32()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct C2sTeleport {
    pub dimension: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

impl C2sTeleport {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        Ok(Self {
            dimension: reader.read_string(32_767)?,
            x: reader.read_f64()?,
            y: reader.read_f64()?,
            z: reader.read_f64()?,
            yaw: reader.read_f32()?,
            pitch: reader.read_f32()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sSetWorldTime {
    pub dimension: String,
    pub time: Option<i32>,
    pub freeze_time: Option<bool>,
}

impl C2sSetWorldTime {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        let dimension = reader.read_string(32_767)?;
        let time = if reader.read_bool()? {
            Some(reader.read_i32()?)
        } else {
            None
        };
        let freeze_time = if reader.read_bool()? {
            Some(reader.read_bool()?)
        } else {
            None
        };
        Ok(Self {
            dimension,
            time,
            freeze_time,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct C2sSetNoPhysicalTrigger {
    pub enabled: bool,
}

impl C2sSetNoPhysicalTrigger {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        Ok(Self {
            enabled: reader.read_bool()?,
        })
    }
}

// ---------------------------------------------------------------------------
// World Properties (C2S + S2C)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorldPropertyWidget {
    Checkbox,
    Slider { min: i32, max: i32 },
    Textbox,
    Time,
    Button,
    ButtonArray { other_buttons: Vec<String> },
}

impl WorldPropertyWidget {
    pub fn write(&self, writer: &mut BufWriter) {
        match self {
            Self::Checkbox => writer.write_varint(0),
            Self::Slider { min, max } => {
                writer.write_varint(1);
                writer.write_i32(*min);
                writer.write_i32(*max);
            }
            Self::Textbox => writer.write_varint(2),
            Self::Time => writer.write_varint(3),
            Self::Button => writer.write_varint(4),
            Self::ButtonArray { other_buttons } => {
                writer.write_varint(5);
                writer.write_list(other_buttons, |buf, s| buf.write_string(s));
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldPropertySpec {
    pub id: String,
    pub name: String,
    pub localize_name: bool,
    pub widget: WorldPropertyWidget,
    pub serialized_value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldPropertyCategorySpec {
    pub name: String,
    pub localize_name: bool,
    pub properties: Vec<WorldPropertySpec>,
}

/// Encodes S2C `axiom:register_world_properties`.
///
/// Time complexity: O(c + p) in categories `c` and total properties `p`.
pub fn encode_s2c_register_world_properties(categories: &[WorldPropertyCategorySpec]) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_list(categories, |buf, cat| {
        buf.write_string(&cat.name);
        buf.write_bool(cat.localize_name);
        buf.write_list(&cat.properties, |buf, prop| {
            buf.write_string(&prop.id);
            buf.write_string(&prop.name);
            buf.write_bool(prop.localize_name);
            prop.widget.write(buf);
            buf.write_byte_array(&prop.serialized_value);
        });
    });
    w.into_bytes()
}

pub fn encode_s2c_set_world_property(property_id: &str, data_type_id: i32, data: &[u8]) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_string(property_id);
    w.write_varint(data_type_id);
    w.write_byte_array(data);
    w.into_bytes()
}

pub fn encode_s2c_ack_world_properties(update_id: i32) -> Vec<u8> {
    let mut w = BufWriter::with_capacity(5);
    w.write_varint(update_id);
    w.into_bytes()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sSetWorldProperty {
    pub property_id: String,
    pub data_type_id: i32,
    pub data: Vec<u8>,
    pub update_id: i32,
}

impl C2sSetWorldProperty {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        Ok(Self {
            property_id: reader.read_string(32_767)?,
            data_type_id: reader.read_varint()?,
            data: reader.read_byte_array(32_767)?,
            update_id: reader.read_varint()?,
        })
    }
}

// ---------------------------------------------------------------------------
// Blocks, Buffers & Chunks (C2S + S2C)
// ---------------------------------------------------------------------------

pub const REASON_REPLACE_MODE: i32 = 1;
pub const REASON_ANGEL: i32 = 128;

#[derive(Debug, Clone, PartialEq)]
pub struct C2sSetBlock {
    pub blocks: Vec<(BlockPos, u32)>,
    pub update_neighbors: bool,
    pub prevent_updates_at: Vec<BlockPos>,
    pub reason: i32,
    pub breaking: bool,
    pub block_hit: BlockHitResult,
    pub hand: i32,
    pub sequence_id: i32,
}

impl C2sSetBlock {
    /// Decodes `axiom:set_block`.
    ///
    /// Time complexity: O(b + p) in placed block count `b` and `prevent_updates_at` count `p`.
    pub fn read(reader: &mut BufReader<'_>, collection_limit: usize) -> ProtoResult<Self> {
        let blocks = reader.read_list(collection_limit, |r| {
            let pos = r.read_block_pos()?;
            let state = r.read_varint()?;
            if state < 0 {
                return Err(ProtocolError::InvalidData(format!(
                    "negative block state id: {state}"
                )));
            }
            Ok((pos, state as u32))
        })?;
        let update_neighbors = reader.read_bool()?;
        let prevent_updates_at = if update_neighbors {
            reader.read_list(collection_limit, BufReader::read_block_pos)?
        } else {
            Vec::new()
        };
        let reason = reader.read_varint()?;
        let breaking = reader.read_bool()?;
        let block_hit = reader.read_block_hit_result()?;
        let hand = reader.read_varint()?;
        let sequence_id = reader.read_varint()?;
        Ok(Self {
            blocks,
            update_neighbors,
            prevent_updates_at,
            reason,
            breaking,
            block_hit,
            hand,
            sequence_id,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockBufferSection {
    pub section_pos: BlockPos,
    pub states: PalettedSection,
    pub block_entities: Vec<(u16, CompressedBlockEntity)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BiomeBufferSection {
    pub section_pos: BlockPos,
    /// Indexed as `(x & 15) + (y & 15) * 16 + (z & 15) * 256`.
    pub values: Box<[u8; 4096]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BufferPayload {
    Blocks(Vec<BlockBufferSection>),
    Biomes {
        palette: Vec<String>,
        default_value: u8,
        sections: Vec<BiomeBufferSection>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sSetBuffer {
    pub dimension: String,
    pub buffer_uuid: Uuid,
    pub payload: BufferPayload,
    pub client_available_dispatch_sends: i32,
}

pub const MAX_BUFFER_SECTIONS_PER_PACKET: usize = 4096;

impl C2sSetBuffer {
    /// Decodes `axiom:set_buffer` (`BlockBuffer` or `BiomeBuffer`).
    ///
    /// Time complexity: O(s * 4096 + e) in section count `s` and block entity count `e`.
    pub fn read(
        reader: &mut BufReader<'_>,
        max_block_state_id: usize,
        max_compressed_be_bytes: usize,
    ) -> ProtoResult<Self> {
        let dimension = reader.read_string(32_767)?;
        let buffer_uuid = reader.read_uuid()?;
        let buffer_type = reader.read_u8()?;

        let payload = match buffer_type {
            0 => {
                let mut sections = Vec::new();
                loop {
                    let raw_pos = reader.read_i64()?;
                    if raw_pos == MIN_POSITION_LONG {
                        break;
                    }
                    if sections.len() >= MAX_BUFFER_SECTIONS_PER_PACKET {
                        return Err(ProtocolError::LimitExceeded {
                            what: "block_buffer_sections",
                            count: sections.len() + 1,
                            max: MAX_BUFFER_SECTIONS_PER_PACKET,
                        });
                    }
                    let section_pos = BlockPos::from_long(raw_pos);
                    let states = PalettedSection::read_blocks(reader, max_block_state_id)?;
                    let be_count = reader.read_varint_usize("block_entities", 4096)?;
                    let mut block_entities = Vec::with_capacity(be_count.min(64));
                    for _ in 0..be_count {
                        let offset = reader.read_i16()? as u16;
                        let be = CompressedBlockEntity::read(reader, max_compressed_be_bytes)?;
                        block_entities.push((offset, be));
                    }
                    sections.push(BlockBufferSection {
                        section_pos,
                        states,
                        block_entities,
                    });
                }
                BufferPayload::Blocks(sections)
            }
            1 => {
                let palette_size = usize::from(reader.read_u8()?);
                let mut palette = Vec::with_capacity(palette_size);
                for _ in 0..palette_size {
                    palette.push(reader.read_string(32_767)?);
                }
                let default_value = reader.read_u8()?;
                let mut sections = Vec::new();
                loop {
                    let raw_pos = reader.read_i64()?;
                    if raw_pos == MIN_POSITION_LONG {
                        break;
                    }
                    if sections.len() >= MAX_BUFFER_SECTIONS_PER_PACKET {
                        return Err(ProtocolError::LimitExceeded {
                            what: "biome_buffer_sections",
                            count: sections.len() + 1,
                            max: MAX_BUFFER_SECTIONS_PER_PACKET,
                        });
                    }
                    let bytes = reader.read_bytes(4096)?;
                    let mut arr = Box::new([0u8; 4096]);
                    arr.copy_from_slice(bytes);
                    sections.push(BiomeBufferSection {
                        section_pos: BlockPos::from_long(raw_pos),
                        values: arr,
                    });
                }
                BufferPayload::Biomes {
                    palette,
                    default_value,
                    sections,
                }
            }
            other => {
                return Err(ProtocolError::InvalidData(format!(
                    "unknown set_buffer type: {other}"
                )));
            }
        };

        let client_available_dispatch_sends = reader.read_varint()?;
        Ok(Self {
            dimension,
            buffer_uuid,
            payload,
            client_available_dispatch_sends,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sRequestChunkData {
    pub request_id: i64,
    pub dimension: String,
    pub send_block_entities_in_chunks: bool,
    pub block_entities: Vec<BlockPos>,
    pub sections: Vec<BlockPos>,
}

impl C2sRequestChunkData {
    /// Decodes `axiom:request_chunk_data`.
    ///
    /// Time complexity: O(b + s) in requested block entity positions `b` and sections `s`.
    pub fn read(reader: &mut BufReader<'_>, collection_limit: usize) -> ProtoResult<Self> {
        let request_id = reader.read_i64()?;
        let dimension = reader.read_string(32_767)?;
        let send_block_entities_in_chunks = reader.read_bool()?;
        let block_entities = reader.read_list(collection_limit, BufReader::read_block_pos)?;
        let sections = reader.read_list(collection_limit, BufReader::read_block_pos)?;
        Ok(Self {
            request_id,
            dimension,
            send_block_entities_in_chunks,
            block_entities,
            sections,
        })
    }
}

/// Encodes an empty `axiom:response_chunk_data` packet with `finished = true`.
pub fn encode_s2c_empty_chunk_response(request_id: i64) -> Vec<u8> {
    let mut w = BufWriter::with_capacity(25);
    w.write_i64(request_id);
    w.write_i64(MIN_POSITION_LONG);
    w.write_i64(MIN_POSITION_LONG);
    w.write_bool(true);
    w.into_bytes()
}

/// Encodes one or more multipart `axiom:response_chunk_data` packets respecting `max_packet_bytes`.
///
/// Time complexity: O(e + s * 4096) in block entities `e` and chunk sections `s`.
pub fn encode_s2c_chunk_responses(
    request_id: i64,
    block_entities: &[(BlockPos, CompressedBlockEntity)],
    sections: &[(BlockPos, Option<PalettedSection>)],
    max_block_state_id: usize,
    max_packet_bytes: usize,
) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();
    let mut be_idx = 0usize;
    let mut sec_idx = 0usize;

    loop {
        let mut w = BufWriter::new();
        w.write_i64(request_id);

        let mut wrote_any = false;

        // Block entities section
        while be_idx < block_entities.len() {
            let (pos, ref be) = block_entities[be_idx];
            let estimated = 8 + 10 + be.compressed.len();
            if wrote_any && w.len() + estimated + 17 > max_packet_bytes {
                break;
            }
            w.write_block_pos(pos);
            be.write(&mut w);
            be_idx += 1;
            wrote_any = true;
        }
        w.write_i64(MIN_POSITION_LONG);

        // Chunk sections (only if all block entities are already flushed)
        if be_idx == block_entities.len() {
            while sec_idx < sections.len() {
                let (pos, ref opt_sec) = sections[sec_idx];
                let mut sec_buf = BufWriter::new();
                sec_buf.write_block_pos(pos);
                match opt_sec {
                    Some(sec) => {
                        sec_buf.write_bool(true);
                        sec.write_blocks(&mut sec_buf, max_block_state_id);
                    }
                    None => sec_buf.write_bool(false),
                }
                let encoded = sec_buf.into_bytes();
                if wrote_any && w.len() + encoded.len() + 9 > max_packet_bytes {
                    break;
                }
                w.write_bytes(&encoded);
                sec_idx += 1;
                wrote_any = true;
            }
        }
        w.write_i64(MIN_POSITION_LONG);

        let finished = be_idx == block_entities.len() && sec_idx == sections.len();
        w.write_bool(finished);
        packets.push(w.into_bytes());

        if finished {
            break;
        }
    }

    packets
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickBlocksSelection {
    PositionSet(Vec<(BlockPos, Box<[u16; 256]>)>),
    Aabb { min: BlockPos, max: BlockPos },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sTickBlocks {
    pub dimension: String,
    pub selection: TickBlocksSelection,
}

impl C2sTickBlocks {
    /// Decodes `axiom:tick_blocks`.
    ///
    /// Time complexity: O(c * 256) in chunk section count `c` for `PositionSet`, O(1) for `Aabb`.
    pub fn read(reader: &mut BufReader<'_>, collection_limit: usize) -> ProtoResult<Self> {
        let dimension = reader.read_string(32_767)?;
        let kind = reader.read_u8()?;
        let selection = match kind {
            0 => {
                let count = reader.read_varint_usize("position_set_chunks", collection_limit)?;
                let mut chunks = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    let pos = reader.read_block_pos()?;
                    let mut masks = Box::new([0u16; 256]);
                    for m in masks.iter_mut() {
                        *m = reader.read_u16()?;
                    }
                    chunks.push((pos, masks));
                }
                TickBlocksSelection::PositionSet(chunks)
            }
            1 => {
                let min = reader.read_block_pos()?;
                let max = reader.read_block_pos()?;
                TickBlocksSelection::Aabb { min, max }
            }
            other => {
                return Err(ProtocolError::InvalidData(format!(
                    "unknown tick_blocks selection type: {other}"
                )));
            }
        };
        Ok(Self {
            dimension,
            selection,
        })
    }
}

// ---------------------------------------------------------------------------
// Entities (C2S + S2C)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sRequestEntityData {
    pub request_id: i64,
    pub uuids: Vec<Uuid>,
}

impl C2sRequestEntityData {
    pub fn read(reader: &mut BufReader<'_>, collection_limit: usize) -> ProtoResult<Self> {
        Ok(Self {
            request_id: reader.read_i64()?,
            uuids: reader.read_list(collection_limit, BufReader::read_uuid)?,
        })
    }
}

/// Encodes multipart `axiom:response_entity_data` packets respecting `max_packet_bytes`.
///
/// Time complexity: O(n) in total serialized NBT bytes `n`.
pub fn encode_s2c_entity_responses(
    request_id: i64,
    entities: &[(Uuid, NbtCompound)],
    max_packet_bytes: usize,
) -> Vec<Vec<u8>> {
    if entities.is_empty() {
        let mut w = BufWriter::with_capacity(10);
        w.write_i64(request_id);
        w.write_bool(true);
        w.write_varint(0);
        return vec![w.into_bytes()];
    }

    let mut encoded_items: Vec<(Uuid, Vec<u8>)> = Vec::with_capacity(entities.len());
    for (uuid, nbt) in entities {
        let mut b = BufWriter::new();
        write_unnamed_compound(&mut b, Some(nbt));
        encoded_items.push((*uuid, b.into_bytes()));
    }

    let mut packets = Vec::new();
    let mut idx = 0usize;
    while idx < encoded_items.len() {
        let mut batch_end = idx;
        let mut size = 14usize; // request_id(8) + finished(1) + varint count(<=5)
        while batch_end < encoded_items.len() {
            let entry_size = 16 + encoded_items[batch_end].1.len();
            if batch_end > idx && size + entry_size > max_packet_bytes {
                break;
            }
            size += entry_size;
            batch_end += 1;
        }
        let finished = batch_end == encoded_items.len();
        let mut w = BufWriter::with_capacity(size);
        w.write_i64(request_id);
        w.write_bool(finished);
        w.write_varint((batch_end - idx) as i32);
        for (uuid, nbt_bytes) in &encoded_items[idx..batch_end] {
            w.write_uuid(*uuid);
            w.write_bytes(nbt_bytes);
        }
        packets.push(w.into_bytes());
        idx = batch_end;
    }
    packets
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpawnEntityEntry {
    pub new_uuid: Uuid,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub copy_from: Option<Uuid>,
    pub tag: Option<NbtCompound>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct C2sSpawnEntity {
    pub entries: Vec<SpawnEntityEntry>,
}

impl C2sSpawnEntity {
    pub fn read(
        reader: &mut BufReader<'_>,
        collection_limit: usize,
        max_nbt_bytes: usize,
    ) -> ProtoResult<Self> {
        let entries = reader.read_list(collection_limit, |r| {
            let new_uuid = r.read_uuid()?;
            let x = r.read_f64()?;
            let y = r.read_f64()?;
            let z = r.read_f64()?;
            let yaw = r.read_f32()?;
            let pitch = r.read_f32()?;
            let copy_from = if r.read_bool()? {
                Some(r.read_uuid()?)
            } else {
                None
            };
            let tag = read_unnamed_compound(r, max_nbt_bytes)?;
            Ok(SpawnEntityEntry {
                new_uuid,
                x,
                y,
                z,
                yaw,
                pitch,
                copy_from,
                tag,
            })
        })?;
        Ok(Self { entries })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassengerManipulation {
    None,
    RemoveAll,
    AddList(Vec<Uuid>),
    RemoveList(Vec<Uuid>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntityPositionUpdate {
    pub relative_flags: u8,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ManipulateEntityEntry {
    pub uuid: Uuid,
    pub position_update: Option<EntityPositionUpdate>,
    pub merge_nbt: Option<NbtCompound>,
    pub passengers: PassengerManipulation,
}

#[derive(Debug, Clone, PartialEq)]
pub struct C2sManipulateEntity {
    pub entries: Vec<ManipulateEntityEntry>,
}

impl C2sManipulateEntity {
    pub fn read(
        reader: &mut BufReader<'_>,
        collection_limit: usize,
        max_nbt_bytes: usize,
    ) -> ProtoResult<Self> {
        let entries = reader.read_list(collection_limit, |r| {
            let uuid = r.read_uuid()?;
            let flags = r.read_i8()?;
            let position_update = if flags >= 0 {
                Some(EntityPositionUpdate {
                    relative_flags: flags as u8,
                    x: r.read_f64()?,
                    y: r.read_f64()?,
                    z: r.read_f64()?,
                    yaw: r.read_f32()?,
                    pitch: r.read_f32()?,
                })
            } else {
                None
            };
            let merge_nbt = read_unnamed_compound(r, max_nbt_bytes)?;
            let passenger_op = r.read_varint()?;
            let passengers = match passenger_op {
                0 => PassengerManipulation::None,
                1 => PassengerManipulation::RemoveAll,
                2 => PassengerManipulation::AddList(
                    r.read_list(collection_limit, BufReader::read_uuid)?,
                ),
                3 => PassengerManipulation::RemoveList(
                    r.read_list(collection_limit, BufReader::read_uuid)?,
                ),
                other => {
                    return Err(ProtocolError::InvalidData(format!(
                        "unknown passenger manipulation enum: {other}"
                    )));
                }
            };
            Ok(ManipulateEntityEntry {
                uuid,
                position_update,
                merge_nbt,
                passengers,
            })
        })?;
        Ok(Self { entries })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sDeleteEntity {
    pub uuids: Vec<Uuid>,
}

impl C2sDeleteEntity {
    pub fn read(reader: &mut BufReader<'_>, collection_limit: usize) -> ProtoResult<Self> {
        Ok(Self {
            uuids: reader.read_list(collection_limit, BufReader::read_uuid)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C2sMarkerNbtRequest {
    pub uuid: Uuid,
    pub reason: i32,
}

impl C2sMarkerNbtRequest {
    pub fn read(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        Ok(Self {
            uuid: reader.read_uuid()?,
            reason: reader.read_varint()?,
        })
    }
}

pub fn encode_s2c_marker_nbt_response(uuid: Uuid, custom_data: &NbtCompound) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_uuid(uuid);
    write_unnamed_compound(&mut w, Some(custom_data));
    w.into_bytes()
}

// ---------------------------------------------------------------------------
// Raw Protocol-778 Packet Encoders (for `send_raw_packet`)
// ---------------------------------------------------------------------------

/// Encodes protocol-778 `CAcknowledgeBlockChange` payload (packet ID 5).
pub fn encode_raw_block_changed_ack(sequence_id: i32) -> Vec<u8> {
    let mut w = BufWriter::with_capacity(5);
    w.write_varint(sequence_id);
    w.into_bytes()
}

/// Encodes protocol-778 `CChunksBiomes` payload (packet ID 14) for one or more chunks.
///
/// Vanilla Minecraft encodes `ChunkPos` via `ChunkPos.asLong(x, z) = (z << 32) | (x as u32)`
/// (big-endian `chunk_z` followed by `chunk_x`), followed by the VarInt-prefixed concatenation
/// of `SectionBiomePalette`s across all vertical sections.
///
/// Time complexity: O(c * s * 4096) in chunks `c` and vertical sections per chunk `s`.
pub fn encode_raw_chunks_biomes(
    chunks: &[(i32, i32, Vec<PalettedSection>)],
    max_biome_id: usize,
) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_varint(chunks.len() as i32);
    for (chunk_x, chunk_z, sections) in chunks {
        let chunk_key = (i64::from(*chunk_z) << 32) | i64::from(*chunk_x as u32);
        w.write_i64(chunk_key);
        let mut data = BufWriter::new();
        for section in sections {
            section.write_section_biomes(&mut data, max_biome_id);
        }
        w.write_byte_array(data.as_slice());
    }
    w.into_bytes()
}
