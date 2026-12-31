use std::cell::RefCell;
use std::io::Read;

use flate2::read::DeflateDecoder;
use ruzstd::decoding::{BlockDecodingStrategy, Dictionary, FrameDecoder};

use super::{ProtoResult, ProtocolError};

/// Raw-deflated Zstandard dictionary bundled from Moulberry/AxiomPaperPlugin (MIT) and
/// inflated once per thread on first block-entity decode.
const BLOCK_ENTITIES_DICT_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/block_entities_v1.dict.deflate"));

// 4-byte little-endian dictionary ID extracted at build time from `assets/block_entities_v1.dict`.
include!(concat!(env!("OUT_DIR"), "/block_entities_dict_id.rs"));

const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
const MAX_RAW_BLOCK_LEN: usize = 128 * 1024;

thread_local! {
    static PLAIN_DECODER: RefCell<FrameDecoder> = RefCell::new(FrameDecoder::new());
    static DICT_DECODER: RefCell<Option<FrameDecoder>> = const { RefCell::new(None) };
}

/// Decompresses a plain Zstandard frame (no dictionary), used by `axiom:tunnel`.
///
/// Reuses a thread-local [`FrameDecoder`] to avoid re-allocating scratch buffers per frame.
///
/// Time complexity: O(n) in the decompressed output size `n`.
pub fn decompress_plain(
    compressed: &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    check_size("zstd_uncompressed_size", expected_size, max_size)?;
    PLAIN_DECODER.with(|cell| {
        let mut decoder = cell.borrow_mut();
        decompress_with_decoder(&mut decoder, compressed, expected_size, max_size)
    })
}

/// Decompresses a Zstandard frame compressed with Axiom's `block_entities_v1.dict`.
///
/// Decodes `BLOCK_ENTITIES_DICT` once per thread and reuses the [`FrameDecoder`] across frames.
///
/// Time complexity: O(n) in the decompressed output size `n`.
pub fn decompress_block_entity(
    compressed: &[u8],
    expected_size: usize,
    max_size: usize,
) -> ProtoResult<Vec<u8>> {
    check_size("block_entity_nbt_size", expected_size, max_size)?;
    DICT_DECODER.with(|cell| {
        let mut slot = cell.borrow_mut();
        let decoder = match slot.as_mut() {
            Some(dec) => dec,
            None => {
                let mut raw_dict = Vec::with_capacity(32 * 1024);
                DeflateDecoder::new(BLOCK_ENTITIES_DICT_DEFLATE)
                    .read_to_end(&mut raw_dict)
                    .map_err(|e| {
                        ProtocolError::InvalidData(format!("failed to inflate bundled dict: {e}"))
                    })?;
                let dict = Dictionary::decode_dict(&raw_dict).map_err(|e| {
                    ProtocolError::InvalidData(format!("failed to decode bundled dict: {e}"))
                })?;
                let mut dec = FrameDecoder::new();
                dec.add_dict(dict).map_err(|e| {
                    ProtocolError::InvalidData(format!("failed to register bundled dict: {e}"))
                })?;
                slot.insert(dec)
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
        .map_err(|e| ProtocolError::InvalidData(format!("zstd header error: {e}")))?;

    let fcs = decoder.content_size();
    if fcs > max_size as u64 {
        return Err(ProtocolError::LimitExceeded {
            what: "zstd_content_size",
            count: usize::try_from(fcs).unwrap_or(usize::MAX),
            max: max_size,
        });
    }
    if fcs > 0 && fcs != expected_size as u64 {
        return Err(ProtocolError::InvalidData(format!(
            "zstd header content size mismatch: expected {expected_size}, header {fcs}"
        )));
    }

    let mut out = Vec::with_capacity(expected_size.min(64 * 1024));
    let mut scratch = [0u8; 8192];
    while !decoder.is_finished() || decoder.can_collect() > 0 {
        if !decoder.is_finished() {
            decoder
                .decode_blocks(&mut source, BlockDecodingStrategy::UptoBytes(16 * 1024))
                .map_err(|e| ProtocolError::InvalidData(format!("zstd decode error: {e}")))?;
        }
        loop {
            let n = decoder
                .read(&mut scratch)
                .map_err(|e| ProtocolError::InvalidData(format!("zstd read error: {e}")))?;
            if n == 0 {
                break;
            }
            if out.len().saturating_add(n) > expected_size {
                return Err(ProtocolError::LimitExceeded {
                    what: "zstd_decoded_bytes",
                    count: out.len().saturating_add(n),
                    max: expected_size,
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
