use super::{BufReader, BufWriter, ProtoResult, ProtocolError};

/// Number of block entries in one 16x16x16 chunk section.
pub const BLOCK_SECTION_SIZE: usize = 4096;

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

/// Packs `values` into Minecraft 1.16+ non-spanning 64-bit words at `bits` per entry, calling
/// `emit(word)` for each packed word.
///
/// Time complexity: O(n) in `values.len()`.
pub fn pack_paletted_longs(values: &[u32], bits: u8, mut emit: impl FnMut(u64)) {
    if bits == 0 || bits > 32 {
        return;
    }
    let values_per_long = 64 / usize::from(bits);
    let bits_usize = usize::from(bits);
    for chunk in values.chunks(values_per_long) {
        let mut word = 0u64;
        let mut shift = 0usize;
        for &val in chunk {
            word |= u64::from(val) << shift;
            shift += bits_usize;
        }
        emit(word);
    }
}

/// Packs `u8` indirect palette indices into Minecraft 1.16+ non-spanning 64-bit words.
///
/// Time complexity: O(n) in `values.len()`.
fn pack_paletted_longs_u8(values: &[u8], bits: u8, mut emit: impl FnMut(u64)) {
    if bits == 0 || bits > 8 {
        return;
    }
    let values_per_long = 64 / usize::from(bits);
    let bits_usize = usize::from(bits);
    for chunk in values.chunks(values_per_long) {
        let mut word = 0u64;
        let mut shift = 0usize;
        for &val in chunk {
            word |= u64::from(val) << shift;
            shift += bits_usize;
        }
        emit(word);
    }
}

/// Unpacks up to `entry_count` bit-packed entries of width `bits` from `words`, mapping each raw
/// entry through `resolve`.
///
/// Time complexity: O(entry_count).
pub fn unpack_paletted_longs(
    words: impl Iterator<Item = ProtoResult<u64>>,
    entry_count: usize,
    bits: u8,
    mut resolve: impl FnMut(u32) -> ProtoResult<u32>,
) -> ProtoResult<Vec<u32>> {
    if bits == 0 || bits > 32 {
        return Err(ProtocolError::InvalidData("invalid palette bits per entry"));
    }
    let values_per_long = 64 / usize::from(bits);
    let bits_usize = usize::from(bits);
    let mask = (1u64 << bits) - 1;
    let mut entries = Vec::with_capacity(entry_count);

    for word_res in words {
        let word = word_res?;
        let take = (entry_count - entries.len()).min(values_per_long);
        let mut shift = 0usize;
        for _ in 0..take {
            let raw_val = ((word >> shift) & mask) as u32;
            entries.push(resolve(raw_val)?);
            shift += bits_usize;
        }
        if entries.len() == entry_count {
            break;
        }
    }
    Ok(entries)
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
            Self::Dense(v) => v.get(index).copied().unwrap_or(0),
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
            return Err(ProtocolError::InvalidData("single palette id out of range"));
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
                return Err(ProtocolError::InvalidData("palette entry id out of range"));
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
        return Err(ProtocolError::InvalidData("invalid palette bits per entry"));
    }

    let values_per_long = 64 / usize::from(bits);
    let long_count = entry_count.div_ceil(values_per_long);
    let mut first_val: Option<u32> = None;
    let mut all_same = true;
    let entries = unpack_paletted_longs(
        (0..long_count).map(|_| reader.read_u64()),
        entry_count,
        bits,
        |raw_val| {
            let resolved = match &palette {
                Some(pal) => pal
                    .get(raw_val as usize)
                    .copied()
                    .ok_or(ProtocolError::InvalidData("palette index out of bounds"))?,
                None => {
                    if (raw_val as usize) >= max_valid_id {
                        return Err(ProtocolError::InvalidData("direct palette id out of range"));
                    }
                    raw_val
                }
            };
            match first_val {
                Some(f) if f != resolved => all_same = false,
                None => first_val = Some(resolved),
                _ => {}
            }
            Ok(resolved)
        },
    )?;

    if all_same && let Some(value) = first_val {
        return Ok(PalettedSection::Single {
            value,
            len: entries.len(),
        });
    }
    Ok(PalettedSection::Dense(entries))
}

/// Encodes a Minecraft 1.21.5+ / 26.4 `PalettedContainer` without a `dataArrayLength` VarInt prefix.
///
/// Uses a stack-allocated 512-slot open-addressed index table for O(entry_count) indirect
/// palette deduplication with zero heap allocation for mapped indices.
///
/// Time complexity: O(1) for `Single`, O(entry_count) for `Dense`.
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

    // max_indirect_bits is 8 (blocks, <= 256) or 3 (biomes, <= 8); load factor <= 0.5 in 512 slots.
    const TABLE_SIZE: usize = 512;
    const TABLE_MASK: usize = TABLE_SIZE - 1;
    let max_indirect_entries = (1usize << max_indirect_bits).min(256);

    let mut palette = [0u32; 256];
    let mut palette_len = 0usize;
    let mut ht_keys = [0u32; TABLE_SIZE];
    let mut ht_vals = [u16::MAX; TABLE_SIZE];
    let mut mapped = [0u8; BLOCK_SECTION_SIZE];
    let mut use_direct = entries.len() > BLOCK_SECTION_SIZE;

    if !use_direct {
        for (i, &val) in entries.iter().enumerate() {
            let mut slot = ((val.wrapping_mul(0x9E37_79B1)) >> 23) as usize & TABLE_MASK;
            let pal_idx = loop {
                let existing = ht_vals[slot];
                if existing == u16::MAX {
                    if palette_len >= max_indirect_entries {
                        use_direct = true;
                        break 0u8;
                    }
                    let idx = palette_len as u8;
                    palette[palette_len] = val;
                    palette_len += 1;
                    ht_keys[slot] = val;
                    ht_vals[slot] = u16::from(idx);
                    break idx;
                }
                if ht_keys[slot] == val {
                    break existing as u8;
                }
                slot = (slot + 1) & TABLE_MASK;
            };
            if use_direct {
                break;
            }
            mapped[i] = pal_idx;
        }
    }

    if !use_direct && palette_len == 1 {
        writer.write_u8(0);
        writer.write_varint(palette[0] as i32);
        return;
    }

    if use_direct {
        let bits = direct_bits.max(1);
        writer.write_u8(bits);
        pack_paletted_longs(entries, bits, |word| writer.write_u64(word));
    } else {
        let bits = ceil_log2(palette_len).max(min_indirect_bits);
        writer.write_u8(bits);
        writer.write_varint(palette_len as i32);
        for &id in &palette[..palette_len] {
            writer.write_varint(id as i32);
        }
        pack_paletted_longs_u8(&mapped[..entries.len()], bits, |word| {
            writer.write_u64(word);
        });
    }
}
