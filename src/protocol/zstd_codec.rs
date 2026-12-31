use std::sync::Mutex;

use ruzstd::decoding::{BlockDecodingStrategy, Dictionary, FrameDecoder};
use ruzstd::io::Read;

use super::{BufWriter, ProtoResult, ProtocolError};

/// Raw-deflated Zstandard dictionary bundled from Moulberry/AxiomPaperPlugin (MIT) and
/// inflated once on first block-entity decode.
const BLOCK_ENTITIES_DICT_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/block_entities_v1.dict.deflate"));

// 4-byte little-endian dictionary ID extracted at build time from `assets/block_entities_v1.dict`.
include!(concat!(env!("OUT_DIR"), "/block_entities_dict_id.rs"));

const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
const MAX_RAW_BLOCK_LEN: usize = 128 * 1024;

struct ZstdDecoders {
    plain: FrameDecoder,
    dict: Option<FrameDecoder>,
}

static DECODERS: Mutex<Option<ZstdDecoders>> = Mutex::new(None);

fn with_decoders<R>(f: impl FnOnce(&mut ZstdDecoders) -> R) -> R {
    let mut guard = DECODERS.lock().unwrap_or_else(|e| e.into_inner());
    let decs = guard.get_or_insert_with(|| ZstdDecoders {
        plain: FrameDecoder::new(),
        dict: None,
    });
    f(decs)
}

/// Decompresses a plain Zstandard frame (no dictionary), used by `axiom:tunnel`.
///
/// Reuses a pooled [`FrameDecoder`] to avoid re-allocating scratch buffers per frame.
///
/// Time complexity: O(n) in the decompressed output size `n`.
pub fn decompress_plain(
    compressed: &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    check_size("zstd_uncompressed_size", expected_size, max_size)?;
    with_decoders(|decs| {
        decompress_with_decoder(&mut decs.plain, compressed, expected_size, max_size)
    })
}

/// Decompresses a Zstandard frame compressed with Axiom's `block_entities_v1.dict`.
///
/// Decodes `BLOCK_ENTITIES_DICT` once and reuses the [`FrameDecoder`] across frames.
///
/// Time complexity: O(n) in the decompressed output size `n`.
pub fn decompress_block_entity(
    compressed: &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    check_size("block_entity_nbt_size", expected_size, max_size)?;
    with_decoders(|decs| {
        let decoder = match decs.dict.as_mut() {
            Some(dec) => dec,
            None => {
                let raw_dict = miniz_oxide::inflate::decompress_to_vec(BLOCK_ENTITIES_DICT_DEFLATE)
                    .map_err(|_| ProtocolError::InvalidData("failed to inflate bundled dict"))?;
                let dict = Dictionary::decode_dict(&raw_dict)
                    .map_err(|_| ProtocolError::InvalidData("failed to decode bundled dict"))?;
                let mut dec = FrameDecoder::new();
                dec.add_dict(dict)
                    .map_err(|_| ProtocolError::InvalidData("failed to register bundled dict"))?;
                decs.dict.insert(dec)
            }
        };
        decompress_with_decoder(decoder, compressed, expected_size, max_size)
    })
}

fn check_size(what: &'static str, expected_size: usize, max_size: usize) -> ProtoResult<()> {
    if expected_size > max_size {
        return Err(ProtocolError::LimitExceeded {
            what,
            count: expected_size,
            max: max_size,
        });
    }
    Ok(())
}

/// Resets `decoder` and decodes a Zstd frame into a vector bounded by `max_size`, verifying exact `expected_size`.
///
/// Time complexity: O(n) in the decompressed output size `n`.
fn decompress_with_decoder(
    decoder: &mut FrameDecoder,
    compressed: &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    let mut source = compressed;
    decoder.set_max_window_size((max_size as u64).max(2 * 1024 * 1024));
    decoder
        .reset(&mut source)
        .map_err(|_| ProtocolError::InvalidData("zstd header error"))?;

    let fcs = decoder.content_size();
    if fcs > max_size as u64 {
        return Err(ProtocolError::LimitExceeded {
            what: "zstd_content_size",
            count: usize::try_from(fcs).unwrap_or(usize::MAX),
            max: max_size,
        });
    }
    if fcs > 0 && fcs != expected_size as u64 {
        return Err(ProtocolError::InvalidData(
            "zstd header content size mismatch",
        ));
    }

    let mut out = Vec::with_capacity(expected_size.min(64 * 1024));
    while !decoder.is_finished() || decoder.can_collect() > 0 {
        if !decoder.is_finished() {
            decoder
                .decode_blocks(&mut source, BlockDecodingStrategy::UptoBytes(16 * 1024))
                .map_err(|_| ProtocolError::InvalidData("zstd decode error"))?;
        }
        loop {
            let avail = decoder.can_collect();
            if avail == 0 {
                break;
            }
            let prev = out.len();
            let room = expected_size.saturating_sub(prev);
            let want = avail.min(room.saturating_add(1)).min(16 * 1024);
            out.resize(prev + want, 0);
            let n = decoder
                .read(&mut out[prev..prev + want])
                .map_err(|_| ProtocolError::InvalidData("zstd read error"))?;
            out.truncate(prev + n);
            if n == 0 {
                break;
            }
            if out.len() > expected_size {
                return Err(ProtocolError::LimitExceeded {
                    what: "zstd_decoded_bytes",
                    count: out.len(),
                    max: expected_size,
                });
            }
        }
    }
    if out.len() != expected_size {
        return Err(ProtocolError::InvalidData(
            "zstd decompressed length mismatch",
        ));
    }
    Ok(out)
}

/// Writes uncompressed bytes through `write_payload` directly into a single-block Zstd raw frame
/// referencing `block_entities_v1.dict`, avoiding an intermediate copy for payloads `<= 128 KiB`.
///
/// Returns `(uncompressed_len, frame_bytes)`.
///
/// Time complexity: O(n) in the serialized payload length `n`.
pub fn encode_block_entity_frame_with(write_payload: impl FnOnce(&mut BufWriter)) -> (usize, Vec<u8>) {
    const SINGLE_BLOCK_HDR_LEN: usize = 16;
    let mut w = BufWriter::with_capacity(128);
    w.write_bytes(&[0u8; SINGLE_BLOCK_HDR_LEN]);
    write_payload(&mut w);
    let payload_len = w.len() - SINGLE_BLOCK_HDR_LEN;
    if payload_len <= MAX_RAW_BLOCK_LEN {
        let buf = w.as_mut_slice();
        buf[0..4].copy_from_slice(&ZSTD_MAGIC);
        buf[4] = 0xA3;
        buf[5..9].copy_from_slice(&BLOCK_ENTITIES_DICT_ID.to_le_bytes());
        buf[9..13].copy_from_slice(&(payload_len as u32).to_le_bytes());
        let blk_hdr = 1u32 | ((payload_len as u32) << 3);
        buf[13..16].copy_from_slice(&blk_hdr.to_le_bytes()[..3]);
        return (payload_len, w.into_bytes());
    }
    let frame = encode_block_entity_frame(&w.as_slice()[SINGLE_BLOCK_HDR_LEN..]);
    (payload_len, frame)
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

    out.extend_from_slice(&ZSTD_MAGIC);
    // FCS_Field_Size=2 (u32), Single_Segment=1, Checksum=0, Dictionary_ID_Flag=3 (u32)
    out.push(0xA3);
    out.extend_from_slice(&BLOCK_ENTITIES_DICT_ID.to_le_bytes());
    out.extend_from_slice(&(uncompressed.len() as u32).to_le_bytes());

    if uncompressed.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00]);
        return out;
    }

    let mut offset = 0usize;
    while offset < uncompressed.len() {
        let end = (offset + MAX_RAW_BLOCK_LEN).min(uncompressed.len());
        let chunk = &uncompressed[offset..end];
        let is_last = u32::from(end == uncompressed.len());
        let header = is_last | ((chunk.len() as u32) << 3);
        out.extend_from_slice(&header.to_le_bytes()[..3]);
        out.extend_from_slice(chunk);
        offset = end;
    }

    out
}
