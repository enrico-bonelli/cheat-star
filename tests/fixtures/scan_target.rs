//! Cooperative scanner fixture. Only named fields in this process can change.
//! No target PID, file path, address or executable command is accepted.
#![forbid(unsafe_code)]
use serde_json::json;
use std::{
    hint::black_box,
    io::{self, BufRead, Write},
    sync::atomic::{AtomicI32, AtomicUsize, Ordering::SeqCst},
};

static SCORE: AtomicI32 = AtomicI32::new(713_942_875);
static RESERVE: AtomicI32 = AtomicI32::new(612_345_678);
#[repr(align(4096))]
struct Page([u8; 4096]);
static READ_ONLY: Page = Page([0x56; 4096]);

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
}

impl Samples {
    fn request(&mut self, line: &str) -> Option<String> {
        let words: Vec<_> = line.split_ascii_whitespace().collect();
        let (op, field, arg) = match words.as_slice() {
            ["REPOINT"] => {
                let next = if self.middle.load(SeqCst) == addr(&SCORE) {
                    addr(&RESERVE)
                } else {
                    addr(&SCORE)
                };
                self.middle.store(next, SeqCst);
                return Some("OK".into());
            }
            ["TOUCH"] => {
                touch()?;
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
            _ => return None,
        }
        Some("OK".into())
    }
}

fn main() -> io::Result<()> {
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
    });
    s.root = addr(&s.middle);
    let fields: std::collections::BTreeMap<_, _> = [
        ("score", addr(&SCORE)),
        ("i32", addr(&SCORE)),
        ("reserve", addr(&RESERVE)),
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
