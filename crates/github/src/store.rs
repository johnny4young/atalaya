use crate::{Fault, Saved, picture_file};
use atalaya_core::{Detail, Group, Item, Snapshot, Space, epoch, iso};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

/// The repos of one owner that are on the board.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Pick {
    pub owner: String,
    pub repos: Vec<String>,
}

/// How the window is, whoever uses it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Settings {
    pub dark: Option<bool>,
    pub lang: Option<String>,
    pub split: Option<f32>,
    /// The last one used, to show its board before GitHub answers.
    pub account: String,
}

/// What one account chose and saw.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Own {
    pub picks: Vec<Pick>,
    pub last_visit: i64,
    /// Last time the window was in use.
    pub last_seen: i64,
    /// Repos created after this are announced as new.
    pub repos_seen: i64,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "atalaya_core::null_as_default"
    )]
    pub groups: Vec<Group>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "atalaya_core::null_as_default"
    )]
    pub pinned: Vec<String>,
}

impl Own {
    /// What a board says about how it was set up.
    fn of(board: &Snapshot) -> Self {
        let picks = board.spaces.iter().filter(|s| !s.is_virtual()).map(|s| Pick {
            owner: s.owner.clone(),
            repos: s.own().iter().map(|r| r.name.clone()).collect(),
        });
        Self { picks: picks.collect(), repos_seen: board.now, ..Self::default() }
    }

    /// Drops pinned and grouped refs that are no longer picked, keeping emptied groups.
    pub fn prune_unpicked(&mut self) {
        let picked: HashSet<String> = self
            .picks
            .iter()
            .flat_map(|pick| {
                pick.repos.iter().map(move |repo| format!("{}/{repo}", pick.owner).to_lowercase())
            })
            .collect();
        let keeps = |key: &String| {
            let norm = key.trim().to_lowercase();
            norm.contains('/') && picked.contains(&norm)
        };
        self.pinned.retain(keeps);
        for group in &mut self.groups {
            group.repos.retain(keeps);
        }
    }
}

/// The folder where the app keeps what it knows between runs. Each account has its own inside.
#[derive(Clone)]
pub struct Home {
    pub folder: PathBuf,
}

/// What is kept of one account.
#[derive(Clone)]
pub struct Store {
    folder: PathBuf,
    guard: Arc<Mutex<Guard>>,
}

/// Keeps a text still being read from bringing back what was deleted.
#[derive(Default)]
struct Guard {
    /// Repos whose texts are kept, as `owner/name`. All of them until the board is known.
    repos: Option<HashSet<String>>,
    /// Pictures of texts still to be saved.
    pending: HashSet<String>,
    /// When each text saved in this run was asked for.
    asked: HashMap<PathBuf, Instant>,
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    let read = serde_json::from_slice(&bytes);
    if let Err(error) = &read {
        eprintln!("atalaya: {}: {error}", path.display());
    }
    read.ok()
}

/// Reads a file, or puts it aside when it is broken, because the next save takes its place.
/// Returns whether it was put aside.
fn read_or_aside<T: DeserializeOwned>(path: &Path) -> Result<T, bool> {
    read(path).ok_or_else(|| fs::rename(path, path.with_extension("broken.json")).is_ok())
}

/// Only the user may read what is kept: it has texts of private repos.
fn private_folder(path: &Path) -> io::Result<()> {
    let mut make = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.recursive(true).create(path)
}

fn private_file() -> fs::OpenOptions {
    let mut open = fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    open.create(true);
    open
}

/// Closes to others what an earlier version left open. Links are left alone.
#[cfg(unix)]
fn tighten(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_dir() {
        for entry in fs::read_dir(path)? {
            tighten(&entry?.path())?;
        }
    }
    if kind.is_dir() || kind.is_file() {
        let mode = if kind.is_dir() { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// Through a second file, so closing the app halfway never leaves half of one.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    private_folder(path.parent().unwrap())?;
    let half = path.with_extension("part");
    let done = private_file()
        .write(true)
        .truncate(true)
        .open(&half)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| fs::rename(&half, path));
    if done.is_err() {
        fs::remove_file(&half).ok();
    }
    done
}

impl Home {
    /// `ATALAYA_HOME`, or the folder the system gives to apps.
    pub fn standard() -> Option<Self> {
        let own = std::env::var_os("ATALAYA_HOME").map(PathBuf::from);
        Some(Self { folder: own.or_else(|| Some(dirs::data_dir()?.join("Atalaya")))? })
    }

    /// Takes the folder for this copy of the app, until the file is dropped or the process
    /// ends. `None` when another copy has it.
    pub fn lock(&self) -> io::Result<Option<fs::File>> {
        private_folder(&self.folder)?;
        let file = private_file().write(true).truncate(false).open(self.folder.join("lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }

    /// Brings what an earlier version kept to how it is kept now. Failing leaves the rest where
    /// it was, for the next start.
    pub fn update(&self) -> io::Result<()> {
        #[cfg(unix)]
        let closed = self.close_to_others();
        #[cfg(not(unix))]
        let closed = Ok(());
        self.move_to_its_account().and(closed)
    }

    #[cfg(unix)]
    fn close_to_others(&self) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        // The folder goes last, and says that the rest is done.
        if fs::metadata(&self.folder).is_ok_and(|m| m.permissions().mode() & 0o077 != 0) {
            let ours = [
                "settings.json",
                "settings.broken.json",
                "board.json",
                "atalaya.log",
                "atalaya.old.log",
            ];
            for part in ours.iter().chain(&["details", "images", "accounts"]) {
                let part = self.folder.join(part);
                if part.exists() {
                    tighten(&part)?;
                }
            }
            fs::set_permissions(&self.folder, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// There was one board for every account, which goes to the one it belongs to.
    fn move_to_its_account(&self) -> io::Result<()> {
        let board = self.folder.join("board.json");
        let saved: Option<Saved> = read(&board);
        let own: Option<Own> = read(&self.settings_file());
        let own = own.filter(|own| !own.picks.is_empty() || own.last_visit > 0);
        if !board.exists() && own.is_none() {
            return Ok(());
        }
        let own = own.or_else(|| Some(Own::of(&saved.as_ref()?.board))).unwrap_or_default();
        // It started with the user's own repos. `me` may be another account that refreshed it.
        let first = saved.as_ref().and_then(|s| s.board.spaces.first()).map(|s| &s.owner);
        let first = first.or_else(|| own.picks.first().map(|p| &p.owner)).filter(|o| !o.is_empty());
        let me = first.or(saved.as_ref().map(|s| &s.me)).cloned().unwrap_or_default();
        let Some(store) = self.store(&me).filter(|s| !s.board_file().exists()) else {
            return Ok(());
        };
        // What was chosen goes first and the board last: until then, all of this is done again.
        if store.own().picks.is_empty() {
            store.save_own(&own)?;
        }
        self.save_settings(&Settings { account: me, ..self.settings() })?;
        for part in ["details", "images"] {
            join(&self.folder.join(part), &store.folder.join(part))?;
        }
        if board.exists() { fs::rename(board, store.board_file()) } else { Ok(()) }
    }

    fn settings_file(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    pub fn settings(&self) -> Settings {
        let mut settings: Settings = read_or_aside(&self.settings_file()).unwrap_or_default();
        if settings.account.is_empty() {
            settings.account = self.latest_account().unwrap_or_default();
        }
        settings
    }

    fn latest_account(&self) -> Option<String> {
        let accounts = fs::read_dir(self.folder.join("accounts")).ok()?.flatten();
        let used = |a: &fs::DirEntry| fs::metadata(a.path().join("board.json"))?.modified();
        let (_, last) = accounts.filter_map(|a| Some((used(&a).ok()?, a))).max_by_key(|a| a.0)?;
        last.file_name().into_string().ok()
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        write(&self.settings_file(), &serde_json::to_vec_pretty(settings)?)
    }

    /// What is kept of an account. `None` when its name cannot be the one of a folder.
    pub fn store(&self, account: &str) -> Option<Store> {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        if account.is_empty() || !account.bytes().all(plain) {
            return None;
        }
        // GitHub does not tell upper from lower case in a name.
        let folder = self.folder.join("accounts").join(account.to_ascii_lowercase());
        Some(Store { folder, guard: Arc::default() })
    }

    /// Starts from a board made elsewhere, with its texts and pictures. Only on the first run.
    pub fn adopt(&self, board: &Path) -> io::Result<()> {
        if self.latest_account().is_some() || self.folder.join("board.json").exists() {
            return Ok(());
        }
        let from = board.parent().unwrap_or(Path::new(""));
        let mut board: Snapshot = serde_json::from_slice(&fs::read(board)?)?;
        // Every mark starts at `now`: one that is no date would hide all later changes.
        if epoch(&iso(board.now)) != Some(board.now) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // The gathered space only repeats the others, and has no owner to pick.
        board.spaces.retain(|s| !s.is_all());
        let own = Own { last_visit: board.last_visit, ..Own::of(&board) };
        let saved = Saved::adopted(board);
        let store = self.store(&saved.me).ok_or(io::ErrorKind::InvalidData)?;
        for part in ["details", "images"] {
            if from.join(part).is_dir() {
                copy(&from.join(part), &store.folder.join(part))?;
            }
        }
        store.save_own(&own)?;
        self.save_settings(&Settings { account: saved.me.clone(), ..self.settings() })?;
        store.save(&saved)
    }

    pub fn log(&self, line: &str) {
        let file = self.folder.join("atalaya.log");
        // Enough for months of notes; past that only the latest matter.
        if fs::metadata(&file).is_ok_and(|m| m.len() > 512 * 1024) {
            fs::rename(&file, file.with_extension("old.log")).ok();
        }
        if let Ok(mut file) = private_file().append(true).open(file) {
            writeln!(file, "{line}").ok();
        }
    }
}

impl Store {
    /// Where the board is, with its texts and pictures beside it.
    pub fn board_file(&self) -> PathBuf {
        self.folder.join("board.json")
    }

    fn own_file(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    pub fn own(&self) -> Own {
        read_or_aside(&self.own_file()).unwrap_or_else(|aside| {
            // The board still knows which repos were chosen.
            let board = if aside { self.saved() } else { None };
            board.map(|saved| Own::of(&saved.board)).unwrap_or_default()
        })
    }

    pub fn save_own(&self, own: &Own) -> io::Result<()> {
        write(&self.own_file(), &serde_json::to_vec_pretty(own)?)
    }

    pub fn saved(&self) -> Option<Saved> {
        read(&self.board_file())
    }

    pub fn save(&self, saved: &Saved) -> io::Result<()> {
        let bytes = if saved.board.spaces.iter().any(Space::is_virtual) {
            #[derive(Serialize)]
            struct View<'a> {
                now: i64,
                last_visit: i64,
                spaces: Vec<&'a Space>,
                me: &'a str,
                marks: &'a std::collections::BTreeMap<String, crate::Mark>,
                mine_at: i64,
            }
            let spaces = saved.board.spaces.iter().filter(|s| !s.is_virtual()).collect();
            let view = View {
                now: saved.board.now,
                last_visit: saved.board.last_visit,
                spaces,
                me: &saved.me,
                marks: &saved.marks,
                mine_at: saved.mine_at,
            };
            serde_json::to_vec(&view)?
        } else {
            serde_json::to_vec(saved)?
        };
        write(&self.board_file(), &bytes)
    }

    fn detail_file(&self, owner: &str, repo: &str, item: &Item) -> PathBuf {
        self.folder.join("details").join(owner).join(repo).join(format!("{}.json", item.file()))
    }

    /// Keeps a text, unless its repo left the board while it was being read or one asked for later
    /// is already there.
    pub fn save_detail(
        &self,
        owner: &str,
        repo: &str,
        item: &Item,
        detail: &Detail,
        asked: Instant,
    ) -> io::Result<()> {
        let mut guard = self.guard.lock().unwrap();
        guard.pending.retain(|file| !detail.images.values().any(|f| f == file));
        if !guard.keeps(owner, repo) {
            return Ok(());
        }
        if ![owner, repo].into_iter().all(is_name) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = self.detail_file(owner, repo, item);
        if guard.asked.get(&file).is_some_and(|last| *last > asked) {
            return Ok(());
        }
        write(&file, &serde_json::to_vec(detail)?)?;
        guard.asked.insert(file, asked);
        Ok(())
    }

    /// Keeps a picture of a text that is about to be saved, unless its repo left the board.
    pub fn save_picture(
        &self,
        owner: &str,
        repo: &str,
        url: &str,
        bytes: &[u8],
    ) -> io::Result<String> {
        let mut guard = self.guard.lock().unwrap();
        if !guard.keeps(owner, repo) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let name = picture_file(url);
        write(&self.folder.join("images").join(&name), bytes)?;
        guard.pending.insert(name.clone());
        Ok(name)
    }

    /// Whether a picture is already there for a text that is about to be saved.
    pub fn has_picture(&self, file: &str) -> bool {
        if !is_name(file) {
            return false;
        }
        let mut guard = self.guard.lock().unwrap();
        let has = self.folder.join("images").join(file).is_file();
        if has {
            guard.pending.insert(file.into());
        }
        has
    }

    /// Lets the texts of a board be kept, besides the ones that already were.
    pub fn allow(&self, board: &Snapshot) {
        if let Some(repos) = &mut self.guard.lock().unwrap().repos {
            repos.extend(on(board));
        }
    }

    /// Deletes the texts of repos that are not on the board, and the pictures only they had.
    /// It only looks at what is in the folder, and never through a link.
    pub fn clean(&self, board: &Snapshot) -> io::Result<()> {
        let mut guard = self.guard.lock().unwrap();
        guard.repos = Some(on(board));
        let (mut kept, mut left) = (vec![], vec![]);
        for owner in inside(&self.folder.join("details"))? {
            for repo in inside(&owner.path())? {
                let file = repo.file_name().to_string_lossy().into_owned();
                // A board made elsewhere brings a whole repo in one file.
                let name = match repo.file_type()? {
                    kind if kind.is_dir() => file.as_str(),
                    kind if kind.is_file() && file.ends_with(".json") => &file[..file.len() - 5],
                    _ => continue,
                };
                let keeps = guard.keeps(&owner.file_name().to_string_lossy(), name);
                if keeps { &mut kept } else { &mut left }.push(repo.path());
            }
        }
        if left.is_empty() {
            return Ok(());
        }
        // Pictures go first: cut halfway, the next time still finds something left.
        let mut used = guard.pending.clone();
        for path in kept {
            if path.is_dir() {
                for text in
                    inside(&path)?.iter().filter(|f| f.path().extension() == Some("json".as_ref()))
                {
                    used.extend(from_file::<Detail>(&text.path())?.images.into_values());
                }
            } else {
                let texts: HashMap<String, Detail> = from_file(&path)?;
                used.extend(texts.into_values().flat_map(|d| d.images.into_values()));
            }
        }
        for picture in inside(&self.folder.join("images"))? {
            if picture.file_type()?.is_file()
                && !used.contains(&*picture.file_name().to_string_lossy())
            {
                fs::remove_file(picture.path())?;
            }
        }
        for path in left {
            if path.is_dir() {
                fs::remove_dir_all(&path)?
            } else {
                fs::remove_file(&path)?
            }
            // Goes only when it is empty.
            fs::remove_dir(path.parent().unwrap()).ok();
        }
        Ok(())
    }
}

impl Guard {
    fn keeps(&self, owner: &str, repo: &str) -> bool {
        let name = format!("{owner}/{repo}").to_lowercase();
        self.repos.as_ref().is_none_or(|repos| repos.contains(&name))
    }
}

/// Whether a name GitHub gave can be the one of a folder.
fn is_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    !["", ".", ".."].contains(&name) && name.bytes().all(plain)
}

/// Every repo with something on a board, also the ones of others.
fn on(board: &Snapshot) -> HashSet<String> {
    let of = |s: &Space| -> Vec<String> { (0..s.repos.len()).map(|r| s.key_of(r)).collect() };
    board.spaces.iter().flat_map(of).collect()
}

/// What a folder has; nothing when it is not there or is a link.
fn inside(folder: &Path) -> io::Result<Vec<fs::DirEntry>> {
    if !fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
        return Ok(vec![]);
    }
    fs::read_dir(folder)?.collect()
}

/// A text that is broken is read again from GitHub, so it holds nothing back.
fn from_file<T: DeserializeOwned + Default>(path: &Path) -> io::Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?).unwrap_or_default())
}

/// Moves what is not there yet. What is in both places stays in both.
fn join(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_err() {
        return if from.exists() { fs::rename(from, to) } else { Ok(()) };
    }
    for entry in inside(from)? {
        join(&entry.path(), &to.join(entry.file_name()))?;
    }
    // Goes only when it is empty.
    fs::remove_dir(from).ok();
    Ok(())
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &to)?;
        } else {
            write(&to, &fs::read(entry.path())?)?;
        }
    }
    Ok(())
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Fault::Other(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{Own, Pick, on};
    use atalaya_core::{Repo, Snapshot, Space};

    #[test]
    fn own_of_ignores_all_and_group_spaces() {
        let mut board = Snapshot {
            now: 42,
            last_visit: 10,
            spaces: vec![
                Space {
                    name: "Personal".into(),
                    owner: "me".into(),
                    repos: vec![Repo::empty("app")],
                    group: false,
                },
                Space {
                    name: "org".into(),
                    owner: "org".into(),
                    repos: vec![Repo::empty("app")],
                    group: false,
                },
            ],
        };
        board.gather();
        board.spaces.push(Space {
            name: "Focus".into(),
            owner: String::new(),
            repos: vec![Repo { from: Some("me".into()), ..Repo::empty("app") }],
            group: true,
        });

        let own = Own::of(&board);
        assert_eq!(
            own.picks,
            vec![
                Pick { owner: "me".into(), repos: vec!["app".into()] },
                Pick { owner: "org".into(), repos: vec!["app".into()] },
            ]
        );
        assert!(on(&board).contains("me/app"));
        assert!(on(&board).contains("org/app"));
        assert!(!on(&board).contains("me/me/app"));
        assert!(!on(&board).contains("org/org/app"));
    }
}
