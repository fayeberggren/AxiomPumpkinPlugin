use std::collections::HashMap;
use std::io::{Read, Write};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};

use crate::block_entities::block_entity_id_for_block;
use crate::protocol::{
    BLUEPRINT_VERSION, BlockPos, BufReader, BufWriter, DATA_VERSION,
    MAX_S2C_BLUEPRINT_MANIFEST_BYTES, ProtoResult, ProtocolError,
    nbt::{
        NbtCompound, NbtTag, read_named_compound, read_unnamed_compound, write_named_compound,
        write_unnamed_compound,
    },
    packets::CompressedBlockEntity,
    palette::{BLOCK_SECTION_SIZE, PalettedSection, block_section_index, ceil_log2},
};

pub const BLUEPRINT_MAGIC: i32 = 0x0AE5_BB36;

#[derive(Debug, Clone, PartialEq)]
pub struct BlueprintHeader {
    pub version: i32,
    pub name: String,
    pub author: String,
    pub tags: Vec<String>,
    pub thumbnail_yaw: f32,
    pub thumbnail_pitch: f32,
    pub locked_thumbnail: bool,
    pub block_count: i32,
    pub contains_air: bool,
}

impl BlueprintHeader {
    pub fn read_wire(reader: &mut BufReader<'_>) -> ProtoResult<Self> {
        let version = reader.read_varint()?;
        let name = reader.read_string(32_767)?;
        let author = reader.read_string(32_767)?;
        let tags = reader.read_list(1024, |r| r.read_string(32_767))?;
        let block_count = reader.read_i32()?;
        let contains_air = reader.read_bool()?;
        Ok(Self {
            version,
            name,
            author,
            tags,
            thumbnail_yaw: 135.0,
            thumbnail_pitch: 30.0,
            locked_thumbnail: true,
            block_count,
            contains_air,
        })
    }

    pub fn write_wire(&self, writer: &mut BufWriter) {
        writer.write_varint(BLUEPRINT_VERSION);
        writer.write_string(&self.name);
        writer.write_string(&self.author);
        writer.write_list(&self.tags, |buf, t| buf.write_string(t));
        writer.write_i32(self.block_count);
        writer.write_bool(self.contains_air);
    }

    pub fn from_nbt(tag: &NbtCompound) -> Self {
        let version = tag.get_i32("Version").unwrap_or(BLUEPRINT_VERSION);
        let name = tag.get_str("Name").unwrap_or("").to_owned();
        let author = tag.get_str("Author").unwrap_or("").to_owned();
        let thumbnail_yaw = tag.get_f32("ThumbnailYaw").unwrap_or(135.0);
        let thumbnail_pitch = tag.get_f32("ThumbnailPitch").unwrap_or(30.0);
        let locked_thumbnail = tag.get_bool("LockedThumbnail").unwrap_or(false);
        let block_count = tag.get_i32("BlockCount").unwrap_or(0);
        let contains_air = tag.get_bool("ContainsAir").unwrap_or(false);
        let tags = tag
            .get_list("Tags")
            .map(|list| {
                list.iter()
                    .filter_map(|t| t.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            version,
            name,
            author,
            tags,
            thumbnail_yaw,
            thumbnail_pitch,
            locked_thumbnail,
            block_count,
            contains_air,
        }
    }

    pub fn to_nbt(&self) -> NbtCompound {
        let mut tag = NbtCompound::new();
        let tags = self
            .tags
            .iter()
            .map(|t| NbtTag::String(t.clone()))
            .collect();
        tag.insert("Version", NbtTag::Int(BLUEPRINT_VERSION));
        tag.insert("Name", NbtTag::String(self.name.clone()));
        tag.insert("Author", NbtTag::String(self.author.clone()));
        tag.insert("Tags", NbtTag::List(tags));
        tag.insert("ThumbnailYaw", NbtTag::Float(self.thumbnail_yaw));
        tag.insert("ThumbnailPitch", NbtTag::Float(self.thumbnail_pitch));
        tag.insert(
            "LockedThumbnail",
            NbtTag::Byte(i8::from(self.locked_thumbnail)),
        );
        tag.insert("BlockCount", NbtTag::Int(self.block_count));
        tag.insert("ContainsAir", NbtTag::Byte(i8::from(self.contains_air)));
        tag
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawBlueprint {
    pub header: BlueprintHeader,
    pub thumbnail: Vec<u8>,
    pub sections: Vec<(BlockPos, PalettedSection)>,
    pub block_entities: Vec<(BlockPos, CompressedBlockEntity)>,
    pub entities: Vec<NbtCompound>,
}

impl RawBlueprint {
    /// Decodes `RawBlueprint` from wire bytes (`axiom:upload_blueprint`).
    ///
    /// Time complexity: O(s * 4096 + b + e) in sections `s`, block entities `b`, and entities `e`.
    pub fn read_wire(
        reader: &mut BufReader<'_>,
        max_block_state_id: usize,
        max_bytes: usize,
    ) -> ProtoResult<Self> {
        let header = BlueprintHeader::read_wire(reader)?;
        let thumbnail = reader.read_byte_array(max_bytes)?;

        let chunk_count = reader.read_varint_usize("blueprint_sections", 4096)?;
        let mut sections = Vec::with_capacity(chunk_count.min(256));
        for _ in 0..chunk_count {
            let pos = reader.read_block_pos()?;
            let states = PalettedSection::read_blocks(reader, max_block_state_id)?;
            sections.push((pos, states));
        }

        let be_count = reader.read_varint_usize("blueprint_block_entities", 65_536)?;
        let mut block_entities = Vec::with_capacity(be_count.min(256));
        for _ in 0..be_count {
            let pos = reader.read_block_pos()?;
            let be = CompressedBlockEntity::read(reader, max_bytes)?;
            block_entities.push((pos, be));
        }

        let entity_count = reader.read_varint_usize("blueprint_entities", 65_536)?;
        let mut entities = Vec::with_capacity(entity_count.min(64));
        for _ in 0..entity_count {
            if let Some(tag) = read_unnamed_compound(reader, max_bytes)? {
                entities.push(tag);
            }
        }

        Ok(Self {
            header,
            thumbnail,
            sections,
            block_entities,
            entities,
        })
    }

    /// Encodes `RawBlueprint` into wire bytes (`axiom:response_blueprint`).
    ///
    /// Time complexity: O(s * 4096 + b + e) in sections `s`, block entities `b`, and entities `e`.
    pub fn write_wire(&self, writer: &mut BufWriter, max_block_state_id: usize) {
        self.header.write_wire(writer);
        writer.write_byte_array(&self.thumbnail);
        writer.write_list(&self.sections, |buf, (pos, sec)| {
            buf.write_block_pos(*pos);
            sec.write_blocks(buf, max_block_state_id);
        });
        writer.write_list(&self.block_entities, |buf, (pos, be)| {
            buf.write_block_pos(*pos);
            be.write(buf);
        });
        writer.write_list(&self.entities, |buf, tag| {
            write_unnamed_compound(buf, Some(tag));
        });
    }
}

/// Sanitizes an Axiom blueprint path (`"/folder/name.bp"` or `"/folder/name"`) into a safe
/// relative path without leading slash or traversal segments (`..`).
///
/// Time complexity: O(n) in the path length `n`.
pub fn sanitize_blueprint_relative_path(raw_path: &str, require_bp_ext: bool) -> Option<String> {
    if !raw_path.starts_with('/') || raw_path.contains('\\') || raw_path.contains('\0') {
        return None;
    }
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    if require_bp_ext && !trimmed.ends_with(".bp") {
        return None;
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    let joined = parts.join("/");
    if !require_bp_ext && !joined.ends_with(".bp") {
        Some(format!("{joined}.bp"))
    } else {
        Some(joined)
    }
}

/// Resolved block state metadata `(name, properties)` used when converting between `.bp` NBT palettes
/// and runtime numeric block state IDs.
pub struct BlockStateDesc {
    pub name: String,
    pub properties: Vec<(String, String)>,
}

/// Encodes a [`RawBlueprint`] into Axiom's official `.bp` v2 file format (gzip-compressed NBT body).
///
/// Time complexity: O(s * 4096 + b + e) in sections `s`, block entities `b`, and entities `e`.
pub fn encode_bp_file(
    bp: &RawBlueprint,
    describe_state: impl Fn(u32) -> BlockStateDesc,
    max_nbt_bytes: usize,
) -> ProtoResult<Vec<u8>> {
    let mut out = BufWriter::new();
    out.write_i32(BLUEPRINT_MAGIC);

    // Header NBT
    let mut header_buf = BufWriter::new();
    write_named_compound(&mut header_buf, &bp.header.to_nbt());
    let header_bytes = header_buf.into_bytes();
    out.write_i32(header_bytes.len() as i32);
    out.write_bytes(&header_bytes);

    // Thumbnail PNG bytes
    out.write_i32(bp.thumbnail.len() as i32);
    out.write_bytes(&bp.thumbnail);

    // BlockRegion NBT
    let mut section_lookup: HashMap<BlockPos, &PalettedSection> =
        HashMap::with_capacity(bp.sections.len());
    let mut regions = Vec::with_capacity(bp.sections.len());
    for (pos, sec) in &bp.sections {
        section_lookup.insert(*pos, sec);
        let mut region = NbtCompound::new();
        region.insert("X", NbtTag::Int(pos.x));
        region.insert("Y", NbtTag::Int(pos.y));
        region.insert("Z", NbtTag::Int(pos.z));
        region.insert(
            "BlockStates",
            NbtTag::Compound(encode_nbt_block_palette(sec, &describe_state)),
        );
        regions.push(NbtTag::Compound(region));
    }

    // BlockEntities NBT
    let mut be_list = Vec::with_capacity(bp.block_entities.len());
    for (pos, compressed_be) in &bp.block_entities {
        let sec_pos = BlockPos::new(pos.x >> 4, pos.y >> 4, pos.z >> 4);
        let Some(sec) = section_lookup.get(&sec_pos) else {
            continue;
        };
        let state_id = sec.get(block_section_index(
            (pos.x & 15) as usize,
            (pos.y & 15) as usize,
            (pos.z & 15) as usize,
        ));
        let desc = describe_state(state_id);
        let Some(be_id) = block_entity_id_for_block(&desc.name) else {
            continue;
        };
        let mut tag = compressed_be.decompress(max_nbt_bytes)?;
        tag.insert("x", NbtTag::Int(pos.x));
        tag.insert("y", NbtTag::Int(pos.y));
        tag.insert("z", NbtTag::Int(pos.z));
        tag.insert("id", NbtTag::String(be_id.to_owned()));
        be_list.push(NbtTag::Compound(tag));
    }

    let mut body = NbtCompound::new();
    body.insert("DataVersion", NbtTag::Int(DATA_VERSION));
    body.insert("BlockRegion", NbtTag::List(regions));
    body.insert("BlockEntities", NbtTag::List(be_list));
    body.insert(
        "Entities",
        NbtTag::List(bp.entities.iter().cloned().map(NbtTag::Compound).collect()),
    );

    let mut raw_body = BufWriter::new();
    write_named_compound(&mut raw_body, &body);
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(raw_body.as_slice())
        .map_err(|e| ProtocolError::InvalidData(format!("gzip compress blueprint failed: {e}")))?;
    let compressed_body = gz
        .finish()
        .map_err(|e| ProtocolError::InvalidData(format!("gzip finish blueprint failed: {e}")))?;

    out.write_i32(compressed_body.len() as i32);
    out.write_bytes(&compressed_body);
    Ok(out.into_bytes())
}

/// Reads only the [`BlueprintHeader`] and PNG thumbnail from a `.bp` file for manifest indexing.
///
/// Time complexity: O(h + t) in header length `h` and thumbnail length `t`.
pub fn read_bp_manifest_entry(
    file_bytes: &[u8],
    max_nbt_bytes: usize,
) -> ProtoResult<(BlueprintHeader, Vec<u8>)> {
    let mut r = BufReader::new(file_bytes);
    let magic = r.read_i32()?;
    if magic != BLUEPRINT_MAGIC {
        return Err(ProtocolError::InvalidData(
            "not a valid Axiom blueprint file".into(),
        ));
    }
    let header_len = r.read_i32()?;
    if header_len < 0 {
        return Err(ProtocolError::InvalidData(
            "negative blueprint header len".into(),
        ));
    }
    let header_slice = r.read_bytes(header_len as usize)?;
    let mut hr = BufReader::new(header_slice);
    let header_nbt = read_named_compound(&mut hr, max_nbt_bytes)?;
    let header = BlueprintHeader::from_nbt(&header_nbt);

    let thumb_len = r.read_i32()?;
    if thumb_len < 0 {
        return Err(ProtocolError::InvalidData("negative thumbnail len".into()));
    }
    let thumbnail = r.read_bytes(thumb_len as usize)?.to_vec();
    Ok((header, thumbnail))
}

/// Decodes a full `.bp` file into a [`RawBlueprint`] ready to transmit via `axiom:response_blueprint`.
///
/// Time complexity: O(s * 4096 + b + e) in sections `s`, block entities `b`, and entities `e`.
pub fn decode_bp_file(
    file_bytes: &[u8],
    resolve_state: impl Fn(&str, &[(String, String)]) -> Option<u32>,
    void_air_state_id: u32,
    structure_void_state_id: u32,
    max_nbt_bytes: usize,
) -> ProtoResult<RawBlueprint> {
    let mut r = BufReader::new(file_bytes);
    let magic = r.read_i32()?;
    if magic != BLUEPRINT_MAGIC {
        return Err(ProtocolError::InvalidData(
            "not a valid Axiom blueprint file".into(),
        ));
    }
    let header_len = r.read_i32()?;
    if header_len < 0 {
        return Err(ProtocolError::InvalidData(
            "negative blueprint header len".into(),
        ));
    }
    let header_slice = r.read_bytes(header_len as usize)?;
    let mut hr = BufReader::new(header_slice);
    let header_nbt = read_named_compound(&mut hr, max_nbt_bytes)?;
    let header = BlueprintHeader::from_nbt(&header_nbt);

    let thumb_len = r.read_i32()?;
    if thumb_len < 0 {
        return Err(ProtocolError::InvalidData("negative thumbnail len".into()));
    }
    let thumbnail = r.read_bytes(thumb_len as usize)?.to_vec();

    let body_len = r.read_i32()?;
    if body_len < 0 {
        return Err(ProtocolError::InvalidData(
            "negative blueprint body len".into(),
        ));
    }
    let compressed_body = r.read_bytes(body_len as usize)?;
    let mut gz = GzDecoder::new(compressed_body);
    let mut raw_body = Vec::new();
    gz.read_to_end(&mut raw_body)
        .map_err(|e| ProtocolError::InvalidData(format!("gzip decode blueprint failed: {e}")))?;

    let mut br = BufReader::new(&raw_body);
    let body_nbt = read_named_compound(&mut br, max_nbt_bytes.max(16 * 1024 * 1024))?;

    let empty_id = if header.version <= 1 {
        structure_void_state_id
    } else {
        void_air_state_id
    };

    let mut sections = Vec::new();
    if let Some(regions) = body_nbt.get_list("BlockRegion") {
        for tag in regions {
            let Some(region) = tag.as_compound() else {
                continue;
            };
            let x = region.get_i32("X").unwrap_or(0);
            let y = region.get_i32("Y").unwrap_or(0);
            let z = region.get_i32("Z").unwrap_or(0);
            let Some(states_tag) = region.get_compound("BlockStates") else {
                continue;
            };
            let mut sec = decode_nbt_block_palette(states_tag, &resolve_state, empty_id)?;
            // Upgrade v1 blueprints (empty = structure_void) to v2 wire format (empty = void_air).
            if header.version <= 1 && structure_void_state_id != void_air_state_id {
                sec.replace_value(structure_void_state_id, void_air_state_id);
            }
            sections.push((BlockPos::new(x, y, z), sec));
        }
    }

    let mut block_entities = Vec::new();
    if let Some(bes) = body_nbt.get_list("BlockEntities") {
        for tag in bes {
            let Some(be_nbt) = tag.as_compound() else {
                continue;
            };
            let x = be_nbt.get_i32("x").unwrap_or(0);
            let y = be_nbt.get_i32("y").unwrap_or(0);
            let z = be_nbt.get_i32("z").unwrap_or(0);
            let mut stripped = be_nbt.clone();
            stripped.remove("x");
            stripped.remove("y");
            stripped.remove("z");
            stripped.remove("id");
            block_entities.push((
                BlockPos::new(x, y, z),
                CompressedBlockEntity::compress(&stripped),
            ));
        }
    }

    let mut entities = Vec::new();
    if let Some(ents) = body_nbt.get_list("Entities") {
        for tag in ents {
            if let Some(c) = tag.as_compound() {
                entities.push(c.clone());
            }
        }
    }

    Ok(RawBlueprint {
        header,
        thumbnail,
        sections,
        block_entities,
        entities,
    })
}

/// Encodes multipart S2C `axiom:blueprint_manifest` packets split at ~1 MB.
///
/// Time complexity: O(m) in manifest entry count `m` and thumbnail sizes.
pub fn encode_s2c_blueprint_manifest(
    entries: &[(String, BlueprintHeader, Vec<u8>)],
) -> Vec<Vec<u8>> {
    if entries.is_empty() {
        let mut w = BufWriter::new();
        w.write_bool(true);
        w.write_string("");
        return vec![w.into_bytes()];
    }

    let mut packets = Vec::new();
    let mut idx = 0usize;
    let mut first = true;
    while idx < entries.len() {
        let mut w = BufWriter::new();
        w.write_bool(first);
        first = false;
        let mut wrote_any = false;
        while idx < entries.len() {
            let (path, header, thumb) = &entries[idx];
            let est = path.len() + thumb.len() + 64;
            if wrote_any && w.len() + est > MAX_S2C_BLUEPRINT_MANIFEST_BYTES {
                break;
            }
            w.write_string(path);
            header.write_wire(&mut w);
            w.write_byte_array(thumb);
            idx += 1;
            wrote_any = true;
        }
        w.write_string("");
        packets.push(w.into_bytes());
    }
    packets
}

/// Encodes S2C `axiom:response_blueprint`.
pub fn encode_s2c_response_blueprint(
    path: &str,
    blueprint: &RawBlueprint,
    max_block_state_id: usize,
) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_string(path);
    blueprint.write_wire(&mut w, max_block_state_id);
    w.into_bytes()
}

/// Encodes a 4096-entry [`PalettedSection`] into Minecraft's disk NBT `{palette, data}` format.
///
/// Time complexity: O(1) for `Single`, O(4096) for `Dense`.
fn encode_nbt_block_palette(
    sec: &PalettedSection,
    describe_state: &impl Fn(u32) -> BlockStateDesc,
) -> NbtCompound {
    let entries = match sec {
        PalettedSection::Single { value, .. } => {
            let desc = describe_state(*value);
            let mut entry = NbtCompound::new();
            entry.insert("Name", NbtTag::String(desc.name));
            if !desc.properties.is_empty() {
                let mut props = NbtCompound::new();
                for (k, v) in desc.properties {
                    props.insert(k, NbtTag::String(v));
                }
                entry.insert("Properties", NbtTag::Compound(props));
            }
            let mut out = NbtCompound::new();
            out.insert("palette", NbtTag::List(vec![NbtTag::Compound(entry)]));
            return out;
        }
        PalettedSection::Dense(entries) => entries.as_slice(),
    };

    let mut palette_ids: Vec<u32> = Vec::new();
    let mut index_map: HashMap<u32, usize> = HashMap::new();
    for &id in entries {
        index_map.entry(id).or_insert_with(|| {
            let idx = palette_ids.len();
            palette_ids.push(id);
            idx
        });
    }

    let palette_nbt: Vec<NbtTag> = palette_ids
        .iter()
        .map(|&id| {
            let desc = describe_state(id);
            let mut entry = NbtCompound::new();
            entry.insert("Name", NbtTag::String(desc.name));
            if !desc.properties.is_empty() {
                let mut props = NbtCompound::new();
                for (k, v) in desc.properties {
                    props.insert(k, NbtTag::String(v));
                }
                entry.insert("Properties", NbtTag::Compound(props));
            }
            NbtTag::Compound(entry)
        })
        .collect();

    let mut out = NbtCompound::new();
    out.insert("palette", NbtTag::List(palette_nbt));

    if palette_ids.len() > 1 {
        let bits = ceil_log2(palette_ids.len()).max(4);
        let values_per_long = 64 / usize::from(bits);
        let long_count = BLOCK_SECTION_SIZE.div_ceil(values_per_long);
        let mut data = Vec::with_capacity(long_count);
        let mut idx = 0usize;
        for _ in 0..long_count {
            let mut word: u64 = 0;
            for slot in 0..values_per_long {
                if idx >= entries.len() {
                    break;
                }
                let pal_idx = index_map[&entries[idx]] as u64;
                word |= pal_idx << (slot * usize::from(bits));
                idx += 1;
            }
            data.push(word as i64);
        }
        out.insert("data", NbtTag::LongArray(data));
    }

    out
}

/// Decodes Minecraft's disk NBT `{palette, data}` format into a 4096-entry [`PalettedSection`].
///
/// Time complexity: O(4096).
fn decode_nbt_block_palette(
    tag: &NbtCompound,
    resolve_state: &impl Fn(&str, &[(String, String)]) -> Option<u32>,
    fallback_id: u32,
) -> ProtoResult<PalettedSection> {
    let Some(palette_list) = tag.get_list("palette") else {
        return Ok(PalettedSection::filled(BLOCK_SECTION_SIZE, fallback_id));
    };
    if palette_list.is_empty() {
        return Ok(PalettedSection::filled(BLOCK_SECTION_SIZE, fallback_id));
    }

    let mut palette = Vec::with_capacity(palette_list.len());
    for entry in palette_list {
        let Some(comp) = entry.as_compound() else {
            palette.push(fallback_id);
            continue;
        };
        let name = comp.get_str("Name").unwrap_or("minecraft:void_air");
        let mut props = Vec::new();
        if let Some(prop_comp) = comp.get_compound("Properties") {
            for (k, v) in prop_comp.iter() {
                if let Some(s) = v.as_str() {
                    props.push((k.to_owned(), s.to_owned()));
                }
            }
        }
        palette.push(resolve_state(name, &props).unwrap_or(fallback_id));
    }

    if palette.len() == 1 {
        return Ok(PalettedSection::filled(BLOCK_SECTION_SIZE, palette[0]));
    }

    let Some(NbtTag::LongArray(data)) = tag.get("data") else {
        return Ok(PalettedSection::filled(BLOCK_SECTION_SIZE, palette[0]));
    };

    let bits = ceil_log2(palette.len()).max(4);
    let values_per_long = 64 / usize::from(bits);
    let mask = (1u64 << bits) - 1;
    let mut entries = Vec::with_capacity(BLOCK_SECTION_SIZE);

    for &raw_word in data {
        let word = raw_word as u64;
        for slot in 0..values_per_long {
            if entries.len() == BLOCK_SECTION_SIZE {
                break;
            }
            let pal_idx = ((word >> (slot * usize::from(bits))) & mask) as usize;
            entries.push(*palette.get(pal_idx).unwrap_or(&fallback_id));
        }
    }
    entries.resize(BLOCK_SECTION_SIZE, fallback_id);
    Ok(PalettedSection::from_dense(entries))
}
