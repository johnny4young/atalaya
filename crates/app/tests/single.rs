//! The app itself, opened twice with the same folder.
use atalaya_github::Home;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn a_second_copy_says_so_and_writes_nothing() {
    let folder = std::env::temp_dir().join(format!("atalaya-single-{}", std::process::id()));
    let home = Home { folder: folder.clone() };
    let _first = home.lock().unwrap().unwrap();
    // Without the user's session, in case it did open.
    let mut second = Command::new(env!("CARGO_BIN_EXE_atalaya"))
        .env("ATALAYA_HOME", &folder)
        .env("HOME", &folder)
        .env("GH_CONFIG_DIR", &folder)
        .env("PATH", "")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while second.try_wait().unwrap().is_none() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(50));
    }
    second.kill().ok();
    let ended = second.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&ended.stderr).into_owned();
    let files = std::fs::read_dir(&folder).unwrap().count();
    std::fs::remove_dir_all(folder).unwrap();
    assert!(ended.status.code() == Some(1) && said.contains("already open"), "{said}");
    assert_eq!(files, 1, "only the lock of the first");
}
