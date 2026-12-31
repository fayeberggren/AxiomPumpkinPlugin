use miniz_oxide::inflate::TINFLStatus;

use crate::block_entities::block_entity_id_for_block;
use crate::protocol::{
    BLUEPRINT_VERSION, BlockPos, BufReader, BufWriter, DATA_VERSION,
    MAX_S2C_BLUEPRINT_MANIFEST_BYTES, ProtoResult, ProtocolError,
    nbt::{
        NbtCompound, NbtTag, read_named_compound, read_unnamed_compound, write_named_compound,
        write_unnamed_compound,
    },
    packets::CompressedBlockEntity,
    palette::{
        BLOCK_SECTION_SIZE, PalettedSection, block_section_index, ceil_log2, pack_paletted_longs,
        unpack_paletted_longs,
    },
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
    let mut joined = String::with_capacity(trimmed.len() + 3);
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        if !joined.is_empty() {
            joined.push('/');
        }
        joined.push_str(seg);
    }
    if !require_bp_ext && !joined.ends_with(".bp") {
        joined.push_str(".bp");
    }
    Some(joined)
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
    mut describe_state: impl FnMut(u32) -> BlockStateDesc,
    max_nbt_bytes: usize,
) -> ProtoResult<Vec<u8>> {
    encode_bp_file_inner(bp, &mut describe_state, max_nbt_bytes)
}

fn encode_bp_file_inner(
    bp: &RawBlueprint,
    describe_state: &mut dyn FnMut(u32) -> BlockStateDesc,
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
    let mut section_lookup: Vec<(i64, &PalettedSection)> = Vec::with_capacity(bp.sections.len());
    let mut regions = Vec::with_capacity(bp.sections.len());
    let mut pal_scratch = NbtPaletteScratch::new();
    for (pos, sec) in &bp.sections {
        section_lookup.push((pos.as_long(), sec));
        let mut region = NbtCompound::new();
        region.insert("X", NbtTag::Int(pos.x));
        region.insert("Y", NbtTag::Int(pos.y));
        region.insert("Z", NbtTag::Int(pos.z));
        region.insert(
            "BlockStates",
            NbtTag::Compound(encode_nbt_block_palette(
                sec,
                describe_state,
                &mut pal_scratch,
            )),
        );
        regions.push(NbtTag::Compound(region));
    }
    crate::sort_by(&mut section_lookup, |a, b| a.0.cmp(&b.0));

    // BlockEntities NBT
    let total_be_limit = max_nbt_bytes.max(16 * 1024 * 1024);
    let mut total_be_bytes = 0usize;
    let mut be_list = Vec::with_capacity(bp.block_entities.len());
    for (pos, compressed_be) in &bp.block_entities {
        let sec_pos = BlockPos::new(pos.x >> 4, pos.y >> 4, pos.z >> 4).as_long();
        let Ok(idx) = section_lookup.binary_search_by_key(&sec_pos, |&(k, _)| k) else {
            continue;
        };
        let sec = section_lookup[idx].1;
        let state_id = sec.get(block_section_index(
            (pos.x & 15) as usize,
            (pos.y & 15) as usize,
            (pos.z & 15) as usize,
        ));
        let desc = describe_state(state_id);
        let Some(be_id) = block_entity_id_for_block(&desc.name) else {
            continue;
        };
        total_be_bytes = total_be_bytes.saturating_add(compressed_be.original_size.max(0) as usize);
        if total_be_bytes > total_be_limit {
            return Err(ProtocolError::LimitExceeded {
                what: "blueprint_block_entities_nbt",
                count: total_be_bytes,
                max: total_be_limit,
            });
        }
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
    let compressed_body = gzip_compress(raw_body.as_slice());

    out.write_i32(compressed_body.len() as i32);
    out.write_bytes(&compressed_body);
    Ok(out.into_bytes())
}

/// 16-entry nibble lookup table for IEEE 802.3 CRC-32 (`0xEDB8_8320`, 64 bytes `.rodata`).
const CRC32_NIBBLE_LUT: [u32; 16] = {
    let mut t = [0u32; 16];
    let mut i = 0usize;
    while i < 16 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 4 {
            c = if (c & 1) != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// Computes IEEE 802.3 CRC-32 (RFC 1952 gzip checksum, polynomial `0xEDB8_8320`) using a 4-bit
/// nibble table.
///
/// Time complexity: O(n) in `data.len()`.
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        crc = (crc >> 4) ^ CRC32_NIBBLE_LUT[(crc & 0x0F) as usize];
        crc = (crc >> 4) ^ CRC32_NIBBLE_LUT[(crc & 0x0F) as usize];
    }
    !crc
}

/// Wraps raw DEFLATE output from `miniz_oxide` in a standard RFC 1952 gzip stream.
///
/// Time complexity: O(n) in `raw.len()`.
pub fn gzip_compress(raw: &[u8]) -> Vec<u8> {
    let deflated = miniz_oxide::deflate::compress_to_vec(raw, 6);
    let mut out = Vec::with_capacity(10 + deflated.len() + 8);
    // RFC 1952 header: ID1=0x1f, ID2=0x8b, CM=8 (deflate), FLG=0, MTIME=0, XFL=0, OS=255
    out.extend_from_slice(&[0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0, 0, 0xFF]);
    out.extend_from_slice(&deflated);
    out.extend_from_slice(&crc32_ieee(raw).to_le_bytes());
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out
}

/// Decodes a single-member RFC 1952 gzip stream up to `limit` uncompressed bytes, verifying
/// CRC-32 and ISIZE.
///
/// Time complexity: O(n) in the decompressed length `n`.
pub fn gzip_decompress_with_limit(compressed: &[u8], limit: usize) -> ProtoResult<Vec<u8>> {
    if compressed.len() < 18 || compressed[0] != 0x1F || compressed[1] != 0x8B {
        return Err(ProtocolError::InvalidData("invalid gzip header"));
    }
    if compressed[2] != 8 {
        return Err(ProtocolError::InvalidData(
            "unsupported gzip compression method",
        ));
    }
    let flg = compressed[3];
    if (flg & 0xE0) != 0 {
        return Err(ProtocolError::InvalidData("invalid gzip reserved flags"));
    }
    let trailer_start = compressed.len() - 8;
    let mut pos = 10usize;
    if (flg & 0x04) != 0 {
        // FEXTRA
        if pos + 2 > trailer_start {
            return Err(ProtocolError::UnexpectedEof);
        }
        let xlen = u16::from_le_bytes([compressed[pos], compressed[pos + 1]]) as usize;
        pos = pos.saturating_add(2).saturating_add(xlen);
    }
    for flag in [0x08u8, 0x10u8] {
        // FNAME, then FCOMMENT (each NUL-terminated)
        if (flg & flag) != 0 {
            let Some(rel) = compressed
                .get(pos..trailer_start)
                .and_then(|s| s.iter().position(|&b| b == 0))
            else {
                return Err(ProtocolError::UnexpectedEof);
            };
            pos += rel + 1;
        }
    }
    if (flg & 0x02) != 0 {
        // FHCRC
        pos = pos.saturating_add(2);
    }
    if pos > trailer_start {
        return Err(ProtocolError::UnexpectedEof);
    }

    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(
        &compressed[pos..trailer_start],
        limit,
    )
    .map_err(|err| match err.status {
        TINFLStatus::HasMoreOutput => ProtocolError::LimitExceeded {
            what: "blueprint_body_gzip",
            count: limit.saturating_add(1),
            max: limit,
        },
        _ => ProtocolError::InvalidData("gzip decode blueprint failed"),
    })?;

    let expected_crc = u32::from_le_bytes([
        compressed[trailer_start],
        compressed[trailer_start + 1],
        compressed[trailer_start + 2],
        compressed[trailer_start + 3],
    ]);
    let expected_len = u32::from_le_bytes([
        compressed[trailer_start + 4],
        compressed[trailer_start + 5],
        compressed[trailer_start + 6],
        compressed[trailer_start + 7],
    ]);
    if crc32_ieee(&raw) != expected_crc || (raw.len() as u32) != expected_len {
        return Err(ProtocolError::InvalidData(
            "gzip trailer checksum or length mismatch",
        ));
    }
    Ok(raw)
}

fn read_i32_len_bytes<'a>(r: &mut BufReader<'a>) -> ProtoResult<&'a [u8]> {
    let len = r.read_i32()?;
    if len < 0 {
        return Err(ProtocolError::InvalidData("negative blueprint section len"));
    }
    r.read_bytes(len as usize)
}

fn read_bp_header_and_thumbnail(
    r: &mut BufReader<'_>,
    max_nbt_bytes: usize,
) -> ProtoResult<(BlueprintHeader, Vec<u8>)> {
    if r.read_i32()? != BLUEPRINT_MAGIC {
        return Err(ProtocolError::InvalidData("not a valid Axiom blueprint file"));
    }
    let header_slice = read_i32_len_bytes(r)?;
    let mut hr = BufReader::new(header_slice);
    let header_nbt = read_named_compound(&mut hr, max_nbt_bytes)?;
    let header = BlueprintHeader::from_nbt(&header_nbt);
    let thumbnail = read_i32_len_bytes(r)?.to_vec();
    Ok((header, thumbnail))
}

/// Reads only the [`BlueprintHeader`] and PNG thumbnail from a `.bp` file for manifest indexing.
///
/// Time complexity: O(h + t) in header length `h` and thumbnail length `t`.
pub fn read_bp_manifest_entry(
    file_bytes: &[u8],
    max_nbt_bytes: usize,
) -> ProtoResult<(BlueprintHeader, Vec<u8>)> {
    let mut r = BufReader::new(file_bytes);
    read_bp_header_and_thumbnail(&mut r, max_nbt_bytes)
}

/// Reads only the [`BlueprintHeader`] and PNG thumbnail directly from `reader` (e.g. an open
/// `std::fs::File`) without reading the compressed block/entity body from disk.
///
/// Time complexity: O(h + t) in header length `h` and thumbnail length `t`.
pub fn read_bp_manifest_from_reader(
    reader: &mut dyn std::io::Read,
    max_nbt_bytes: usize,
    max_thumbnail_bytes: usize,
) -> ProtoResult<(BlueprintHeader, Vec<u8>)> {
    let read_i32_be = |r: &mut dyn std::io::Read| -> ProtoResult<i32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b).map_err(|_| ProtocolError::UnexpectedEof)?;
        Ok(i32::from_be_bytes(b))
    };

    if read_i32_be(reader)? != BLUEPRINT_MAGIC {
        return Err(ProtocolError::InvalidData("not a valid Axiom blueprint file"));
    }
    let header_len = read_i32_be(reader)?;
    if header_len < 0 {
        return Err(ProtocolError::InvalidData("negative blueprint header len"));
    }
    let header_len = header_len as usize;
    if header_len > max_nbt_bytes {
        return Err(ProtocolError::LimitExceeded {
            what: "blueprint_header",
            count: header_len,
            max: max_nbt_bytes,
        });
    }
    let mut header_bytes = vec![0u8; header_len];
    reader
        .read_exact(&mut header_bytes)
        .map_err(|_| ProtocolError::UnexpectedEof)?;
    let mut hr = BufReader::new(&header_bytes);
    let header_nbt = read_named_compound(&mut hr, max_nbt_bytes)?;
    let header = BlueprintHeader::from_nbt(&header_nbt);

    let thumb_len = read_i32_be(reader)?;
    if thumb_len < 0 {
        return Err(ProtocolError::InvalidData("negative thumbnail len"));
    }
    let thumb_len = thumb_len as usize;
    if thumb_len > max_thumbnail_bytes {
        return Err(ProtocolError::LimitExceeded {
            what: "blueprint_thumbnail",
            count: thumb_len,
            max: max_thumbnail_bytes,
        });
    }
    let mut thumbnail = vec![0u8; thumb_len];
    reader
        .read_exact(&mut thumbnail)
        .map_err(|_| ProtocolError::UnexpectedEof)?;
    Ok((header, thumbnail))
}

/// Decodes a full `.bp` file into a [`RawBlueprint`] ready to transmit via `axiom:response_blueprint`.
///
/// Time complexity: O(s * 4096 + b + e) in sections `s`, block entities `b`, and entities `e`.
pub fn decode_bp_file(
    file_bytes: &[u8],
    mut resolve_state: impl FnMut(&str, &[(String, String)]) -> Option<u32>,
    void_air_state_id: u32,
    structure_void_state_id: u32,
    max_nbt_bytes: usize,
) -> ProtoResult<RawBlueprint> {
    decode_bp_file_inner(
        file_bytes,
        &mut resolve_state,
        void_air_state_id,
        structure_void_state_id,
        max_nbt_bytes,
    )
}

type BlockStateResolver<'a> = &'a mut dyn FnMut(&str, &[(String, String)]) -> Option<u32>;

fn decode_bp_file_inner(
    file_bytes: &[u8],
    resolve_state: BlockStateResolver<'_>,
    void_air_state_id: u32,
    structure_void_state_id: u32,
    max_nbt_bytes: usize,
) -> ProtoResult<RawBlueprint> {
    let mut r = BufReader::new(file_bytes);
    let (header, thumbnail) = read_bp_header_and_thumbnail(&mut r, max_nbt_bytes)?;
    let compressed_body = read_i32_len_bytes(&mut r)?;
    let body_limit = max_nbt_bytes.max(16 * 1024 * 1024);
    let raw_body = gzip_decompress_with_limit(compressed_body, body_limit)?;

    let mut br = BufReader::new(&raw_body);
    let mut body_nbt = read_named_compound(&mut br, body_limit)?;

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
            let mut sec = decode_nbt_block_palette(states_tag, resolve_state, empty_id)?;
            // Upgrade v1 blueprints (empty = structure_void) to v2 wire format (empty = void_air).
            if header.version <= 1 && structure_void_state_id != void_air_state_id {
                sec.replace_value(structure_void_state_id, void_air_state_id);
            }
            sections.push((BlockPos::new(x, y, z), sec));
        }
    }

    let mut block_entities = Vec::new();
    if let Some(NbtTag::List(bes)) = body_nbt.remove("BlockEntities") {
        block_entities.reserve(bes.len());
        for tag in bes {
            let NbtTag::Compound(mut be_nbt) = tag else {
                continue;
            };
            let x = be_nbt.get_i32("x").unwrap_or(0);
            let y = be_nbt.get_i32("y").unwrap_or(0);
            let z = be_nbt.get_i32("z").unwrap_or(0);
            be_nbt.retain(|k, _| !matches!(k, "x" | "y" | "z" | "id"));
            block_entities.push((
                BlockPos::new(x, y, z),
                CompressedBlockEntity::compress(&be_nbt),
            ));
        }
    }

    let mut entities = Vec::new();
    if let Some(NbtTag::List(ents)) = body_nbt.remove("Entities") {
        entities.reserve(ents.len());
        for tag in ents {
            if let NbtTag::Compound(c) = tag {
                entities.push(c);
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
            let mark = w.len();
            w.write_string(path);
            header.write_wire(&mut w);
            w.write_byte_array(thumb);
            if wrote_any && w.len() + 1 > MAX_S2C_BLUEPRINT_MANIFEST_BYTES {
                w.truncate(mark);
                break;
            }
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

fn block_state_to_nbt(desc: BlockStateDesc) -> NbtTag {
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
}

/// Reusable scratch buffers for O(4096) palette deduplication across all sections of a blueprint.
struct NbtPaletteScratch {
    ht_keys: Vec<u32>,
    ht_vals: Vec<u16>,
    mapped: Vec<u32>,
}

impl NbtPaletteScratch {
    const TABLE_SIZE: usize = 8192;
    const TABLE_MASK: usize = Self::TABLE_SIZE - 1;

    const fn new() -> Self {
        Self {
            ht_keys: Vec::new(),
            ht_vals: Vec::new(),
            mapped: Vec::new(),
        }
    }

    fn reset(&mut self, entry_count: usize) {
        if self.ht_keys.is_empty() {
            self.ht_keys.resize(Self::TABLE_SIZE, 0);
            self.ht_vals.resize(Self::TABLE_SIZE, u16::MAX);
        } else {
            self.ht_vals.fill(u16::MAX);
        }
        self.mapped.clear();
        self.mapped.reserve(entry_count);
    }
}

/// Encodes a 4096-entry [`PalettedSection`] into Minecraft's disk NBT `{palette, data}` format.
///
/// Time complexity: O(1) for `Single`, O(4096) for `Dense`.
fn encode_nbt_block_palette(
    sec: &PalettedSection,
    describe_state: &mut dyn FnMut(u32) -> BlockStateDesc,
    scratch: &mut NbtPaletteScratch,
) -> NbtCompound {
    let entries = match sec {
        PalettedSection::Single { value, .. } => {
            let mut out = NbtCompound::new();
            out.insert(
                "palette",
                NbtTag::List(vec![block_state_to_nbt(describe_state(*value))]),
            );
            return out;
        }
        PalettedSection::Dense(entries) => entries.as_slice(),
    };

    // Open-addressed hash table (8192 slots for <= 4096 unique section states, load factor <= 0.5)
    // guarantees O(4096) palette deduplication without HashMap monomorphisation.
    scratch.reset(entries.len());
    let mut palette_ids: Vec<u32> = Vec::new();

    for &id in entries {
        let mut slot = ((id.wrapping_mul(0x9E37_79B1)) >> 19) as usize & NbtPaletteScratch::TABLE_MASK;
        let pal_idx = loop {
            let existing = scratch.ht_vals[slot];
            if existing == u16::MAX {
                let idx = palette_ids.len() as u32;
                palette_ids.push(id);
                scratch.ht_keys[slot] = id;
                scratch.ht_vals[slot] = idx as u16;
                break idx;
            }
            if scratch.ht_keys[slot] == id {
                break u32::from(existing);
            }
            slot = (slot + 1) & NbtPaletteScratch::TABLE_MASK;
        };
        scratch.mapped.push(pal_idx);
    }

    let palette_nbt: Vec<NbtTag> = palette_ids
        .iter()
        .map(|&id| block_state_to_nbt(describe_state(id)))
        .collect();

    let mut out = NbtCompound::new();
    out.insert("palette", NbtTag::List(palette_nbt));

    if palette_ids.len() > 1 {
        let bits = ceil_log2(palette_ids.len()).max(4);
        let values_per_long = 64 / usize::from(bits);
        let mut data = Vec::with_capacity(BLOCK_SECTION_SIZE.div_ceil(values_per_long));
        pack_paletted_longs(&scratch.mapped, bits, |word| data.push(word as i64));
        out.insert("data", NbtTag::LongArray(data));
    }

    out
}

/// Decodes Minecraft's disk NBT `{palette, data}` format into a 4096-entry [`PalettedSection`].
///
/// Time complexity: O(4096).
fn decode_nbt_block_palette(
    tag: &NbtCompound,
    resolve_state: BlockStateResolver<'_>,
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
        let props: Vec<(String, String)> = comp
            .get_compound("Properties")
            .map(|c| {
                c.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.to_owned(), s.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        palette.push(resolve_state(name, &props).unwrap_or(fallback_id));
    }

    if palette.len() == 1 {
        return Ok(PalettedSection::filled(BLOCK_SECTION_SIZE, palette[0]));
    }

    let Some(NbtTag::LongArray(data)) = tag.get("data") else {
        return Ok(PalettedSection::filled(BLOCK_SECTION_SIZE, palette[0]));
    };

    let bits = ceil_log2(palette.len()).max(4);
    let mut entries = unpack_paletted_longs(
        data.iter().map(|&raw| Ok(raw as u64)),
        BLOCK_SECTION_SIZE,
        bits,
        |pal_idx| Ok(*palette.get(pal_idx as usize).unwrap_or(&fallback_id)),
    )?;
    entries.resize(BLOCK_SECTION_SIZE, fallback_id);
    Ok(PalettedSection::from_dense(entries))
}
