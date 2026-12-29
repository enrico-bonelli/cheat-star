//! Live multi-thread Linux `x86_64` integration tests for `cheat-star-ptrace`.
//!
//! Uses a self-reexec child helper (`CHEAT_STAR_PTRACE_HELPER=1`) so every test
//! exercises real `ptrace` syscalls against a live multi-threaded child process
//! (compatible with Yama `ptrace_scope = 1`).

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::FileExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cheat_star_ptrace::{
    AddressWatcher, CodePatch, GpReg, HwWatcher, MemProt, MemoryOperand, PtraceError, SegmentReg,
    WatchConfig, WatchKind, WatchSize, guarded_code_patch, is_wine_process, remote_mmap,
    remote_mprotect, remote_munmap,
};

const HELPER_ENV: &str = "CHEAT_STAR_PTRACE_HELPER";

/// Dedicated writer called ONLY by the child's main thread so it has a distinct RIP.
#[inline(never)]
fn child_write_from_main(ptr: *mut u32, count: u32) {
    for i in 1..=count {
        // SAFETY: `ptr` points to a heap-allocated, aligned `u32` owned by the
        // helper for the duration of the command.
        unsafe { std::ptr::write_volatile(ptr, i) };
        std::hint::black_box(i);
    }
}

/// Dedicated writer called ONLY by a newly spawned child thread so it has a distinct RIP.
#[inline(never)]
fn child_write_from_spawned(ptr: *mut u32, count: u32) {
    for i in 100..(100 + count) {
        // SAFETY: `ptr` points to a heap-allocated, aligned `u32` that outlives
        // the joined worker thread.
        unsafe { std::ptr::write_volatile(ptr, i) };
        std::hint::black_box(i);
    }
}

/// Dedicated reader called ONLY by the child's main thread.
#[inline(never)]
fn child_read_from_main(ptr: *const u32, count: u32) -> u32 {
    let mut sum = 0u32;
    for _ in 0..count {
        // SAFETY: `ptr` points to a valid, initialized `u32`.
        sum = sum.wrapping_add(unsafe { std::ptr::read_volatile(ptr) });
    }
    std::hint::black_box(sum)
}

/// Dedicated reader called ONLY by a newly spawned child thread.
#[inline(never)]
fn child_read_from_spawned(ptr: *const u32, count: u32) -> u32 {
    let mut sum = 0u32;
    for _ in 0..count {
        // SAFETY: `ptr` points to a valid, initialized `u32` outliving this thread.
        sum = sum.wrapping_add(unsafe { std::ptr::read_volatile(ptr) });
    }
    std::hint::black_box(sum)
}

/// Allocates a 4096-byte RWX anonymous mapping in the helper child.
fn alloc_rwx_page() -> *mut u8 {
    // SAFETY: Anonymous private `mmap` with `fd = -1` and `offset = 0` has no
    // pointer preconditions and returns either a valid 4096-byte page or `MAP_FAILED`.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(ptr, libc::MAP_FAILED, "helper mmap failed");
    ptr.cast::<u8>()
}

/// Allocates an 8192-byte RWX region and unmaps the second page so `[base, base+4096)`
/// is immediately followed by an unmapped page.
fn alloc_rwx_page_before_unmapped() -> *mut u8 {
    // SAFETY: Anonymous private `mmap` of 2 pages has no pointer preconditions.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            8192,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(ptr, libc::MAP_FAILED, "helper 2-page mmap failed");
    let base = ptr.cast::<u8>();
    // SAFETY: `base.add(4096)` is the page-aligned second page of our 8192-byte mapping.
    let rc = unsafe { libc::munmap(base.add(4096).cast(), 4096) };
    assert_eq!(rc, 0, "helper munmap of guard page failed");
    base
}

#[test]
fn helper_child() {
    if std::env::var_os(HELPER_ENV).is_none() {
        return;
    }

    // Keep an idle background thread alive so all tests exercise multi-thread StopAll.
    let bg_stop = Arc::new(AtomicBool::new(false));
    let bg_flag = Arc::clone(&bg_stop);
    let bg_thread = thread::spawn(move || {
        while !bg_flag.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(2));
        }
    });

    // Watched 4-byte aligned values (var A and var B).
    let watched = Box::into_raw(Box::new(0x1234_5678u32));
    let watched_b = Box::into_raw(Box::new(0x8765_4321u32));

    // RWX spin page:
    //   0: f3 90        pause
    //   2: 8a 07        mov al, byte ptr [rdi]
    //   4: 84 c0        test al, al
    //   6: 75 f8        jne 0  (next rip = 8, 8 - 8 = 0)
    //   8: c3           ret
    let spin_page = alloc_rwx_page();
    let spin_code: [u8; 9] = [0xf3, 0x90, 0x8a, 0x07, 0x84, 0xc0, 0x75, 0xf8, 0xc3];
    // SAFETY: `spin_page` is a valid 4096-byte writable mapping and `spin_code.len() == 9`.
    unsafe {
        std::ptr::copy_nonoverlapping(spin_code.as_ptr(), spin_page, spin_code.len());
    }

    // RWX exec stub page:
    //   0: 89 f8        mov eax, edi
    //   2: 83 c0 01     add eax, 1
    //   5: c3           ret
    let exec_page = alloc_rwx_page();
    let exec_code: [u8; 6] = [0x89, 0xf8, 0x83, 0xc0, 0x01, 0xc3];
    // SAFETY: `exec_page` is a valid 4096-byte writable mapping and `exec_code.len() == 6`.
    unsafe {
        std::ptr::copy_nonoverlapping(exec_code.as_ptr(), exec_page, exec_code.len());
    }

    // RWX store stub page (`extern "C" fn(*mut u8, u32)`):
    //   0: 89 77 10     mov dword ptr [rdi + 0x10], esi
    //   3: c3           ret
    let store_page = alloc_rwx_page();
    let store_code: [u8; 4] = [0x89, 0x77, 0x10, 0xc3];
    // SAFETY: `store_page` is a valid 4096-byte writable mapping and `store_code.len() == 4`.
    unsafe {
        std::ptr::copy_nonoverlapping(store_code.as_ptr(), store_page, store_code.len());
    }
    let entity_a = Box::into_raw(Box::new([0u8; 64]));
    let entity_b = Box::into_raw(Box::new([0u8; 64]));
    let entity_c = Box::into_raw(Box::new([0u8; 64]));

    // Dedicated scratch page for `guarded_code_patch` tests.
    let patch_page = alloc_rwx_page();
    // SAFETY: `patch_page` is a valid 4096-byte writable mapping.
    unsafe {
        for i in 0..64usize {
            *patch_page.add(i) = (i as u8).wrapping_add(0x10);
        }
    }

    // Page-end spin stub placed right before an unmapped page (`page_end`):
    //   page_end - 9: c3        ret
    //   page_end - 8: 8a 07     mov al, byte ptr [rdi]
    //   page_end - 6: 84 c0     test al, al
    //   page_end - 4: 74 f9     je page_end - 9   (next rip = page_end - 2, -7 = 0xf9)
    //   page_end - 2: eb f8     jmp page_end - 8  (next rip = page_end, -8 = 0xf8)
    let page_end_base = alloc_rwx_page_before_unmapped();
    let page_end_stub: [u8; 9] = [0xc3, 0x8a, 0x07, 0x84, 0xc0, 0x74, 0xf9, 0xeb, 0xf8];
    // SAFETY: `page_end_base` is a valid 4096-byte writable mapping, so offset
    // `4096 - 9..4096` lies strictly within it.
    unsafe {
        std::ptr::copy_nonoverlapping(
            page_end_stub.as_ptr(),
            page_end_base.add(4096 - page_end_stub.len()),
            page_end_stub.len(),
        );
    }
    let leader_spin_flag = Box::into_raw(Box::new(0u8));

    let anchor_addr = helper_child as *const () as usize as u64;

    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "READY pid={} anchor={:#x} watched={:#x} watched_b={:#x} spin={:#x} exec={:#x} patch={:#x} leader_flag={:#x} store={:#x} ea={:#x} eb={:#x} ec={:#x}",
        std::process::id(),
        anchor_addr,
        watched as usize as u64,
        watched_b as usize as u64,
        spin_page as usize as u64,
        exec_page as usize as u64,
        patch_page as usize as u64,
        leader_spin_flag as usize as u64,
        store_page as usize as u64,
        entity_a as usize as u64,
        entity_b as usize as u64,
        entity_c as usize as u64,
    )
    .unwrap();
    out.flush().unwrap();

    let spin_flag = Box::new(AtomicBool::new(false));
    let mut spin_handle: Option<thread::JoinHandle<()>> = None;
    let tight_write_stop = Arc::new(AtomicBool::new(false));
    let mut tight_write_handle: Option<thread::JoinHandle<()>> = None;
    let spawner_stop = Arc::new(AtomicBool::new(false));
    let mut spawner_handle: Option<thread::JoinHandle<()>> = None;

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        match parts[0] {
            "ping" => {
                writeln!(out, "pong").unwrap();
            }
            "store_entities" => {
                let code_addr = store_page as usize;
                // SAFETY: `code_addr` points to our valid x86-64 stub
                // `mov dword ptr [rdi+0x10], esi; ret` in `store_page`.
                let f: extern "C" fn(*mut u8, u32) = unsafe { std::mem::transmute(code_addr) };
                for i in 1..=3u32 {
                    f(entity_a.cast::<u8>(), 100 + i);
                }
                for i in 1..=2u32 {
                    f(entity_b.cast::<u8>(), 200 + i);
                }
                let ec_addr = entity_c as usize;
                let h = thread::spawn(move || {
                    // SAFETY: Same valid x86-64 stub in `store_page` and `ec_addr`
                    // outlives this joined thread.
                    let tf: extern "C" fn(*mut u8, u32) = unsafe { std::mem::transmute(code_addr) };
                    for i in 1..=4u32 {
                        tf(ec_addr as *mut u8, 300 + i);
                    }
                });
                h.join().unwrap();
                writeln!(out, "stored_entities").unwrap();
            }
            "spin_start" => {
                spin_flag.store(true, Ordering::Release);
                let flag_addr = &*spin_flag as *const AtomicBool as usize;
                let code_addr = spin_page as usize;
                let entered = Arc::new(AtomicBool::new(false));
                let entered_bg = Arc::clone(&entered);
                spin_handle = Some(thread::spawn(move || {
                    // SAFETY: `code_addr` points to our valid x86-64 spin stub
                    // `extern "C" fn(*const AtomicBool)` in `spin_page`.
                    let f: extern "C" fn(*const AtomicBool) =
                        unsafe { std::mem::transmute(code_addr) };
                    entered_bg.store(true, Ordering::Release);
                    f(flag_addr as *const AtomicBool);
                }));
                while !entered.load(Ordering::Acquire) {
                    thread::yield_now();
                }
                // Give the spinner a moment to enter `spin_page`.
                thread::sleep(Duration::from_millis(10));
                writeln!(out, "spinning").unwrap();
            }
            "spin_stop" => {
                spin_flag.store(false, Ordering::Release);
                if let Some(h) = spin_handle.take() {
                    h.join().unwrap();
                }
                writeln!(out, "stopped").unwrap();
            }
            "write_main" => {
                let count: u32 = parts[1].parse().unwrap();
                child_write_from_main(watched, count);
                // Also perform a few reads (which must not trigger Write-only watchpoints).
                let _ = child_read_from_main(watched, 3);
                writeln!(out, "wrote_main {count}").unwrap();
            }
            "write_spawned" => {
                let count: u32 = parts[1].parse().unwrap();
                let addr = watched as usize;
                let h = thread::spawn(move || {
                    child_write_from_spawned(addr as *mut u32, count);
                });
                h.join().unwrap();
                writeln!(out, "wrote_spawned {count}").unwrap();
            }
            "write_b_main" => {
                let count: u32 = parts[1].parse().unwrap();
                child_write_from_main(watched_b, count);
                writeln!(out, "wrote_b_main {count}").unwrap();
            }
            "write_b_spawned" => {
                let count: u32 = parts[1].parse().unwrap();
                let addr = watched_b as usize;
                let h = thread::spawn(move || {
                    child_write_from_spawned(addr as *mut u32, count);
                });
                h.join().unwrap();
                writeln!(out, "wrote_b_spawned {count}").unwrap();
            }
            "read_main" => {
                let count: u32 = parts[1].parse().unwrap();
                let sum = child_read_from_main(watched, count);
                writeln!(out, "read_main {sum}").unwrap();
            }
            "read_spawned" => {
                let count: u32 = parts[1].parse().unwrap();
                let addr = watched as usize;
                let h = thread::spawn(move || child_read_from_spawned(addr as *const u32, count));
                let sum = h.join().unwrap();
                writeln!(out, "read_spawned {sum}").unwrap();
            }
            "exec" => {
                let count: u32 = parts[1].parse().unwrap();
                let code_addr = exec_page as usize;
                // SAFETY: `exec_page` contains our valid 6-byte `extern "C" fn(u32) -> u32`
                // returning `x + 1`.
                let f: extern "C" fn(u32) -> u32 = unsafe { std::mem::transmute(code_addr) };
                let mut total = 0u32;
                for i in 0..count {
                    total = total.wrapping_add(f(i));
                }
                writeln!(out, "exec_sum {total}").unwrap();
            }
            "spin_leader_page_end" => {
                // SAFETY: `leader_spin_flag` is a valid heap-allocated `u8`.
                unsafe { std::ptr::write_volatile(leader_spin_flag, 1u8) };
                writeln!(out, "leader_spinning").unwrap();
                out.flush().unwrap();
                // Entry point is `page_end - 8` (`mov al, [rdi]`).
                let entry_addr = page_end_base as usize + 4096 - 8;
                // SAFETY: `entry_addr` points to our valid x86-64 page-end loop stub
                // `extern "C" fn(*const u8)` which exits via `ret` once `*rdi == 0`.
                let f: extern "C" fn(*const u8) = unsafe { std::mem::transmute(entry_addr) };
                f(leader_spin_flag as *const u8);
                writeln!(out, "leader_done").unwrap();
            }
            "tight_writer_start" => {
                tight_write_stop.store(false, Ordering::Release);
                let stop = Arc::clone(&tight_write_stop);
                let addr = watched as usize;
                tight_write_handle = Some(thread::spawn(move || {
                    let mut n = 0u32;
                    while !stop.load(Ordering::Relaxed) {
                        n = n.wrapping_add(1);
                        // SAFETY: `addr` is the valid heap-allocated `watched` `u32`.
                        unsafe { std::ptr::write_volatile(addr as *mut u32, n) };
                    }
                }));
                writeln!(out, "tight_writer_started").unwrap();
            }
            "tight_writer_stop" => {
                tight_write_stop.store(true, Ordering::Release);
                if let Some(h) = tight_write_handle.take() {
                    h.join().unwrap();
                }
                writeln!(out, "tight_writer_stopped").unwrap();
            }
            "spawner_start" => {
                spawner_stop.store(false, Ordering::Release);
                let stop = Arc::clone(&spawner_stop);
                let addr = watched as usize;
                spawner_handle = Some(thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let h = thread::spawn(move || {
                            child_write_from_spawned(addr as *mut u32, 2);
                        });
                        let _ = h.join();
                    }
                }));
                writeln!(out, "spawner_started").unwrap();
            }
            "spawner_stop" => {
                spawner_stop.store(true, Ordering::Release);
                if let Some(h) = spawner_handle.take() {
                    h.join().unwrap();
                }
                writeln!(out, "spawner_stopped").unwrap();
            }
            "exec_self" => {
                writeln!(out, "execing").unwrap();
                out.flush().unwrap();
                let exe = std::env::current_exe().expect("current_exe");
                let err = Command::new(exe)
                    .env_remove(HELPER_ENV)
                    .args(["--exact", "helper_child", "--nocapture"])
                    .exec();
                panic!("exec_self failed: {err}");
            }
            "quit" => {
                break;
            }
            other => {
                panic!("unknown helper command: {other}");
            }
        }
        out.flush().unwrap();
    }

    tight_write_stop.store(true, Ordering::Release);
    if let Some(h) = tight_write_handle.take() {
        let _ = h.join();
    }
    spawner_stop.store(true, Ordering::Release);
    if let Some(h) = spawner_handle.take() {
        let _ = h.join();
    }
    spin_flag.store(false, Ordering::Release);
    if let Some(h) = spin_handle.take() {
        let _ = h.join();
    }
    bg_stop.store(true, Ordering::Release);
    let _ = bg_thread.join();

    // SAFETY: `watched`, `watched_b`, `leader_spin_flag`, and `entity_*` were
    // created by `Box::into_raw` above and all threads are joined.
    unsafe {
        drop(Box::from_raw(watched));
        drop(Box::from_raw(watched_b));
        drop(Box::from_raw(leader_spin_flag));
        drop(Box::from_raw(entity_a));
        drop(Box::from_raw(entity_b));
        drop(Box::from_raw(entity_c));
    }
    // Exit immediately so the test harness does not print extra noise after helper_child.
    std::process::exit(0);
}

struct TargetChild {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    pid: u32,
    anchor: u64,
    watched: u64,
    watched_b: u64,
    spin_page: u64,
    exec_page: u64,
    patch_page: u64,
    leader_flag: u64,
    store_page: u64,
    entity_a: u64,
    entity_b: u64,
    entity_c: u64,
}

impl TargetChild {
    fn spawn() -> Self {
        let exe = std::env::current_exe().expect("current_exe");
        let mut child = Command::new(exe)
            .env(HELPER_ENV, "1")
            .args(["--exact", "helper_child", "--nocapture"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn helper child");

        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());

        let mut ready_line = String::new();
        loop {
            ready_line.clear();
            let n = stdout.read_line(&mut ready_line).expect("read ready");
            assert!(n > 0, "helper exited before READY");
            if ready_line.starts_with("READY ") {
                break;
            }
        }

        let mut pid = 0u32;
        let mut anchor = 0u64;
        let mut watched = 0u64;
        let mut watched_b = 0u64;
        let mut spin_page = 0u64;
        let mut exec_page = 0u64;
        let mut patch_page = 0u64;
        let mut leader_flag = 0u64;
        let mut store_page = 0u64;
        let mut entity_a = 0u64;
        let mut entity_b = 0u64;
        let mut entity_c = 0u64;

        for token in ready_line.split_whitespace().skip(1) {
            if let Some((k, v)) = token.split_once('=') {
                match k {
                    "pid" => pid = v.parse().unwrap(),
                    "anchor" => {
                        anchor = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "watched" => {
                        watched = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "watched_b" => {
                        watched_b = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "spin" => {
                        spin_page = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "exec" => {
                        exec_page = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "patch" => {
                        patch_page = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "leader_flag" => {
                        leader_flag = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "store" => {
                        store_page = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
                    }
                    "ea" => entity_a = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap(),
                    "eb" => entity_b = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap(),
                    "ec" => entity_c = u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap(),
                    _ => {}
                }
            }
        }
        assert_eq!(pid, child.id());

        Self {
            child,
            stdin,
            stdout,
            pid,
            anchor,
            watched,
            watched_b,
            spin_page,
            exec_page,
            patch_page,
            leader_flag,
            store_page,
            entity_a,
            entity_b,
            entity_c,
        }
    }

    fn cmd(&mut self, command: &str) -> String {
        writeln!(self.stdin, "{command}").expect("write cmd");
        self.stdin.flush().expect("flush cmd");
        self.read_line()
    }

    fn read_line(&mut self) -> String {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read reply");
        assert!(n > 0, "child closed stdout unexpectedly");
        line.trim().to_owned()
    }
}

impl Drop for TargetChild {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find_map_perms(pid: u32, addr: u64) -> Option<String> {
    let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).ok()?;
    for line in maps.lines() {
        let mut parts = line.split_whitespace();
        let range = parts.next()?;
        let perms = parts.next()?;
        let (start_hex, end_hex) = range.split_once('-')?;
        let start = u64::from_str_radix(start_hex, 16).ok()?;
        let end = u64::from_str_radix(end_hex, 16).ok()?;
        if addr >= start && addr < end {
            return Some(perms.to_owned());
        }
    }
    None
}

fn read_child_bytes(pid: u32, addr: u64, len: usize) -> Vec<u8> {
    let mem = File::open(format!("/proc/{pid}/mem")).expect("open /proc/pid/mem");
    let mut buf = vec![0u8; len];
    mem.read_exact_at(&mut buf, addr)
        .expect("read /proc/pid/mem");
    buf
}

#[test]
fn live_remote_mmap_near_mprotect_and_munmap() {
    let mut child = TargetChild::spawn();
    assert!(!is_wine_process(child.pid).expect("is_wine_process"));

    // Allocate 4096 bytes near `child.anchor` within ±2 GiB.
    let addr = remote_mmap(child.pid, 4096, Some(child.anchor), MemProt::RW)
        .expect("remote_mmap near anchor");
    assert_ne!(addr, 0);
    assert_eq!(addr % 4096, 0);
    let max_dist = (i32::MAX as u64) - 4096;
    assert!(
        addr.abs_diff(child.anchor) <= max_dist,
        "allocation {addr:#x} too far from anchor {:#x}",
        child.anchor
    );
    assert_eq!(find_map_perms(child.pid, addr).as_deref(), Some("rw-p"));

    // Write and verify bytes into the remotely mapped page using guarded_code_patch.
    let payload = b"cheat-star-ptrace-ok!";
    guarded_code_patch(
        child.pid,
        &[CodePatch {
            address: addr + 3, // intentionally unaligned across an 8-byte boundary
            expected: Some(vec![0u8; payload.len()]),
            bytes: payload.to_vec(),
        }],
        &[],
    )
    .expect("patch remote mapping");
    assert_eq!(
        read_child_bytes(child.pid, addr + 3, payload.len()),
        payload
    );

    // Change protection to RX, then R, verifying `/proc/<pid>/maps`.
    remote_mprotect(child.pid, addr, 4096, MemProt::RX).expect("mprotect RX");
    assert_eq!(find_map_perms(child.pid, addr).as_deref(), Some("r-xp"));

    remote_mprotect(child.pid, addr, 4096, MemProt::R).expect("mprotect R");
    assert_eq!(find_map_perms(child.pid, addr).as_deref(), Some("r--p"));

    // Unmap and verify it disappeared from `/proc/<pid>/maps`.
    remote_munmap(child.pid, addr, 4096).expect("remote_munmap");
    assert_eq!(find_map_perms(child.pid, addr), None);

    // Target must still be completely healthy.
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_rip_guard_busy_and_stale_bytes() {
    let mut child = TargetChild::spawn();
    assert_eq!(child.cmd("spin_start"), "spinning");

    // 1. remote_munmap MUST reject with Busy while worker RIP is inside `spin_page`.
    let err = remote_munmap(child.pid, child.spin_page, 4096).unwrap_err();
    assert!(
        matches!(err, PtraceError::Busy(_)),
        "expected Busy on munmap under active RIP, got {err:?}"
    );
    assert!(
        find_map_perms(child.pid, child.spin_page).is_some(),
        "spin_page must remain mapped after Busy rejection"
    );

    // 2. guarded_code_patch MUST reject with Busy when patch overlaps active RIP.
    // Cover the entire 8-byte spin loop `[spin_page, spin_page + 8)` so RIP is
    // guaranteed to fall inside the patch span regardless of loop phase.
    let err = guarded_code_patch(
        child.pid,
        &[CodePatch {
            address: child.spin_page,
            expected: Some(vec![0xf3, 0x90, 0x8a, 0x07, 0x84, 0xc0, 0x75, 0xf8]),
            bytes: vec![0x90; 8],
        }],
        &[],
    )
    .unwrap_err();
    assert!(
        matches!(err, PtraceError::Busy(_)),
        "expected Busy on patch over active RIP, got {err:?}"
    );

    // 3. guarded_code_patch MUST reject with Busy when active RIP lies in `guarded_ranges`.
    let err = guarded_code_patch(
        child.pid,
        &[CodePatch {
            address: child.patch_page,
            expected: None,
            bytes: vec![0xaa, 0xbb],
        }],
        &[(child.spin_page, child.spin_page + 16)],
    )
    .unwrap_err();
    assert!(
        matches!(err, PtraceError::Busy(_)),
        "expected Busy on guarded_ranges hit, got {err:?}"
    );
    // Verify `patch_page` was untouched.
    assert_eq!(
        read_child_bytes(child.pid, child.patch_page, 2),
        vec![0x10, 0x11]
    );

    // 4. StaleBytes on expected mismatch, leaving memory untouched.
    let err = guarded_code_patch(
        child.pid,
        &[CodePatch {
            address: child.patch_page + 5,
            expected: Some(vec![0xff, 0xff, 0xff]),
            bytes: vec![0xde, 0xad, 0xbe],
        }],
        &[],
    )
    .unwrap_err();
    assert!(
        matches!(err, PtraceError::StaleBytes),
        "expected StaleBytes, got {err:?}"
    );
    assert_eq!(
        read_child_bytes(child.pid, child.patch_page + 5, 3),
        vec![0x15, 0x16, 0x17]
    );

    // 5. Valid multi-patch across adjacent bytes inside the same 8-byte word succeeds.
    guarded_code_patch(
        child.pid,
        &[
            CodePatch {
                address: child.patch_page + 1,
                expected: Some(vec![0x11, 0x12]),
                bytes: vec![0xaa, 0xbb],
            },
            CodePatch {
                address: child.patch_page + 3,
                expected: Some(vec![0x13, 0x14, 0x15, 0x16, 0x17, 0x18]),
                bytes: vec![0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6],
            },
        ],
        &[],
    )
    .expect("multi-patch should succeed");
    assert_eq!(
        read_child_bytes(child.pid, child.patch_page, 10),
        vec![0x10, 0xaa, 0xbb, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0x19]
    );

    // Stop spinner and verify child exits spinner and stays healthy.
    assert_eq!(child.cmd("spin_stop"), "stopped");
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_hwwatcher_write_and_readwrite_across_cloned_threads() {
    let mut child = TargetChild::spawn();

    // --- Phase A: Write watchpoint ---
    let mut watcher = HwWatcher::start(
        child.pid,
        WatchConfig {
            address: child.watched,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 32,
        },
    )
    .expect("start Write HwWatcher");

    assert_eq!(child.cmd("write_main 5"), "wrote_main 5");
    assert_eq!(child.cmd("write_spawned 7"), "wrote_spawned 7");

    let deadline = Instant::now() + Duration::from_secs(3);
    let snap = loop {
        let s = watcher.hits();
        if s.total_hits >= 12 || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(5));
    };

    assert!(snap.active, "watcher should remain active");
    assert!(snap.error.is_none(), "unexpected error: {:?}", snap.error);
    assert_eq!(
        snap.total_hits, 12,
        "expected 5 main + 7 cloned-thread write hits, got {snap:?}"
    );
    assert!(
        snap.hits.len() >= 2,
        "expected distinct RIPs for main and cloned thread writers, got {:?}",
        snap.hits
    );
    let counts: Vec<u64> = snap.hits.iter().map(|h| h.count).collect();
    assert!(
        counts.contains(&7) && counts.contains(&5),
        "expected hit counts 7 and 5 across the two writers, got {counts:?}"
    );
    for hit in &snap.hits {
        assert_eq!(
            hit.registers.cs, 0x33,
            "expected x86-64 Linux user CS 0x33, got {:#x}",
            hit.registers.cs
        );
    }

    watcher.stop().expect("clean Write watcher stop");
    assert!(!watcher.hits().active);

    // Child must continue executing writes on main and new threads without SIGTRAP crashes.
    assert_eq!(child.cmd("write_main 4"), "wrote_main 4");
    assert_eq!(child.cmd("write_spawned 4"), "wrote_spawned 4");
    assert_eq!(child.cmd("ping"), "pong");

    // --- Phase B: ReadWrite watchpoint ---
    let mut rw_watcher = HwWatcher::start(
        child.pid,
        WatchConfig {
            address: child.watched,
            kind: WatchKind::ReadWrite,
            size: WatchSize::Byte4,
            max_unique_rips: 32,
        },
    )
    .expect("start ReadWrite HwWatcher");

    let r1 = child.cmd("read_main 4");
    assert!(r1.starts_with("read_main "));
    let r2 = child.cmd("read_spawned 6");
    assert!(r2.starts_with("read_spawned "));

    let deadline = Instant::now() + Duration::from_secs(3);
    let rw_snap = loop {
        let s = rw_watcher.hits();
        if s.total_hits >= 10 || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(5));
    };

    assert!(rw_snap.active);
    assert!(rw_snap.error.is_none());
    assert_eq!(
        rw_snap.total_hits, 10,
        "expected 4 main + 6 cloned-thread read hits, got {rw_snap:?}"
    );
    assert!(
        rw_snap.hits.len() >= 2,
        "expected distinct RIPs for main and cloned readers, got {:?}",
        rw_snap.hits
    );

    rw_watcher.stop().expect("clean ReadWrite watcher stop");
    assert!(!rw_watcher.hits().active);

    // Verify clean execution after detach.
    let r3 = child.cmd("read_main 3");
    assert!(r3.starts_with("read_main "));
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_hwwatcher_execute_with_rf_resume_flag() {
    let mut child = TargetChild::spawn();

    let mut watcher = HwWatcher::start(
        child.pid,
        WatchConfig {
            address: child.exec_page,
            kind: WatchKind::Execute,
            size: WatchSize::Byte1,
            max_unique_rips: 16,
        },
    )
    .expect("start Execute HwWatcher");

    // Calling `f(i) = i + 1` for i = 0..10 produces sum 1+2+...+10 = 55.
    assert_eq!(child.cmd("exec 10"), "exec_sum 55");

    let deadline = Instant::now() + Duration::from_secs(3);
    let snap = loop {
        let s = watcher.hits();
        if s.total_hits >= 10 || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(5));
    };

    assert!(snap.active);
    assert!(snap.error.is_none());
    assert_eq!(
        snap.total_hits, 10,
        "expected 10 execute hits, got {snap:?}"
    );
    assert_eq!(snap.hits.len(), 1);
    assert_eq!(snap.hits[0].rip, child.exec_page);
    assert_eq!(snap.hits[0].count, 10);
    assert_eq!(
        snap.hits[0].registers.cs, 0x33,
        "expected x86-64 Linux user CS 0x33, got {:#x}",
        snap.hits[0].registers.cs
    );

    watcher.stop().expect("clean Execute watcher stop");
    assert!(!watcher.hits().active);

    // Calling again after stop must run cleanly with zero leftover traps.
    assert_eq!(child.cmd("exec 10"), "exec_sum 55");
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_mutual_exclusion_between_watcher_and_remote_mmap() {
    let mut child = TargetChild::spawn();

    let mut watcher = HwWatcher::start(
        child.pid,
        WatchConfig {
            address: child.watched,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 16,
        },
    )
    .expect("start HwWatcher");

    // While HwWatcher holds the PID lock, remote_mmap, guarded_code_patch, and
    // a second HwWatcher must all return Busy without disturbing the watcher.
    let err = remote_mmap(child.pid, 4096, None, MemProt::RW).unwrap_err();
    assert!(
        matches!(err, PtraceError::Busy(_)),
        "expected Busy for remote_mmap while HwWatcher active, got {err:?}"
    );

    let err = guarded_code_patch(
        child.pid,
        &[CodePatch {
            address: child.patch_page,
            expected: None,
            bytes: vec![0x90],
        }],
        &[],
    )
    .unwrap_err();
    assert!(
        matches!(err, PtraceError::Busy(_)),
        "expected Busy for guarded_code_patch while HwWatcher active, got {err:?}"
    );

    let err = HwWatcher::start(
        child.pid,
        WatchConfig {
            address: child.watched,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 16,
        },
    )
    .err()
    .expect("second HwWatcher must fail");
    assert!(
        matches!(err, PtraceError::Busy(_)),
        "expected Busy for second HwWatcher, got {err:?}"
    );

    // Active watcher must still be undisturbed and recording hits.
    assert_eq!(child.cmd("write_main 3"), "wrote_main 3");
    let deadline = Instant::now() + Duration::from_secs(3);
    let snap = loop {
        let s = watcher.hits();
        if s.total_hits >= 3 || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert!(snap.active);
    assert_eq!(snap.total_hits, 3);

    watcher.stop().expect("stop HwWatcher");

    // Once stopped, remote_mmap + remote_munmap must succeed cleanly!
    let addr =
        remote_mmap(child.pid, 4096, None, MemProt::RW).expect("remote_mmap after watcher stop");
    remote_munmap(child.pid, addr, 4096).expect("remote_munmap after watcher stop");
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_remote_mmap_when_leader_rip_at_page_end() {
    let mut child = TargetChild::spawn();
    assert_eq!(child.cmd("spin_leader_page_end"), "leader_spinning");
    // Let the leader thread enter the `[page_end - 8, page_end)` spin loop.
    thread::sleep(Duration::from_millis(10));

    // Repeatedly inject `remote_mmap` + `remote_munmap` while the leader's RIP
    // sits within 2..8 bytes of an unmapped page boundary.
    for _ in 0..8 {
        let addr = remote_mmap(child.pid, 4096, None, MemProt::RW)
            .expect("remote_mmap at page-end RIP must not fault");
        assert_eq!(addr % 4096, 0);
        remote_munmap(child.pid, addr, 4096).expect("remote_munmap at page-end RIP must not fault");
    }

    // Clear the leader's spin flag via guarded_code_patch so it exits cleanly.
    guarded_code_patch(
        child.pid,
        &[CodePatch {
            address: child.leader_flag,
            expected: Some(vec![1u8]),
            bytes: vec![0u8],
        }],
        &[],
    )
    .expect("clear leader_flag");
    assert_eq!(child.read_line(), "leader_done");
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_hwwatcher_stop_racing_tight_writer_loop() {
    let mut child = TargetChild::spawn();
    assert_eq!(child.cmd("tight_writer_start"), "tight_writer_started");

    for _ in 0..5 {
        let mut watcher = HwWatcher::start(
            child.pid,
            WatchConfig {
                address: child.watched,
                kind: WatchKind::Write,
                size: WatchSize::Byte4,
                max_unique_rips: 16,
            },
        )
        .expect("start watcher against tight writer");

        let deadline = Instant::now() + Duration::from_secs(2);
        let snap = loop {
            let s = watcher.hits();
            if s.total_hits >= 50 || Instant::now() >= deadline {
                break s;
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert!(
            snap.total_hits >= 50,
            "expected >=50 hits from tight writer, got {snap:?}"
        );

        // Stop right while the tight writer is slamming DR0.
        watcher
            .stop()
            .expect("stop watcher racing tight writer loop");
        assert!(!watcher.hits().active);
    }

    assert_eq!(child.cmd("tight_writer_stop"), "tight_writer_stopped");
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_hwwatcher_start_racing_thread_spawner() {
    let mut child = TargetChild::spawn();
    assert_eq!(child.cmd("spawner_start"), "spawner_started");

    for _ in 0..5 {
        let mut watcher = HwWatcher::start(
            child.pid,
            WatchConfig {
                address: child.watched,
                kind: WatchKind::Write,
                size: WatchSize::Byte4,
                max_unique_rips: 32,
            },
        )
        .expect("start watcher racing active thread spawner");

        let deadline = Instant::now() + Duration::from_secs(2);
        let snap = loop {
            let s = watcher.hits();
            if s.total_hits >= 4 || Instant::now() >= deadline {
                break s;
            }
            thread::sleep(Duration::from_millis(2));
        };
        assert!(
            snap.total_hits >= 4,
            "expected hits from dynamically spawned threads, got {snap:?}"
        );
        assert!(snap.error.is_none(), "unexpected error: {:?}", snap.error);

        watcher
            .stop()
            .expect("stop watcher racing active thread spawner");
    }

    assert_eq!(child.cmd("spawner_stop"), "spawner_stopped");
    assert_eq!(child.cmd("ping"), "pong");
}

/// A hit can happen while the watcher is detaching. Its `SIGTRAP` must never
/// reach the game, where it would be fatal.
#[test]
fn live_hwwatcher_detaching_during_hits_never_kills_the_target() {
    let mut child = TargetChild::spawn();
    assert_eq!(child.cmd("tight_writer_start"), "tight_writer_started");
    for round in 0..150 {
        let mut watcher = HwWatcher::start(
            child.pid,
            WatchConfig {
                address: child.watched,
                kind: WatchKind::Write,
                size: WatchSize::Byte4,
                max_unique_rips: 16,
            },
        )
        .unwrap_or_else(|e| panic!("round {round}: {e}"));
        let paused = round % 2 == 1;
        if paused {
            send_signal(child.pid, libc::SIGSTOP);
            thread::sleep(Duration::from_millis(2));
        }
        watcher
            .stop()
            .unwrap_or_else(|e| panic!("round {round}: {e}"));
        if paused {
            send_signal(child.pid, libc::SIGCONT);
        }
    }
    assert_eq!(child.cmd("tight_writer_stop"), "tight_writer_stopped");
    assert_eq!(child.cmd("ping"), "pong");
}

fn send_signal(pid: u32, sig: libc::c_int) {
    // SAFETY: `pid` is a valid positive child PID owned by this test and `sig`
    // is a standard POSIX signal number.
    let rc = unsafe { libc::kill(pid as libc::pid_t, sig) };
    assert_eq!(
        rc,
        0,
        "kill({pid}, {sig}) failed: {}",
        std::io::Error::last_os_error()
    );
}

#[test]
fn live_hwwatcher_preserves_external_sigstop_and_resumes_on_sigcont() {
    let mut child = TargetChild::spawn();
    assert_eq!(child.cmd("tight_writer_start"), "tight_writer_started");

    let mut watcher = HwWatcher::start(
        child.pid,
        WatchConfig {
            address: child.watched,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 16,
        },
    )
    .expect("start watcher for SIGSTOP/SIGCONT test");

    // Confirm hits are flowing before SIGSTOP.
    let deadline = Instant::now() + Duration::from_secs(3);
    let before_stop = loop {
        let s = watcher.hits();
        if s.total_hits >= 20 || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(2));
    };
    assert!(before_stop.active);
    assert!(before_stop.total_hits >= 20);

    // Send an external SIGSTOP; PTRACE_LISTEN must keep the child stopped
    // rather than prematurely waking it with PTRACE_CONT.
    send_signal(child.pid, libc::SIGSTOP);

    // Wait until hits stabilize (all threads entered group-stop).
    let settle_deadline = Instant::now() + Duration::from_secs(2);
    let mut last_hits = watcher.hits().total_hits;
    loop {
        thread::sleep(Duration::from_millis(30));
        let now_hits = watcher.hits().total_hits;
        if now_hits == last_hits {
            break;
        }
        last_hits = now_hits;
        assert!(
            Instant::now() < settle_deadline,
            "child kept hitting watchpoint after SIGSTOP (PTRACE_LISTEN failed?)"
        );
    }

    // Over a 100 ms observation window while SIGSTOPped, zero new hits may occur.
    let stopped_hits = watcher.hits().total_hits;
    thread::sleep(Duration::from_millis(100));
    let still_stopped = watcher.hits();
    assert!(still_stopped.active);
    assert!(still_stopped.error.is_none());
    assert_eq!(
        still_stopped.total_hits, stopped_hits,
        "child must remain stopped under PTRACE_LISTEN while externally SIGSTOPped"
    );

    // Send external SIGCONT and confirm the child resumes and hits resume.
    send_signal(child.pid, libc::SIGCONT);
    let resume_deadline = Instant::now() + Duration::from_secs(3);
    let after_cont = loop {
        let s = watcher.hits();
        if s.total_hits >= stopped_hits + 20 || Instant::now() >= resume_deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(2));
    };
    assert!(after_cont.active);
    assert!(after_cont.error.is_none());
    assert!(
        after_cont.total_hits >= stopped_hits + 20,
        "expected hits to resume after SIGCONT, got {after_cont:?}"
    );

    // Also verify `stop()` detaches cleanly from threads parked in `PTRACE_LISTEN`
    // while preserving the external `SIGSTOP`.
    send_signal(child.pid, libc::SIGSTOP);
    let settle_deadline = Instant::now() + Duration::from_secs(2);
    let mut last_hits = watcher.hits().total_hits;
    loop {
        thread::sleep(Duration::from_millis(30));
        let now_hits = watcher.hits().total_hits;
        if now_hits == last_hits {
            break;
        }
        last_hits = now_hits;
        assert!(
            Instant::now() < settle_deadline,
            "child failed to enter second SIGSTOP"
        );
    }

    watcher
        .stop()
        .expect("stop watcher while child is externally SIGSTOPped");
    assert!(!watcher.hits().active);

    // After detach, the child must still be stopped (watched counter frozen).
    thread::sleep(Duration::from_millis(20));
    let val_a = read_child_bytes(child.pid, child.watched, 4);
    thread::sleep(Duration::from_millis(80));
    let val_b = read_child_bytes(child.pid, child.watched, 4);
    assert_eq!(
        val_a, val_b,
        "external SIGSTOP must remain preserved after watcher detach"
    );

    // Wake child with SIGCONT and verify it is completely healthy.
    send_signal(child.pid, libc::SIGCONT);
    assert_eq!(child.cmd("tight_writer_stop"), "tight_writer_stopped");
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_hwwatcher_detects_execve_process_replaced() {
    let mut child = TargetChild::spawn();

    let mut watcher = HwWatcher::start(
        child.pid,
        WatchConfig {
            address: child.watched,
            kind: WatchKind::Write,
            size: WatchSize::Byte4,
            max_unique_rips: 16,
        },
    )
    .expect("start watcher for execve test");

    assert_eq!(child.cmd("exec_self"), "execing");

    let deadline = Instant::now() + Duration::from_secs(3);
    let snap = loop {
        let s = watcher.hits();
        if !s.active || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(5));
    };

    assert!(
        !snap.active,
        "watcher must become inactive after target execve"
    );
    assert_eq!(
        snap.error.as_deref(),
        Some("target process executed a new image (execve)"),
        "expected ProcessReplaced error message, got {:?}",
        snap.error
    );

    let stop_err = watcher
        .stop()
        .expect_err("stop() must surface ProcessReplaced error");
    assert!(
        matches!(stop_err, PtraceError::ProcessReplaced),
        "expected PtraceError::ProcessReplaced, got {stop_err:?}"
    );
}

#[test]
fn live_remote_mprotect_rip_guard() {
    let mut child = TargetChild::spawn();
    assert_eq!(child.cmd("spin_start"), "spinning");

    // Removing execute permission while a thread's RIP is inside `spin_page` MUST fail with Busy.
    let err = remote_mprotect(child.pid, child.spin_page, 4096, MemProt::RW).unwrap_err();
    assert!(
        matches!(err, PtraceError::Busy(_)),
        "expected Busy on mprotect RW under active RIP, got {err:?}"
    );
    assert_eq!(
        find_map_perms(child.pid, child.spin_page).as_deref(),
        Some("rwxp"),
        "spin_page permissions must be unchanged after Busy rejection"
    );

    // Keeping execute permission (RX and RWX) MUST succeed even with active RIP.
    remote_mprotect(child.pid, child.spin_page, 4096, MemProt::RX)
        .expect("mprotect RX under active RIP should succeed");
    assert_eq!(
        find_map_perms(child.pid, child.spin_page).as_deref(),
        Some("r-xp")
    );

    remote_mprotect(child.pid, child.spin_page, 4096, MemProt::RWX)
        .expect("mprotect RWX under active RIP should succeed");
    assert_eq!(
        find_map_perms(child.pid, child.spin_page).as_deref(),
        Some("rwxp")
    );

    // Once the spinner thread leaves `spin_page`, removing execute permission succeeds.
    assert_eq!(child.cmd("spin_stop"), "stopped");
    remote_mprotect(child.pid, child.spin_page, 4096, MemProt::RW)
        .expect("mprotect RW after spin_stop should succeed");
    assert_eq!(
        find_map_perms(child.pid, child.spin_page).as_deref(),
        Some("rw-p")
    );
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_hwwatcher_multi_slot_write_and_execute() {
    let mut child = TargetChild::spawn();

    // Arm 3 simultaneous hardware watchpoints across DR0, DR1, DR2:
    // - DR0: Write on var A (`watched`)
    // - DR1: Write on var B (`watched_b`)
    // - DR2: Execute on helper stub (`exec_page`)
    let mut watcher = HwWatcher::start_multi(
        child.pid,
        &[
            WatchConfig {
                address: child.watched,
                kind: WatchKind::Write,
                size: WatchSize::Byte4,
                max_unique_rips: 32,
            },
            WatchConfig {
                address: child.watched_b,
                kind: WatchKind::Write,
                size: WatchSize::Byte4,
                max_unique_rips: 32,
            },
            WatchConfig {
                address: child.exec_page,
                kind: WatchKind::Execute,
                size: WatchSize::Byte1,
                max_unique_rips: 32,
            },
        ],
    )
    .expect("start 3-slot HwWatcher");

    assert_eq!(child.cmd("write_main 4"), "wrote_main 4");
    assert_eq!(child.cmd("write_spawned 3"), "wrote_spawned 3");
    assert_eq!(child.cmd("write_b_main 5"), "wrote_b_main 5");
    assert_eq!(child.cmd("write_b_spawned 2"), "wrote_b_spawned 2");
    assert_eq!(child.cmd("exec 6"), "exec_sum 21");

    let deadline = Instant::now() + Duration::from_secs(3);
    let snap = loop {
        let s = watcher.hits();
        if s.total_hits >= 20 || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(5));
    };

    assert!(snap.active, "multi-slot watcher should remain active");
    assert!(snap.error.is_none(), "unexpected error: {:?}", snap.error);
    assert_eq!(
        snap.total_hits, 20,
        "expected 7 (DR0) + 7 (DR1) + 6 (DR2) = 20 hits, got {snap:?}"
    );

    let slot0_hits: Vec<_> = snap.hits.iter().filter(|h| h.slot == 0).collect();
    let slot1_hits: Vec<_> = snap.hits.iter().filter(|h| h.slot == 1).collect();
    let slot2_hits: Vec<_> = snap.hits.iter().filter(|h| h.slot == 2).collect();

    let sum0: u64 = slot0_hits.iter().map(|h| h.count).sum();
    let sum1: u64 = slot1_hits.iter().map(|h| h.count).sum();
    let sum2: u64 = slot2_hits.iter().map(|h| h.count).sum();
    assert_eq!(sum0, 7, "DR0 hits: {slot0_hits:?}");
    assert_eq!(sum1, 7, "DR1 hits: {slot1_hits:?}");
    assert_eq!(sum2, 6, "DR2 hits: {slot2_hits:?}");
    assert!(
        slot0_hits.len() >= 2,
        "expected main + cloned thread RIPs on DR0: {slot0_hits:?}"
    );
    assert!(
        slot1_hits.len() >= 2,
        "expected main + cloned thread RIPs on DR1: {slot1_hits:?}"
    );
    assert_eq!(slot2_hits.len(), 1, "DR2 hits: {slot2_hits:?}");
    assert_eq!(slot2_hits[0].rip, child.exec_page);

    watcher.stop().expect("clean 3-slot watcher stop");
    assert!(!watcher.hits().active);

    // Continued execution of all 3 targets must proceed cleanly with zero leftover traps.
    assert_eq!(child.cmd("write_main 2"), "wrote_main 2");
    assert_eq!(child.cmd("write_spawned 2"), "wrote_spawned 2");
    assert_eq!(child.cmd("write_b_main 2"), "wrote_b_main 2");
    assert_eq!(child.cmd("write_b_spawned 2"), "wrote_b_spawned 2");
    assert_eq!(child.cmd("exec 5"), "exec_sum 15");
    assert_eq!(child.cmd("ping"), "pong");
}

#[test]
fn live_address_watcher_tracks_distinct_addresses_and_bases_across_threads() {
    let mut child = TargetChild::spawn();
    let operand = MemoryOperand {
        base: Some(GpReg::Rdi),
        index: None,
        scale: 1,
        displacement: 0x10,
        segment: SegmentReg::None,
        address_size: 64,
        ip_relative: false,
        instruction_len: 3,
    };

    let mut watcher = AddressWatcher::start(child.pid, child.store_page, operand, 64)
        .expect("start AddressWatcher");

    assert_eq!(child.cmd("store_entities"), "stored_entities");

    let deadline = Instant::now() + Duration::from_secs(3);
    let snap = loop {
        let s = watcher.hits();
        if s.total_hits >= 9 || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(5));
    };

    assert!(snap.active, "AddressWatcher should remain active");
    assert!(snap.error.is_none(), "unexpected error: {:?}", snap.error);
    assert_eq!(snap.total_hits, 9, "expected 3 + 2 + 4 = 9 hits: {snap:?}");
    assert_eq!(snap.hits.len(), 3, "expected 3 unique addresses: {snap:?}");

    // Sorted by count DESC: entity_c (4), entity_a (3), entity_b (2).
    assert_eq!(snap.hits[0].address, child.entity_c + 0x10);
    assert_eq!(snap.hits[0].base, Some(child.entity_c));
    assert_eq!(snap.hits[0].count, 4);

    assert_eq!(snap.hits[1].address, child.entity_a + 0x10);
    assert_eq!(snap.hits[1].base, Some(child.entity_a));
    assert_eq!(snap.hits[1].count, 3);

    assert_eq!(snap.hits[2].address, child.entity_b + 0x10);
    assert_eq!(snap.hits[2].base, Some(child.entity_b));
    assert_eq!(snap.hits[2].count, 2);

    watcher.stop().expect("clean AddressWatcher stop");
    assert!(!watcher.hits().active);

    // Executing the instruction again after stop must succeed with zero leftover traps.
    assert_eq!(child.cmd("store_entities"), "stored_entities");
    assert_eq!(child.cmd("ping"), "pong");
}
