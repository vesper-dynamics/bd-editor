//! Linux host example. Supply an empty private directory for one synthetic writer.
//! Each invocation is a separate process. No real document or shell history is read.
use bd_editor::{
    Bias,
    buffer::Actor,
    document::{
        Document,
        replica::{Anchor, Replica},
    },
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

fn publish(folder: &Path, replica: &Replica, anchors: &[Anchor]) -> io::Result<()> {
    let bytes = replica.checkpoint_with_anchors(anchors)?;
    let temp = folder.join(format!(".writing-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .mode(0o600)
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temp, folder.join("current"))?;
        File::open(folder)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or(io::ErrorKind::InvalidInput)?;
    let folder = Path::new(&dir);
    let path = folder.join("current");
    let invalid = |e| io::Error::other(format!("{e:?}"));
    match args.next().as_deref() {
        Some("create") if fs::read_dir(folder)?.next().is_none() => {
            let seed = Document::new("alpha").map_err(invalid)?.snapshot();
            let mut r = Replica::new(seed, 1);
            let change = r
                .snapshot()
                .propose(Actor::Human, vec![(0..5, "β".into())])
                .map_err(invalid)?;
            r.apply(change).map_err(invalid)?;
            let cursor = r.anchor(2, Bias::Left).map_err(invalid)?;
            let top = r.anchor(0, Bias::Left).map_err(invalid)?;
            publish(folder, &r, &[cursor, top])
        }
        Some("undo") => {
            let (mut r, positions) = Replica::recover_with_anchors(&fs::read(path)?)?;
            assert_eq!(r.snapshot().line(0), Some("β"));
            assert!(r.undo().map_err(invalid)?);
            publish(folder, &r, &positions)
        }
        Some("check") => {
            let (mut r, positions) = Replica::recover_with_anchors(&fs::read(path)?)?;
            assert_eq!(r.snapshot().line(0), Some("alpha"));
            assert!(r.redo().map_err(invalid)?);
            assert_eq!(r.snapshot().line(0), Some("β"));
            assert_eq!(positions.len(), 2);
            assert_eq!(r.resolve(&positions[0]).map_err(invalid)?, 2);
            assert_eq!(r.resolve(&positions[1]).map_err(invalid)?, 0);
            println!("PASS   durable cursor, viewport, undo and redo across separate processes");
            Ok(())
        }
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}
