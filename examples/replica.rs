//! Release smoke measurements. Linux RSS is sampled for this process alone.
use bd_editor::{
    buffer::Actor,
    document::{Document, replica::Replica},
};
use std::{hint::black_box, time::Instant};
fn rss() -> String {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .unwrap_or("unknown")
        .to_owned()
}
fn main() -> Result<(), bd_editor::document::Error> {
    if std::env::args().nth(1).as_deref() == Some("dense") {
        return dense();
    }
    let long = std::env::args().nth(1).as_deref() == Some("long");
    let start = Instant::now();
    let doc = if long {
        Document::new(&"x".repeat(1_000_000))
    } else {
        Document::from_lines((0..1_000_000).map(|_| "one line"), 0)
    }?;
    let mut a = Replica::new(doc.snapshot(), 1);
    let mut b = a.fork(2)?;
    println!("seed + fork {:?} {}", start.elapsed(), rss());
    let now = Instant::now();
    for _ in 0..10000 {
        black_box(a.snapshot());
    }
    println!("10000 snapshots {:?}", now.elapsed());
    let mut times = Vec::new();
    for i in 0..100 {
        let r = if i % 2 == 0 { &mut a } else { &mut b };
        let now = Instant::now();
        let s = r.snapshot();
        let n = s.bytes() / 2;
        r.apply(s.propose(Actor::Human, vec![(n..n, "x".into())])?)?;
        times.push(now.elapsed());
    }
    times.sort();
    println!(
        "edit p50 {:?} p95 {:?} p99 {:?} {}",
        times[49],
        times[94],
        times[98],
        rss()
    );
    let batch = b.since(&a.version())?;
    let now = Instant::now();
    a.merge(&batch)?;
    println!("merge {} {:?} {}", batch.count(), now.elapsed(), rss());
    assert_eq!(a.snapshot().bytes(), doc.snapshot().bytes() + 100);
    Ok(())
}

// Alternate two offline writers at the same small region. Measure the last
// quarter separately so a short, cheap initial history cannot hide growth.
fn dense() -> Result<(), bd_editor::document::Error> {
    let mut a = Replica::new(Document::new("[]")?.snapshot(), 1);
    let mut b = a.fork(2)?;
    let mut tail = Vec::new();
    let start = Instant::now();
    for i in 0..4096 {
        let r = if i % 2 == 0 { &mut a } else { &mut b };
        let n = r.snapshot().bytes() - 1;
        let now = Instant::now();
        r.apply(
            r.snapshot()
                .propose(Actor::Human, vec![(n..n, "x".into())])?,
        )?;
        if i >= 3072 {
            tail.push(now.elapsed());
        }
    }
    let edits = start.elapsed();
    tail.sort();
    let left = a.history();
    let right = b.history();
    let now = Instant::now();
    a.merge(&right)?;
    let merge = now.elapsed();
    b.merge(&left)?;
    assert_eq!(a.snapshot().line(0), b.snapshot().line(0));
    assert_eq!(a.snapshot().bytes(), 4098);
    let now = Instant::now();
    assert!(a.undo()?);
    let undo = now.elapsed();
    assert_eq!(a.snapshot().bytes(), 4097);
    println!(
        "4096 edits {edits:?}, tail p95 {:?}, p99 {:?}, merge 2048 {merge:?}, undo {undo:?}, {}",
        tail[972],
        tail[1013],
        rss()
    );
    Ok(())
}
