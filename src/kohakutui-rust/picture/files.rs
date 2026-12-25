//! Writing a PNG.

use super::scale::Rgba;

pub(super) fn png(from: &Rgba) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, from.wide as u32, from.high as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&from.data).ok()?;
    writer.finish().ok()?;
    Some(out)
}
