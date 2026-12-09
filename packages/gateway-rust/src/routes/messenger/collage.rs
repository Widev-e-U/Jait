use image::{RgbImage, codecs::jpeg::JpegEncoder, imageops};

const AVATAR_SIDE: u32 = 192;
const TILE_SIDE: u32 = AVATAR_SIDE / 2;

// Inputs are the bounded notification JPEGs in member order.
pub(super) fn compose_room_avatar(photos: Vec<Vec<u8>>) -> Option<Vec<u8>> {
    match photos.len() {
        1 => return photos.into_iter().next(),
        2..=4 => {}
        _ => return None,
    }

    let count = photos.len();
    let mut collage = RgbImage::new(AVATAR_SIDE, AVATAR_SIDE);
    for (index, photo) in photos.into_iter().enumerate() {
        let (left, top, height) = match count {
            2 => (index as u32 * TILE_SIDE, 0, AVATAR_SIDE),
            3 if index == 0 => (0, 0, AVATAR_SIDE),
            3 => (TILE_SIDE, (index as u32 - 1) * TILE_SIDE, TILE_SIDE),
            _ => (
                (index as u32 % 2) * TILE_SIDE,
                (index as u32 / 2) * TILE_SIDE,
                TILE_SIDE,
            ),
        };
        let tile = image::load_from_memory_with_format(&photo, image::ImageFormat::Jpeg)
            .ok()?
            .resize_to_fill(TILE_SIDE, height, imageops::FilterType::Lanczos3)
            .to_rgb8();
        imageops::replace(&mut collage, &tile, i64::from(left), i64::from(top));
    }

    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode_image(&collage)
        .ok()?;
    Some(jpeg)
}
