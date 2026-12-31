pub mod nbt;
pub mod packets;
pub mod palette;
pub mod zstd_codec;

use std::fmt;

/// Axiom network API version implemented by this plugin (matches AxiomPaperPlugin 6.0.1+26.4).
pub const API_VERSION: i32 = 10;
/// Minecraft Java Edition 26.4.1 network protocol version (matches Pumpkin `0.3.1+26.4.1-26.70`).
pub const PROTOCOL_VERSION: i32 = 779;
/// Minecraft 26.4.1 world/data version (`WORLD_VERSION = 5141` in Pumpkin `0.3.1+26.4.1-26.70`).
pub const DATA_VERSION: i32 = 5141;

/// Returns whether a client's reported Minecraft protocol version shares Pumpkin `26.4`'s registries.
///
/// Time complexity: O(1).
pub const fn is_supported_protocol_version(protocol_version: i32) -> bool {
    protocol_version == 778 || protocol_version == 779
}

pub const SERVER_CONFIG_VERSION: u8 = 0;
pub const BLUEPRINT_VERSION: i32 = 2;

/// Sentinel packed position (`BlockPos.asLong(-33554432, -2048, -33554432)` = `0x8000_0020_0000_0800`).
pub const MIN_POSITION_LONG: i64 = BlockPos::new(-33_554_432, -2048, -33_554_432).as_long();

pub const TUNNEL_BUFFER_FLAG_FIRST: u8 = 1;
pub const TUNNEL_BUFFER_FLAG_LAST: u8 = 2;
pub const TUNNEL_PACKET_FLAG_ZSTD_COMPRESSED: u8 = 1;

pub const DEFAULT_TUNNEL_SPLIT_SIZE: i32 = 31_000;
pub const DEFAULT_MAX_TUNNEL_PACKET_SIZE: i32 = 2_097_152;
pub const DEFAULT_COLLECTION_READ_LIMIT: usize = 1024;
pub const LARGE_COLLECTION_READ_LIMIT: usize = 32_767;
pub const DEFAULT_NBT_ACCOUNTER_LIMIT: usize = 131_072;
pub const MAX_S2C_CHUNK_RESPONSE_BYTES: usize = 0x100_000 - 64;
pub const MAX_S2C_ENTITY_RESPONSE_BYTES: usize = 0x100_000;
pub const MAX_S2C_BLUEPRINT_MANIFEST_BYTES: usize = 1_000_000;
pub const MAX_HEIGHTMAP_BYTES: usize = 2_000_000;

/// Protocol-778 clientbound Play packet IDs used via `send_raw_packet`.
pub const PACKET_ID_BLOCK_CHANGED_ACK: i32 = 5;
pub const PACKET_ID_CHUNKS_BIOMES: i32 = 14;

/// C2S channel names.
pub mod c2s {
    pub const TUNNEL: &str = "axiom:tunnel";
    pub const HELLO: &str = "axiom:hello";
    pub const SET_GAMEMODE: &str = "axiom:set_gamemode";
    pub const SET_FLY_SPEED: &str = "axiom:set_fly_speed";
    pub const TELEPORT: &str = "axiom:teleport";
    pub const SET_WORLD_TIME: &str = "axiom:set_world_time";
    pub const SET_NO_PHYSICAL_TRIGGER: &str = "axiom:set_no_physical_trigger";
    pub const SET_WORLD_PROPERTY: &str = "axiom:set_world_property";
    pub const REQUEST_CHUNK_DATA: &str = "axiom:request_chunk_data";
    pub const REQUEST_ENTITY_DATA: &str = "axiom:request_entity_data";
    pub const SPAWN_ENTITY: &str = "axiom:spawn_entity";
    pub const MANIPULATE_ENTITY: &str = "axiom:manipulate_entity";
    pub const DELETE_ENTITY: &str = "axiom:delete_entity";
    pub const MARKER_NBT_REQUEST: &str = "axiom:marker_nbt_request";
    pub const SET_BLOCK: &str = "axiom:set_block";
    pub const SET_BUFFER: &str = "axiom:set_buffer";
    pub const TICK_BLOCKS: &str = "axiom:tick_blocks";
    pub const UPLOAD_BLUEPRINT: &str = "axiom:upload_blueprint";
    pub const REQUEST_BLUEPRINT: &str = "axiom:request_blueprint";
    pub const ANNOTATION_UPDATE: &str = "axiom:annotation_update";
}

/// S2C channel names.
pub mod s2c {
    pub const HELLO: &str = "axiom:hello";
    pub const GOODBYE: &str = "axiom:goodbye";
    pub const ENABLE: &str = "axiom:enable";
    pub const UPDATE_AVAILABLE_DISPATCH_SENDS: &str = "axiom:update_available_dispatch_sends";
    pub const RESTRICTIONS: &str = "axiom:restrictions";
    pub const RESPONSE_CHUNK_DATA: &str = "axiom:response_chunk_data";
    pub const RESPONSE_ENTITY_DATA: &str = "axiom:response_entity_data";
    pub const REGISTER_WORLD_PROPERTIES: &str = "axiom:register_world_properties";
    pub const SET_WORLD_PROPERTY: &str = "axiom:set_world_property";
    pub const ACK_WORLD_PROPERTIES: &str = "axiom:ack_world_properties";
    pub const MARKER_NBT_RESPONSE: &str = "axiom:marker_nbt_response";
    pub const ANNOTATION_UPDATE: &str = "axiom:annotation_update";
    pub const BLUEPRINT_MANIFEST: &str = "axiom:blueprint_manifest";
    pub const RESPONSE_BLUEPRINT: &str = "axiom:response_blueprint";
    pub const ADD_SERVER_HEIGHTMAP: &str = "axiom:add_server_heightmap";
    pub const CUSTOM_BLOCKS: &str = "axiom:custom_blocks";
    pub const REGISTER_CUSTOM_ITEMS: &str = "axiom:register_custom_items";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    UnexpectedEof,
    VarIntTooLong,
    InvalidUtf8,
    LimitExceeded {
        what: &'static str,
        count: usize,
        max: usize,
    },
    TrailingBytes(usize),
    InvalidData(&'static str),
}

impl ProtocolError {
    /// Appends a human-readable description to `out` without pulling in `core::fmt`.
    pub fn write_message(&self, out: &mut String) {
        match *self {
            Self::UnexpectedEof => out.push_str("unexpected end of buffer"),
            Self::VarIntTooLong => out.push_str("varint exceeded 5 bytes"),
            Self::InvalidUtf8 => out.push_str("invalid UTF-8 string"),
            Self::LimitExceeded { what, count, max } => {
                out.push_str(what);
                out.push_str(" size ");
                crate::push_u64(out, count as u64);
                out.push_str(" exceeds limit ");
                crate::push_u64(out, max as u64);
            }
            Self::TrailingBytes(n) => {
                crate::push_u64(out, n as u64);
                out.push_str(" unread trailing bytes in packet");
            }
            Self::InvalidData(msg) => out.push_str(msg),
        }
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = String::new();
        self.write_message(&mut s);
        f.write_str(&s)
    }
}

impl std::error::Error for ProtocolError {}

pub type ProtoResult<T> = Result<T, ProtocolError>;

/// Packed Minecraft block or section coordinates (26-bit X, 26-bit Z, 12-bit Y).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub const fn as_long(self) -> i64 {
        let x = (self.x as i64) & 0x03FF_FFFF;
        let z = (self.z as i64) & 0x03FF_FFFF;
        let y = (self.y as i64) & 0x0FFF;
        (x << 38) | (z << 12) | y
    }

    pub const fn from_long(raw: i64) -> Self {
        let x = (raw >> 38) as i32;
        let y = ((raw << 52) >> 52) as i32;
        let z = ((raw << 26) >> 38) as i32;
        Self { x, y, z }
    }

    pub const fn clamped_for_bounds(self) -> Self {
        const fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
            if v < lo {
                lo
            } else if v > hi {
                hi
            } else {
                v
            }
        }
        Self {
            x: clamp_i32(self.x, -33_554_431, 33_554_431),
            y: clamp_i32(self.y, -2047, 2047),
            z: clamp_i32(self.z, -33_554_431, 33_554_431),
        }
    }
}

/// 128-bit UUID stored in big-endian byte order (most-significant 64 bits first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uuid(pub [u8; 16]);

impl Uuid {
    pub const fn from_u64_pair(hi: u64, lo: u64) -> Self {
        let hi_b = hi.to_be_bytes();
        let lo_b = lo.to_be_bytes();
        Self([
            hi_b[0], hi_b[1], hi_b[2], hi_b[3], hi_b[4], hi_b[5], hi_b[6], hi_b[7], lo_b[0],
            lo_b[1], lo_b[2], lo_b[3], lo_b[4], lo_b[5], lo_b[6], lo_b[7],
        ])
    }

    pub const fn to_u64_pair(self) -> (u64, u64) {
        let hi = u64::from_be_bytes([
            self.0[0], self.0[1], self.0[2], self.0[3], self.0[4], self.0[5], self.0[6], self.0[7],
        ]);
        let lo = u64::from_be_bytes([
            self.0[8], self.0[9], self.0[10], self.0[11], self.0[12], self.0[13], self.0[14],
            self.0[15],
        ]);
        (hi, lo)
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut buf = [b'-'; 36];
        let mut out = 0usize;
        for (i, &byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                out += 1;
            }
            buf[out] = HEX[(byte >> 4) as usize];
            buf[out + 1] = HEX[(byte & 0x0F) as usize];
            out += 2;
        }
        // SAFETY: `buf` contains only ASCII hex digits and '-'.
        let s = std::str::from_utf8(&buf).unwrap_or("");
        f.write_str(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockHitResult {
    pub block_pos: BlockPos,
    pub direction: u8,
    pub click_x: f32,
    pub click_y: f32,
    pub click_z: f32,
    pub inside: bool,
    pub world_border: bool,
}

/// Big-endian cursor over Minecraft `FriendlyByteBuf` wire bytes.
pub struct BufReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BufReader<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub const fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining_slice(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }

    pub fn ensure_fully_read(&self) -> ProtoResult<()> {
        let rem = self.remaining();
        if rem != 0 {
            return Err(ProtocolError::TrailingBytes(rem));
        }
        Ok(())
    }

    pub fn read_bytes(&mut self, len: usize) -> ProtoResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(ProtocolError::UnexpectedEof)?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or(ProtocolError::UnexpectedEof)?;
        self.pos = end;
        Ok(slice)
    }

    fn read_array<const N: usize>(&mut self) -> ProtoResult<[u8; N]> {
        let rest = self.data.get(self.pos..).unwrap_or(&[]);
        let Some((head, _)) = rest.split_first_chunk::<N>() else {
            return Err(ProtocolError::UnexpectedEof);
        };
        self.pos += N;
        Ok(*head)
    }

    pub fn read_u8(&mut self) -> ProtoResult<u8> {
        Ok(self.read_array::<1>()?[0])
    }

    pub fn read_i8(&mut self) -> ProtoResult<i8> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_bool(&mut self) -> ProtoResult<bool> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_u16(&mut self) -> ProtoResult<u16> {
        Ok(u16::from_be_bytes(self.read_array()?))
    }

    pub fn read_i16(&mut self) -> ProtoResult<i16> {
        Ok(i16::from_be_bytes(self.read_array()?))
    }

    pub fn read_i32(&mut self) -> ProtoResult<i32> {
        Ok(i32::from_be_bytes(self.read_array()?))
    }

    pub fn read_i64(&mut self) -> ProtoResult<i64> {
        Ok(i64::from_be_bytes(self.read_array()?))
    }

    pub fn read_u64(&mut self) -> ProtoResult<u64> {
        Ok(self.read_i64()? as u64)
    }

    pub fn read_f32(&mut self) -> ProtoResult<f32> {
        Ok(f32::from_be_bytes(self.read_array()?))
    }

    pub fn read_f32_array<const N: usize>(&mut self) -> ProtoResult<[f32; N]> {
        let mut out = [0.0; N];
        for slot in &mut out {
            *slot = self.read_f32()?;
        }
        Ok(out)
    }

    pub fn read_f64(&mut self) -> ProtoResult<f64> {
        Ok(f64::from_be_bytes(self.read_array()?))
    }

    /// Reads a Minecraft 32-bit LEB128 VarInt.
    ///
    /// Time complexity: O(1) (at most 5 bytes).
    pub fn read_varint(&mut self) -> ProtoResult<i32> {
        let mut value: u32 = 0;
        let mut shift: u32 = 0;
        for _ in 0..5 {
            let byte = self.read_u8()?;
            value |= u32::from(byte & 0x7F) << shift;
            if (byte & 0x80) == 0 {
                return Ok(value as i32);
            }
            shift += 7;
        }
        Err(ProtocolError::VarIntTooLong)
    }

    pub fn read_varint_usize(&mut self, what: &'static str, max: usize) -> ProtoResult<usize> {
        let raw = self.read_varint()?;
        if raw < 0 {
            return Err(ProtocolError::InvalidData("negative length prefix"));
        }
        let count = raw as usize;
        if count > max {
            return Err(ProtocolError::LimitExceeded { what, count, max });
        }
        Ok(count)
    }

    pub fn read_string(&mut self, max_bytes: usize) -> ProtoResult<String> {
        let len = self.read_varint_usize("string", max_bytes)?;
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| ProtocolError::InvalidUtf8)
    }

    pub fn read_byte_array(&mut self, max_len: usize) -> ProtoResult<Vec<u8>> {
        let len = self.read_varint_usize("byte_array", max_len)?;
        Ok(self.read_bytes(len)?.to_vec())
    }

    pub fn read_uuid(&mut self) -> ProtoResult<Uuid> {
        Ok(Uuid(self.read_array()?))
    }

    pub fn read_block_pos(&mut self) -> ProtoResult<BlockPos> {
        Ok(BlockPos::from_long(self.read_i64()?))
    }

    pub fn read_block_hit_result(&mut self) -> ProtoResult<BlockHitResult> {
        let block_pos = self.read_block_pos()?;
        let dir_raw = self.read_varint()?;
        if !(0..=5).contains(&dir_raw) {
            return Err(ProtocolError::InvalidData("invalid block hit direction"));
        }
        let direction = dir_raw as u8;
        let click_x = self.read_f32()?;
        let click_y = self.read_f32()?;
        let click_z = self.read_f32()?;
        let inside = self.read_bool()?;
        let world_border = self.read_bool()?;
        Ok(BlockHitResult {
            block_pos,
            direction,
            click_x,
            click_y,
            click_z,
            inside,
            world_border,
        })
    }

    /// Reads a length-prefixed list of items up to `max_count`.
    ///
    /// Time complexity: O(n) in the decoded item count `n`.
    pub fn read_list<T>(
        &mut self,
        max_count: usize,
        mut read_item: impl FnMut(&mut Self) -> ProtoResult<T>,
    ) -> ProtoResult<Vec<T>> {
        let count = self.read_varint_usize("list", max_count)?;
        let mut out = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            out.push(read_item(self)?);
        }
        Ok(out)
    }
}

/// Encoded byte length of a Minecraft 32-bit LEB128 VarInt (`1..=5`).
#[inline]
pub const fn varint_len(v: i32) -> usize {
    let x = v as u32;
    if x < (1 << 7) {
        1
    } else if x < (1 << 14) {
        2
    } else if x < (1 << 21) {
        3
    } else if x < (1 << 28) {
        4
    } else {
        5
    }
}

/// Growable big-endian Minecraft `FriendlyByteBuf` encoder.
#[derive(Debug, Default, Clone)]
pub struct BufWriter {
    buf: Vec<u8>,
}

impl BufWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }

    pub fn truncate(&mut self, len: usize) {
        self.buf.truncate(len);
    }

    pub fn reserve(&mut self, additional: usize) {
        self.buf.reserve(additional);
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.buf
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn write_bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_i8(&mut self, v: i8) {
        self.buf.push(v as u8);
    }

    pub fn write_bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_f32_array(&mut self, vals: &[f32]) {
        for &v in vals {
            self.write_f32(v);
        }
    }

    pub fn write_f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    /// Writes a Minecraft 32-bit LEB128 VarInt.
    ///
    /// Time complexity: O(1) (at most 5 bytes).
    pub fn write_varint(&mut self, v: i32) {
        let mut x = v as u32;
        loop {
            if (x & !0x7F) == 0 {
                self.buf.push(x as u8);
                return;
            }
            self.buf.push(((x & 0x7F) as u8) | 0x80);
            x >>= 7;
        }
    }

    pub fn write_string(&mut self, s: &str) {
        self.write_varint(s.len() as i32);
        self.buf.extend_from_slice(s.as_bytes());
    }

    pub fn write_byte_array(&mut self, data: &[u8]) {
        self.write_varint(data.len() as i32);
        self.buf.extend_from_slice(data);
    }

    pub fn write_uuid(&mut self, uuid: Uuid) {
        self.buf.extend_from_slice(&uuid.0);
    }

    pub fn write_block_pos(&mut self, pos: BlockPos) {
        self.write_i64(pos.as_long());
    }

    /// Writes a length-prefixed collection.
    ///
    /// Time complexity: O(n) in the number of items `n`.
    pub fn write_list<T>(&mut self, items: &[T], mut write_item: impl FnMut(&mut Self, &T)) {
        self.write_varint(items.len() as i32);
        for item in items {
            write_item(self, item);
        }
    }
}
