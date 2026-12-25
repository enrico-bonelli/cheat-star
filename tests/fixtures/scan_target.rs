//! Cooperative scanner fixture. Only named fields in this process can change.
//! No target PID, file path, address or executable command is accepted.
#![forbid(unsafe_code)]
use serde_json::json;
use std::{
    hint::black_box,
    io::{self, BufRead, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering::SeqCst},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

static SCORE: AtomicI32 = AtomicI32::new(713_942_875);
static RESERVE: AtomicI32 = AtomicI32::new(612_345_678);
static STATIC_CHAIN_ROOT: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
struct ChainInner {
    pad: [u64; 3],
    value: AtomicI32,
}

#[repr(C)]
struct ChainOuter {
    pad: [u64; 4],
    mid: *mut ChainInner,
}
#[repr(align(4096))]
struct Page([u8; 4096]);
static READ_ONLY: Page = Page([0x56; 4096]);
static MODULE_MARKER: [u8; 16] = [
    0xDE, 0xAD, 0x42, 0x19, 0x7E, 0xC3, 0x55, 0xA8, 0x11, 0x9F, 0x6B, 0x04, 0xE2, 0x3C, 0x8D, 0x77,
];

// Start the four-byte value exactly one byte after a four-byte boundary.
#[repr(align(4))]
struct Odd([u8; 5]);

fn addr<T: ?Sized>(value: &T) -> usize {
    std::ptr::from_ref(value).cast::<()>() as usize
}

#[inline(never)]
fn touch() -> Option<()> {
    let next = SCORE.load(SeqCst).checked_add(1)?;
    SCORE.store(next, SeqCst);
    Some(())
}

#[inline(never)]
fn spawned_writer_step() {
    let prev = SCORE.load(SeqCst);
    SCORE.store(prev.wrapping_add(2), SeqCst);
}

#[inline(never)]
fn target_code_helper(value: i32) -> i32 {
    black_box(value.wrapping_mul(3).wrapping_add(7))
}

#[inline(never)]
fn target_code(value: i32) -> i32 {
    black_box(target_code_helper(black_box(value)).wrapping_add(1))
}

#[inline(never)]
fn compute_bonus(x: i32) -> i32 {
    let a = black_box(x);
    let b = black_box(1i32);
    let c = black_box(0i32);
    black_box(a.wrapping_add(b).wrapping_add(c))
}

// A single allocation keeps the samples stable even in optimized builds.
struct Samples {
    i8: i8,
    u8: u8,
    i16: i16,
    u16: u16,
    u32: u32,
    i64: i64,
    u64: u64,
    f32: f32,
    f64: f64,
    zero32: f32,
    zero64: f64,
    utf8: Vec<u8>,
    utf16: Vec<u16>,
    pattern: [u8; 8],
    odd: Odd,
    middle: AtomicUsize,
    root: usize,
    chain_inner: Box<ChainInner>,
    chain_outer: Box<ChainOuter>,
    bigbuf: Option<Vec<u8>>,
    decay: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

impl Drop for Samples {
    fn drop(&mut self) {
        self.stop_decay();
    }
}

impl Samples {
    fn stop_decay(&mut self) {
        if let Some((stop, handle)) = self.decay.take() {
            stop.store(true, SeqCst);
            let _ = handle.join();
        }
    }

    fn request(&mut self, line: &str) -> Option<String> {
        let words: Vec<_> = line.split_ascii_whitespace().collect();
        let (op, field, arg) = match words.as_slice() {
            ["DECAY"] => {
                if self.decay.is_none() {
                    let stop = Arc::new(AtomicBool::new(false));
                    let flag = stop.clone();
                    let handle = thread::spawn(move || {
                        while !flag.load(SeqCst) {
                            SCORE.fetch_sub(1, SeqCst);
                            RESERVE.fetch_sub(1, SeqCst);
                            thread::sleep(Duration::from_millis(5));
                        }
                    });
                    self.decay = Some((stop, handle));
                }
                return Some("OK".into());
            }
            ["STOP_DECAY"] => {
                self.stop_decay();
                return Some("OK".into());
            }
            ["REPOINT"] => {
                let next = if self.middle.load(SeqCst) == addr(&SCORE) {
                    addr(&RESERVE)
                } else {
                    addr(&SCORE)
                };
                self.middle.store(next, SeqCst);
                return Some("OK".into());
            }
            ["REBUILD_CHAIN"] => {
                let current = self.chain_inner.value.load(SeqCst);
                let new_inner = Box::new(ChainInner {
                    pad: [0xA1A2_A3A4_A5A6_A7A8; 3],
                    value: AtomicI32::new(current),
                });
                let new_outer = Box::new(ChainOuter {
                    pad: [0xB1B2_B3B4_B5B6_B7B8; 4],
                    mid: std::ptr::from_ref(&*new_inner).cast_mut(),
                });
                STATIC_CHAIN_ROOT.store(addr(&*new_outer), SeqCst);
                let target = addr(&new_inner.value);
                self.chain_outer = new_outer;
                self.chain_inner = new_inner;
                black_box(&STATIC_CHAIN_ROOT);
                return Some(format!("chain_target {target:#x}"));
            }
            ["TOUCH"] => {
                touch()?;
                return Some("OK".into());
            }
            ["SPAWN_WRITER"] => {
                let handle = thread::spawn(|| {
                    for _ in 0..3 {
                        spawned_writer_step();
                        thread::sleep(Duration::from_millis(2));
                    }
                });
                handle.join().ok()?;
                return Some("OK".into());
            }
            ["CALL_BONUS", n] => {
                let value: i32 = n.parse().ok()?;
                return Some(compute_bonus(value).to_string());
            }
            ["BIGBUF"] => {
                const BOUNDARY: usize = 4 * 1024 * 1024;
                const BIG_LEN: usize = 6 * 1024 * 1024;
                const SECOND_LEN: usize = 512 * 1024;
                const BOUNDARY_PAT: [u8; 8] = [0x5E, 0xA1, 0x9C, 0x37, 0xD4, 0x82, 0x0F, 0xB6];
                const SECOND_PAT: [u8; 8] = [0x6F, 0xB2, 0x4E, 0x91, 0xC8, 0x05, 0x7A, 0x3D];
                const TRACKED: u32 = 0x1357_2468;

                let mut buf = vec![0u8; BIG_LEN];
                buf[BOUNDARY - 3..BOUNDARY + 5].copy_from_slice(&BOUNDARY_PAT);
                buf[0x1000..0x1004].copy_from_slice(&TRACKED.to_le_bytes());
                buf[BOUNDARY + 0x1000..BOUNDARY + 0x1004].copy_from_slice(&TRACKED.to_le_bytes());

                // Read-only static data cannot share the heap buffer's writable
                // mapping, even when the allocator merges neighboring blocks.
                static SECOND: [u8; SECOND_LEN] = {
                    let mut data = [0; SECOND_LEN];
                    let mut i = 0;
                    while i < SECOND_PAT.len() {
                        data[0x2000 + i] = SECOND_PAT[i];
                        i += 1;
                    }
                    data
                };
                let second = black_box(&SECOND);

                let base = addr(&buf[0]);
                let boundary_hit = addr(&buf[BOUNDARY - 3]);
                let val_a = addr(&buf[0x1000]);
                let val_b = addr(&buf[BOUNDARY + 0x1000]);
                let second_base = addr(&second[0]);
                let second_hit = addr(&second[0x2000]);

                self.bigbuf = Some(buf);
                return Some(
                    json!({
                        "base": format!("{base:#x}"),
                        "len": BIG_LEN,
                        "boundary_hit": format!("{boundary_hit:#x}"),
                        "val_a": format!("{val_a:#x}"),
                        "val_b": format!("{val_b:#x}"),
                        "second_base": format!("{second_base:#x}"),
                        "second_len": SECOND_LEN,
                        "second_hit": format!("{second_hit:#x}"),
                    })
                    .to_string(),
                );
            }
            ["BUMP_BIGBUF"] => {
                let buf = self.bigbuf.as_mut()?;
                let old = u32::from_le_bytes(buf[0x1000..0x1004].try_into().ok()?);
                buf[0x1000..0x1004].copy_from_slice(&old.checked_add(1)?.to_le_bytes());
                return Some("OK".into());
            }
            ["READ", name] => ("READ", *name, ""),
            [op @ ("INC" | "DEC")] => (*op, "score", "1"),
            [op @ ("INC" | "DEC"), name] => (*op, *name, "1"),
            [op @ ("INC" | "DEC" | "SET"), name, value] => (*op, *name, *value),
            _ => return None,
        };
        macro_rules! integer {
            ($old:expr) => {{
                let old = $old;
                if op == "READ" {
                    return Some(old.to_string());
                }
                let value = arg.parse().ok()?;
                match op {
                    "INC" => old.checked_add(value)?,
                    "DEC" => old.checked_sub(value)?,
                    _ => value,
                }
            }};
        }
        macro_rules! float {
            ($old:expr,$ty:ty) => {{
                let old = $old;
                if op == "READ" {
                    return Some(old.to_string());
                }
                let value: $ty = arg.parse().ok()?;
                let result = match op {
                    "INC" => old + value,
                    "DEC" => old - value,
                    _ => value,
                };
                if !result.is_finite() {
                    return None;
                }
                result
            }};
        }
        match field {
            "score" | "i32" => SCORE.store(integer!(SCORE.load(SeqCst)), SeqCst),
            "reserve" => RESERVE.store(integer!(RESERVE.load(SeqCst)), SeqCst),
            "chain" if op == "READ" => {
                return Some(self.chain_inner.value.load(SeqCst).to_string());
            }
            "i8" => self.i8 = integer!(self.i8),
            "u8" => self.u8 = integer!(self.u8),
            "i16" => self.i16 = integer!(self.i16),
            "u16" => self.u16 = integer!(self.u16),
            "u32" => self.u32 = integer!(self.u32),
            "i64" => self.i64 = integer!(self.i64),
            "u64" => self.u64 = integer!(self.u64),
            "f32" => self.f32 = float!(self.f32, f32),
            "f64" => self.f64 = float!(self.f64, f64),
            "zero32" => self.zero32 = float!(self.zero32, f32),
            "zero64" => self.zero64 = float!(self.zero64, f64),
            "odd" => {
                let old = i32::from_le_bytes(self.odd.0[1..].try_into().ok()?);
                self.odd.0[1..].copy_from_slice(&integer!(old).to_le_bytes());
            }
            "utf8" if op == "READ" => {
                let end = self
                    .utf8
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(self.utf8.len());
                return Some(String::from_utf8_lossy(&self.utf8[..end]).into_owned());
            }
            "utf16" if op == "READ" => {
                let end = self
                    .utf16
                    .iter()
                    .position(|&u| u == 0)
                    .unwrap_or(self.utf16.len());
                return Some(String::from_utf16_lossy(&self.utf16[..end]));
            }
            _ => return None,
        }
        Some("OK".into())
    }
}

fn main() -> io::Result<()> {
    // Spawn a grandchild instance of this fixture that inherits our pipes and
    // exit immediately, exercising Linux PR_SET_CHILD_SUBREAPER adoption.
    if std::env::args().nth(1).as_deref() == Some("--spawn-grandchild") {
        let exe = std::env::current_exe()?;
        let _grandchild = std::process::Command::new(exe)
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::inherit())
            .spawn()?;
        return Ok(());
    }
    // Opt-in oversized sparse mapping. Touch a single byte, leaving the
    // remaining anonymous pages uncommitted for the pagemap integration test.
    let mut sparse = Vec::<u8>::new();
    let gib = match std::env::args().nth(1).as_deref() {
        Some("--sparse") => 5u64,
        Some("--sparse-small") => 2,
        _ => 0,
    };
    if gib > 0 {
        sparse
            .try_reserve_exact(usize::try_from(gib * 1024 * 1024 * 1024).unwrap())
            .map_err(io::Error::other)?;
        sparse.push(7);
    }
    let chain_inner = Box::new(ChainInner {
        pad: [0x1122_3344_5566_7788; 3],
        value: AtomicI32::new(555),
    });
    let chain_outer = Box::new(ChainOuter {
        pad: [0x8877_6655_4433_2211; 4],
        mid: std::ptr::from_ref(&*chain_inner).cast_mut(),
    });
    STATIC_CHAIN_ROOT.store(addr(&*chain_outer), SeqCst);
    let mut s = Box::new(Samples {
        i8: -101,
        u8: 229,
        i16: -23456,
        u16: 54321,
        u32: 3_100_000_007,
        i64: -8_000_000_000_000_003,
        u64: 18_000_000_000_000_000_003,
        f32: 12.3,
        f64: -12.3,
        zero32: -0.0,
        zero64: -0.0,
        utf8: "Caffè-星\0".as_bytes().to_vec(),
        utf16: "Neve-☃\0".encode_utf16().collect(),
        pattern: [0xA3, 0x71, 0x00, 0xC4, 0xF9, 0x1B, 0x38, 0xDA],
        odd: Odd([0xAC, 0x78, 0x56, 0x34, 0x12]),
        middle: AtomicUsize::new(addr(&SCORE)),
        root: 0,
        chain_inner,
        chain_outer,
        bigbuf: None,
        decay: None,
    });
    s.root = addr(&s.middle);
    black_box(&MODULE_MARKER);
    black_box(&STATIC_CHAIN_ROOT);
    black_box(target_code(black_box(21)));
    black_box(compute_bonus(black_box(0)));
    let fields: std::collections::BTreeMap<_, _> = [
        ("score", addr(&SCORE)),
        ("i32", addr(&SCORE)),
        ("reserve", addr(&RESERVE)),
        ("chain_target", addr(&s.chain_inner.value)),
        ("chain_root", addr(&STATIC_CHAIN_ROOT)),
        ("code", target_code as fn(i32) -> i32 as usize),
        ("bonus_fn", compute_bonus as fn(i32) -> i32 as usize),
        ("i8", addr(&s.i8)),
        ("u8", addr(&s.u8)),
        ("i16", addr(&s.i16)),
        ("u16", addr(&s.u16)),
        ("u32", addr(&s.u32)),
        ("i64", addr(&s.i64)),
        ("u64", addr(&s.u64)),
        ("f32", addr(&s.f32)),
        ("f64", addr(&s.f64)),
        ("zero32", addr(&s.zero32)),
        ("zero64", addr(&s.zero64)),
        ("root", addr(&s.root)),
        ("middle", s.root),
        ("odd", addr(&s.odd.0[1])),
        ("utf8", addr(&s.utf8[0])),
        ("utf16", addr(&s.utf16[0])),
        ("pattern", addr(&s.pattern)),
        ("readonly", addr(&READ_ONLY.0)),
        ("marker", addr(&MODULE_MARKER)),
    ]
    .into_iter()
    .map(|(key, address)| (key, format!("{address:#x}")))
    .collect();
    let mut out = io::stdout().lock();
    black_box(&*s);
    writeln!(
        out,
        "{}",
        json!({"pid":std::process::id(),"pointer_size":size_of::<usize>(),"fields":fields})
    )?;
    out.flush()?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim() == "QUIT" {
            s.stop_decay();
            writeln!(out, "OK")?;
            out.flush()?;
            break;
        }
        let reply = s.request(&line).unwrap_or_else(|| "ERR".into());
        black_box(&*s);
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    drop(black_box(sparse));
    Ok(())
}
