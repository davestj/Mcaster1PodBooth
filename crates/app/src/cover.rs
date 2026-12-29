// SPDX-License-Identifier: GPL-3.0-or-later
//! The picture of a show: any photo becomes one that podcast directories accept.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, Rgba, RgbaImage};

/// What Apple Podcasts asks for: square, and between these sides.
const LEAST: u32 = 1400;
const MOST: u32 = 3000;
/// Pixels of the picture in the window.
const SMALL: u32 = 320;

pub struct Cover {
    /// Name of the file in the folder of the show.
    pub file: String,
    pub small: RgbaImage,
}

fn read(path: &Path) -> Result<DynamicImage> {
    let open = || -> image::ImageResult<DynamicImage> {
        let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
        // Phones store which way is up beside the picture.
        let up = decoder.orientation()?;
        let mut picture = DynamicImage::from_decoder(decoder)?;
        picture.apply_orientation(up);
        Ok(picture)
    };
    open().with_context(|| format!("{} can't be read as a JPEG or PNG picture", path.display()))
}

/// Cuts the middle out as a square, and saves it as a JPEG in the folder. The original stays as it
/// is, and nothing it says about place and camera is copied.
pub fn prepare(from: &Path, folder: &Path) -> Result<Cover> {
    let picture = read(from)?;
    let (width, height) = (picture.width(), picture.height());
    let side = width.min(height);
    ensure!(
        side >= LEAST,
        "the picture is {width} x {height}. Podcast directories need at least {LEAST} x {LEAST}, so that it stays sharp"
    );
    let mut square = picture.crop_imm((width - side) / 2, (height - side) / 2, side, side);
    if side > MOST {
        square = square.resize_exact(MOST, MOST, FilterType::Lanczos3);
    }
    // JPEG has no transparency.
    let mut flat = RgbaImage::from_pixel(square.width(), square.height(), Rgba([255; 4]));
    image::imageops::overlay(&mut flat, &square.to_rgba8(), 0, 0);
    let flat: RgbImage = DynamicImage::ImageRgba8(flat).into_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 90).encode_image(&flat)?;
    // A new picture needs a new name, or podcast apps keep showing the old one.
    let file = format!("cover-{}.jpg", jiff::Timestamp::now().as_millisecond());
    std::fs::write(folder.join(&file), bytes).context("saving the cover picture")?;
    Ok(Cover { file, small: shrink(&DynamicImage::ImageRgb8(flat)) })
}

pub fn load(folder: &Path, file: &str) -> Result<Cover> {
    Ok(Cover { file: file.to_owned(), small: shrink(&read(&folder.join(file))?) })
}

/// A smaller copy for inside of the MP3, which every listener downloads.
pub fn embedded(folder: &Path, file: &str) -> Result<Vec<u8>> {
    let small = read(&folder.join(file))?.resize_exact(1000, 1000, FilterType::Lanczos3).into_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 85).encode_image(&small)?;
    Ok(bytes)
}

/// The cover in the middle of a screen, for the parts of a video without a camera.
pub fn screen(folder: &Path, file: &str, width: usize, height: usize) -> Result<podbooth_camera::Picture> {
    let side = height as u32 * 4 / 5;
    let small = read(&folder.join(file))?.resize_exact(side, side, FilterType::Lanczos3).into_rgba8();
    let [r, g, b, a] = crate::theme::WINDOW.to_array();
    let mut screen = RgbaImage::from_pixel(width as u32, height as u32, Rgba([r, g, b, a]));
    let (x, y) = ((width as u32 - side) / 2, (height as u32 - side) / 2);
    image::imageops::overlay(&mut screen, &small, x.into(), y.into());
    Ok(podbooth_camera::Picture { width, height, data: screen.into_raw(), number: 0 })
}

fn shrink(picture: &DynamicImage) -> RgbaImage {
    picture.resize_exact(SMALL, SMALL, FilterType::CatmullRom).into_rgba8()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_photo_becomes_a_cover() {
        let folder = std::env::temp_dir().join(format!("podbooth-cover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let photo = folder.join("photo.png");
        // Red at the sides, and a see-through middle, which becomes white.
        let paint = |x: u32, _| if (200..3400).contains(&x) { Rgba([0, 0, 0, 0]) } else { Rgba([255, 0, 0, 255]) };
        RgbaImage::from_fn(3600, 3200, paint).save(&photo).unwrap();
        let cover = prepare(&photo, &folder).unwrap();
        let made = image::open(folder.join(&cover.file)).unwrap();
        assert_eq!((made.width(), made.height(), made.color()), (3000, 3000, image::ColorType::Rgb8));
        assert!(made.to_rgb8().get_pixel(1500, 1500).0.iter().all(|v| *v > 250));
        assert_eq!(load(&folder, &cover.file).unwrap().small.dimensions(), (SMALL, SMALL));
        RgbaImage::new(1399, 5000).save(&photo).unwrap();
        assert!(prepare(&photo, &folder).err().unwrap().to_string().contains("1399 x 5000"));
        std::fs::write(&photo, "no picture").unwrap();
        assert!(prepare(&photo, &folder).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
