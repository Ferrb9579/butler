//! In-memory local preview for saved files as in T3's PreviewImageContent.
//! The path never reaches a provider. Incular owns static decoding, and its
//! scheduled MemoryImage path owns animated GIF and WebP playback.
use incular::image::{AnimatedGifDecoder, AnimatedWebpDecoder, ImageHandle};
use std::{io, path::Path, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Webp,
    Gif,
}

impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        let suffix = path.extension()?.to_str()?;
        if suffix.eq_ignore_ascii_case("jpg") || suffix.eq_ignore_ascii_case("jpeg") {
            Some(Self::Jpeg)
        } else if suffix.eq_ignore_ascii_case("webp") {
            Some(Self::Webp)
        } else if suffix.eq_ignore_ascii_case("gif") {
            Some(Self::Gif)
        } else {
            None
        }
    }

    fn has_matching_header(self, bytes: &[u8]) -> bool {
        match self {
            Self::Jpeg => bytes.starts_with(&[0xff, 0xd8, 0xff]),
            Self::Webp => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
            Self::Gif => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        }
    }
}

#[derive(Clone, PartialEq)]
pub enum Source {
    Still(ImageHandle),
    AnimatedMemory(Arc<[u8]>),
}

#[derive(Clone, PartialEq)]
pub struct FileImage {
    pub source: Source,
    pub width: u32,
    pub height: u32,
}

pub fn load(root: &Path, file: &Path, format: Format) -> io::Result<FileImage> {
    // The shared workspace reader opens an anchored regular nonsymlink
    // file and bounds compressed bytes to 16 MiB before decoding.
    let bytes = butler::project_file_views::read_image_bytes(root, file)?;
    decode(bytes.into(), format)
}

fn decode(bytes: Arc<[u8]>, format: Format) -> io::Result<FileImage> {
    fn bad(error: impl std::fmt::Display) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unable to load workspace image: {error}"),
        )
    }
    if !format.has_matching_header(&bytes) {
        return Err(bad("The file does not match its image extension."));
    }
    if format == Format::Webp
        && let Some(mut codec) = AnimatedWebpDecoder::from_bytes(bytes.clone()).map_err(bad)?
    {
        let first = codec.decode_next().map_err(bad)?;
        let decoded = first.image.image().decoded();
        return Ok(FileImage {
            width: decoded.width(),
            height: decoded.height(),
            source: Source::AnimatedMemory(bytes),
        });
    }
    if format == Format::Gif {
        let mut codec = AnimatedGifDecoder::from_bytes(bytes.clone()).map_err(bad)?;
        let first = codec.decode_next().map_err(bad)?;
        let image = first.image.image().clone();
        return Ok(FileImage {
            width: image.decoded().width(),
            height: image.decoded().height(),
            source: if codec.frame_count().get() > 1 {
                Source::AnimatedMemory(bytes)
            } else {
                Source::Still(image)
            },
        });
    }
    let image = ImageHandle::from_bytes(&bytes).map_err(bad)?;
    Ok(FileImage {
        width: image.decoded().width(),
        height: image.decoded().height(),
        source: Source::Still(image),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use butler::RealPath;

    const JPEG: &[u8] = include_bytes!("../assets/test-media/fixture.jpg");
    const STILL: &[u8] = include_bytes!("../assets/test-media/fixture.webp");
    const MOTION: &[u8] = include_bytes!("../assets/test-media/fixture-motion.webp");

    #[test]
    fn saved_file_images_decode_real_jpeg_webp_pixels_and_reject_a_mislabeled_file() {
        for (kind, bytes) in [(Format::Jpeg, JPEG), (Format::Webp, STILL)] {
            let picture = decode(Arc::from(bytes), kind).unwrap();
            assert_eq!((picture.width, picture.height), (12, 8));
            let Source::Still(image) = picture.source else {
                panic!("unexpected animation")
            };
            let pixel = &image.decoded().pixels()[0..4];
            assert!(
                pixel
                    .iter()
                    .zip([180u8, 32, 90, 255])
                    .all(|(&actual, expected)| actual.abs_diff(expected) <= 5),
                "{pixel:?}"
            );
        }
        assert!(decode(Arc::from(STILL), Format::Jpeg).is_err());
        assert!(decode(Arc::from(&JPEG[..20]), Format::Jpeg).is_err());
        assert_eq!(Format::from_path(Path::new("a.JPEG")), Some(Format::Jpeg));
        assert_eq!(Format::from_path(Path::new("a.webp.exe")), None);
    }

    #[test]
    fn gif_preview_keeps_both_native_frames_and_rejects_incomplete_data() {
        let bytes = include_bytes!("../assets/test-media/fixture-motion.gif");
        assert_eq!(
            Format::from_path(Path::new("animation.GIF")),
            Some(Format::Gif)
        );
        let picture = decode(Arc::from(bytes.as_slice()), Format::Gif).unwrap();
        assert_eq!((picture.width, picture.height), (12, 8));
        let Source::AnimatedMemory(encoded) = picture.source else {
            panic!("animation was flattened")
        };
        assert_eq!(encoded.as_ref(), bytes);
        let mut decoder = AnimatedGifDecoder::from_bytes(encoded).unwrap();
        assert_eq!(decoder.frame_count().get(), 2);
        let first = decoder.decode_next().unwrap();
        let second = decoder.decode_next().unwrap();
        assert_eq!(
            &first.image.image().decoded().pixels()[..4],
            &[180, 32, 90, 255]
        );
        assert_eq!(
            &second.image.image().decoded().pixels()[..4],
            &[40, 118, 210, 255]
        );
        assert!(decode(Arc::from(&bytes[..20]), Format::Gif).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn anchored_workspace_load_preserves_the_exact_image_and_rejects_links() {
        use std::{fs, os::unix::fs::symlink};
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let f = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-still-media-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(f.0.join("project/assets")).unwrap();
        fs::write(f.0.join("outside.jpg"), JPEG).unwrap();
        fs::write(f.0.join("project/assets/sample.jpg"), JPEG).unwrap();
        symlink(f.0.join("outside.jpg"), f.0.join("project/assets/link.jpg")).unwrap();
        let root = f.0.join("project").real_path().unwrap();
        assert_eq!(
            load(&root, Path::new("assets/sample.jpg"), Format::Jpeg)
                .unwrap()
                .width,
            12
        );
        assert!(load(&root, Path::new("../outside.jpg"), Format::Jpeg).is_err());
        assert!(load(&root, Path::new("assets/link.jpg"), Format::Jpeg).is_err());
        assert_eq!(fs::read(root.join("assets/sample.jpg")).unwrap(), JPEG);
        assert_eq!(fs::read(f.0.join("outside.jpg")).unwrap(), JPEG);
    }

    #[test]
    fn animated_webp_keeps_both_frames_and_timing_for_incular_playback() {
        let picture = decode(Arc::from(MOTION), Format::Webp).unwrap();
        assert_eq!((picture.width, picture.height), (12, 8));
        let Source::AnimatedMemory(bytes) = picture.source else {
            panic!("animation was flattened")
        };
        let mut decoder = AnimatedWebpDecoder::from_bytes(bytes).unwrap().unwrap();
        assert_eq!(decoder.frame_count().get(), 2);
        let first = decoder.decode_next().unwrap();
        let second = decoder.decode_next().unwrap();
        assert_eq!(first.duration.as_millis(), 120);
        assert_eq!(second.duration.as_millis(), 240);
        assert_eq!(
            &first.image.image().decoded().pixels()[0..4],
            &[180, 32, 90, 255]
        );
        assert_eq!(
            &second.image.image().decoded().pixels()[0..4],
            &[40, 118, 210, 255]
        );
    }
}
