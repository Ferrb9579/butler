//! Pictures sent with a message. Each is copied into the profile when it is
//! attached, so the thread keeps it if the original file is moved.

use image::{ExtendedColorType, ImageFormat, ImageReader, codecs::png::PngEncoder};
use std::{
    fs,
    io::{self, Cursor},
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// PROVIDER_SEND_TURN_MAX_IMAGE_BYTES
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_PER_MESSAGE: usize = 100;
const MAX_SIDE: u32 = 16_384;

#[derive(Debug, thiserror::Error)]
pub enum AttachmentError {
    #[error("{0} is not a PNG, JPEG, GIF or WebP picture.")]
    Format(String),
    #[error("{0} is larger than 10 MB.")]
    TooLarge(String),
    #[error("Could not attach the picture: {0}")]
    Io(#[from] io::Error),
    #[error("Could not read the picture: {0}")]
    Decode(#[from] image::ImageError),
}

/// Pixels ready to draw, scaled to fit a square.
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Attachments {
    folder: PathBuf,
}

impl Attachments {
    pub fn new(profile: impl Into<PathBuf>) -> Self {
        Self {
            folder: profile.into().join("attachments"),
        }
    }

    pub fn import(&self, file: &Path) -> Result<PathBuf, AttachmentError> {
        let name = || {
            file.file_name().map_or_else(
                || "The file".into(),
                |name| name.to_string_lossy().into_owned(),
            )
        };
        let length = fs::metadata(file)?.len();
        if length > MAX_BYTES {
            return Err(AttachmentError::TooLarge(name()));
        }
        let data = fs::read(file)?;
        // Trust the contents, not the name.
        let extension = match image::guess_format(&data) {
            Ok(ImageFormat::Png) => "png",
            Ok(ImageFormat::Jpeg) => "jpg",
            Ok(ImageFormat::Gif) => "gif",
            Ok(ImageFormat::WebP) => "webp",
            _ => return Err(AttachmentError::Format(name())),
        };
        self.store(&data, extension)
    }

    /// Keep a picture that was copied as pixels, such as a screenshot.
    pub fn import_rgba(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<PathBuf, AttachmentError> {
        use image::ImageEncoder;
        let mut data = Vec::new();
        PngEncoder::new(&mut data).write_image(rgba, width, height, ExtendedColorType::Rgba8)?;
        if data.len() as u64 > MAX_BYTES {
            return Err(AttachmentError::TooLarge("The picture".into()));
        }
        self.store(&data, "png")
    }

    fn store(&self, data: &[u8], extension: &str) -> Result<PathBuf, AttachmentError> {
        fs::create_dir_all(&self.folder)?;
        let path = self.folder.join(format!("{}.{extension}", Uuid::new_v4()));
        fs::write(&path, data)?;
        Ok(path)
    }

    /// Forget a picture that was removed before it was sent.
    pub fn discard(&self, path: &Path) {
        if path.parent() == Some(&self.folder) {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn thumbnail(path: &Path, side: u32) -> Result<Thumbnail, AttachmentError> {
    let mut reader = ImageReader::new(Cursor::new(fs::read(path)?)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let picture = reader.decode()?.thumbnail(side, side).into_rgba8();
    Ok(Thumbnail {
        width: picture.width(),
        height: picture.height(),
        rgba: picture.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;

    #[test]
    fn pictures_are_kept_by_content_and_other_files_are_refused() {
        let folder = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-attach-{}", Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        let attachments = Attachments::new(&folder);
        let stored = attachments.import_rgba(4, 2, &[200; 32]).unwrap();
        let misnamed = folder.join("photo.txt");
        fs::rename(&stored, &misnamed).unwrap();
        let kept = attachments.import(&misnamed).unwrap();
        assert_eq!(kept.extension().unwrap(), "png");
        let small = thumbnail(&kept, 2).unwrap();
        assert_eq!((small.width, small.height, small.rgba.len()), (2, 1, 8));

        let text = folder.join("fake.png");
        fs::write(&text, "not a picture").unwrap();
        assert!(
            matches!(attachments.import(&text), Err(AttachmentError::Format(name)) if name == "fake.png")
        );
        attachments.discard(&text);
        assert!(text.exists(), "only its own copies are removed");
        attachments.discard(&kept);
        assert!(!kept.exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
