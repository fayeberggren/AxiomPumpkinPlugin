use crate::protocol::{BufReader, BufWriter, ProtoResult, ProtocolError, Uuid, varint_len};

const ANNOTATIONS_FILE_MAGIC: [u8; 4] = *b"AXAN";
const ANNOTATIONS_FILE_VERSION: u8 = 1;
const OPAQUE_ALPHA: i32 = 0xFF00_0000u32 as i32;
const MAX_ANNOTATIONS_PER_WORLD: usize = 4096;
/// Keep full-sync payloads safely under Minecraft's 1 MiB S2C custom-payload limit.
const MAX_ANNOTATION_SYNC_BYTES: usize = 900_000;

#[derive(Debug, Clone, PartialEq)]
pub enum AnnotationData {
    Line {
        x: i32,
        y: i32,
        z: i32,
        line_width: f32,
        colour: i32,
        offsets: Vec<u8>,
    },
    Text {
        text: String,
        pos: [f32; 3],
        rot: [f32; 4],
        direction: u8,
        fallback_yaw: f32,
        scale: f32,
        billboard_mode: u8,
        colour: i32,
        shadow: bool,
    },
    Image {
        image_url: String,
        pos: [f32; 3],
        rot: [f32; 4],
        direction: u8,
        fallback_yaw: f32,
        width: f32,
        opacity: f32,
        billboard_mode: u8,
    },
    FreehandOutline {
        x: i32,
        y: i32,
        z: i32,
        offset_count: i32,
        colour: i32,
        offsets: Vec<u8>,
    },
    LinesOutline {
        positions: Vec<i64>,
        colour: i32,
    },
    BoxOutline {
        from_x: i32,
        from_y: i32,
        from_z: i32,
        to_x: i32,
        to_y: i32,
        to_z: i32,
        colour: i32,
    },
}

impl AnnotationData {
    /// Exact serialized byte length matching [`AnnotationData::write`] without allocating.
    ///
    /// Time complexity: O(1).
    pub fn encoded_len(&self) -> usize {
        match self {
            Self::Line {
                x, y, z, offsets, ..
            } => {
                1 + varint_len(*x)
                    + varint_len(*y)
                    + varint_len(*z)
                    + 4
                    + 4
                    + varint_len(offsets.len() as i32)
                    + offsets.len()
            }
            Self::Text { text, .. } => {
                1 + varint_len(text.len() as i32) + text.len() + 12 + 16 + 1 + 4 + 4 + 1 + 4 + 1
            }
            Self::Image { image_url, .. } => {
                1 + varint_len(image_url.len() as i32) + image_url.len() + 12 + 16 + 1 + 4 + 4 + 4 + 1
            }
            Self::FreehandOutline {
                x,
                y,
                z,
                offset_count,
                offsets,
                ..
            } => {
                1 + varint_len(*x)
                    + varint_len(*y)
                    + varint_len(*z)
                    + varint_len(*offset_count)
                    + 4
                    + varint_len(offsets.len() as i32)
                    + offsets.len()
            }
            Self::LinesOutline { positions, .. } => {
                1 + varint_len(positions.len() as i32) + positions.len() * 8 + 4
            }
            Self::BoxOutline {
                from_x,
                from_y,
                from_z,
                to_x,
                to_y,
                to_z,
                ..
            } => {
                1 + varint_len(*from_x)
                    + varint_len(*from_y)
                    + varint_len(*from_z)
                    + varint_len(*to_x)
                    + varint_len(*to_y)
                    + varint_len(*to_z)
                    + 4
            }
        }
    }

    pub fn set_position(&mut self, new_pos: [f32; 3]) {
        match self {
            Self::Text { pos, .. } | Self::Image { pos, .. } => *pos = new_pos,
            _ => {}
        }
    }

    pub fn set_rotation(&mut self, new_rot: [f32; 4]) {
        match self {
            Self::Text { rot, .. } | Self::Image { rot, .. } => *rot = new_rot,
            _ => {}
        }
    }

    pub fn read(reader: &mut BufReader<'_>, max_bytes: usize) -> ProtoResult<Self> {
        match reader.read_u8()? {
            0 => Ok(Self::Line {
                x: reader.read_varint()?,
                y: reader.read_varint()?,
                z: reader.read_varint()?,
                line_width: reader.read_f32()?,
                colour: reader.read_i32()? | OPAQUE_ALPHA,
                offsets: reader.read_byte_array(max_bytes)?,
            }),
            1 => Ok(Self::Text {
                text: reader.read_string(32_767)?,
                pos: reader.read_f32_array()?,
                rot: reader.read_f32_array()?,
                direction: reader.read_u8()?,
                fallback_yaw: reader.read_f32()?,
                scale: reader.read_f32()?,
                billboard_mode: reader.read_u8()?,
                colour: reader.read_i32()?,
                shadow: reader.read_bool()?,
            }),
            2 => Ok(Self::Image {
                image_url: reader.read_string(32_767)?,
                pos: reader.read_f32_array()?,
                rot: reader.read_f32_array()?,
                direction: reader.read_u8()?,
                fallback_yaw: reader.read_f32()?,
                width: reader.read_f32()?,
                opacity: reader.read_f32()?,
                billboard_mode: reader.read_u8()?,
            }),
            3 => Ok(Self::FreehandOutline {
                x: reader.read_varint()?,
                y: reader.read_varint()?,
                z: reader.read_varint()?,
                offset_count: reader.read_varint()?,
                colour: reader.read_i32()? | OPAQUE_ALPHA,
                offsets: reader.read_byte_array(max_bytes)?,
            }),
            4 => {
                let count = reader.read_varint_usize("lines_outline_positions", max_bytes / 8)?;
                let mut positions = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    positions.push(reader.read_i64()?);
                }
                Ok(Self::LinesOutline {
                    positions,
                    colour: reader.read_i32()? | OPAQUE_ALPHA,
                })
            }
            5 => Ok(Self::BoxOutline {
                from_x: reader.read_varint()?,
                from_y: reader.read_varint()?,
                from_z: reader.read_varint()?,
                to_x: reader.read_varint()?,
                to_y: reader.read_varint()?,
                to_z: reader.read_varint()?,
                colour: reader.read_i32()? | OPAQUE_ALPHA,
            }),
            _ => Err(ProtocolError::InvalidData("unknown annotation data type")),
        }
    }

    pub fn write(&self, writer: &mut BufWriter) {
        match self {
            Self::Line {
                x,
                y,
                z,
                line_width,
                colour,
                offsets,
            } => {
                writer.write_u8(0);
                writer.write_varint(*x);
                writer.write_varint(*y);
                writer.write_varint(*z);
                writer.write_f32(*line_width);
                writer.write_i32(*colour | OPAQUE_ALPHA);
                writer.write_byte_array(offsets);
            }
            Self::Text {
                text,
                pos,
                rot,
                direction,
                fallback_yaw,
                scale,
                billboard_mode,
                colour,
                shadow,
            } => {
                writer.write_u8(1);
                writer.write_string(text);
                writer.write_f32_array(pos);
                writer.write_f32_array(rot);
                writer.write_u8(*direction);
                writer.write_f32(*fallback_yaw);
                writer.write_f32(*scale);
                writer.write_u8(*billboard_mode);
                writer.write_i32(*colour);
                writer.write_bool(*shadow);
            }
            Self::Image {
                image_url,
                pos,
                rot,
                direction,
                fallback_yaw,
                width,
                opacity,
                billboard_mode,
            } => {
                writer.write_u8(2);
                writer.write_string(image_url);
                writer.write_f32_array(pos);
                writer.write_f32_array(rot);
                writer.write_u8(*direction);
                writer.write_f32(*fallback_yaw);
                writer.write_f32(*width);
                writer.write_f32(*opacity);
                writer.write_u8(*billboard_mode);
            }
            Self::FreehandOutline {
                x,
                y,
                z,
                offset_count,
                colour,
                offsets,
            } => {
                writer.write_u8(3);
                writer.write_varint(*x);
                writer.write_varint(*y);
                writer.write_varint(*z);
                writer.write_varint(*offset_count);
                writer.write_i32(*colour | OPAQUE_ALPHA);
                writer.write_byte_array(offsets);
            }
            Self::LinesOutline { positions, colour } => {
                writer.write_u8(4);
                writer.write_varint(positions.len() as i32);
                for &p in positions {
                    writer.write_i64(p);
                }
                writer.write_i32(*colour | OPAQUE_ALPHA);
            }
            Self::BoxOutline {
                from_x,
                from_y,
                from_z,
                to_x,
                to_y,
                to_z,
                colour,
            } => {
                writer.write_u8(5);
                writer.write_varint(*from_x);
                writer.write_varint(*from_y);
                writer.write_varint(*from_z);
                writer.write_varint(*to_x);
                writer.write_varint(*to_y);
                writer.write_varint(*to_z);
                writer.write_i32(*colour | OPAQUE_ALPHA);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnnotationUpdateAction {
    Create { uuid: Uuid, data: AnnotationData },
    Delete { uuid: Uuid },
    Move { uuid: Uuid, to: [f32; 3] },
    ClearAll,
    Rotate { uuid: Uuid, to: [f32; 4] },
}

impl AnnotationUpdateAction {
    pub fn read(reader: &mut BufReader<'_>, max_bytes: usize) -> ProtoResult<Self> {
        match reader.read_u8()? {
            0 => Ok(Self::Create {
                uuid: reader.read_uuid()?,
                data: AnnotationData::read(reader, max_bytes)?,
            }),
            1 => Ok(Self::Delete {
                uuid: reader.read_uuid()?,
            }),
            2 => Ok(Self::Move {
                uuid: reader.read_uuid()?,
                to: reader.read_f32_array()?,
            }),
            3 => Ok(Self::ClearAll),
            4 => Ok(Self::Rotate {
                uuid: reader.read_uuid()?,
                to: reader.read_f32_array()?,
            }),
            _ => Err(ProtocolError::InvalidData("unknown annotation update action")),
        }
    }

    pub fn write(&self, writer: &mut BufWriter) {
        match self {
            Self::Create { uuid, data } => {
                writer.write_u8(0);
                writer.write_uuid(*uuid);
                data.write(writer);
            }
            Self::Delete { uuid } => {
                writer.write_u8(1);
                writer.write_uuid(*uuid);
            }
            Self::Move { uuid, to } => {
                writer.write_u8(2);
                writer.write_uuid(*uuid);
                writer.write_f32_array(to);
            }
            Self::ClearAll => writer.write_u8(3),
            Self::Rotate { uuid, to } => {
                writer.write_u8(4);
                writer.write_uuid(*uuid);
                writer.write_f32_array(to);
            }
        }
    }
}

/// Decodes a C2S or S2C `axiom:annotation_update` payload.
///
/// Time complexity: O(a) in action count `a` and payload size.
pub fn decode_annotation_updates(
    reader: &mut BufReader<'_>,
    collection_limit: usize,
    max_bytes: usize,
) -> ProtoResult<Vec<AnnotationUpdateAction>> {
    reader.read_list(collection_limit, |r| {
        AnnotationUpdateAction::read(r, max_bytes)
    })
}

/// Encodes an S2C `axiom:annotation_update` payload.
///
/// Time complexity: O(a) in action count `a`.
pub fn encode_annotation_updates(actions: &[AnnotationUpdateAction]) -> Vec<u8> {
    let mut w = BufWriter::new();
    w.write_list(actions, |buf, action| action.write(buf));
    w.into_bytes()
}

/// Ordered per-world annotation store preserving insertion order.
#[derive(Debug, Clone)]
pub struct WorldAnnotations {
    entries: Vec<(Uuid, AnnotationData)>,
    /// Running sum of `1 + 16 + data.encoded_len()` across all stored entries.
    entries_sync_bytes: usize,
}

impl Default for WorldAnnotations {
    fn default() -> Self {
        Self::new()
    }
}

impl WorldAnnotations {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            entries_sync_bytes: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn full_sync_len(&self) -> usize {
        varint_len((self.entries.len() + 1) as i32) + 1 + self.entries_sync_bytes
    }

    /// Applies incoming annotation actions and returns `true` if any stored annotation changed.
    ///
    /// Enforces [`MAX_ANNOTATIONS_PER_WORLD`] and [`MAX_ANNOTATION_SYNC_BYTES`] so world sync
    /// payloads never exceed Minecraft's 1 MiB S2C custom-payload limit.
    ///
    /// Time complexity: O(a * n) where `a` is actions and `n` is stored annotations (zero
    /// serialization allocations).
    pub fn apply(&mut self, actions: &[AnnotationUpdateAction]) -> bool {
        let mut dirty = false;
        for action in actions {
            match action {
                AnnotationUpdateAction::Create { uuid, data } => {
                    let entry_bytes = 1 + 16 + data.encoded_len();
                    let cur_len = self.entries.len();
                    if let Some((_, existing)) = self.entries.iter_mut().find(|(id, _)| id == uuid)
                    {
                        let old_bytes = 1 + 16 + existing.encoded_len();
                        let next_entries_bytes = self
                            .entries_sync_bytes
                            .saturating_sub(old_bytes)
                            .saturating_add(entry_bytes);
                        let next_total =
                            varint_len((cur_len + 1) as i32) + 1 + next_entries_bytes;
                        if next_total <= MAX_ANNOTATION_SYNC_BYTES {
                            *existing = data.clone();
                            self.entries_sync_bytes = next_entries_bytes;
                            dirty = true;
                        }
                    } else if cur_len < MAX_ANNOTATIONS_PER_WORLD {
                        let next_entries_bytes = self.entries_sync_bytes.saturating_add(entry_bytes);
                        let next_total =
                            varint_len((cur_len + 2) as i32) + 1 + next_entries_bytes;
                        if next_total <= MAX_ANNOTATION_SYNC_BYTES {
                            self.entries.push((*uuid, data.clone()));
                            self.entries_sync_bytes = next_entries_bytes;
                            dirty = true;
                        }
                    }
                }
                AnnotationUpdateAction::Delete { uuid } => {
                    if let Some(idx) = self.entries.iter().position(|(id, _)| id == uuid) {
                        let (_, removed) = self.entries.remove(idx);
                        let old_bytes = 1 + 16 + removed.encoded_len();
                        self.entries_sync_bytes = self.entries_sync_bytes.saturating_sub(old_bytes);
                        dirty = true;
                    }
                }
                AnnotationUpdateAction::Move { uuid, to } => {
                    if let Some((_, existing)) = self.entries.iter_mut().find(|(id, _)| id == uuid)
                    {
                        existing.set_position(*to);
                        dirty = true;
                    }
                }
                AnnotationUpdateAction::ClearAll => {
                    if !self.entries.is_empty() {
                        self.entries.clear();
                        self.entries_sync_bytes = 0;
                        dirty = true;
                    }
                }
                AnnotationUpdateAction::Rotate { uuid, to } => {
                    if let Some((_, existing)) = self.entries.iter_mut().find(|(id, _)| id == uuid)
                    {
                        existing.set_rotation(*to);
                        dirty = true;
                    }
                }
            }
        }
        dirty
    }

    /// Builds the full sync payload (`ClearAll` followed by every stored `Create`).
    ///
    /// Time complexity: O(n) in stored annotations `n`.
    pub fn encode_full_sync(&self) -> Vec<u8> {
        let mut w = BufWriter::with_capacity(self.full_sync_len());
        w.write_varint((self.entries.len() + 1) as i32);
        w.write_u8(3); // ClearAll
        for (uuid, data) in &self.entries {
            w.write_u8(0); // Create
            w.write_uuid(*uuid);
            data.write(&mut w);
        }
        w.into_bytes()
    }

    /// Serializes stored annotations to disk bytes.
    ///
    /// Time complexity: O(n) in stored annotations `n`.
    pub fn save_bytes(&self) -> Vec<u8> {
        let mut w = BufWriter::with_capacity(10 + self.entries_sync_bytes);
        w.write_bytes(&ANNOTATIONS_FILE_MAGIC);
        w.write_u8(ANNOTATIONS_FILE_VERSION);
        w.write_list(&self.entries, |buf, (uuid, data)| {
            buf.write_uuid(*uuid);
            data.write(buf);
        });
        w.into_bytes()
    }

    /// Loads stored annotations from disk bytes.
    ///
    /// Time complexity: O(n) in stored annotations `n`.
    pub fn load_bytes(bytes: &[u8]) -> ProtoResult<Self> {
        let mut r = BufReader::new(bytes);
        let magic = r.read_bytes(4)?;
        if magic != ANNOTATIONS_FILE_MAGIC {
            return Err(ProtocolError::InvalidData("invalid annotation file magic"));
        }
        let version = r.read_u8()?;
        if version != ANNOTATIONS_FILE_VERSION {
            return Err(ProtocolError::InvalidData(
                "unsupported annotation file version",
            ));
        }
        let entries = r.read_list(100_000, |buf| {
            let uuid = buf.read_uuid()?;
            let data = AnnotationData::read(buf, 2 * 1024 * 1024)?;
            Ok((uuid, data))
        })?;
        let entries_sync_bytes = entries
            .iter()
            .fold(0usize, |acc, (_, d)| acc.saturating_add(1 + 16 + d.encoded_len()));
        Ok(Self {
            entries,
            entries_sync_bytes,
        })
    }
}
