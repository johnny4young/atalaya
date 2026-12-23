use crate::{Fault, Saved, picture_file};
use atalaya_core::{Detail, Item, Snapshot};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The repos of one owner that are on the board.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Pick {
    pub owner: String,
    pub repos: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Settings {
    pub picks: Vec<Pick>,
    pub last_visit: i64,
    /// Last time the window was in use.
    pub last_seen: i64,
    /// Repos created after this are announced as new.
    pub repos_seen: i64,
    pub dark: Option<bool>,
    pub lang: Option<String>,
    pub split: Option<f32>,
}

impl Settings {
    /// What a board says about how it was set up.
    fn of(board: &Snapshot) -> Self {
        let picks = board.spaces.iter().map(|s| Pick {
            owner: s.owner.clone(),
            repos: s.own().iter().map(|r| r.name.clone()).collect(),
        });
        Self { picks: picks.collect(), repos_seen: board.now, ..Self::default() }
    }
}

/// The folder where the app keeps what it knows between runs.
#[derive(Clone)]
pub struct Home {
    pub folder: PathBuf,
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    let read = serde_json::from_slice(&bytes);
    if let Err(error) = &read {
        eprintln!("atalaya: {}: {error}", path.display());
    }
    read.ok()
}

/// Through a second file, so closing the app halfway never leaves half of one.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let half = path.with_extension("part");
    fs::write(&half, bytes)?;
    fs::rename(half, path)
}

impl Home {
    /// `ATALAYA_HOME`, or the folder the system gives to apps.
    pub fn standard() -> Option<Self> {
        let own = std::env::var_os("ATALAYA_HOME").map(PathBuf::from);
        Some(Self { folder: own.or_else(|| Some(dirs::data_dir()?.join("Atalaya")))? })
    }

    fn settings_file(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    /// Where the board is, with its texts and pictures beside it.
    pub fn board_file(&self) -> PathBuf {
        self.folder.join("board.json")
    }

    pub fn settings(&self) -> Settings {
        let file = self.settings_file();
        if let Some(settings) = read(&file) {
            return settings;
        }
        // Kept aside, because the next save takes its place.
        if fs::rename(&file, file.with_extension("broken.json")).is_err() {
            return Settings::default();
        }
        // The board still knows which repos were chosen.
        let board = self.saved().map(|saved| saved.board);
        board.map(|b| Settings::of(&b)).unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        write(&self.settings_file(), &serde_json::to_vec_pretty(settings)?)
    }

    pub fn saved(&self) -> Option<Saved> {
        read(&self.board_file())
    }

    pub fn save(&self, saved: &Saved) -> io::Result<()> {
        write(&self.board_file(), &serde_json::to_vec(saved)?)
    }

    /// Starts from a board made elsewhere, with its texts and pictures. Only on the first run.
    pub fn adopt(&self, board: &Path) -> io::Result<()> {
        if self.board_file().exists() {
            return Ok(());
        }
        let from = board.parent().unwrap_or(Path::new(""));
        for part in ["details", "images"] {
            if from.join(part).is_dir() {
                copy(&from.join(part), &self.folder.join(part))?;
            }
        }
        let board: Snapshot = serde_json::from_slice(&fs::read(board)?)?;
        let Settings { picks, repos_seen, .. } = Settings::of(&board);
        let last_visit = board.last_visit;
        let settings = Settings { picks, repos_seen, last_visit, ..self.settings() };
        self.save_settings(&settings)?;
        self.save(&Saved::adopted(board))
    }

    fn detail_file(&self, owner: &str, repo: &str, item: &Item) -> PathBuf {
        self.folder.join("details").join(owner).join(repo).join(format!("{}.json", item.file()))
    }

    pub fn save_detail(
        &self,
        owner: &str,
        repo: &str,
        item: &Item,
        detail: &Detail,
    ) -> io::Result<()> {
        write(&self.detail_file(owner, repo, item), &serde_json::to_vec(detail)?)
    }

    pub fn save_picture(&self, url: &str, bytes: &[u8]) -> io::Result<String> {
        let name = picture_file(url);
        write(&self.folder.join("images").join(&name), bytes)?;
        Ok(name)
    }

    pub fn log(&self, line: &str) {
        let file = self.folder.join("atalaya.log");
        // Enough for months of notes; past that only the latest matter.
        if fs::metadata(&file).is_ok_and(|m| m.len() > 512 * 1024) {
            fs::rename(&file, file.with_extension("old.log")).ok();
        }
        let mut open = fs::OpenOptions::new();
        if let Ok(mut file) = open.create(true).append(true).open(file) {
            use io::Write;
            writeln!(file, "{line}").ok();
        }
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Fault::Other(error.to_string())
    }
}
