//! Reads classes from a real Mono program. Needs `mono` and `mcs`.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use cheat_star::{
    compat::run_aa_script_session,
    scan::{Launched, Process, Session, WritePolicy, mono::MonoKind},
};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

const POLICY: WritePolicy = WritePolicy::CodePatch;

/// The compiled program, or `None` without Mono.
fn program() -> Option<&'static PathBuf> {
    static PROGRAM: OnceLock<Option<PathBuf>> = OnceLock::new();
    PROGRAM
        .get_or_init(|| {
            let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("mono-{}.exe", std::process::id()));
            let source = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mono.cs");
            let built = Command::new("mcs")
                .arg(format!("-out:{}", out.display()))
                .arg(match std::env::var("CHEAT_STAR_MONO_BITS").as_deref() {
                    Ok("32") => "-platform:x86",
                    _ => "-platform:anycpu",
                })
                .arg(source)
                .status();
            if built.is_ok_and(|s| s.success()) {
                Some(out)
            } else {
                eprintln!("Skipped: mcs is not installed");
                None
            }
        })
        .as_ref()
}

/// The running program. `CHEAT_STAR_MONO` can name another command than
/// `mono`, with its arguments after semicolons, such as `wine`, and
/// `CHEAT_STAR_MONO_BITS=32` asks for a 32-bit program.
fn start() -> Option<(Launched, Session)> {
    let runner = std::env::var("CHEAT_STAR_MONO").unwrap_or_else(|_| "mono".into());
    let mut words = runner.split(';');
    let mut command = Command::new(words.next().unwrap());
    let program = program()?;
    command.args(words).arg(program).stdout(Stdio::piped());
    if runner != "mono" {
        // Wine's 32-bit loader leaves the program without its parent.
        cheat_star::scan::enable_subreaper().unwrap();
    }
    let mut game = Launched::spawn(&mut command).unwrap();
    let out = game.child_mut().stdout.take().unwrap();
    let mut lines = BufReader::new(out).lines();
    assert!(lines.any(|l| l.unwrap().trim() == "ready"));
    if runner == "mono" {
        let session = game.attach_writable().unwrap();
        return Some((game, session));
    }
    // Proton starts the program as a child of other ones.
    let name = program.file_name().unwrap().to_str().unwrap();
    let mut all = Process::list().unwrap().into_iter();
    let session = all.find_map(|p| {
        let line = std::fs::read(format!("/proc/{}/cmdline", p.pid)).ok()?;
        let first = line.split(|b| *b == 0).next()?;
        let ours = String::from_utf8_lossy(first).ends_with(name);
        let session = ours.then(|| p.attach_writable().ok()).flatten()?;
        windows(&session).then_some(session)
    });
    let session = session.expect("the program runs under Wine");
    eprintln!(
        "Windows program, {} bytes",
        session.pointer_width().unwrap()
    );
    Some((game, session))
}

fn windows(session: &Session) -> bool {
    // A 32-bit program under recent Wine versions has two of them.
    let modules = session.modules().unwrap();
    modules
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case("ntdll.dll"))
}

/// The program must go on while Cheat Star uses its runtime.
fn alive(session: &Session, ticks: u64) {
    let before = int(session, ticks);
    std::thread::sleep(Duration::from_millis(300));
    let after = int(session, ticks);
    assert!(after > before + 3, "{before} {after}");
}

fn word(session: &Session, at: u64) -> u64 {
    let width = session.pointer_width().unwrap();
    let mut bytes = session.read_bytes(at, width).unwrap();
    bytes.resize(8, 0);
    u64::from_le_bytes(bytes.try_into().unwrap())
}

fn int(session: &Session, at: u64) -> i32 {
    i32::from_le_bytes(session.read_bytes(at, 4).unwrap().try_into().unwrap())
}

#[test]
fn classes_fields_and_methods_match_the_program() {
    let Some((mut game, session)) = start() else {
        return;
    };
    assert_eq!(session.mono_kind(), Some(MonoKind::Mono));
    assert!(!session.mono_connected());
    let mut mono = session.mono(POLICY).unwrap();
    let images = mono.images().unwrap();
    assert!(images.iter().any(|i| i.name == "mscorlib"), "{images:?}");
    let own = images.iter().find(|i| i.name.starts_with("mono-")).unwrap();
    let names: Vec<_> = mono
        .classes(own.image)
        .unwrap()
        .iter()
        .map(|c| c.full_name())
        .collect();
    assert_eq!(
        names,
        [
            "<Module>",
            "Program",
            "Arena.Player",
            "Arena.Player+Bag",
            "Arena.Unit"
        ]
    );

    let player = mono.find_class("Arena", "Player").unwrap().unwrap();
    assert_eq!(mono.find_class("", "player").unwrap(), Some(player));
    assert_eq!(mono.find_class("Arena", "Nobody").unwrap(), None);
    let bag = mono.find_class("Arena", "Player+Bag").unwrap().unwrap();
    assert_eq!(mono.class(bag).unwrap().full_name(), "Arena.Player+Bag");
    let parents = mono.parents(player).unwrap();
    let parents: Vec<_> = parents.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(parents, ["Player", "Unit", "Object"]);

    let fields = mono.fields(player, true).unwrap();
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    assert!(field("instance").is_static() && !field("health").is_static());
    assert!(field("Limit").is_const());
    assert_eq!(field("health").type_name, "System.Int32");
    assert_eq!((field("health").kind, field("speed").kind), (8, 12));

    // Follow the static field to the only player and read its values.
    let data = mono.static_data(player).unwrap().unwrap();
    assert_eq!(int(&session, data + field("coins").offset as u64), 77);
    let slot = data + field("instance").offset as u64;
    let ticks = data + field("ticks").offset as u64;
    alive(&session, ticks);
    // By now the garbage collector has moved the object to its final place.
    let object = word(&session, slot);
    assert_eq!(int(&session, object + field("health").offset as u64), 100);
    assert_eq!(mono.object_class(object).unwrap(), player);
    assert_eq!(
        mono.object_header(player).unwrap(),
        word(&session, object) & !7
    );

    let methods = mono.methods(player, false).unwrap();
    let names: Vec<_> = methods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, [".ctor", "Spend", "Check", ".cctor"]);
    assert!(methods[2].is_static());
    let signature = mono.signature(methods[2].method).unwrap();
    assert_eq!(signature.result, "System.Boolean");
    assert_eq!(
        signature.types(),
        "System.String,System.Collections.Generic.List<System.Int32>"
    );
    assert_eq!(signature.parameters[1].1, "list");

    let code = mono.symbol("Arena.Player:Spend").unwrap().unwrap();
    for name in ["Player:Spend", "Arena:Player:Spend", "Player.Spend"] {
        assert_eq!(mono.symbol(name).unwrap(), Some(code), "{name}");
    }
    assert_eq!(mono.symbol("Player:Nothing").unwrap(), None);
    let info = mono.code_at(code + 4).unwrap().unwrap();
    assert_eq!((info.method, info.start), (methods[1].method, code));
    assert!(info.size > 10);
    assert!(mono.class(0x1234).is_err());
    drop(mono);

    // The helper leaves after a quiet time and comes back when needed.
    // Windows programs may only sleep in steps of 2 ms.
    std::thread::sleep(Duration::from_secs(if windows(&session) { 12 } else { 6 }));
    alive(&session, ticks);
    let mut mono = session.mono(POLICY).unwrap();
    assert_eq!(mono.find_class("Arena", "Player").unwrap(), Some(player));
    alive(&session, ticks);
    drop(mono);
    assert!(game.child_mut().try_wait().unwrap().is_none());
}

#[test]
fn scripts_and_lua_use_classes_by_name() {
    let Some((_game, session)) = start() else {
        return;
    };
    let lua = r#"
assert(monopipe == nil and LaunchMonoDataCollector() == 1)
assert(monopipe and not mono_isil2cpp())
local player = mono_findClass('Arena', 'Player')
assert(mono_class_getFullName(player) == 'Arena.Player')
assert(mono_findClass('Arena', 'Missing') == nil and mono_findMethod('Arena', 'Missing', 'x') == 0)
local offsets, static = {}, mono_class_getStaticFieldAddress(mono_enumDomains()[1], player)
for _, f in ipairs(mono_class_enumFields(player, true)) do offsets[f.name] = f end
assert(readInteger(static + offsets.coins.offset) == 77 and offsets.coins.isStatic)
local hero = readPointer(static + offsets.instance.offset)
assert(readFloat(hero + offsets.speed.offset) == 2.5)
assert(mono_string_readString(readPointer(hero + offsets.name.offset)) == 'hero')
local class, name = mono_object_getClass(hero)
assert(class == player and name == 'Player')
local found = false
for _, at in ipairs(mono_class_findInstancesOfClassListOnly(nil, player)) do found = found or at == hero end
assert(found, 'instance')
local spend = mono_findMethod('Arena', 'Player', 'Spend')
local types, names, result = mono_method_getSignature(spend)
assert(types == 'System.Int32' and names[1] == 'amount' and result == 'System.Int32')
local code = mono_compile_method(spend)
assert(getAddress('Player:Spend') == code and getAddress('Arena.Player:Spend+4') == code + 4)
local info = mono_getJitInfo(code + 3)
assert(info.method == spend and info.code_start == code)
assert(getAddressSafe('Player:Nothing') == nil)
local images = 0
for _, assembly in ipairs(mono_enumAssemblies()) do
  local image = mono_getImageFromAssembly(assembly)
  assert(#mono_image_get_name(image) > 0)
  images = images + 1
end
assert(images >= 2)
writeInteger(static + offsets.coins.offset, 500)
print('done')
"#;
    let table = format!("<CheatTable><LuaScript><![CDATA[{lua}]]></LuaScript></CheatTable>");
    let table = cheat_star::Table::parse(table).unwrap();
    let session = session.with_write_policy(POLICY);
    let run = table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&session),
            ..Default::default()
        })
        .unwrap();
    assert!(
        run.output.iter().any(|l| l.contains("done")),
        "{:?}",
        run.output
    );
}

/// A script like the templates of Cheat Engine, without any fixed address.
#[test]
fn a_script_hooks_a_method_by_name() {
    let Some((mut game, session)) = start() else {
        return;
    };
    let width = session.pointer_width().unwrap() as u32;
    let register = if width == 8 { "rax" } else { "eax" };
    let mut symbols = BTreeMap::new();
    let mut run = |script: &str, enable| {
        let done = run_aa_script_session(&session, script, enable, POLICY, &mut symbols);
        done.unwrap();
        symbols.get("counter").copied()
    };
    let code = session
        .mono(POLICY)
        .unwrap()
        .symbol("Player:Spend")
        .unwrap()
        .unwrap();
    let before = session.read_bytes(code, 32).unwrap();
    // Move whole instructions until the jump fits.
    let mut decoder = iced_x86::Decoder::new(width * 8, &before, 0);
    let mut moved = String::new();
    while decoder.position() < 5 {
        moved.push_str(&format!("  reassemble(target+{:X})\n", decoder.position()));
        let _ = decoder.decode();
    }
    let len = decoder.position();
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|b| format!("{b:02X} "))
            .collect::<String>()
    };
    let script = format!(
        "[ENABLE]
define(target,Arena.Player:Spend)
aobscanregion(found,Player:Spend,Player:Spend+20,{})
alloc(newmem,256,target)
label(counter)
registersymbol(counter)
newmem:
{moved}  push {register}
  mov {register},counter
  inc dword ptr [{register}]
  pop {register}
  jmp found+{len:X}
counter:
  dd 0
Arena.Player:Spend:
  jmp newmem
[DISABLE]
Arena.Player:Spend:
  db {}
unregistersymbol(counter)
dealloc(newmem)
",
        hex(&before[..8]),
        hex(&before[..5]),
    );
    let counter = run(&script, true).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(int(&session, counter) > 20, "{}", int(&session, counter));
    run(&script, false);
    assert_eq!(session.read_bytes(code, 32).unwrap(), before);
    assert!(game.child_mut().try_wait().unwrap().is_none());
}
