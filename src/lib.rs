pub mod annotations;
pub mod block_entities;
pub mod blueprints;
pub mod config;
pub mod permissions;
pub mod protocol;
pub mod rate_limit;
pub mod regex;
pub mod tunnel;

#[cfg(target_family = "wasm")]
mod plugin;

/// In-place O(n log n) heapsort avoiding `core::slice::sort`'s large per-type sorting networks.
///
/// Time complexity: O(n log n) worst-case, O(1) extra space.
pub(crate) fn sort_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> std::cmp::Ordering) {
    let n = slice.len();
    if n < 2 {
        return;
    }
    let sift = |arr: &mut [T], mut root: usize, end: usize, cmp: &mut dyn FnMut(&T, &T) -> std::cmp::Ordering| {
        loop {
            let mut child = 2 * root + 1;
            if child >= end {
                break;
            }
            if child + 1 < end && cmp(&arr[child], &arr[child + 1]).is_lt() {
                child += 1;
            }
            if cmp(&arr[root], &arr[child]).is_lt() {
                arr.swap(root, child);
                root = child;
            } else {
                break;
            }
        }
    };
    for start in (0..n / 2).rev() {
        sift(slice, start, n, &mut cmp);
    }
    for end in (1..n).rev() {
        slice.swap(0, end);
        sift(slice, 0, end, &mut cmp);
    }
}

/// In-place O(n log n) ascending sort for [`Ord`] slices.
///
/// Time complexity: O(n log n) worst-case.
pub(crate) fn sort_slice<T: Ord>(slice: &mut [T]) {
    sort_by(slice, Ord::cmp);
}

/// Appends decimal digits of `n` to `out` without pulling in `core::fmt`.
///
/// Time complexity: O(log n).
pub(crate) fn push_u64(out: &mut String, mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    // SAFETY: `buf[i..]` contains only ASCII digits `'0'..='9'`.
    out.push_str(unsafe { core::str::from_utf8_unchecked(&buf[i..]) });
}

/// Appends signed decimal digits of `n` to `out` without pulling in `core::fmt`.
///
/// Time complexity: O(log |n|).
pub(crate) fn push_i64(out: &mut String, n: i64) {
    if n < 0 {
        out.push('-');
    }
    push_u64(out, n.unsigned_abs());
}

/// Appends `"true"` or `"false"` to `out`.
pub(crate) fn push_bool(out: &mut String, v: bool) {
    out.push_str(if v { "true" } else { "false" });
}

/// Appends four uppercase ASCII hex digits for `n & 0xFFFF` to `out`.
pub(crate) fn push_hex4(out: &mut String, n: u32) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let buf = [
        HEX[((n >> 12) & 0xF) as usize],
        HEX[((n >> 8) & 0xF) as usize],
        HEX[((n >> 4) & 0xF) as usize],
        HEX[(n & 0xF) as usize],
    ];
    // SAFETY: `HEX` contains only ASCII bytes.
    out.push_str(unsafe { core::str::from_utf8_unchecked(&buf) });
}

/// Concatenates string slices with a single allocation and no `core::fmt` overhead.
///
/// Time complexity: O(n) in total byte length `n`.
#[cfg(target_family = "wasm")]
pub(crate) fn concat_strs(parts: &[&str]) -> String {
    let mut len = 0usize;
    for p in parts {
        len += p.len();
    }
    let mut out = String::with_capacity(len);
    for p in parts {
        out.push_str(p);
    }
    out
}

/// Short static label for a `std::io::Error` without pulling in POSIX `strerror` tables.
#[cfg(target_family = "wasm")]
pub(crate) fn io_error_str(err: &std::io::Error) -> &'static str {
    use std::io::ErrorKind;
    match err.kind() {
        ErrorKind::NotFound => "not found",
        ErrorKind::PermissionDenied => "permission denied",
        ErrorKind::AlreadyExists => "already exists",
        ErrorKind::InvalidInput => "invalid input",
        ErrorKind::InvalidData => "invalid data",
        ErrorKind::UnexpectedEof => "unexpected eof",
        _ => "i/o error",
    }
}

/// Compact read-only table of static strings packed into one concatenated `&'static str` plus a
/// `u16` end-offset table (2 bytes per entry instead of an 8-byte `&str` fat pointer).
pub struct PackedStrTable {
    pub blob: &'static str,
    pub ends: &'static [u16],
}

impl PackedStrTable {
    pub const fn len(&self) -> usize {
        self.ends.len()
    }

    pub const fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Returns the entry at `idx` in O(1) without allocating.
    ///
    /// Time complexity: O(1).
    pub fn get(&self, idx: usize) -> Option<&'static str> {
        let end = usize::from(*self.ends.get(idx)?);
        let start = if idx == 0 {
            0
        } else {
            usize::from(self.ends[idx - 1])
        };
        Some(&self.blob[start..end])
    }

    /// Iterates over all entries in order.
    pub fn iter(&self) -> impl Iterator<Item = &'static str> + '_ {
        (0..self.ends.len()).map(|i| self.get(i).unwrap_or(""))
    }

    /// Binary-searches a strictly sorted packed string table.
    ///
    /// Time complexity: O(log N) in `self.len()`.
    pub fn binary_search(&self, needle: &str) -> Result<usize, usize> {
        let mut lo = 0usize;
        let mut hi = self.ends.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let entry = self.get(mid).unwrap_or("");
            match entry.cmp(needle) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Ok(mid),
            }
        }
        Err(lo)
    }
}

#[macro_export]
#[doc(hidden)]
macro_rules! packed_str_table {
    ($($s:literal),* $(,)?) => {{
        const LENS: &[usize] = &[$($s.len()),*];
        const COUNT: usize = LENS.len();
        const ENDS: [u16; COUNT] = {
            let mut arr = [0u16; COUNT];
            let mut acc = 0usize;
            let mut i = 0usize;
            while i < COUNT {
                acc += LENS[i];
                assert!(acc <= u16::MAX as usize);
                arr[i] = acc as u16;
                i += 1;
            }
            arr
        };
        $crate::PackedStrTable {
            blob: concat!($($s),*),
            ends: &ENDS,
        }
    }};
}
