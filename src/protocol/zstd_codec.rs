use std::io::Read;

use ruzstd::decoding::{BlockDecodingStrategy, Dictionary, FrameDecoder};

use super::{ProtoResult, ProtocolError};

/// Pre-trained Zstandard dictionary bundled from Moulberry/AxiomPaperPlugin (MIT).
pub const BLOCK_ENTITIES_DICT: &[u8] = include_bytes!("../../assets/block_entities_v1.dict");

/// 4-byte little-endian dictionary ID stored at bytes 4..8 of `block_entities_v1.dict`.
pub const BLOCK_ENTITIES_DICT_ID: u32 = u32::from_le_bytes([
    BLOCK_ENTITIES_DICT[4],
    BLOCK_ENTITIES_DICT[5],
    BLOCK_ENTITIES_DICT[6],
    BLOCK_ENTITIES_DICT[7],
]);

const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
const MAX_RAW_BLOCK_LEN: usize = 128 * 1024;

/// Decompresses a plain Zstandard frame (no dictionary), used by `axiom:tunnel`.
///
/// Time complexity: O(n) in the decompressed output size `n`.
pub fn decompress_plain(
    compressed: &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    if expected_size > max_size {
        return Err(ProtocolError::LimitExceeded {
            what: "zstd_uncompressed_size",
            count: expected_size,
            max: max_size,
        });
    }
    let mut decoder = FrameDecoder::new();
    let mut cursor = compressed;
    decoder
        .reset(&mut cursor)
        .map_err(|e| ProtocolError::InvalidData(format!("zstd header error: {e}")))?;
    decode_bounded(&mut decoder, &mut cursor, expected_size, max_size)
}

/// Decompresses a Zstandard frame compressed with Axiom's `block_entities_v1.dict`.
///
/// Time complexity: O(n) in the decompressed output size `n`.
pub fn decompress_block_entity(
    compressed: &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    if expected_size > max_size {
        return Err(ProtocolError::LimitExceeded {
            what: "block_entity_nbt_size",
            count: expected_size,
            max: max_size,
        });
    }
    let dict = Dictionary::decode_dict(BLOCK_ENTITIES_DICT)
        .map_err(|e| ProtocolError::InvalidData(format!("failed to decode bundled dict: {e}")))?;
    let mut decoder = FrameDecoder::new();
    decoder
        .add_dict(dict)
        .map_err(|e| ProtocolError::InvalidData(format!("failed to register bundled dict: {e}")))?;
    let mut cursor = compressed;
    decoder
        .reset(&mut cursor)
        .map_err(|e| ProtocolError::InvalidData(format!("zstd dict header error: {e}")))?;
    decode_bounded(&mut decoder, &mut cursor, expected_size, max_size)
}

/// Decodes a Zstd frame into a vector bounded by `max_size`, verifying exact `expected_size`.
///
/// Time complexity: O(n) in the decompressed output size `n`.
fn decode_bounded(
    decoder: &mut FrameDecoder,
    source: &mut &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_size.min(64 * 1024));
    let mut scratch = [0u8; 8192];
    while !decoder.is_finished() || decoder.can_collect() > 0 {
        if !decoder.is_finished() {
            decoder
                .decode_blocks(&mut *source, BlockDecodingStrategy::UptoBytes(16 * 1024))
                .map_err(|e| ProtocolError::InvalidData(format!("zstd decode error: {e}")))?;
        }
        loop {
            let n = decoder
                .read(&mut scratch)
                .map_err(|e| ProtocolError::InvalidData(format!("zstd read error: {e}")))?;
            if n == 0 {
                break;
            }
            if out.len().saturating_add(n) > max_size {
                return Err(ProtocolError::LimitExceeded {
                    what: "zstd_decoded_bytes",
                    count: out.len().saturating_add(n),
                    max: max_size,
                });
            }
            out.extend_from_slice(&scratch[..n]);
        }
    }
    if out.len() != expected_size {
        return Err(ProtocolError::InvalidData(format!(
            "zstd decompressed length mismatch: expected {expected_size}, got {}",
            out.len()
        )));
    }
    Ok(out)
}

/// Encodes `uncompressed` into an RFC 8878 Zstandard frame referencing `block_entities_v1.dict`.
///
/// Uses valid Zstd raw blocks with `Dictionary_ID = BLOCK_ENTITIES_DICT_ID` so the Axiom client's
/// `Zstd.decompress(bytes, zstdDictDecompress, originalSize)` decodes it natively without requiring
/// a C Zstd library inside `wasm32-wasip3`.
///
/// Time complexity: O(n) in `uncompressed.len()`.
pub fn encode_block_entity_frame(uncompressed: &[u8]) -> Vec<u8> {
    let chunk_count = uncompressed.len().div_ceil(MAX_RAW_BLOCK_LEN).max(1);
    let mut out = Vec::with_capacity(13 + chunk_count * 3 + uncompressed.len());

    // Frame Magic Number
    out.extend_from_slice(&ZSTD_MAGIC);
    // Frame_Header_Descriptor:
    //   FCS_Field_Size = 2 (bits 7..6 = 10 -> 4-byte u32 content size)
    //   Single_Segment_Flag = 1 (bit 5 -> omit Window_Descriptor)
    //   Content_Checksum_Flag = 0 (bit 2)
    //   Dictionary_ID_Flag = 3 (bits 1..0 = 11 -> 4-byte Dictionary_ID)
    out.push(0xA3);
    // Dictionary_ID (4 bytes LE)
    out.extend_from_slice(&BLOCK_ENTITIES_DICT_ID.to_le_bytes());
    // Frame_Content_Size (4 bytes LE)
    out.extend_from_slice(&(uncompressed.len() as u32).to_le_bytes());

    if uncompressed.is_empty() {
        // Single empty last Raw_Block (Last_Block=1, Block_Type=0, Block_Size=0)
        out.extend_from_slice(&[0x01, 0x00, 0x00]);
        return out;
    }

    let mut offset = 0usize;
    while offset < uncompressed.len() {
        let end = (offset + MAX_RAW_BLOCK_LEN).min(uncompressed.len());
        let chunk = &uncompressed[offset..end];
        let is_last = u32::from(end == uncompressed.len());
        let header = is_last | ((chunk.len() as u32) << 3);
        let h_bytes = header.to_le_bytes();
        out.extend_from_slice(&h_bytes[..3]);
        out.extend_from_slice(chunk);
        offset = end;
    }

    out
}
