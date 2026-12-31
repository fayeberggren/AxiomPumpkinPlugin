pub mod annotations;
pub mod block_entities;
pub mod blueprints;
pub mod config;
pub mod permissions;
pub mod protocol;
pub mod rate_limit;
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
