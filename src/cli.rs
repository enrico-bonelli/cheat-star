//! Command dispatch shared by the standalone CLI and desktop binary.
use crate::lua_batch;
use cheat_star::Table;
use std::path::PathBuf;

pub enum Action {
    Done,
    Open(Option<PathBuf>),
}

fn write_json(value: &impl serde::Serialize) {
    let mut out = std::io::stdout().lock();
    if let Err(err) = serde_json::to_writer_pretty(&mut out, value) {
        eprintln!("{err}");
        std::process::exit(1);
    }
    use std::io::Write;
    if writeln!(out).is_err() {
        std::process::exit(1);
    }
}

fn lua_timeout_seconds() -> u64 {
    match std::env::var_os("CHEAT_STAR_LUA_TIMEOUT") {
        None => 5,
        Some(v) => v
            .to_str()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| (1..=3600).contains(n))
            .unwrap_or_else(|| {
                eprintln!("CHEAT_STAR_LUA_TIMEOUT must be 1..3600 seconds");
                std::process::exit(2)
            }),
    }
}

fn deadline(
    seconds: u64,
    launched: std::sync::Arc<std::sync::Mutex<Option<cheat_star::scan::Launched>>>,
) -> std::sync::mpsc::Sender<()> {
    let (done, wait) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        // Give cooperative cancellation a brief grace window to return cleanly
        // and reap the child before the hard watchdog forces process exit.
        let hard_limit =
            std::time::Duration::from_secs(seconds) + std::time::Duration::from_millis(500);
        if matches!(
            wait.recv_timeout(hard_limit),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            if let Some(mut child) = launched.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = child.stop();
            }
            eprintln!("Lua wall time limit exceeded");
            std::process::exit(1);
        }
    });
    done
}

/// Find where the code that a table patches is in another game version.
fn repair_table(args: Vec<std::ffi::OsString>, usage: &str) {
    use cheat_star::compat::repair::{Outcome, Program, ProgramFile, repair_table};
    let mut args = args.into_iter();
    let (table, mut program, mut output) = (args.next(), None, None);
    while let (Some(flag), Some(value)) = (args.next(), args.next()) {
        match flag.to_str() {
            Some(kind @ ("--pid" | "--exe")) if program.is_none() => {
                program = Some((kind == "--pid", value));
            }
            Some("--output") if output.is_none() => output = Some(PathBuf::from(value)),
            _ => program = None,
        }
    }
    let (Some(table), Some((live, target))) = (table, program) else {
        eprintln!("{usage}");
        std::process::exit(2);
    };
    let result = (|| -> anyhow::Result<()> {
        let mut table = Table::open(&PathBuf::from(table))?;
        let program: Box<dyn Program> = if live {
            let pid = target.to_str().and_then(|s| s.parse().ok());
            let pid = pid.ok_or_else(|| anyhow::anyhow!("Expected PID"))?;
            Box::new(cheat_star::scan::Process::by_pid(pid)?.attach()?)
        } else {
            Box::new(ProgramFile::open(&PathBuf::from(target))?)
        };
        let report = repair_table(program.as_ref(), &table)?;
        write_json(&report);
        if let Some(path) = output {
            let count = report.apply(&mut table, |o| o == Outcome::Repaired)?;
            table.save_copy(&path)?;
            eprintln!("{count} entries repaired: {}", path.display());
        }
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

pub fn dispatch() -> Action {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let desktop = if cfg!(feature = "gui") {
        "[TABLE.CT] | "
    } else {
        ""
    };
    let usage = format!(
        "Usage: cheat-star {desktop}--session (--pid PID [--allow-write] | --image IMAGE.json | --launch [--allow-write] -- PROGRAM [ARGS...]) | --mcp [--allow-write] [--process NAME]... | --capabilities TABLE.CT [--memory IMAGE.json] | --check-table TABLE.CT | --check-aa TABLE.CT [--memory IMAGE.json] | --check-mixed TABLE.CT [--local-data] | --check-hotkeys TABLE.CT | --check-lua TABLE.CT | --audit-lua TABLE.CT... | --run-lua TABLE.CT [ID[@ENTRY]] [--memory IMAGE.json [--simulate-writes] | --pid PID [--allow-write] | --launch [--allow-write] -- PROGRAM [ARGS...]] [--allow-record ID[@ENTRY]]... [--local-data ID[@ENTRY]]... [--allow-hotkey ID[@ENTRY]]... [--advance-ms N] [--responses INPUT.json] | --repair-table TABLE.CT (--pid PID | --exe PROGRAM.exe) [--output NEW.CT] | --compare-tables BEFORE.CT AFTER.CT | --version | --help\nCHEAT_STAR_LUA_TIMEOUT sets the watchdog in seconds (1..3600, default 5)"
    );
    let path = match first.as_deref().and_then(|arg| arg.to_str()) {
        Some("--mcp") => {
            let mut allowed = Vec::new();
            let mut allow_write = false;
            while let Some(arg) = args.next() {
                if arg == "--allow-write" {
                    allow_write = true;
                    continue;
                }
                let name = args.next().and_then(|name| name.into_string().ok());
                let (true, Some(name)) = (arg == "--process", name) else {
                    eprintln!("{usage}");
                    std::process::exit(2);
                };
                allowed.push(name);
            }
            if let Err(e) = crate::terminal::mcp::serve(allowed, allow_write) {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
            return Action::Done;
        }
        Some("--session") => {
            let mut mode = None;
            let mut target_arg: Option<std::ffi::OsString> = None;
            let mut allow_write = false;
            let mut launch_cmd: Option<(std::ffi::OsString, Vec<std::ffi::OsString>)> = None;
            while let Some(arg) = args.next() {
                if arg == "--allow-write" && !allow_write {
                    allow_write = true;
                } else if (arg == "--pid" || arg == "--image") && mode.is_none() {
                    let Some(val) = args.next() else {
                        eprintln!("{usage}");
                        std::process::exit(2);
                    };
                    mode = Some(if arg == "--pid" { "pid" } else { "image" });
                    target_arg = Some(val);
                } else if arg == "--launch" && mode.is_none() {
                    mode = Some("launch");
                } else if arg == "--" && mode == Some("launch") && launch_cmd.is_none() {
                    let Some(program) = args.next() else {
                        eprintln!("{usage}");
                        std::process::exit(2);
                    };
                    launch_cmd = Some((program, args.collect()));
                    break;
                } else {
                    eprintln!("{usage}");
                    std::process::exit(2);
                }
            }
            let start = match mode {
                Some("image") => {
                    if allow_write {
                        eprintln!("--allow-write cannot be used with --image");
                        std::process::exit(2);
                    }
                    crate::terminal::Start::Image(PathBuf::from(target_arg.unwrap()))
                }
                Some("pid") => {
                    let pid = target_arg
                        .unwrap()
                        .to_str()
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or_else(|| {
                            eprintln!("Expected PID");
                            std::process::exit(1);
                        });
                    crate::terminal::Start::Pid { pid, allow_write }
                }
                Some("launch") => {
                    let Some((program, program_args)) = launch_cmd else {
                        eprintln!("{usage}");
                        std::process::exit(2);
                    };
                    if let Err(e) = cheat_star::scan::enable_subreaper() {
                        eprintln!("{e:#}");
                        std::process::exit(1);
                    }
                    crate::terminal::Start::Launch {
                        program,
                        args: program_args,
                        allow_write,
                    }
                }
                _ => {
                    eprintln!("{usage}");
                    std::process::exit(2);
                }
            };
            if let Err(e) = crate::terminal::session(start) {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
            return Action::Done;
        }
        Some("--capabilities") if matches!(args.len(), 1 | 3) => {
            let path = PathBuf::from(args.next().unwrap());
            let file = match args.next() {
                None => None,
                Some(flag) if flag == "--memory" => Some(PathBuf::from(args.next().unwrap())),
                _ => {
                    eprintln!("{usage}");
                    std::process::exit(2);
                }
            };
            let result = Table::open(&path)
                .and_then(|t| {
                    let memory = file
                        .as_deref()
                        .map(cheat_star::scan::MemoryImage::open)
                        .transpose()?;
                    t.compatibility_matrix(memory.as_ref())
                })
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1)
                });
            write_json(&result);
            return Action::Done;
        }
        Some("--version" | "-V") if args.len() == 0 => {
            println!("Cheat Star {}", env!("CARGO_PKG_VERSION"));
            return Action::Done;
        }
        Some("--help" | "-h") if args.len() == 0 => {
            println!("{usage}");
            return Action::Done;
        }
        Some("--check-aa") if matches!(args.len(), 1 | 3) => {
            let path = PathBuf::from(args.next().unwrap());
            let image = match args.next() {
                None => None,
                Some(flag) if flag == "--memory" => Some(PathBuf::from(args.next().unwrap())),
                _ => {
                    eprintln!("{usage}");
                    std::process::exit(2);
                }
            };
            let check = Table::open(&path)
                .and_then(|t| match image {
                    None => t.check_aa(),
                    Some(file) => {
                        use anyhow::Context;
                        let memory = cheat_star::scan::MemoryImage::open(&file)
                            .with_context(|| file.display().to_string())?;
                        t.check_aa_with_image(&memory)
                    }
                })
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                });
            write_json(&check);
            if check.errors > 0 || check.verification.failed() {
                std::process::exit(1);
            }
            return Action::Done;
        }
        Some("--check-mixed") if matches!(args.len(), 1 | 2) => {
            let path = PathBuf::from(args.next().unwrap());
            let local = match args.next() {
                None => false,
                Some(flag) if flag == "--local-data" => true,
                _ => {
                    eprintln!("{usage}");
                    std::process::exit(2);
                }
            };
            let check = Table::open(&path)
                .and_then(|t| {
                    if local {
                        t.check_mixed_with_local_data()
                    } else {
                        t.check_mixed()
                    }
                })
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1)
                });
            write_json(&check);
            return Action::Done;
        }
        Some("--check-hotkeys") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let check = Table::open(&path)
                .and_then(|t| t.check_hotkeys())
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1)
                });
            write_json(&check);
            return Action::Done;
        }
        Some("--check-lua") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let check = Table::open(&path)
                .and_then(|t| t.check_lua())
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                });
            write_json(&check);
            if !check.errors.is_empty() {
                std::process::exit(1);
            }
            return Action::Done;
        }
        Some("--repair-table") => {
            repair_table(args.collect(), &usage);
            return Action::Done;
        }
        Some("--audit-lua") if args.len() > 1 => {
            let report = lua_batch::audit(args.map(PathBuf::from)).unwrap_or_else(|e| {
                eprintln!("{e:#}");
                std::process::exit(1)
            });
            write_json(&report);
            if report.errors > 0 {
                std::process::exit(1)
            }
            return Action::Done;
        }
        Some("--audit-lua") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let check = Table::open(&path)
                .and_then(|t| t.audit_lua())
                .unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                });
            write_json(&check);
            if !check.syntax.errors.is_empty() {
                std::process::exit(1);
            }
            return Action::Done;
        }
        Some("--run-lua") if args.len() > 0 => {
            let path = PathBuf::from(args.next().unwrap());
            let mut args = args.peekable();
            let parse_id = |arg: std::ffi::OsString| {
                arg.to_str()
                    .and_then(|s| s.parse::<cheat_star::lua::RecordSelector>().ok())
                    .unwrap_or_else(|| {
                        eprintln!("Expected a decimal record ID or ID@ENTRY");
                        std::process::exit(2);
                    })
            };
            let id = args
                .next_if(|v| {
                    v != "--memory"
                        && v != "--pid"
                        && v != "--launch"
                        && v != "--allow-write"
                        && v != "--allow-record"
                        && v != "--local-data"
                        && v != "--allow-hotkey"
                        && v != "--advance-ms"
                        && v != "--simulate-writes"
                        && v != "--responses"
                        && v != "--"
                })
                .map(parse_id);
            let mut allowed = Vec::new();
            let mut hotkeys = Vec::new();
            let mut advance = None;
            let mut memory = None;
            let mut pid: Option<u32> = None;
            let mut launch = false;
            let mut launch_cmd: Option<(std::ffi::OsString, Vec<std::ffi::OsString>)> = None;
            let mut allow_write = false;
            let mut simulate = false;
            let mut local_data = Vec::new();
            let mut responses = None;
            while let Some(flag) = args.next() {
                if flag == "--simulate-writes" && !simulate {
                    simulate = true;
                    continue;
                }
                if flag == "--allow-write" && !allow_write {
                    allow_write = true;
                    continue;
                }
                if flag == "--launch" && !launch {
                    launch = true;
                    continue;
                }
                if flag == "--" && launch && launch_cmd.is_none() {
                    let Some(program) = args.next() else {
                        eprintln!("{usage}");
                        std::process::exit(2);
                    };
                    launch_cmd = Some((program, args.collect()));
                    break;
                }
                match args.next() {
                    Some(value) if flag == "--pid" && pid.is_none() => {
                        pid = Some(
                            value
                                .to_str()
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or_else(|| {
                                    eprintln!("Expected PID");
                                    std::process::exit(2);
                                }),
                        );
                    }
                    Some(value) if flag == "--advance-ms" && advance.is_none() => {
                        advance = Some(
                            value
                                .to_str()
                                .and_then(|v| v.parse::<u32>().ok())
                                .unwrap_or_else(|| {
                                    eprintln!("Expected a nonnegative millisecond count");
                                    std::process::exit(2);
                                }),
                        );
                    }
                    Some(file) if flag == "--responses" && responses.is_none() => {
                        responses = Some(PathBuf::from(file))
                    }
                    Some(file) if flag == "--memory" && memory.is_none() => {
                        memory = Some(PathBuf::from(file))
                    }
                    Some(value) if flag == "--allow-hotkey" && hotkeys.len() < 32 => {
                        hotkeys.push(parse_id(value))
                    }
                    Some(value) if flag == "--local-data" && local_data.len() < 32 => {
                        local_data.push(parse_id(value))
                    }
                    Some(value) if flag == "--allow-record" && allowed.len() < 32 => {
                        allowed.push(parse_id(value))
                    }
                    _ => {
                        eprintln!("{usage}");
                        std::process::exit(2);
                    }
                }
            }
            if launch && launch_cmd.is_none() {
                eprintln!("{usage}");
                std::process::exit(2);
            }
            if memory.is_some() && (pid.is_some() || launch) {
                eprintln!("--memory cannot be combined with --pid or --launch");
                std::process::exit(2);
            }
            if pid.is_some() && launch {
                eprintln!("--pid cannot be combined with --launch");
                std::process::exit(2);
            }
            if simulate && (pid.is_some() || launch) {
                eprintln!("--simulate-writes cannot be combined with --pid or --launch");
                std::process::exit(2);
            }
            if allow_write && memory.is_some() {
                eprintln!("--allow-write cannot be used with --memory");
                std::process::exit(2);
            }
            if allow_write && pid.is_none() && !launch {
                eprintln!("--allow-write requires --pid or --launch");
                std::process::exit(2);
            }
            if !allowed.is_empty() && id.is_none() && hotkeys.is_empty() {
                eprintln!("--allow-record requires a root or --allow-hotkey");
                std::process::exit(2);
            }
            if !local_data.is_empty() && (memory.is_some() || simulate || pid.is_some() || launch) {
                eprintln!(
                    "--local-data cannot be combined with --memory, --simulate-writes, --pid, or --launch"
                );
                std::process::exit(2);
            }
            if simulate && memory.is_none() {
                eprintln!("--simulate-writes requires --memory IMAGE.json");
                std::process::exit(2);
            }
            // Validate timeout before spawning any child process.
            let timeout_seconds = lua_timeout_seconds();
            let responses = responses.map(|file| {
                cheat_star::lua::Responses::open(&file).unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", file.display());
                    std::process::exit(1);
                })
            });
            let image = memory.map(|file| {
                cheat_star::scan::MemoryImage::open(&file).unwrap_or_else(|e| {
                    eprintln!("{}: {e:#}", file.display());
                    std::process::exit(1);
                })
            });
            let table = Table::open(&path).unwrap_or_else(|e| {
                eprintln!("{}: {e:#}", path.display());
                std::process::exit(1);
            });
            let mode = if allow_write {
                cheat_star::scan::AccessMode::ReadWrite
            } else {
                cheat_star::scan::AccessMode::ReadOnly
            };
            let launched = std::sync::Arc::new(std::sync::Mutex::new(None));
            let live = if let Some(pid) = pid {
                let session = cheat_star::scan::Process::by_pid(pid)
                    .and_then(|p| p.attach_mode(mode))
                    .unwrap_or_else(|e| {
                        eprintln!("{e:#}");
                        std::process::exit(1);
                    });
                Some(session)
            } else if let Some((program, program_args)) = launch_cmd {
                if let Err(e) = cheat_star::scan::enable_subreaper() {
                    eprintln!("{e:#}");
                    std::process::exit(1);
                }
                let mut child = cheat_star::scan::Launched::command(&program, &program_args)
                    .unwrap_or_else(|e| {
                        eprintln!("{e:#}");
                        std::process::exit(1);
                    });
                let session = match child.attach_mode(mode) {
                    Ok(session) => session,
                    Err(e) => {
                        let _ = child.stop();
                        eprintln!("{e:#}");
                        std::process::exit(1);
                    }
                };
                *launched.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
                Some(session)
            } else {
                None
            };
            // Cooperative cancellation runs at `timeout_seconds`, with a detached
            // hard watchdog slightly after in case an OS call blocks.
            let done = deadline(timeout_seconds, launched.clone());
            let result = table.run_lua_with_local_data(
                cheat_star::lua::Session {
                    id,
                    image: image.as_ref(),
                    live: live.as_ref(),
                    allowed: &allowed,
                    hotkeys: &hotkeys,
                    advance_ms: advance.unwrap_or(0),
                    simulate,
                    extended_stdlib: live.is_some(),
                    responses: responses.as_ref(),
                    timeout: Some(std::time::Duration::from_secs(timeout_seconds)),
                    ..Default::default()
                },
                &local_data,
            );
            drop(done);
            drop(live);
            if let Some(mut child) = launched.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = child.stop();
            }
            match result {
                Ok(run) => write_json(&run),
                Err(e) => {
                    eprintln!("{}: {e:#}", path.display());
                    std::process::exit(1);
                }
            }
            return Action::Done;
        }
        Some("--compare-tables") if args.len() == 2 => {
            let before = PathBuf::from(args.next().unwrap());
            let after = PathBuf::from(args.next().unwrap());
            let report =
                cheat_star::compare::Comparison::open(&before, &after).unwrap_or_else(|err| {
                    eprintln!("{err:#}");
                    std::process::exit(1);
                });
            write_json(&report);
            return Action::Done;
        }
        Some("--check-table") if args.len() == 1 => {
            let path = PathBuf::from(args.next().unwrap());
            let table = Table::open(&path).unwrap_or_else(|err| {
                eprintln!("{}: {err:#}", path.display());
                std::process::exit(1);
            });
            let report = table.compatibility();
            println!("Entries: {}", table.entries.len());
            for status in cheat_star::compat::Status::ALL {
                println!("{}: {}", status.label(), report.count(status));
            }
            println!(
                "AA scripts with Lua: {}",
                report.scripts.values().filter(|s| s.lua).count()
            );
            println!(
                "AA declared names: {}",
                report
                    .symbols
                    .iter()
                    .filter(|s| !s.providers.is_empty())
                    .count()
            );
            println!(
                "AA possible dependent entries: {}",
                report.script_dependents()
            );
            println!(
                "AA names with multiple scripts: {}",
                report
                    .symbols
                    .iter()
                    .filter(|s| s.providers.len() > 1)
                    .count()
            );
            println!(
                "AA partial indexes: {}",
                report.scripts.values().filter(|s| s.partial).count()
            );
            println!("Lua literal calls: {}", report.lua.calls.len());
            println!("Lua skipped arguments: {}", report.lua.skipped);
            println!("Lua partial index: {}", report.lua.partial);
            println!("Graph targets: {}", report.graph.len());
            println!(
                "Graph ambiguous targets: {}",
                report
                    .graph
                    .iter()
                    .filter(|(k, links)| links.ambiguous(k))
                    .count()
            );
            return Action::Done;
        }
        Some("--") if args.len() == 1 => args.next().map(PathBuf::from),
        arg if args.len() != 0 || arg.is_some_and(|s| s.starts_with('-')) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
        _ => first.map(PathBuf::from),
    };
    Action::Open(path)
}
