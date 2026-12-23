//! One refresh without a window: `ATALAYA_HOME=<folder> cargo run --example refresh [board.json]`
use atalaya_github::{Fault, Gh, Home, Saved, active, list, refresh};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn main() -> Result<(), Fault> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let home = Home::standard().expect("a folder for the data");
    let Some(_lock) = home.lock()? else {
        return Err(Fault::Other("Atalaya is open with this folder".into()));
    };
    home.update()?;
    if let Some(board) = std::env::args().nth(1) {
        home.adopt(board.as_ref())?;
    }
    let gh = Gh::find()?;
    let (me, all) = list(&gh)?;
    let store = home.store(&me).expect("a name for the folder");
    let mut saved = store.saved().unwrap_or_else(|| Saved::new(now));
    let mut own = store.own();
    if own.picks.is_empty() {
        own.picks = active(&all, &me, now);
        store.save_own(&own)?;
    }
    saved.me = me;
    saved.arrange(&own.picks);
    let start = Instant::now();
    let report = refresh(&gh, &mut saved, now, &mut |_, _| {})?;
    println!("{:.1} s, {report:?}", start.elapsed().as_secs_f32());
    for space in &saved.board.spaces {
        for repo in &space.repos {
            let owner = repo.owner.as_ref().unwrap_or(&space.owner);
            println!("{owner}/{}: {} items, {} ahead", repo.name, repo.items.len(), repo.ahead);
        }
    }
    Ok(store.save(&saved)?)
}
