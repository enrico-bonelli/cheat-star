# Cheat Star · Roadmap

**Versione di riferimento — 0.8.0, 25 dicembre 2026** (consolidamento di Fase 2 Step 1–5, Fase 3 Step 6–9, watchpoint hardware multi-slot `DR0–DR3`, esecuzione opt-in degli script `.CT` in GUI e pacchettizzazione AppImage/sorgenti verificata offline). Cheat Star è una preview MIT per Linux x86_64. Questa pagina riassume il percorso verso la 1.0 e conserva le misure di ogni versione. La [pianificazione operativa](pianificazione.md) contiene le attività, le dipendenze, le prove di accettazione e le decisioni aperte.

**Obiettivo aperto — parità con Cheat Engine.** La [verifica della 0.7.2](#verifica-della-072) documenta la stabilizzazione iniziale; la [verifica della 0.8.0](#verifica-di-fase-2-fase-3-e-rilascio-080) registra le capacità live opt-in, la parità API Lua Step 9, i watchpoint multi-slot `DR0–DR3`, l’esecuzione desktop opt-in degli script `.CT` e la verifica end-to-end dei pacchetti `0.8.0`; il rapporto [ESITO-TEST-LIVE_WINE32-PROTON32-001.md](ESITO-TEST-LIVE_WINE32-PROTON32-001.md) documenta la diagnosi live su Wine32/Proton32 e il confronto x64. La [matrice](COMPATIBILITY-IT.md) distingue prove automatiche e limiti.

## Stato del progetto

- **Disponibile (live, desktop e CLI)**
  - Editor `.CT` XML lossless, organizzazione delle tabelle, scanner multi-regione in streaming (rimosso il tetto precedente da 4 MiB), supporto `pagemap` per spazi virtuali >4 GiB, ricerca AOB su moduli ELF32/64 e PE32/64 (`Session::modules`, `aob_scan_module`), Memory Browser con vista **Hex** e **Disassembly x86/x86-64 (`iced-x86` 1.22)** (`Follow target`, `Back`, copia, `NOP` opt-in).
  - Avvio diretto del bersaglio (`--launch` con Linux `PR_SET_CHILD_SUBREAPER` tramite `rustix` sicuro, `0` `unsafe`, per mantenere nella discendenza sotto `ptrace_scope=1` anche i figli WoW64/orfani del sottoalbero avviato; `reap_adopted` raccoglie solo zombie già terminati con `waitpid(Some(pid), NOHANG)` senza segnalare né terminare processi adottati vivi; non aggira Yama per processi esterni, namespace utente separati o target non-dumpable), **scrittura memoria live opt-in esplicita** (`AccessMode::ReadWrite`, default conservativo `WritePolicy::PrivateData` su `rw-p`, gestione `AccessError::PartialWrite`, formattazione `DisplayMode::Hex`/`Whole`, zero-padding stringhe), **Freeze live (`Freezer`)** su indirizzi e catene di puntatori mobili con barriere concorrenti, modifica live e `F2` hex/value edit nel Memory Viewer.
  - **Bridge Lua 5.3 live** (`Backend::Live`, `--run-lua --pid/--launch [--allow-write]` e comando JSONL `run_lua`) con `getOpenedProcessID()` reale, `AOBScanModule`, `AOBScanUnique`, `AOBScanModuleUnique`, `disassemble`, `getInstructionSize`, `splitDisassembledString`, `extended_stdlib` sicuro (`setmetatable`, `os.clock`, `bit32`), timeout cooperativo uniforme e budget cumulativo condiviso (`LiveBudget`).
  - **Pointer Scanner live e offline** (`src/scan/pointers.rs`, comandi JSONL `pointer_scan` / `pointer_rescan` / `pointer_add`, dialog GUI `PointerScanner`) con offset ≠ 0, radici su moduli statici ELF/PE, rescan cross-restart con ASLR ed export `.CT` `<Offsets>`.
  - **Auto Assembler nativo x86/x86-64 e code caves live (Step 7–8):** assemblatore puro Rust su `iced-x86` (`src/scan/asm.rs`, sostituzione inline **Assembla** nel Memory Browser), motore AA multi-pass (`src/compat/assembler/engine.rs`) con `define`, `aobscan`/`aobscanmodule`, `assert`, `readmem`, `reassemble`, `label`, `registersymbol`/`unregistersymbol`, `{$lua}`→AA, `alloc`/`globalalloc`/`dealloc` con dry-run a zero effetti collaterali (`autoAssembleCheck`) e rollback automatico su errore, e patch RIP-guarded atomiche (`WritePolicy::CodePatch`, JSONL `assemble`/`auto_assemble_check`/`auto_assemble`/`alloc`/`dealloc`, Lua `assemble`/`autoAssemble`/`autoAssembleCheck`/`allocateMemory`/`deAlloc`).
  - **Crate isolato `crates/cheat-star-ptrace` e watchpoint hardware multi-slot `DR0–DR3` (Step 8 + 0.8.0):** tutto il codice `unsafe` FFI (`libc` Linux-only) è confinato in `crates/cheat-star-ptrace` (`#![deny(unsafe_op_in_unsafe_fn)]`, `#![deny(clippy::undocumented_unsafe_blocks)]`), mentre il core `cheat-star` mantiene `#![forbid(unsafe_code)]` intatto al 100% (`0` `unsafe`). Include Stop-All multi-thread, selezione di un thread `CS == 0x33`, salvataggio/ripristino SUD Linux 6.4+, `mmap`/`munmap`/`mprotect` remoti ±2 GiB con `MAP_FIXED_NOREPLACE` e `PidGuard` mutuo-esclusivo operativi live su **Linux nativo, Wine x64 e Proton x64** (mentre su 32-bit WoW64 `Wine32`/`Proton32` `remote_mmap` restituisce `AccessError::Unsupported` lasciando intatti `guarded_code_patch` / `patchCode`), e watchpoint hardware multi-slot `DR0–DR3` (fino a 4 watchpoint simultanei in `cheat-star-ptrace`, `Session::watch_access_multi`, `Session::watch_access` e Lua `debug_setBreakpoint`, con `PTRACE_SEIZE` + `PTRACE_O_TRACECLONE`, risoluzione trap-RIP con `iced-x86`, JSONL `watch_start`/`watch_hits`/`watch_stop`, finestra desktop **Watchpoint hardware** «Trova cosa scrive/accede» con ispettore registri e **Apri nel disassemblatore**).
  - **Parità API Lua CE (Step 9), esecuzione opt-in `.CT` nella GUI (0.8.0) e VM Lua live persistente (Step 11):** convertitori `*ByteTable*`, `bAnd..bNot`, `patchCode`, `compareExchangeInteger`, `fullAccess`, `pause`/`unpause` con auto-resume RAII, `registerCustomTypeAutoAssembler` statico `iced-x86`, `debug_*Breakpoint*` multi-slot (`DR0–DR3`), audit sulle 17 tabelle portato a **14/17** tabelle con **0** irrisolte (da **50 → 18** chiamate irrisolte); nella GUI (`src/desktop/scripts.rs`) attivazione/disattivazione asincrona opt-in degli script `.CT` (`[ENABLE]`/`[DISABLE]` + `moActivateChildrenAsWell`/`moDeactivateChildrenAsWell`/`moHideChildren`/`moAlwaysHideChildren` con rollback automatico; inattivi all’apertura e azzerati su disconnessione/cambio processo/downgrade/ricaricamento) su **VM Lua 5.3 live persistente** (`PersistentLiveLua` in `src/lua/runtime/persistent.rs`, thread `cs-lua-live-<pid>`), che conserva globali, helper, `AddressList`, `disableInfo` e timer `createTimer` in tempo reale (pompati in modo non bloccante solo quando armati), con ponte UI agnostico `UiPrompt`/`UiAnswer`/`UiBridge` (`inputQuery`, `messageDialog`, `showSelectionList`, clipboard), sospensione del watchdog cooperativo durante l’input utente, log **Output Lua** nei Dettagli e cleanup garantito (`unpause` + detach watchpoint) su `shutdown()`/`Drop`.
  - **Pacchettizzazione `0.8.0` verificata offline:** `Cheat_Star-0.8.0-x86_64.AppImage` con soglia `<= GLIBC_2.36`, `THIRD-PARTY.txt` aggiornato (`iced-x86`, `rustix`, `epaint_default_fonts`), `cheat-star-0.8.0-source.tar.gz` verificato con `cargo metadata --offline --locked --no-deps` e compilazione/test puliti offline dall’archivio estratto.
  - Sicurezza di memoria del core: `#![forbid(unsafe_code)]` tuttora intatto al 100% in `src/lib.rs`, `src/main.rs` e `tests/fixtures/scan_target.rs` (`0` `unsafe`); `unsafe` confinato al solo crate isolato `crates/cheat-star-ptrace`.
- **Disponibile offline** — esecuzione esplicita di Lua da riga di comando su immagini di memoria, scritture simulate, timer, eventi, dipendenze e hotkey virtuali. Con `--local-data` Lua può leggere i dati locali delle voci selezionate. Le voci miste e solo AA supportano un sottoinsieme con `define`, `assert`, ricerca di pattern univoci e `db`, `dw`, `dd`, `dq` su immagine privata con simulazione esplicita.
- **Limiti attuali**
  - L’editor desktop non esegue script automaticamente all’apertura (richiede sessione scrivibile + opt-in esplicito **Consenti script**).
  - Restano fuori: speedhack, tabelle binarie/cifrate `.CETRAINER`, e la verifica live su giochi reali oltre alle fixture e su un secondo ambiente Linux pulito. Allocazione remota (`alloc`/`remote_mmap`/`remote_mprotect`/`remote_munmap`) e code caves Auto Assembler funzionano live su **Linux nativo, Wine x64 e Proton x64** (`CS == 0x33` + `SudGuard` + `MAP_FIXED_NOREPLACE`), mentre i target 32-bit WoW64 (`Wine32`/`Proton32`) restituiscono in modo pulito `AccessError::Unsupported` per `remote_mmap` continuando a supportare `guarded_code_patch` / `patchCode`.
  - **Wine32 / Proton32 live sbloccati e verificati PASS con `PR_SET_CHILD_SUBREAPER` (`rustix`, `0` `unsafe`)**: la causa diagnosticata in [ESITO-TEST-LIVE_WINE32-PROTON32-001.md](ESITO-TEST-LIVE_WINE32-PROTON32-001.md) (ri-parentamento WoW64 a `systemd --user` sotto `yama.ptrace_scope = 1`) è risolta nel sottoalbero avviato attivando `enable_subreaper()`. Sia **Wine32** (`wine-11.23`, `cs-score32.exe`) sia **Proton32** (`Proton Experimental 11.0-20261221`, `0x401000: push ebp`) sono verificati **PASS** completi (`Verified 32-bit pointer width`, disassemblaggio PE32 `push ebp`, modulo PE32 `size 0x5000` + AOB, pointer scan/rescan `["cs-score32.exe"+3004]+0`, bridge Lua live RO/RW) insieme a **Wine x64** e **Proton x64**. Il meccanismo vale esclusivamente per i discendenti del sottoalbero avviato da Cheat Star e non aggira Yama per processi avviati esternamente, namespace utente separati o target non-dumpable.

## Tappe e criteri di verifica

La 1.0 punta a un flusso completo sulle tabelle dichiarate compatibili. Il [perimetro della 1.0](pianificazione.md#perimetro-della-10) distingue le capacità già verificate live, i passi ancora in corso e le richieste escluse. Le versioni e fasi indicano l’ordine effettivo e proposto. Ogni fase si chiude con prove ripetibili.

| Versione / Fase | Obiettivo | Quando considerarlo completato |
|---|---|---|
| 0.1.28–0.1.32 · completata | Identità delle voci, eventi e dipendenze Lua | ID duplicati selezionabili senza ambiguità. Test ripetibili per chiamate annidate, veto, errore, disattivazione e riattivazione, senza callback residue. |
| 0.1.33–0.1.38 · conclusa | Diagnostica degli script misti | Esiti separati per analisi, compilazione e disponibilità delle funzioni. |
| 0.1.39 · completata | Correttezza dello scanner, XML e build CLI | Regressioni numeriche coperte, schede Lua indipendenti e test superati anche senza GUI. |
| 0.1.40 · completata | Letture ripetibili senza gioco | Anteprime numeriche e catena di puntatori confrontate tra immagine e figlio. Test di annullamento, intervalli mancanti e uscita. |
| 0.1.41 · completata | Parità dei filtri numerici | Stessi indirizzi e valori attesi sui dati comuni. Differenze di tipo esplicite e prime misure del costo per scansione. |
| 0.1.42–0.1.44 · completata | Lettura condivisa, ricerche e prestazioni | Un contratto per immagini e sessioni. AOB, testo, intervalli e arrotondamenti verificati sul figlio. Costi e annullamento misurati. |
| 0.2.x–0.7.x · base 0.7.2 | Stabilizzazione lettura, `.CT`, Lua/AA offline, matrice e flussi desktop/CLI | Baseline 0.7.2 documentata sotto; parità operativa con Cheat Engine proseguita in Fase 2 e Fase 3. |
| Fase 2 · completata (Step 1–5) | Capacità live opt-in (scrittura, Freeze, moduli, Lua live, Pointer Scanner) | **Step 1**: `--launch`, `AccessMode::ReadWrite` opt-in, `WritePolicy::PrivateData`, `Session::write_*`, JSONL `write`. **Step 2**: `Freezer` concorrente con barriere, modifica live e `F2` hex/value edit nel Memory Viewer. **Step 3**: parser ELF32/64 e PE32/64 (`Session::modules`), streaming multi-regione `Session::query` / `aob_scan_module` senza tetto 4 MiB. **Step 4**: bridge Lua 5.3 live (`Backend::Live`, `--run-lua`, `run_lua`, `AOBScanUnique`, `bit32`, timeout cooperativo, `LiveBudget`). **Step 5**: Pointer Scanner live/offline con offset ≠ 0, radici statiche ELF/PE, rescan cross-restart ASLR, export `.CT` `<Offsets>`, GUI `PointerScanner`. |
| Fase 3 · Step 6 + Subreaper completati | Disassembler x86/x86-64 (`iced-x86` 1.22) e `PR_SET_CHILD_SUBREAPER` sicuro (`rustix` 1.1.6, `0` `unsafe`) | Vista Disassembly nel Memory Browser (`Follow target`, `Back`, copia, `NOP` opt-in), comando JSONL `disassemble`, API Lua `disassemble`/`getInstructionSize`/`splitDisassembledString`, `enable_subreaper`/`is_subreaper`/`reap_adopted` zombie-only su `--launch` e `tests/windows_child.rs`: verificati **PASS** live su Linux nativo, Wine x64, **Wine32**, Proton x64 e **Proton32**. |
| Fase 3 · Step 7 completato | Auto Assembler nativo x86/x86-64 | Assemblatore puro Rust (`src/scan/asm.rs`, `iced-x86`), motore AA multi-pass (`src/compat/assembler/engine.rs`) con `{$lua}`→AA, `autoAssemble`/`autoAssembleCheck`, `WritePolicy::CodePatch` opt-in, JSONL `assemble`/`auto_assemble*` e sostituzione inline **Assembla** nel Memory Browser, con `#![forbid(unsafe_code)]` intatto. |
| Fase 3 · Step 8 completato | Crate Linux `ptrace` isolato, code caves e HW watchpoints | Crate isolato `crates/cheat-star-ptrace` (`unsafe` confinato, core sempre `#![forbid(unsafe_code)]`) per `PTRACE_SEIZE`/Stop-All/SUD Linux 6.4+, `remote_mmap`/`munmap`/`mprotect` ±2 GiB, `guarded_code_patch` RIP-checked, AA `alloc`/`globalalloc`/`dealloc` con dry-run a zero effetti collaterali e rollback, Lua `allocateMemory`/`deAlloc`, JSONL `alloc`/`dealloc`/`watch_*`, e HW watchpoints `DR0–DR3` (`PTRACE_O_TRACECLONE`, GUI **Watchpoint hardware** «Trova cosa scrive/accede»). |
| 0.8.0 · completata | Consolidamento Step 9, multi-slot `DR0–DR3`, script GUI opt-in e pacchettizzazione | Parità API Lua CE Step 9 (14/17 tabelle a 0 irrisolte, 50 → 18 chiamate irrisolte), watchpoint hardware multi-slot `DR0–DR3` (fino a 4 simultanei in `cheat-star-ptrace`, `Session::watch_access_multi` e Lua `debug_setBreakpoint`), esecuzione opt-in `.CT` nella GUI (`[ENABLE]`/`[DISABLE]` e opzioni di gruppo con rollback), AppImage `0.8.0` (`<= GLIBC_2.36`, `THIRD-PARTY.txt` con `iced-x86`/`rustix`) e verifica pulita offline dell’archivio sorgente. |
| Step 11 · completato | VM Lua live persistente, timer reali e ponte modali/clipboard GUI | `PersistentLiveLua` (`src/lua/runtime/persistent.rs`) con stato condiviso tra `<LuaScript>` e più voci `[ENABLE]`/`[DISABLE]`, timer `createTimer` in tempo reale con recupero errori, ponte `UiPrompt`/`UiAnswer`/`UiBridge` con pausa del timeout durante i dialoghi utente, modali `egui` (`inputQuery`, `messageDialog`, `showSelectionList`), clipboard, log **Output Lua** nell’Inspector e test di regressione (`tests/lua_persistent.rs`, `src/desktop/scripts.rs`). |
| Step 12 · completato | Ergonomia GUI desktop, barra di sessione live e consenso rapido 1-clic | Collegamento immediato `ReadOnly` alla selezione del processo (con **Riconnetti** su errore), barra di sessione sempre visibile con **Browser memoria** (indirizzo iniziale leggibile/eseguibile automatico), **Abilita scritture** e **Consenti script**, modale di consenso rapido 1-clic per modifica/blocco valori e attivazione script senza mai alterare i default sicuri, fix hit-testing casella `[ ]` disgiunta dal corpo riga, menu contestuali completi e test headless `egui` a `760×480`. |
| 0.8.x · successiva | Prove sul campo e secondo ambiente Linux | Secondo ambiente Linux pulito, prove su giochi reali oltre alle fixture, eventuale adattatore MCP `stdio` opzionale (read-only / PID-scoped) post-core. |
| 0.9.x | Beta e candidata al rilascio | Prove di aggiornamento e rimozione, segnalazioni classificate, difetti bloccanti risolti e candidata riprovata. |
| 1.0 | Prima versione stabile | Matrice verificata, nessun blocco aperto, pacchetti verificati e limiti pubblicati. |

## Registro delle misure

Campione locale di **17 tabelle**. Il campo storico `aa_records` comprende 419 record con script, suddivisi in 310 con solo Lua, 83 misti e 26 con solo AA. La serie misura l’analisi degli script. Non esiste un esecutore AA nativo. Le tabelle di terzi restano fuori dai pacchetti. La serie distingue i controlli statici dai test di esecuzione su esempi controllati.

| Indicatore | 0.1.27 | 0.1.28 | 0.1.29 | 0.1.30 | 0.1.31 | 0.1.32 | 0.1.33 | 0.1.34 | 0.1.35 | 0.1.36 | 0.1.37 | 0.1.38 | 0.1.39 | 0.1.40 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Test automatici superati | 314 | 322 | 328 | 338 | 350 | 355 | 363 | 371 | 381 | 392 | 398 | 406 | 414 | 421 |
| Test live esclusi | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 |
| Blocchi Lua compilati senza errori | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 | 755 / 755 |
| Chiamate globali dirette non risolte | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 | 56 / 5.696 |
| Nomi Lua non risolti | 27 | 27 | 27 | 27 | 27 | 27 | 27 | 27 | 27 | 27 | 27 | 27 | 27 | 27 |
| Chiamate ad API virtuali | 87 | 87 | 87 | 87 | 87 | 87 | 87 | 87 | 87 | 87 | 87 | 87 | 87 | 87 |
| Record con script parziali nell’analisi AA | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 | 62 / 419 |
| Record misti parziali nell’analisi statica | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 | 37 / 83 |
| Record misti preparati singolarmente | — | — | — | — | — | — | 1 / 83 | 1 / 83 | 1 / 83 | 1 / 83 | 1 / 83 | 1 / 83 | 1 / 83 | 1 / 83 |
| Modelli di dati locali pronti tra le voci candidate | — | — | — | — | — | — | — | — | 13 / 13 | 13 / 13 | 13 / 13 | 13 / 13 | 13 / 13 | 13 / 13 |
| Voci compilate con dati locali tra i modelli pronti | — | — | — | — | — | — | — | — | — | — | 13 / 13 | 13 / 13 | 13 / 13 | 13 / 13 |
| Voci miste preparate in almeno una modalità | — | — | — | — | — | — | — | — | — | — | 14 / 83 | 14 / 83 | 14 / 83 | 14 / 83 |
| Chiamate a funzioni disponibili nelle voci con dati locali | — | — | — | — | — | — | — | — | — | — | — | 320 / 409 | 320 / 409 | 320 / 409 |
| Hotkey XML che superano il controllo preliminare | 37 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 | 44 / 53 |

La 0.1.28 distingue tutte le **10 associazioni con ID duplicato** tramite `ID@INDICE`. Sette passano il controllo e tre incontrano un secondo limite AA. In totale restano nove associazioni bloccate. L’indice parte da zero e segue l’ordine delle voci all’apertura. Dopo una modifica strutturale, rigenerare i selettori con `--check-hotkeys`.

### Diagnosi delle nove associazioni nella 0.1.29

Il traguardo della 0.1.29 è completato. Il motore identifica la prima operazione AA respinta per tutte le nove associazioni. Sei nuovi test usano XML sintetico e coprono anche ID duplicati, più hotkey per voce, commenti, fasi e direttive malformate.

| Prima operazione respinta | Fase | Associazioni | Blocchi Lua nella voce |
|---|---|---:|---|
| `aobscanmodule` | `Enable` | 8 | Nessuno |
| `alloc` | `Enable` | 1 | Uno |

Il supporto di esecuzione rimane invariato. Otto voci sono esclusivamente AA e una è mista. Per trovare le righe nel proprio file usare `--check-hotkeys`. Il campo `owners[].aa_blocker` identifica selettore, fase, riga a partire da 1, operazione, motivo e numero di blocchi Lua non vuoti. Il campo `aa_blockers` aggrega le associazioni per prima operazione respinta. L’analisi statica di una direttiva e la sua esecuzione sono verifiche distinte.

Un controllo positivo indica che il motore può preparare la voce con le opzioni richieste. Indirizzi, risultati delle callback e comportamento durante una partita richiedono prove separate. Il numero di chiamate riconosciute da solo non misura la compatibilità di una tabella.

### Cicli di attivazione nella 0.1.30

Il traguardo della 0.1.30 è completato. Dieci [test di regressione](tests/lua_cycles.rs) verificano la sequenza degli eventi con due attivazioni, dipendenze annidate, veto e riattivazione durante una callback. Le registrazioni di una voce terminano con il suo ciclo. Un tentativo di avvio respinto perde le nuove registrazioni, mentre una disattivazione respinta mantiene attiva la voce.

Nella verifica dei pacchetti la prima attivazione termina prima della scadenza del timer. Solo il secondo ciclo riceve il clic e il proprio timer al millisecondo 3. La sequenza attesa è `start 1 → stop 1 → start 2 → click 2 → tick 2 3 → stop 2`. Le 17 tabelle producono gli stessi risultati statici della 0.1.29.

### Diagnostica delle callback nella 0.1.31

Dodici [test di regressione](tests/lua_diagnostics.rs) coprono gli errori annidati e il riavvio della sessione. Nella prova con due voci di ID 41 il timer della voce `41@0` attiva al millisecondo 7 una hotkey della voce `41@1`. Il messaggio distingue i due gestori e conserva l’orario iniziale anche se la seconda callback fa avanzare l’orologio virtuale.

La prova sul pacchetto simula due errori durante il rilascio di `41@1`. Il messaggio indica prima il blocco `Disable` alla riga 6, poi l’errore di `onMemRecPostExecute`. Le misure statiche sulle 17 tabelle rimangono invariate rispetto alla 0.1.30. I sette test live restano esclusi.

### Verifica integrata nella 0.1.32

La prima tappa si chiude con cinque [prove di integrazione](tests/lua_matrix.rs). La [tabella sintetica](tests/fixtures/lifecycle.xml) contiene tre voci con ID 41. Dopo un veto all’avvio e uno all’arresto, il test inverte l’ordine visibile delle due dipendenze e le riattiva. Gli indici del registro e della diagnosi dei cicli restano quelli iniziali.

| Tempo virtuale | Risultato atteso |
|---|---|
| 4 ms | Il rilascio anticipato di `41@2` fallisce. La causa precede l’errore della notifica finale. |
| 5 ms | Il timer del secondo ciclo scatta una sola volta. Dopo 8 cambi di stato delle dipendenze tutte e tre le voci sono inattive. |
| 6 ms | Un timer attiva una hotkey virtuale e il motore segnala il ciclo `41@1 → 41@2 → 41@1`. |

La build confronta i risultati della libreria Rust, della riga di comando e dell’AppImage nella sequenza `5, 4, 6, 4, 6, 5`. Il confronto include l’intero JSON oppure il messaggio di errore con la traccia Lua. La tabella di partenza rimane invariata. Le 17 tabelle mantengono le stesse misure statiche della 0.1.31. I sette test live restano esclusi.

### Script misti nella 0.1.33

Il nuovo controllo `--check-mixed` distingue il primo problema dell’analisi statica dalla prima operazione che il motore Lua rifiuta durante la preparazione. Il campione contiene 83 voci miste distribuite su 8 delle 17 tabelle. Ogni voce conta una volta, anche quando ha più hotkey. Il trattino nella serie storica indica che la misura non era disponibile.

| Copertura statica | Voci | Preparate | Primo rifiuto `alloc` | `origin` | `registersymbol` |
|---|---:|---:|---:|---:|---:|
| Parziale | 37 | 0 | 34 | 3 | 0 |
| Senza errori o operazioni sconosciute | 46 | 1 | 14 | 30 | 1 |
| **Totale** | **83** | **1** | **48** | **33** | **1** |

In tutti i 37 casi parziali la preparazione si ferma nella fase `Enable` prima della prima riga segnalata dall’analizzatore. `origin` identifica una riga che imposta l’indirizzo o l’etichetta di partenza. I primi limiti statici più frequenti sono `pushfq` (11), `add` (7) e `push` (4). Il numero di blocchi Lua compilabili resta 755 su 755. La preparazione riguarda una sola voce alla volta e non prova l’esecuzione di una tabella.

Nel rapporto JSON consultare `mixed_summary` per il riepilogo e `tables[].mixed_check.records[]` per il selettore, la fase, la riga e il motivo di ogni esito. Gli [otto test sintetici](tests/lua_mixed.rs) includono errori individuati a fine analisi, ID duplicati e blocchi Lua non validi. Il runtime continua ad accettare soltanto `define` e `assert` tra le direttive AA.

### Dichiarazioni locali nella 0.1.34

Il controllo `--check-mixed` ha esaminato i 48 record che il motore rifiuta inizialmente su `alloc`. Anche considerando già verificate tutte le dichiarazioni locali `alloc` riconosciute, ciascuna voce presenta una seconda operazione incompatibile. Questa simulazione riguarda solo la diagnosi AA. Il risultato della preparazione rimane 1 su 83.

| Categoria | Voci | Segue `label` | Segue `registersymbol` | Segue `origin` |
|---|---:|---:|---:|---:|
| Mnemonici di istruzioni native riconosciuti | 34 | 31 | 2 | 1 |
| Dati collocabili entro i limiti locali | 12 | 11 | 1 | 0 |
| Sole dichiarazioni | 1 | 0 | 1 | 0 |
| Posizioni o simboli irrisolti | 1 | 1 | 0 | 0 |
| **Totale** | **48** | **43** | **4** | **1** |

Le 93 dichiarazioni locali indicano complessivamente 4.820.176 byte. Per 91 dichiarazioni c’è un rilascio esplicito. Le due rimanenti sono nella stessa voce. Il controllo AA non verifica eventuali rilasci eseguiti da Lua. Su 863 righe di dati, 108 hanno una collocazione locale verificata e 755 non hanno una posizione locale determinabile. Il riconoscimento delle istruzioni native si basa su un insieme di mnemonici ed è indicativo.

Consultare `mixed_summary.allocations` per i totali e `allocation_review` nelle singole voci per dimensioni, rilascio, simboli e secondo ostacolo. Gli [otto test sintetici](tests/lua_allocations.rs) coprono anche gli indirizzi fuori limite, gli ID duplicati e le dipendenze ambigue. Il campione di 17 tabelle resta invariato.

### Memoria locale nella 0.1.35

Il modello Rust copre tutte le 13 voci candidate della 0.1.34. Dodici contengono dati iniziali, una contiene solo dichiarazioni. Il campione comprende 25.296 byte dichiarati, 288 byte inizializzati da 48 interi e 34 simboli esportati. Le altre 35 voci bloccate da `alloc` restano escluse per istruzioni native o riferimenti irrisolti.

L’[esempio Rust](examples/local_memory.rs) verifica l’isolamento di due attivazioni, il rilascio e il ripristino in una terza attivazione. I 34 simboli hanno superato la verifica. I [dieci test sintetici](tests/lua_local_memory.rs) includono anche valori in virgola mobile, accessi fuori limite, sovrapposizioni e ID duplicati. Ogni modello ha un limite di 1 MiB. I byte privi di inizializzatore partono da zero.

`mixed_summary.local_models` riepiloga i risultati. Il campo `local_model` di ciascuna voce mostra dimensioni e posizioni dei simboli oppure la causa di esclusione dal modello per una voce candidata. Nessuno script del campione è stato eseguito. La preparazione Lua delle voci miste resta 1 su 83.

### Lettura locale da Lua nella 0.1.36

L’opzione `--local-data` abilita le letture per singola voce. Nel [caso sintetico](tests/fixtures/local-data.xml) il motore legge i due interi attesi. Gli [11 nuovi test](tests/lua_local_data.rs) verificano anche i tipi numerici, le letture ai margini, i nomi privati, i selettori duplicati e le callback. Una callback che disattiva e riattiva la propria voce perde l’accesso ai dati del ciclo precedente. La nuova attivazione riceve una copia distinta.

Il campione di 17 tabelle conserva 13 modelli pronti e 34 simboli verificati in Rust. Il controllo predefinito prepara ancora 1 voce mista su 83. Il nuovo percorso di esecuzione è stato provato solo con XML sintetico. La disponibilità del modello da sola non garantisce la compatibilità dello script Lua.

### Controllo preliminare con dati locali nella 0.1.37

`--check-mixed TABELLA.CT --local-data` prepara ciascuna voce candidata come radice singola e compila i blocchi Lua senza eseguirli. Le **13 voci su 13** con modello pronto superano la prova, per un totale di 26 blocchi. Undici appartengono a una tabella CK3 e le altre due a due varianti Linux della stessa famiglia. Nessuna delle tre tabelle presenta errori di compilazione nell’inizializzatore.

| Esito sulle 83 voci miste | Voci |
|---|---:|
| Preparate in modalità predefinita | 1 |
| Preparate in più con dati locali | 13 |
| Escluse dopo `alloc` per istruzioni native | 34 |
| Escluse dopo `alloc` per riferimenti irrisolti | 1 |
| Primo rifiuto su `origin` | 33 |
| Primo rifiuto su `registersymbol` | 1 |

Il rapporto distingue `preflight` e `local_preflight`. La somma dei due gruppi disgiunti compare in `totals.mixed_prepared_either`. Il campo `mixed_summary.local_preflight` indica esiti, errori Lua e blocchi preparati. Le 14 voci sono state verificate singolarmente. La prova non conferma la disponibilità delle funzioni chiamate, l’esecuzione degli script o la possibilità di attivare insieme le voci.

I [sei nuovi test](tests/lua_mixed.rs) controllano anche la separazione fra errori dell’inizializzatore e della fase di disattivazione, gli ID duplicati, i limiti per radice e la stabilità del rapporto predefinito.

### Inventario delle chiamate locali nella 0.1.38

Il controllo `--check-mixed TABELLA.CT --local-data` ha rilevato **409 punti di chiamata globale diretta** nei 26 blocchi Lua delle 13 voci candidate. Si tratta di 27 nomi distinti. Dodici voci contengono chiamate dirette e tutte e dodici citano almeno una funzione di scrittura. La tredicesima non contiene chiamate globali dirette rilevabili. Il campione comprende tre tabelle della famiglia CK3 e nessuno script è stato eseguito.

| Categoria | Punti di chiamata | Voci interessate |
|---|---:|---:|
| Funzioni offline | 153 | 10 |
| Letture disponibili sui dati locali | 167 | 12 |
| Scritture che richiedono la simulazione su immagine | 86 | 12 |
| Lettura `readString` che richiede un’immagine | 1 | 1 |
| Funzione `CK3_NameLists` irrisolta nella voce | 2 | 2 |

Il motore espone funzioni per 320 dei 409 punti. La disponibilità del nome non garantisce che l’argomento sia un simbolo locale valido. I conteggi includono le callback e i rami condizionali. La stessa voce può comparire in più categorie.

Le due chiamate a `CK3_NameLists` usano un nome assegnato altrove nella stessa tabella. `mixed_summary.local_api.assigned_elsewhere` segnala questi casi come sottoinsieme dei nomi irrisolti. La disponibilità dell’assegnazione al momento della chiamata resta da verificare. Gli [otto nuovi test](tests/lua_local_data.rs) coprono anche le funzioni locali omonime, i limiti degli esempi e le diagnosi di compilazione.

### Correzione di rotta nella 0.1.39

- **Scanner.** Tre prove hanno riprodotto i difetti della 0.1.38. Le ricerche esatte riconoscono entrambi i segni dello zero nei float e nei double, conservando i byte originali per il confronto successivo. La parte intera usa la scala del tipo. La prima scansione numerica legge direttamente il blocco se non ci sono byte residui. La velocità non è ancora stata misurata.
- **XML e Lua.** Il parser legge `LuaScriptEntry` e `Options`. Le schede condividono le globali e mantengono le locali separate. Tutte le schede vengono compilate prima dell’avvio esplicito. Le opzioni di attivazione dei figli restano metadati. I [test sintetici](tests/table_tabs.rs) verificano anche il salvataggio senza perdita di dati.
- **Build.** Il comando `bash packaging/check.sh` verifica entrambe le configurazioni. La suite completa supera 414 test e ne esclude 7 legati al profilo di gioco allora incluso. Il sottoinsieme senza GUI supera 362 test e ne esclude 5. I totali non vanno sommati. Il test automatico `scan_child_game` usa già un processo figlio controllato e verifica anche la scadenza del monitor.
- **Limiti.** Il motore offline e la lettura Linux hanno ancora percorsi distinti. La configurazione predefinita dello scanner rimane `rw-p`. Scrittura su processi, freeze, debugger e assembler nativo restano fuori dalle capacità dichiarate. Il nuovo confine di build consente di provare il motore senza dipendenze grafiche. La suddivisione in crate separati verrà valutata dopo le prove di parità.

### Processo di prova nella 0.1.40

- Il [binario di prova](tests/fixtures/scan_target.rs) sostituisce il precedente test con figlio incorporato. La [suite Linux](tests/linux_child.rs) comprende sette test con figlio e uno su un’immagine sparsa. I test del profilo di gioco erano separati. La suite completa supera 421 test e ne esclude 7, quella senza GUI ne supera 369 e ne esclude 5.
- `MemoryImage` e la sessione Linux condividono la logica di lettura delle pagine e di risoluzione delle voci monitorate. I confronti coprono tipi numerici, zeri con segno e cambio del puntatore intermedio. I test Linux verificano anche le ricerche testuali, l’allineamento, le variazioni di valore e la riapertura di una voce XML.
- La pagina reale `r--p` resta esclusa dal visualizzatore Linux. Le mappe `rw-s` e `rwxp` sono simulate nei test unitari. Il pattern di byte viene controllato nel visualizzatore. La ricerca AOB live resta fuori da questa versione.
- Dieci esecuzioni locali dei soli otto test in modalità release senza GUI, con un thread di test e compilazione esclusa, hanno richiesto una mediana di 51,3 ms. Il picco RSS rilevato con `RUSAGE_CHILDREN` è stato di 15.216 KiB. La misura include l’avvio dei processi e non stima il costo di una scansione su un gioco.
- I rapporti sulle 17 tabelle sono invariati rispetto alla 0.1.39, salvo la versione.

## Verifica della 0.7.0

Motore `c2673fb`, 24 dicembre 2026. La [matrice di compatibilità](COMPATIBILITY-IT.md) e le [istruzioni per le sessioni](GUIDA.md#scorciatoie-e-sessioni) accompagnano il codice.

- `bash packaging/check.sh` ha superato 439 test con GUI e 386 senza, con ampia sovrapposizione. La suite Linux in release senza GUI ha superato 14 casi. Dei 10 test esclusi nella prima configurazione e 7 nella seconda, le due misure e la prova grafica (solo GUI) sono state eseguite a parte. Restano esclusi i test live del profilo di gioco, 7 con GUI e 5 senza.
- `bash packaging/desktop-check.sh` ha superato 4 combinazioni su 4 di lingua e backend con eventi da tastiera simulati, KWin virtuale e figlio reale. Restano da verificare manualmente selettore del desktop e tastiera fisica.
- Il campione della 0.1.40 mantiene gli stessi conteggi. Su 17 tabelle, 1.754 voci, 755/755 blocchi Lua compilati, 14/83 miste preparabili (una standard e 13 con dati locali), 34 simboli locali e 44/53 hotkey preparabili. La prova di modifica e riapertura ha verificato l’XML in memoria. Gli script di terzi non sono stati eseguiti.
- Due regressioni hanno ora casi minimi. Una pagina accorciata di 1.023 parole conservava risultati fuori intervallo. Il riuso richiede ora la stessa lunghezza. Un gruppo con sola disattivazione chiedeva permessi per figli già inattivi, impedendo la preparazione di alcuni dati locali. Il controllo si applica ai figli da attivare.

### Prestazioni di scansione

Confronto fra `cad8467` con il solo banco di misura e `c2673fb`. Core i7-12700KF, 62 GiB RAM, Linux x86_64 7.3.9-arch1-1, Rust 1.100.1, release senza GUI, un thread di test, tmpfs. Una prova di riscaldamento e dieci misure per caso. Ogni cella indica mediana [minimo–massimo]. I tempi sono in µs salvo dove indicato. Compilazione esclusa.

Prima ricerca allineata `u32` su parole di quattro byte 07, con la prima parola di quattro byte 08. Ricerca esatta di 09 ripetuto (assente), 08 (un risultato) o 07 (tutte le parole tranne una), poi `Unchanged`. La stima degli snapshot è uguale nelle due versioni. Il picco RSS del processo di test è passato da 84.880 a 85.032 KiB. Il riuso delle pagine migliora l’affinamento denso a 16 e 64 MiB oltre la dispersione delle prove. Sul caso piccolo gli intervalli si sovrappongono.

| Byte della sorgente | Densità | Ricerca iniziale, base | Ricerca iniziale, 0.7.0 | Affinamento prima | Affinamento dopo | Snapshot in byte |
|---:|---|---:|---:|---:|---:|---:|
| 1048576 | assente | 191 [104–194] | 160 [146–335] | 0 [0–3] | 0 [0–4] | 0 |
| 1048576 | raro | 101 [99–104] | 173 [161–189] | 0 [0–0] | 1 [1–1] | 320 |
| 1048576 | denso | 2194 [2078–2794] | 2139 [2088–2836] | 3812 [3531–4162] | 3631 [3501–4168] | 20971520 |
| 16777216 | assente | 1898 [1861–1947] | 1735 [1724–1781] | 1 [0–1] | 1 [0–1] | 0 |
| 16777216 | raro | 1913 [1867–2079] | 1786 [1718–1938] | 1 [1–2] | 1 [1–1] | 320 |
| 16777216 | denso | 15971 [15486–17300] | 15649 [15213–16936] | 34015 [33450–35185] | 22187 [21478–23920] | 38731776 |
| 67108864 | assente | 10697 [10562–11079] | 9979 [9893–10096] | 2 [2–3] | 1 [1–2] | 0 |
| 67108864 | raro | 10816 [10595–11082] | 10003 [9962–10220] | 3 [2–3] | 2 [2–3] | 320 |
| 67108864 | denso | 36040 [35914–36253] | 34342 [33867–34690] | 90260 [89986–90585] | 27936 [27816–28162] | 154927104 |

Nella prima serie con un solo risultato su 1 MiB la ricerca è salita da 101 a 173 µs. Ripetendo il protocollo sulla 0.7.0 si sono misurati 95 µs [95–105] nello stesso caso e 28.098 µs [27.840–28.299] nell’affinamento denso da 64 MiB. Il rallentamento sul caso piccolo non si è riprodotto.

L’annullamento misura il tempo dalla richiesta al ritorno del motore al termine del primo blocco di 256 KiB. La latenza dei comandi grafici è esclusa.

| Byte | Lettura prima | Lettura dopo | Annullamento prima, ns | Annullamento dopo, ns |
|---:|---:|---:|---:|---:|
| 1048576 | 60 [60–119] | 84 [69–122] | 64 [59–154] | 97 [85–300] |
| 16777216 | 1159 [1000–1456] | 871 [772–1195] | 136 [60–186] | 108 [58–408] |
| 67108864 | 6987 [6826–7380] | 6324 [6212–6485] | 443 [341–625] | 324 [214–506] |

Sul figlio di prova della 0.7.0, in µs, avvio e collegamento 2617 [2124–4221], mappe 43 [31–75], prima ricerca 150 [113–241], affinamento 50 [33–77]. I risultati riguardano il carico sintetico locale.

```bash
TMPDIR=/dev/shm cargo test --locked --release --no-default-features --lib measure_snapshots -- --ignored --nocapture --test-threads=1
cargo test --locked --release --no-default-features --test linux_child child_timing -- --ignored --nocapture --test-threads=1
```

## Verifica della 0.7.1

Motore `3111506`, 24 dicembre 2026. La [matrice](COMPATIBILITY-IT.md) riporta i casi, gli esiti e le prove escluse. Le [istruzioni di verifica](RELEASE.md#checking-the-080-changes) includono le dipendenze per i controlli grafici e Windows.

- `bash packaging/check.sh` ha superato formattazione e Clippy, 452 test con GUI, 396 senza GUI e 15 nella suite Linux in release. Le configurazioni si sovrappongono. Le esclusioni ordinarie sono 12 con GUI e 4 senza. Le due misure, i due test Windows e il flusso grafico sono stati eseguiti separatamente. I sette casi che richiedono una partita aperta restano non provati.
- Ripetuti i confronti su 17 tabelle e 1.754 voci, con impronta e conteggi della 0.7.0 invariati. [Copie fisiche e modifica](examples/check.rs) su 17/17 file. Individuati 27 gruppi con indirizzo da distinguere dalle letture singole. Il rapporto per voce indica 316 gruppi in totale.
- Due cicli per campo sul figlio Linux, con riposizionamento e riavvio. [Wine e Proton](tests/windows_child.rs) hanno letto entrambi i cicli del figlio Windows x64. Nel [caso di regressione](tests/lua_matrix.rs) un veto lasciava attivo un discendente se il genitore intermedio prevedeva solo l’attivazione. Il ripristino segue ora l’ordine inverso delle transizioni realmente eseguite.
- Desktop in italiano e inglese, 4/4 casi su Wayland e XWayland, 2/2 su Xvfb e 4/4 col portale GTK. Verificati perdita e sostituzione del processo, seconda ricerca e salvataggio del documento recuperato. Controllo manuale e giochi reali esclusi.
- Con i comandi e il carico della 0.7.0, l’affinamento denso di 64 MiB ha richiesto 28.323 µs [28.045–29.446] e il processo di misura ha raggiunto 84.276 KiB di RSS. Sul figlio, in µs, avvio e collegamento 2569 [2063–2857], mappe 35 [21–38], ricerca 134 [65–155], affinamento 43 [23–49]. Le misure sono locali.

## Verifica della 0.7.2

La revisione del 24 dicembre riapre le tappe 0.2.x–0.7.x rispetto alla parità operativa con Cheat Engine. I risultati storici riguardano il perimetro di ciascuna prova.

- Le [regressioni](tests/stabilization.rs) coprono frazioni, interi con segno in esadecimale, UTF-8 e UTF-16, converter personalizzati, gruppi con veto, simboli su immagine, audit e conservazione di `ShowAsHex`.
- Il controllo della copia passa dal serializzatore XML, dal disco e dalla riapertura. Sullo stesso campione di 17 tabelle, 24 voci prima classificate come dipendenti da un’immagine risultano bloccate. L’audit conta 5.797 chiamate, di cui 59 irrisolte. Compilati 755 blocchi, preparate 14 voci miste su 83. Nessuno script del campione è stato eseguito.
- Il figlio Linux verifica `+X`, protezioni e una scansione `Unknown` con 5 GiB virtuali usando `pagemap`. Wine e Proton x64 verificano ricerca, puntatore e uscita. Su x86 le intestazioni compilate sono verificate, mentre il processo ha negato l’accesso.
- Desktop, CLI e profilo opzionale hanno build distinte. I test X11 usano la consegna di eventi sul display privato. Per le differenze fra ambienti vedere la [matrice](COMPATIBILITY-IT.md).
- Il protocollo cooperativo è confinato ai test. L’interfaccia pubblica non espone i campi del figlio. La simulazione di Lua resta separata dal processo.

### Verifica delle correzioni successive a `46d8563`

- Su 17 tabelle e 1.754 voci il [controllo per voce](packaging/matrix.py) conferma 13 modelli locali preparabili su 48 voci con `alloc` iniziale. Le altre 35 passano tra le 82 voci bloccate. Il rapporto statico complessivo resta identico. Nessuno script del campione è stato eseguito.
- Le [prove su Linux](tests/linux_child.rs) verificano una riserva sparsa di 2 GiB con limite di 512 MiB e una di 5 GiB con limite di 64 MiB. Due mappature dello stesso file, privata e condivisa, conservano entrambe il valore cercato anche quando `pagemap` le indica inizialmente assenti. La [regressione sulla cronologia](src/scan/tests.rs) controlla che `Unchanged` conservi la stima del primo snapshot con una pagina non nulla seguita da pagine a zero.
- `packaging/check.sh` ha superato formattazione e Clippy. Sono passati 477 test con tutte le funzionalità, 418 senza GUI, 54 con la sola GUI e 16 sul figlio Linux in release. Le configurazioni si sovrappongono. Eseguiti a parte i due test `pagemap`, le due misure, i controlli delle intestazioni PE, i processi x64 con Wine e Proton e i sei flussi grafici in italiano e inglese su Xvfb, Wayland e XWayland.
- Le verifiche riguardano i sorgenti locali. Restano esclusi i sette casi che richiedono una partita aperta, la prova del processo Windows a 32 bit e la ricostruzione dell’AppImage.

## Verifica di Fase 2, Fase 3 e rilascio 0.8.0

25 dicembre 2026. Base commit `0844af8` (Step 1–2 in `3db34f6`, Step 3 in `235ce0c`, Step 4 in `0844af8`), con Step 5 (`src/scan/pointers.rs`, `src/scanner/pointers.rs`), Step 6 (`iced-x86` 1.22, `src/scan/disasm.rs`, `src/memory/disasm.rs`), Step 7 (`src/scan/asm.rs`, `src/compat/assembler/engine.rs`) e Step 8 (`crates/cheat-star-ptrace`, `src/scan/remote.rs`, `src/scan/watchpoint.rs`, `src/memory/watchpoint.rs`) verificati sull’albero di lavoro in corso di commit.

- **Suite automatiche (`bash packaging/check.sh`, `CARGO_NET_OFFLINE=true`):**
  - `cargo test --locked --offline --all-features --all-targets`: **595** test superati, **15** esclusi (`#[ignore]`: 7 del vecchio profilo di gioco, 2 `pagemap`, 2 misure di prestazioni, 3 prove Windows/PE e 1 flusso tastiera GUI `native_keyboard`).
  - `cargo test --locked --offline --no-default-features --all-targets`: **526** test superati, **7** esclusi.
  - `cargo test --locked --offline --no-default-features --features gui --bin cheat-star`: **65** test superati, **1** escluso (`native_keyboard`).
  - `cargo test --locked --offline -p cheat-star-ptrace --all-targets`: **18** test superati, **0** esclusi (unit + live multi-thread).
  - `cargo test --locked --offline --release --no-default-features --test linux_child`: **39** test superati, **3** esclusi (`child_timing` e 2 `pagemap`), incluse prove live multi-thread di code cave AA `[ENABLE]`/`[DISABLE]` + rollback, budget allocazioni remote e retry dopo `Busy`, Lua `allocateMemory`/`deAlloc`, `Session::watch_access` su thread principale + thread clonato post-attach (`SPAWN_WRITER`), e mutua esclusione `PidGuard`.
  - Le configurazioni si sovrappongono; `#![forbid(unsafe_code)]` resta attivo al 100% in `src/lib.rs` e `tests/fixtures/scan_target.rs` (`0` `unsafe` nel core).
- **Verifica live Wine / Proton** (diagnosi iniziale in [ESITO-TEST-LIVE_WINE32-PROTON32-001.md](ESITO-TEST-LIVE_WINE32-PROTON32-001.md), sblocco con `PR_SET_CHILD_SUBREAPER` tramite `rustix` 1.1.6 sicuro, `0` `unsafe`):
  - **Wine x64 (`wine-11.23`)**: **PASS** completo sul fixture PE x64 (`Verified 64-bit pointer width`, disassemblaggio PE live `push r15`, modulo PE `cs-score.exe` + AOB, pointer scan/rescan `["cs-score.exe"+3008]+0`, bridge Lua live RO/RW, code cave Auto Assembler `[ENABLE]`/`[DISABLE]` live su `compute_bonus` e Lua `allocateMemory`/`deAlloc`).
  - **Wine32 (`wine-11.23`)**: **PASS** completo sul fixture PE32 x86 (`cs-score32.exe`, `Verified 32-bit pointer width`, disassemblaggio PE32 live `push ebp`, modulo PE32 `cs-score32.exe` + AOB, pointer scan/rescan `["cs-score32.exe"+3004]+0`, bridge Lua live RO/RW, rifiuto pulito `AccessError::Unsupported` per `remote_mmap` su spazio `< 2 GiB` pre-riservato `---p`) sotto `yama.ptrace_scope = 1` grazie a `enable_subreaper()` e pulizia zombie-only `reap_adopted(&[])`.
  - **Proton x64 (`Proton Experimental 11.0-20261221`)**: **PASS** completo sul fixture PE x64 (`cs-score.exe`, `Verified 64-bit pointer width`, `0x140001000: push r15`, modulo PE `size 0x5000` + AOB, pointer scan/rescan `["cs-score.exe"+3008]+0`, bridge Lua live RO/RW, code cave Auto Assembler `[ENABLE]`/`[DISABLE]` live su `compute_bonus` e Lua `allocateMemory`/`deAlloc`).
  - **Proton32 (`Proton Experimental 11.0-20261221`)**: **PASS** completo sul fixture PE32 x86 (`cs-score32.exe`, `Verified 32-bit pointer width`, `0x401000: push ebp`, modulo PE32 `size 0x5000` + AOB, pointer scan/rescan `["cs-score32.exe"+3004]+0`, bridge Lua live RO/RW, rifiuto pulito `AccessError::Unsupported` in assenza di thread `CS == 0x33`) sotto `yama.ptrace_scope = 1` con `bash packaging/windows-check.sh proton32`.
- **Step 9 · Parità API Lua Cheat Engine (25 dicembre 2026):** aggiunte API Priority 1 e Priority 2 in `src/scan/remote.rs` (`Session::pause`/`unpause` via `rustix` sicuro), `src/scan/watchpoint.rs` (`previous_opcode_in_bytes`, `Session::previous_opcode`, `MemoryImage::previous_opcode`), `src/lua/runtime/custom_aa.rs` (`registerCustomTypeAutoAssembler` statico `iced-x86` senza esecuzione nativa) e nel runtime Lua (`patchCode`, `compareExchangeInteger`, `fullAccess`, `pause`/`unpause` con auto-resume RAII, `process`/`getCEVersion`/`getProcesslist`/`getProcessIDFromProcessName`/`openProcess` scoped/`getAutoAttachList`, `collectgarbage` sicuro, `load` solo testo sandboxed, `getMemoryViewForm`, 14 funzioni `*ByteTable*`, `bAnd..bNot`, `getPreviousOpcode`, `debug_setBreakpoint`/`debug_getBreakpointList`/`debug_removeBreakpoint`/`debug_getBreakpointHits` con auto-detach RAII).
  - **Audit `--audit-lua` sulle 17 tabelle `.CT` reali (`5.797` chiamate totali):** chiamate irrisolte ridotte da **50 → 18** (`-64%`; **14/17** tabelle a **0** irrisolte; le 18 residue riguardano esclusivamente API di sistema/file/Mono/esecuzione codice intenzionalmente escluse: `shellExecute` 4, `getFileList` 3, `executeCodeEx` 2, `getTempFolder` 2, `mono_*` 6, `writeRegionToFile` 1).
  - **Suite verificate (`CARGO_NET_OFFLINE=true`, `0` `unsafe` nel core):** `packaging/check.sh` (**624** `--all-features`, **552** `--no-default-features`, **68** `--features gui --bin`, **21** `cheat-star-ptrace`, **48** `linux_child` release), `packaging/windows-check.sh wine` (**PASS**) e `packaging/windows-check.sh wine32` (**PASS**).
- **Rilascio 0.8.0 · Watchpoint multi-slot `DR0–DR3`, esecuzione opt-in `.CT` in GUI e pacchettizzazione end-to-end (25 dicembre 2026):**
  - **Multi-slot `DR0–DR3`:** fino a 4 watchpoint hardware simultanei in `crates/cheat-star-ptrace`, `Session::watch_access_multi` e Lua `debug_setBreakpoint` / `debug_getBreakpointList` / `debug_removeBreakpoint` / `debug_getBreakpointHits`, con tracciamento per slot e distacco automatico RAII.
  - **Esecuzione opt-in `.CT` nella GUI (`src/desktop/scripts.rs`):** attivazione/disattivazione asincrona `[ENABLE]`/`[DISABLE]` e opzioni di gruppo (`moActivateChildrenAsWell`, `moDeactivateChildrenAsWell`, `moHideChildren`, `moAlwaysHideChildren`) con rollback automatico su errore; apertura `.CT` sempre inattiva e reset automatico su disconnessione, cambio processo, ritorno a sola lettura o ricaricamento.
  - **Pacchettizzazione e verifica `0.8.0` offline (`CARGO_NET_OFFLINE=true`):** `packaging/build.sh` verifica `packaging/check.sh` (**633** `--all-features` / 15 esclusi, **554** `--no-default-features` / 7 esclusi, **75** `--features gui --bin` / 1 escluso, **23** `cheat-star-ptrace`, **49** `linux_child` release / 3 esclusi), tetto `<= GLIBC_2.36` (`GLIBC_2.35`), `tests/lua_matrix.rs` sull’AppImage `dist/Cheat_Star-0.8.0-x86_64.AppImage`, `THIRD-PARTY.txt` (`iced-x86`, `rustix`, `epaint_default_fonts`), integrità byte-a-byte dei nuovi file in `dist/cheat-star-0.8.0-source.tar.gz`, risoluzione offline `cargo metadata --offline --locked --no-deps`, compilazione/test puliti dall’archivio estratto (`lua_api_parity` + `cheat-star-ptrace`), `packaging/windows-check.sh wine` e `wine32`.
- **Esclusi / da completare:** restano fuori dalle verifiche correnti i giochi reali oltre alle fixture e la verifica su un secondo ambiente Linux pulito.

## Aggiornamento a ogni versione

1. Eseguire i comandi seguenti dalla radice dei sorgenti. Usare lo stesso insieme di file per il confronto e tenere i rapporti locali in `target/`.
2. Confrontare `corpus_sha256` tra i rapporti. Se cambia, misurare separatamente il nuovo campione. Per la 0.7.2 l’impronta è `62dda5e6091581f1fdbdcd4d74e478a3597dae1183897d5bf1a697488cbad98e`.
3. Aggiornare le misure e indicare i test esclusi. Spiegare le regressioni e aggiungere un esempio sintetico per ogni correzione significativa.
4. Aggiornare il prossimo traguardo e lo [stato delle attività](pianificazione.md#avanzamento). Seguire la [verifica dei pacchetti](RELEASE.md). Controllare il rapporto anche con il binario distribuito.

```bash
bash packaging/check.sh
cargo build --locked
cargo run --locked --offline -- --check-mixed tests/fixtures/local-data.xml --local-data
python3 packaging/roadmap.py examples/tour.CT
# Per il campione locale impostare CT_DIR sulla directory delle tabelle.
cargo run --locked --offline --example local_memory -- "$CT_DIR"/*.ct
python3 packaging/roadmap.py "$CT_DIR"/*.ct > target/roadmap-0.8.0.json
python3 packaging/roadmap.py --binary dist/Cheat_Star-0.8.0-x86_64.AppImage \
  --appimage "$CT_DIR"/*.ct > target/roadmap-appimage-0.8.0.json
cmp target/roadmap-0.8.0.json target/roadmap-appimage-0.8.0.json
python3 packaging/matrix.py "$CT_DIR"/*.ct > target/matrix-0.8.0.json
python3 packaging/matrix.py --binary dist/Cheat_Star-0.8.0-x86_64.AppImage --appimage "$CT_DIR"/*.ct > target/matrix-appimage-0.8.0.json
cmp target/matrix-0.8.0.json target/matrix-appimage-0.8.0.json
```

Il rapporto usa solo `--audit-lua`, `--check-aa`, `--check-mixed` e `--check-hotkeys`. Contiene nomi di file e diagnostica. Prima di condividerlo controllare che questi dati siano pubblicabili. Per una guida alle prove offline consultare la [guida italiana](GUIDA.md#motore-lua-53-offline).
