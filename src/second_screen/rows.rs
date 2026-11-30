//! Copying a frame's rows into a window buffer, whose rows have a stride of their own.

/// Copies `rows` rows of `row_bytes` bytes from `src`, whose rows are
/// `src_stride` bytes apart, into `dst`, whose rows are `dst_stride` apart.
/// Touches nothing else of `dst`, so padding at the end of a row is left alone.
pub(super) fn copy_rows(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    rows: usize,
    row_bytes: usize,
) {
    for y in 0..rows {
        dst[y * dst_stride..][..row_bytes].copy_from_slice(&src[y * src_stride..][..row_bytes]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wider_stride_leaves_the_padding_alone() {
        // Two 2-pixel rows (8 bytes) into a buffer 12 bytes a row.
        let src: Vec<u8> = (1..=16).collect();
        let mut dst = vec![0u8; 24];
        copy_rows(&src, 8, &mut dst, 12, 2, 8);
        assert_eq!(&dst[..8], &src[..8]);
        assert_eq!(&dst[8..12], &[0; 4]);
        assert_eq!(&dst[12..20], &src[8..16]);
        assert_eq!(&dst[20..], &[0; 4]);
    }

    #[test]
    fn a_narrower_buffer_takes_the_left_of_each_row() {
        let src: Vec<u8> = (1..=16).collect();
        let mut dst = vec![0u8; 8];
        copy_rows(&src, 8, &mut dst, 4, 2, 4);
        assert_eq!(dst, [1, 2, 3, 4, 9, 10, 11, 12]);
    }

    #[test]
    fn no_rows_copies_nothing() {
        let mut dst = vec![7u8; 4];
        copy_rows(&[], 8, &mut dst, 4, 0, 4);
        assert_eq!(dst, [7; 4]);
    }
}
