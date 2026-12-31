use crate::protocol::{
    BufReader, ProtoResult, ProtocolError, TUNNEL_BUFFER_FLAG_FIRST, TUNNEL_BUFFER_FLAG_LAST,
    TUNNEL_PACKET_FLAG_ZSTD_COMPRESSED, zstd_codec::decompress_plain,
};

/// Reassembled inner packet extracted from `axiom:tunnel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunneledPacket {
    pub channel: String,
    pub payload: Vec<u8>,
}

/// Per-player multipart fragment assembler for `axiom:tunnel`.
#[derive(Debug, Default)]
pub struct TunnelAssembler {
    in_progress: bool,
    buffer: Vec<u8>,
}

impl TunnelAssembler {
    pub const fn new() -> Self {
        Self {
            in_progress: false,
            buffer: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.in_progress = false;
        self.buffer = Vec::new();
    }

    /// Consumes one `axiom:tunnel` fragment and returns the decoded inner packet when `LAST` arrives.
    ///
    /// Time complexity: O(n) in the fragment length `n` (plus O(m) Zstd decode on `LAST` for
    /// uncompressed payload length `m`).
    pub fn push_fragment(
        &mut self,
        fragment: &[u8],
        max_packet_size: usize,
    ) -> ProtoResult<Option<TunneledPacket>> {
        if fragment.is_empty() {
            self.reset();
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = fragment[0];
        let body = &fragment[1..];
        let is_first = (flags & TUNNEL_BUFFER_FLAG_FIRST) != 0;
        let is_last = (flags & TUNNEL_BUFFER_FLAG_LAST) != 0;

        // Allow modest header overhead above max_packet_size for the outer inner-header wrapper.
        let max_assembled = max_packet_size.saturating_add(4096);

        // Single-fragment fast path: decode directly from `body` with zero buffer copy.
        if is_first && is_last {
            self.buffer.clear();
            self.in_progress = false;
            if body.len() > max_assembled {
                return Err(ProtocolError::LimitExceeded {
                    what: "tunnel_buffer",
                    count: body.len(),
                    max: max_assembled,
                });
            }
            return decode_inner_tunnel_packet(body, max_packet_size).map(Some);
        }

        if is_first {
            self.buffer.clear();
            self.in_progress = true;
        } else if !self.in_progress {
            return Err(ProtocolError::InvalidData(
                "received tunnel continuation without FIRST flag",
            ));
        }

        let new_len = self.buffer.len().saturating_add(body.len());
        if new_len > max_assembled {
            self.reset();
            return Err(ProtocolError::LimitExceeded {
                what: "tunnel_buffer",
                count: new_len,
                max: max_assembled,
            });
        }
        self.buffer.extend_from_slice(body);

        if !is_last {
            return Ok(None);
        }

        self.in_progress = false;
        let result = decode_inner_tunnel_packet(&self.buffer, max_packet_size);
        self.buffer.clear();
        if self.buffer.capacity() > 256 * 1024 {
            self.buffer.shrink_to(64 * 1024);
        }
        result.map(Some)
    }
}

/// Decodes a reassembled inner tunnel payload (`channel`, `uncompressed_size`, `flags`, `data`).
///
/// Time complexity: O(m) in the uncompressed payload length `m`.
pub fn decode_inner_tunnel_packet(
    assembled: &[u8],
    max_packet_size: usize,
) -> ProtoResult<TunneledPacket> {
    let mut reader = BufReader::new(assembled);
    let channel = reader.read_string(32_767)?;
    let uncompressed_size = reader.read_i32()?;
    if uncompressed_size < 0 {
        return Err(ProtocolError::InvalidData(
            "negative tunnel uncompressed size",
        ));
    }
    let uncompressed_size = uncompressed_size as usize;
    if uncompressed_size > max_packet_size {
        return Err(ProtocolError::LimitExceeded {
            what: "tunnel_packet",
            count: uncompressed_size,
            max: max_packet_size,
        });
    }
    let packet_flags = reader.read_u8()?;
    let raw_data = reader.remaining_slice();

    let payload = if (packet_flags & TUNNEL_PACKET_FLAG_ZSTD_COMPRESSED) != 0 {
        decompress_plain(raw_data, uncompressed_size, max_packet_size)?
    } else {
        if raw_data.len() != uncompressed_size {
            return Err(ProtocolError::InvalidData(
                "uncompressed tunnel payload length mismatch",
            ));
        }
        raw_data.to_vec()
    };

    Ok(TunneledPacket { channel, payload })
}
