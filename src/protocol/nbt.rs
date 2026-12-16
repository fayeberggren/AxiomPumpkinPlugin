use super::{BufReader, BufWriter, ProtoResult, ProtocolError};

const MAX_NBT_DEPTH: usize = 512;

/// Java Edition binary NBT tag value.
#[derive(Debug, Clone, PartialEq)]
pub enum NbtTag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List(Vec<NbtTag>),
    Compound(NbtCompound),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl NbtTag {
    pub const fn tag_id(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::ByteArray(_) => 7,
            Self::String(_) => 8,
            Self::List(_) => 9,
            Self::Compound(_) => 10,
            Self::IntArray(_) => 11,
            Self::LongArray(_) => 12,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i8(&self) -> Option<i8> {
        match self {
            Self::Byte(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        self.as_i8().map(|v| v != 0)
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Short(v) => Some(i32::from(*v)),
            Self::Byte(v) => Some(i32::from(*v)),
            _ => None,
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(*v),
            Self::Double(v) => Some(*v as f32),
            Self::Int(v) => Some(*v as f32),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Double(v) => Some(*v),
            Self::Float(v) => Some(f64::from(*v)),
            Self::Int(v) => Some(f64::from(*v)),
            _ => None,
        }
    }

    pub fn as_compound(&self) -> Option<&NbtCompound> {
        match self {
            Self::Compound(c) => Some(c),
            _ => None,
        }
    }

    pub fn as_compound_mut(&mut self) -> Option<&mut NbtCompound> {
        match self {
            Self::Compound(c) => Some(c),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[NbtTag]> {
        match self {
            Self::List(l) => Some(l),
            _ => None,
        }
    }

    pub fn as_list_mut(&mut self) -> Option<&mut Vec<NbtTag>> {
        match self {
            Self::List(l) => Some(l),
            _ => None,
        }
    }
}

/// Ordered NBT compound mapping string keys to [`NbtTag`] values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NbtCompound {
    entries: Vec<(String, NbtTag)>,
}

impl NbtCompound {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &NbtTag)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Looks up a key by linear scan.
    ///
    /// Time complexity: O(k) in the number of entries `k` in this compound.
    pub fn get(&self, key: &str) -> Option<&NbtTag> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Looks up a mutable reference by linear scan.
    ///
    /// Time complexity: O(k) in the number of entries `k`.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut NbtTag> {
        self.entries
            .iter_mut()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Inserts or replaces an entry while preserving key order.
    ///
    /// Time complexity: O(k) in the number of entries `k`.
    pub fn insert(&mut self, key: impl Into<String>, value: NbtTag) {
        let key = key.into();
        if let Some((_, existing)) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            *existing = value;
        } else {
            self.entries.push((key, value));
        }
    }

    /// Removes an entry by key.
    ///
    /// Time complexity: O(k) in the number of entries `k`.
    pub fn remove(&mut self, key: &str) -> Option<NbtTag> {
        let idx = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(idx).1)
    }

    /// Retains only entries satisfying the predicate.
    ///
    /// Time complexity: O(k) in the number of entries `k`.
    pub fn retain(&mut self, mut predicate: impl FnMut(&str, &NbtTag) -> bool) {
        self.entries.retain(|(k, v)| predicate(k, v));
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(NbtTag::as_str)
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(NbtTag::as_bool)
    }

    pub fn get_i32(&self, key: &str) -> Option<i32> {
        self.get(key).and_then(NbtTag::as_i32)
    }

    pub fn get_f32(&self, key: &str) -> Option<f32> {
        self.get(key).and_then(NbtTag::as_f32)
    }

    pub fn get_compound(&self, key: &str) -> Option<&NbtCompound> {
        self.get(key).and_then(NbtTag::as_compound)
    }

    pub fn get_list(&self, key: &str) -> Option<&[NbtTag]> {
        self.get(key).and_then(NbtTag::as_list)
    }
}

struct Accounter {
    used: usize,
    limit: usize,
}

impl Accounter {
    const fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    fn account(&mut self, bytes: usize) -> ProtoResult<()> {
        self.used = self.used.saturating_add(bytes);
        if self.used > self.limit {
            return Err(ProtocolError::LimitExceeded {
                what: "nbt_bytes",
                count: self.used,
                max: self.limit,
            });
        }
        Ok(())
    }
}

fn read_nbt_string(reader: &mut BufReader<'_>, acc: &mut Accounter) -> ProtoResult<String> {
    let len = usize::from(reader.read_u16()?);
    acc.account(36 + len)?;
    let bytes = reader.read_bytes(len)?;
    // Java modified UTF-8 for ASCII/UTF-8 strings decodes directly as UTF-8.
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| ProtocolError::InvalidUtf8)
}

fn write_nbt_string(writer: &mut BufWriter, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(usize::from(u16::MAX));
    writer.write_u16(len as u16);
    writer.write_bytes(&bytes[..len]);
}

/// Reads an NBT compound payload (terminated by TAG_End `0x00`).
///
/// Time complexity: O(b) in the encoded byte length `b` of the compound subtree.
fn read_compound_body(
    reader: &mut BufReader<'_>,
    acc: &mut Accounter,
    depth: usize,
) -> ProtoResult<NbtCompound> {
    if depth > MAX_NBT_DEPTH {
        return Err(ProtocolError::InvalidData("NBT nesting too deep".into()));
    }
    acc.account(48)?;
    let mut compound = NbtCompound::new();
    loop {
        let tag_type = reader.read_u8()?;
        if tag_type == 0 {
            break;
        }
        let name = read_nbt_string(reader, acc)?;
        acc.account(32)?;
        let value = read_tag_payload(reader, tag_type, acc, depth + 1)?;
        compound.insert(name, value);
    }
    Ok(compound)
}

/// Reads a single NBT tag payload given its numeric tag ID.
///
/// Time complexity: O(b) in the encoded byte length `b` of the tag payload.
fn read_tag_payload(
    reader: &mut BufReader<'_>,
    tag_type: u8,
    acc: &mut Accounter,
    depth: usize,
) -> ProtoResult<NbtTag> {
    match tag_type {
        1 => {
            acc.account(9)?;
            Ok(NbtTag::Byte(reader.read_i8()?))
        }
        2 => {
            acc.account(10)?;
            Ok(NbtTag::Short(reader.read_i16()?))
        }
        3 => {
            acc.account(12)?;
            Ok(NbtTag::Int(reader.read_i32()?))
        }
        4 => {
            acc.account(16)?;
            Ok(NbtTag::Long(reader.read_i64()?))
        }
        5 => {
            acc.account(12)?;
            Ok(NbtTag::Float(reader.read_f32()?))
        }
        6 => {
            acc.account(16)?;
            Ok(NbtTag::Double(reader.read_f64()?))
        }
        7 => {
            let len = reader.read_i32()?;
            if len < 0 {
                return Err(ProtocolError::InvalidData("negative NBT byte array".into()));
            }
            let len = len as usize;
            acc.account(24 + len)?;
            let bytes = reader.read_bytes(len)?;
            Ok(NbtTag::ByteArray(bytes.iter().map(|&b| b as i8).collect()))
        }
        8 => Ok(NbtTag::String(read_nbt_string(reader, acc)?)),
        9 => {
            if depth > MAX_NBT_DEPTH {
                return Err(ProtocolError::InvalidData(
                    "NBT list nesting too deep".into(),
                ));
            }
            let elem_type = reader.read_u8()?;
            let len = reader.read_i32()?;
            if len < 0 {
                return Err(ProtocolError::InvalidData(
                    "negative NBT list length".into(),
                ));
            }
            let len = len as usize;
            if elem_type == 0 && len > 0 {
                return Err(ProtocolError::InvalidData(
                    "non-empty NBT list with TAG_End element type".into(),
                ));
            }
            acc.account(37 + len.saturating_mul(4))?;
            let mut items = Vec::with_capacity(len.min(256));
            for _ in 0..len {
                items.push(read_tag_payload(reader, elem_type, acc, depth + 1)?);
            }
            Ok(NbtTag::List(items))
        }
        10 => Ok(NbtTag::Compound(read_compound_body(reader, acc, depth)?)),
        11 => {
            let len = reader.read_i32()?;
            if len < 0 {
                return Err(ProtocolError::InvalidData("negative NBT int array".into()));
            }
            let len = len as usize;
            acc.account(24 + len.saturating_mul(4))?;
            let mut out = Vec::with_capacity(len.min(256));
            for _ in 0..len {
                out.push(reader.read_i32()?);
            }
            Ok(NbtTag::IntArray(out))
        }
        12 => {
            let len = reader.read_i32()?;
            if len < 0 {
                return Err(ProtocolError::InvalidData("negative NBT long array".into()));
            }
            let len = len as usize;
            acc.account(24 + len.saturating_mul(8))?;
            let mut out = Vec::with_capacity(len.min(256));
            for _ in 0..len {
                out.push(reader.read_i64()?);
            }
            Ok(NbtTag::LongArray(out))
        }
        other => Err(ProtocolError::InvalidData(format!(
            "unknown NBT tag type: {other}"
        ))),
    }
}

/// Writes an NBT compound body followed by TAG_End (`0x00`).
///
/// Time complexity: O(b) in the serialized size `b` of the compound subtree.
fn write_compound_body(writer: &mut BufWriter, compound: &NbtCompound) {
    for (name, tag) in compound.iter() {
        writer.write_u8(tag.tag_id());
        write_nbt_string(writer, name);
        write_tag_payload(writer, tag);
    }
    writer.write_u8(0);
}

/// Writes a single NBT tag payload without its tag ID or name.
///
/// Time complexity: O(b) in the serialized size `b` of the tag payload.
fn write_tag_payload(writer: &mut BufWriter, tag: &NbtTag) {
    match tag {
        NbtTag::Byte(v) => writer.write_i8(*v),
        NbtTag::Short(v) => writer.write_i16(*v),
        NbtTag::Int(v) => writer.write_i32(*v),
        NbtTag::Long(v) => writer.write_i64(*v),
        NbtTag::Float(v) => writer.write_f32(*v),
        NbtTag::Double(v) => writer.write_f64(*v),
        NbtTag::ByteArray(arr) => {
            writer.write_i32(arr.len() as i32);
            for &b in arr {
                writer.write_i8(b);
            }
        }
        NbtTag::String(s) => write_nbt_string(writer, s),
        NbtTag::List(items) => {
            let elem_type = items.first().map_or(0, NbtTag::tag_id);
            writer.write_u8(elem_type);
            writer.write_i32(items.len() as i32);
            for item in items {
                write_tag_payload(writer, item);
            }
        }
        NbtTag::Compound(c) => write_compound_body(writer, c),
        NbtTag::IntArray(arr) => {
            writer.write_i32(arr.len() as i32);
            for &v in arr {
                writer.write_i32(v);
            }
        }
        NbtTag::LongArray(arr) => {
            writer.write_i32(arr.len() as i32);
            for &v in arr {
                writer.write_i64(v);
            }
        }
    }
}

/// Reads a **named** root NBT compound (`0x0A` + 2-byte root name + body + `0x00`), matching `NbtIo.read`.
///
/// Time complexity: O(b) in the encoded byte length `b`.
pub fn read_named_compound(
    reader: &mut BufReader<'_>,
    max_bytes: usize,
) -> ProtoResult<NbtCompound> {
    let tag_type = reader.read_u8()?;
    if tag_type == 0 {
        return Ok(NbtCompound::new());
    }
    if tag_type != 10 {
        return Err(ProtocolError::InvalidData(format!(
            "expected root NBT compound (10), got {tag_type}"
        )));
    }
    let mut acc = Accounter::new(max_bytes);
    let _root_name = read_nbt_string(reader, &mut acc)?;
    read_compound_body(reader, &mut acc, 0)
}

/// Writes a **named** root NBT compound with empty root name (`0x0A 0x00 0x00` + body + `0x00`), matching `NbtIo.write`.
///
/// Time complexity: O(b) in the serialized byte length `b`.
pub fn write_named_compound(writer: &mut BufWriter, compound: &NbtCompound) {
    writer.write_u8(10);
    writer.write_u16(0);
    write_compound_body(writer, compound);
}

/// Reads an **unnamed** network root NBT compound (MC 1.20.2+: `0x0A` + body + `0x00`, or `0x00` for null).
///
/// Time complexity: O(b) in the encoded byte length `b`.
pub fn read_unnamed_compound(
    reader: &mut BufReader<'_>,
    max_bytes: usize,
) -> ProtoResult<Option<NbtCompound>> {
    let tag_type = reader.read_u8()?;
    if tag_type == 0 {
        return Ok(None);
    }
    if tag_type != 10 {
        return Err(ProtocolError::InvalidData(format!(
            "expected unnamed root NBT compound (10), got {tag_type}"
        )));
    }
    let mut acc = Accounter::new(max_bytes);
    Ok(Some(read_compound_body(reader, &mut acc, 0)?))
}

/// Writes an **unnamed** network root NBT compound (MC 1.20.2+: `0x0A` + body + `0x00`, or `0x00` for `None`).
///
/// Time complexity: O(b) in the serialized byte length `b`.
pub fn write_unnamed_compound(writer: &mut BufWriter, compound: Option<&NbtCompound>) {
    match compound {
        Some(c) => {
            writer.write_u8(10);
            write_compound_body(writer, c);
        }
        None => writer.write_u8(0),
    }
}

/// Merges `delta` into `target` following Axiom's `manipulate_entity` merge semantics:
/// - If a sub-compound in `delta` is empty, the key is removed from `target`.
/// - If a sub-compound in `delta` contains `"axiom:modify"`, it replaces `target`'s value without that marker key.
/// - Otherwise two compounds merge recursively and non-compound values overwrite.
///
/// Time complexity: O(n * k) where `n` is the total entries in `delta` and `k` is compound fanout.
pub fn merge_axiom_nbt(target: &mut NbtCompound, delta: &NbtCompound) {
    for (key, value) in delta.iter() {
        match value {
            NbtTag::Compound(delta_sub) => {
                if delta_sub.is_empty() {
                    target.remove(key);
                } else if delta_sub.contains("axiom:modify") {
                    let mut cleaned = delta_sub.clone();
                    cleaned.remove("axiom:modify");
                    target.insert(key.to_owned(), NbtTag::Compound(cleaned));
                } else if let Some(NbtTag::Compound(target_sub)) = target.get_mut(key) {
                    merge_axiom_nbt(target_sub, delta_sub);
                } else {
                    target.insert(key.to_owned(), NbtTag::Compound(delta_sub.clone()));
                }
            }
            other => {
                target.insert(key.to_owned(), other.clone());
            }
        }
    }
}

/// Entity NBT keys permitted when `disable_entity_sanitization` is false (matches AxiomPaperPlugin).
const ALLOWED_ENTITY_KEYS: &[&str] = &[
    "id",
    "Pos",
    "Rotation",
    "Invulnerable",
    "CustomName",
    "CustomNameVisible",
    "Silent",
    "NoGravity",
    "Glowing",
    "Tags",
    "Passengers",
    "ArmorItems",
    "HandItems",
    "Small",
    "ShowArms",
    "DisabledSlots",
    "NoBasePlate",
    "Marker",
    "Pose",
    "data",
    "transformation",
    "interpolation_duration",
    "start_interpolation",
    "teleport_duration",
    "billboard",
    "view_range",
    "shadow_radius",
    "shadow_strength",
    "width",
    "height",
    "glow_color_override",
    "brightness",
    "line_width",
    "text_opacity",
    "background",
    "shadow",
    "see_through",
    "default_background",
    "alignment",
    "text",
    "block_state",
    "item",
    "item_display",
];

/// Strips disallowed keys from entity NBT recursively through `Passengers`.
///
/// Time complexity: O(n) in the total number of keys across the entity and its passengers.
pub fn sanitize_entity_nbt(root: &mut NbtCompound) {
    root.retain(|key, _| ALLOWED_ENTITY_KEYS.contains(&key));
    if let Some(NbtTag::List(passengers)) = root.get_mut("Passengers") {
        for passenger in passengers {
            if let NbtTag::Compound(c) = passenger {
                sanitize_entity_nbt(c);
            }
        }
    }
}
