//! Bounds-checked conversion of mapped `PipeWire` frames to packed RGBA.

use hamnava_platform::PlatformError;

// The portal supplies untrusted sizes, offsets and strides. Validate the entire
// layout before allocating or indexing, including padding between rows.
#[allow(clippy::too_many_arguments)] // Mirrors the SPA chunk and negotiated format.
pub fn rgba(
    bytes: &[u8],
    offset: u32,
    size: u32,
    stride: i32,
    width: u32,
    height: u32,
    blue_first: bool,
) -> Result<Vec<u8>, PlatformError> {
    let invalid = || PlatformError::Portal("invalid PipeWire frame layout".into());
    let width = usize::try_from(width).map_err(|_| invalid())?;
    let height = usize::try_from(height).map_err(|_| invalid())?;
    let stride = usize::try_from(stride).map_err(|_| invalid())?;
    let row = width.checked_mul(4).ok_or_else(invalid)?;
    let total = row.checked_mul(height).ok_or_else(invalid)?;
    if width == 0 || height == 0 || stride < row || total > 256 * 1024 * 1024 {
        return Err(invalid());
    }
    let offset = usize::try_from(offset).map_err(|_| invalid())?;
    let size = usize::try_from(size).map_err(|_| invalid())?;
    let end = offset.checked_add(size).ok_or_else(invalid)?;
    let source = bytes.get(offset..end).ok_or_else(invalid)?;
    let required = stride
        .checked_mul(height.saturating_sub(1))
        .and_then(|n| n.checked_add(row))
        .ok_or_else(invalid)?;
    if source.len() < required {
        return Err(invalid());
    }
    let mut output = Vec::with_capacity(total);
    for y in 0..height {
        let start = y.checked_mul(stride).ok_or_else(invalid)?;
        let end = start.checked_add(row).ok_or_else(invalid)?;
        for pixel in source.get(start..end).ok_or_else(invalid)?.chunks_exact(4) {
            let mut pixel = [pixel[0], pixel[1], pixel[2], 255];
            if blue_first {
                pixel.swap(0, 2);
            }
            output.extend_from_slice(&pixel);
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    proptest::proptest! {
        #[test]
        fn arbitrary_layouts_never_panic(
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
            offset in proptest::prelude::any::<u32>(),
            size in proptest::prelude::any::<u32>(),
            stride in proptest::prelude::any::<i32>(),
            width in proptest::prelude::any::<u32>(),
            height in proptest::prelude::any::<u32>(),
        ) {
            let _ = rgba(&bytes, offset, size, stride, width, height, false);
        }

        #[test]
        fn padded_rows_round_trip(
            width in 1usize..32, height in 1usize..32, padding in 0usize..32,
            red in proptest::prelude::any::<u8>(),
        ) {
            let stride = width * 4 + padding;
            let mut bytes = vec![0; stride * height];
            for y in 0..height {
                for x in 0..width { bytes[y * stride + x * 4] = red; }
            }
            let output = rgba(&bytes, 0, u32::try_from(bytes.len()).unwrap(), i32::try_from(stride).unwrap(),
                u32::try_from(width).unwrap(), u32::try_from(height).unwrap(), false).unwrap();
            proptest::prop_assert_eq!(output, [red, 0, 0, 255].repeat(width * height));
        }
    }

    #[test]
    fn strips_offset_and_row_padding_and_makes_alpha_opaque() {
        let bytes = [99, 3, 2, 1, 0, 88, 88, 6, 5, 4, 0];
        assert_eq!(
            rgba(&bytes, 1, 10, 6, 1, 2, true).unwrap(),
            [1, 2, 3, 255, 4, 5, 6, 255]
        );
    }

    #[test]
    fn preserves_rgb_channel_order() {
        assert_eq!(
            rgba(&[1, 2, 3, 4], 0, 4, 4, 1, 1, false).unwrap(),
            [1, 2, 3, 255]
        );
    }

    #[test]
    fn rejects_invalid_layouts() {
        for (offset, size, stride, width, height) in [
            (0, 4, 3, 1, 1),
            (1, 4, 4, 1, 1),
            (0, 3, 4, 1, 1),
            (0, 4, -4, 1, 1),
            (0, 4, 4, 0, 1),
            (0, 4, i32::MAX, u32::MAX, u32::MAX),
        ] {
            assert!(rgba(&[0; 4], offset, size, stride, width, height, false).is_err());
        }
    }
}
