use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::{BufReader, BufWriter, ProtoResult, ProtocolError};

/// Number of block entries in one 16x16x16 chunk section.
pub const BLOCK_SECTION_SIZE: usize = 4096;
/// Number of 4x4x4 biome quart entries in one 16x16x16 chunk section.
pub const BIOME_SECTION_SIZE: usize = 64;

/// Computes `ceil(log2(count))`, minimum 1.
pub const fn ceil_log2(count: usize) -> u8 {
    if count <= 1 {
        return 1;
    }
    (usize::BITS - (count - 1).leading_zeros()) as u8
}

/// Computes the dense storage index inside a 16x16x16 block section (`y` major, then `z`, then `x`).
#[inline]
pub const fn block_section_index(x: usize, y: usize, z: usize) -> usize {
    (y << 8) | (z << 4) | x
}

/// Computes the dense storage index inside a 4x4x4 biome section (`y` major, then `z`, then `x`).
#[inline]
pub const fn biome_section_index(qx: usize, qy: usize, qz: usize) -> usize {
    (qy << 4) | (qz << 2) | qx
}

/// Decoded section palette (block states or biomes), storing homogeneous sections in O(1) memory
/// to prevent single-value amplification attacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PalettedSection {
    Single { value: u32, len: usize },
    Dense(Vec<u32>),
}

impl PalettedSection {
    pub const fn filled(len: usize, value: u32) -> Self {
        Self::Single { value, len }
    }

    pub fn from_dense(entries: Vec<u32>) -> Self {
        if let Some(&first) = entries.first()
            && entries.iter().all(|&v| v == first)
        {
            return Self::Single {
                value: first,
                len: entries.len(),
            };
        }
        Self::Dense(entries)
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Single { len, .. } => *len,
            Self::Dense(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn get(&self, index: usize) -> u32 {
        match self {
            Self::Single { value, .. } => *value,
            Self::Dense(v) => v[index],
        }
    }

    /// Converts to a mutable dense slice, expanding a homogeneous `Single` section on demand.
    ///
    /// Time complexity: O(N) on first expansion from `Single`, O(1) if already `Dense`.
    pub fn make_dense_mut(&mut self) -> &mut Vec<u32> {
        if let Self::Single { value, len } = *self {
            *self = Self::Dense(vec![value; len]);
        }
        match self {
            Self::Dense(v) => v,
            Self::Single { .. } => unreachable!(),
        }
    }

    /// Replaces all occurrences of `from` with `to` in-place.
    ///
    /// Time complexity: O(1) for `Single`, O(N) for `Dense`.
    pub fn replace_value(&mut self, from: u32, to: u32) {
        match self {
            Self::Single { value, .. } => {
                if *value == from {
                    *value = to;
                }
            }
            Self::Dense(v) => {
                for id in v.iter_mut() {
                    if *id == from {
                        *id = to;
                    }
                }
            }
        }
    }

    /// Reads a Minecraft 1.21.5+ / 26.4 (protocol >= 770) `PalettedContainer` for block states (4096 entries),
    /// rejecting any block state ID `>= max_block_state_id`.
    ///
    /// Time complexity: O(1) for `Single`, O(4096) for indirect/direct.
    pub fn read_blocks(reader: &mut BufReader<'_>, max_block_state_id: usize) -> ProtoResult<Self> {
        read_paletted_container(
            reader,
            BLOCK_SECTION_SIZE,
            8,
            ceil_log2(max_block_state_id),
            max_block_state_id,
        )
    }

    /// Writes a Minecraft 26.4 `PalettedContainer` for block states (4096 entries).
    ///
    /// Time complexity: O(1) for `Single`, O(4096) for `Dense`.
    pub fn write_blocks(&self, writer: &mut BufWriter, max_block_state_id: usize) {
        debug_assert_eq!(self.len(), BLOCK_SECTION_SIZE);
        write_paletted_container(writer, self, 4, 8, ceil_log2(max_block_state_id));
    }

    /// Writes a Minecraft 26.4 `SectionBiomePalette` (16x16x16 = 4096 per-block biome IDs).
    ///
    /// Time complexity: O(1) for `Single`, O(4096) for `Dense`.
    pub fn write_section_biomes(&self, writer: &mut BufWriter, max_biome_id: usize) {
        debug_assert_eq!(self.len(), BLOCK_SECTION_SIZE);
        write_paletted_container(writer, self, 1, 8, ceil_log2(max_biome_id));
    }

    /// Reads a Minecraft 26.4 `PalettedContainer` for legacy 4x4x4 biomes (64 quart entries).
    ///
    /// Time complexity: O(1) for `Single`, O(64) for indirect/direct.
    pub fn read_biomes(reader: &mut BufReader<'_>, max_biome_id: usize) -> ProtoResult<Self> {
        read_paletted_container(
            reader,
            BIOME_SECTION_SIZE,
            3,
            ceil_log2(max_biome_id),
            max_biome_id,
        )
    }

    /// Writes a Minecraft 26.4 `PalettedContainer` for biomes (64 quart entries).
    ///
    /// Time complexity: O(1) for `Single`, O(64) for `Dense`.
    pub fn write_biomes(&self, writer: &mut BufWriter, max_biome_id: usize) {
        debug_assert_eq!(self.len(), BIOME_SECTION_SIZE);
        write_paletted_container(writer, self, 1, 3, ceil_log2(max_biome_id));
    }

    /// Returns `true` if every entry equals `empty_id`.
    ///
    /// Time complexity: O(1) for `Single`, O(N) for `Dense`.
    pub fn is_all(&self, empty_id: u32) -> bool {
        match self {
            Self::Single { value, .. } => *value == empty_id,
            Self::Dense(v) => v.iter().all(|&id| id == empty_id),
        }
    }
}

/// Decodes a Minecraft 1.21.5+ / 26.4 `PalettedContainer` without a `dataArrayLength` VarInt prefix.
///
/// Time complexity: O(1) for `Single`, O(entry_count) for indirect/direct.
fn read_paletted_container(
    reader: &mut BufReader<'_>,
    entry_count: usize,
    max_indirect_bits: u8,
    direct_bits: u8,
    max_valid_id: usize,
) -> ProtoResult<PalettedSection> {
    let raw_bits = reader.read_u8()?;
    if raw_bits == 0 {
        let single_id = reader.read_varint()?;
        if single_id < 0 || (single_id as usize) >= max_valid_id {
            return Err(ProtocolError::InvalidData(format!(
                "single palette id {single_id} out of range 0..{max_valid_id}"
            )));
        }
        return Ok(PalettedSection::Single {
            value: single_id as u32,
            len: entry_count,
        });
    }

    let (bits, palette): (u8, Option<Vec<u32>>) = if raw_bits <= max_indirect_bits {
        let palette_len = reader.read_varint_usize("palette", 1usize << raw_bits)?;
        let mut palette = Vec::with_capacity(palette_len);
        for _ in 0..palette_len {
            let id = reader.read_varint()?;
            if id < 0 || (id as usize) >= max_valid_id {
                return Err(ProtocolError::InvalidData(format!(
                    "palette entry id {id} out of range 0..{max_valid_id}"
                )));
            }
            palette.push(id as u32);
        }
        (raw_bits, Some(palette))
    } else {
        let effective_bits = if raw_bits >= direct_bits && raw_bits <= 32 {
            raw_bits
        } else {
            direct_bits
        };
        (effective_bits, None)
    };

    if bits == 0 || bits > 32 {
        return Err(ProtocolError::InvalidData(format!(
            "invalid palette bits per entry: {bits}"
        )));
    }

    let values_per_long = 64 / usize::from(bits);
    let long_count = entry_count.div_ceil(values_per_long);
    let mask = (1u64 << bits) - 1;

    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..long_count {
        let word = reader.read_u64()?;
        for slot in 0..values_per_long {
            if entries.len() == entry_count {
                break;
            }
            let raw_val = ((word >> (slot * usize::from(bits))) & mask) as u32;
            let resolved = match &palette {
                Some(pal) => *pal.get(raw_val as usize).ok_or_else(|| {
                    ProtocolError::InvalidData(format!(
                        "palette index {raw_val} out of bounds (len {})",
                        pal.len()
                    ))
                })?,
                None => {
                    if (raw_val as usize) >= max_valid_id {
                        return Err(ProtocolError::InvalidData(format!(
                            "direct palette id {raw_val} out of range 0..{max_valid_id}"
                        )));
                    }
                    raw_val
                }
            };
            entries.push(resolved);
        }
    }

    Ok(PalettedSection::from_dense(entries))
}

/// Encodes a Minecraft 1.21.5+ / 26.4 `PalettedContainer` without a `dataArrayLength` VarInt prefix.
///
/// Time complexity: O(1) for `Single`, O(entry_count) amortized for `Dense`.
fn write_paletted_container(
    writer: &mut BufWriter,
    section: &PalettedSection,
    min_indirect_bits: u8,
    max_indirect_bits: u8,
    direct_bits: u8,
) {
    let entries = match section {
        PalettedSection::Single { value, .. } => {
            writer.write_u8(0);
            writer.write_varint(*value as i32);
            return;
        }
        PalettedSection::Dense(entries) => entries.as_slice(),
    };

    if entries.is_empty() {
        writer.write_u8(0);
        writer.write_varint(0);
        return;
    }

    let first = entries[0];
    if entries.iter().all(|&v| v == first) {
        writer.write_u8(0);
        writer.write_varint(first as i32);
        return;
    }

    let max_indirect_entries = 1usize << max_indirect_bits;
    let mut palette: Vec<u32> = Vec::new();
    let mut index_map = HashMap::<u32, u32>::new();
    let mut use_direct = false;

    for &val in entries {
        if let Entry::Vacant(e) = index_map.entry(val) {
            if palette.len() >= max_indirect_entries {
                use_direct = true;
                break;
            }
            let idx = palette.len() as u32;
            palette.push(val);
            e.insert(idx);
        }
    }

    let bits = if use_direct {
        direct_bits.max(1)
    } else {
        ceil_log2(palette.len()).max(min_indirect_bits)
    };

    writer.write_u8(bits);
    if !use_direct {
        writer.write_varint(palette.len() as i32);
        for &id in &palette {
            writer.write_varint(id as i32);
        }
    }

    let values_per_long = 64 / usize::from(bits);
    let mut idx = 0usize;
    while idx < entries.len() {
        let mut word: u64 = 0;
        for slot in 0..values_per_long {
            if idx >= entries.len() {
                break;
            }
            let encoded = if use_direct {
                u64::from(entries[idx])
            } else {
                u64::from(index_map[&entries[idx]])
            };
            word |= encoded << (slot * usize::from(bits));
            idx += 1;
        }
        writer.write_u64(word);
    }
}
