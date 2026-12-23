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

impl Library {
    pub fn beside(board: &Path) -> Self {
        Self { folder: board.parent().unwrap_or(Path::new("")).into() }
    }

    /// Reads one item: from its own file, or from the one a board brings for a whole repo.
    pub fn read(&self, owner: &str, repo: &str, item: &Item) -> anyhow::Result<Option<Detail>> {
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

    pub fn has(&self, file: &str) -> bool {
        self.picture(file).is_file()
    }

    fn picture(&self, file: &str) -> PathBuf {
        self.folder.join("images").join(file)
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

/// Decodes a stored picture, reduced to reading size unless `full`.
pub fn decode(library: &Library, file: &str, full: bool) -> anyhow::Result<Picture> {
    let reader = image::ImageReader::open(library.picture(file))?.with_guessed_format()?;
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
