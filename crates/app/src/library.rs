use async_lock::Semaphore;
use atalaya_core::{Detail, Item};
use gpui_kit::*;
use serde_json::value::RawValue;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// The stored texts and pictures that sit next to a board.
#[derive(Clone)]
pub struct Library {
    folder: Arc<Path>,
}

/// Ensures a path segment from untrusted board data cannot escape its parent folder.
fn safe_part(name: &str) -> bool {
    Path::new(name).file_name() == Some(name.as_ref())
}

impl Library {
    pub fn beside(board: &Path) -> Self {
        Self { folder: board.parent().unwrap_or(Path::new("")).into() }
    }

    /// Reads one item: from its own file, or from the one a board brings for a whole repo.
    pub fn read(&self, owner: &str, repo: &str, item: &Item) -> anyhow::Result<Option<Detail>> {
        if !safe_part(owner) || !safe_part(repo) {
            return Ok(None);
        }
        let folder = self.folder.join("details").join(owner);
        let own = folder.join(repo).join(format!("{}.json", item.file()));
        if let Ok(text) = std::fs::read(own) {
            return Ok(Some(serde_json::from_slice(&text)?));
        }
        let path = folder.join(format!("{repo}.json"));
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(path)?;
        let all: HashMap<&str, &RawValue> = serde_json::from_str(&text)?;
        Ok(all.get(item.key().as_str()).map(|raw| serde_json::from_str(raw.get())).transpose()?)
    }

    fn picture(&self, file: &str) -> Option<PathBuf> {
        safe_part(file).then(|| self.folder.join("images").join(file))
    }
}

/// Long side of the copies shown inside a text: sharp at reading size on a dense screen.
const READING_SIZE: u32 = 1400;

#[derive(Clone)]
pub enum Picture {
    Loading,
    Ready {
        image: Arc<RenderImage>,
        /// Real size, which the reduced copy no longer has.
        size: (u32, u32),
    },
    Missing,
}

/// Pictures of the text being read, reduced so that a page of screenshots stays light.
#[derive(Clone, Default)]
pub struct Pictures(Arc<Mutex<HashMap<String, Picture>>>);

impl Pictures {
    pub fn get(&self, url: &str) -> Picture {
        self.0.lock().unwrap().get(url).cloned().unwrap_or(Picture::Missing)
    }

    pub fn set(&self, url: &str, picture: Picture) {
        self.0.lock().unwrap().insert(url.to_string(), picture);
    }

    pub fn source(&self, url: &str) -> ImageSource {
        match self.get(url) {
            Picture::Ready { image, .. } => ImageSource::Render(image),
            Picture::Loading => ImageSource::Custom(Arc::new(|_, _| None)),
            Picture::Missing => ImageSource::Custom(Arc::new(|_, _| {
                Some(Err(ImageCacheError::Asset("not stored".into())))
            })),
        }
    }

    /// Frees the copies the GPU holds.
    pub fn release(&self, window: &mut Window, cx: &mut App) {
        for (_, picture) in self.0.lock().unwrap().drain() {
            if let Picture::Ready { image, .. } = picture {
                cx.drop_image(image, Some(window));
            }
        }
    }
}

/// The longest texture every GPU takes. It also bounds what reducing a picture needs.
const LONGEST_SIDE: u32 = 16_384;
/// Enough for 50 megapixels.
const MOST_MEMORY: u64 = 200 * 1024 * 1024;

/// Pictures decoded at once, so a text full of them does not fill the memory.
pub static DECODING: Semaphore = Semaphore::new(3);

/// Decodes a stored picture, reduced to reading size unless `full`.
pub fn decode(library: &Library, file: &str, full: bool) -> anyhow::Result<Picture> {
    let path = library.picture(file).ok_or_else(|| anyhow::anyhow!("invalid picture path"))?;
    let open = || image::ImageReader::open(&path)?.with_guessed_format();
    // A small file can claim to be a huge picture, and in memory every pixel takes four bytes.
    let (width, height) = open()?.into_dimensions()?;
    let memory = u64::from(width) * u64::from(height) * 4;
    anyhow::ensure!(
        width.max(height) <= LONGEST_SIDE && memory <= MOST_MEMORY,
        "{width} x {height} is too large"
    );
    let mut reader = open()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(2 * MOST_MEMORY);
    reader.limits(limits);
    let picture = reader.decode()?;
    let size = (picture.width(), picture.height());
    let picture = if full || size.0.max(size.1) <= READING_SIZE {
        picture
    } else {
        picture.resize(READING_SIZE, READING_SIZE, image::imageops::FilterType::Triangle)
    };
    let mut pixels = picture.into_rgba8();
    // The GPU takes BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
    Ok(Picture::Ready { image, size })
}

#[cfg(test)]
mod tests {
    use super::{LONGEST_SIDE, Library, decode};

    #[test]
    fn a_picture_that_claims_to_be_huge_is_not_decoded() {
        let folder = std::env::temp_dir().join(format!("atalaya-huge-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("images")).unwrap();
        let library = Library { folder: folder.as_path().into() };
        let save = |name: &str, width, height| {
            let picture = image::GrayImage::new(width, height);
            let file = folder.join("images").join(name);
            picture.save_with_format(file, image::ImageFormat::Png).unwrap();
        };
        save("fine", 300, 200);
        save("huge", 8_000, 8_000);
        save("long", LONGEST_SIDE + 1, 1);
        assert!(decode(&library, "fine", false).is_ok());
        assert!(decode(&library, "huge", false).is_err());
        assert!(decode(&library, "huge", true).is_err());
        assert!(decode(&library, "long", false).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_board_cannot_read_outside_its_folders() {
        let folder = std::env::temp_dir().join(format!("atalaya-path-{}", std::process::id()));
        for part in ["details/me", "images", "secret"] {
            std::fs::create_dir_all(folder.join(part)).unwrap();
        }
        let item: atalaya_core::Item =
            serde_json::from_str(r#"{"kind":"pr","id":"1","title":"t","opened":1,"touched":1}"#)
                .unwrap();
        let detail = folder.join("secret").join(format!("{}.json", item.file()));
        std::fs::write(detail, "{}").unwrap();
        let picture = folder.join("secret.png");
        image::GrayImage::new(1, 1).save(&picture).unwrap();
        let library = Library { folder: folder.as_path().into() };
        assert_eq!(library.read("..", "secret", &item).unwrap(), None);
        assert_eq!(library.read("me", "../../secret", &item).unwrap(), None);
        assert!(decode(&library, "../secret.png", false).is_err());
        assert!(decode(&library, picture.to_str().unwrap(), false).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
