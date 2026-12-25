# Cheat Star · Pianificazione fino alla 1.0

**Base di lavoro — 0.8.0, 25 dicembre 2026** (consolidamento di Fase 2 Step 1–5, Fase 3 Step 6–9, watchpoint hardware multi-slot `DR0–DR3`, esecuzione opt-in degli script `.CT` in GUI e pacchettizzazione `0.8.0` verificata offline). La [roadmap](ROADMAP.md#verifica-della-072) conserva i risultati storici della 0.7.2 e la [verifica di Fase 2, Fase 3 e rilascio 0.8.0](ROADMAP.md#verifica-di-fase-2-fase-3-e-rilascio-080) registra le capacità live opt-in correnti e i risultati di pacchettizzazione. Per ogni voce restano distinti lettura XML, compilazione, preparazione ed esecuzione con effetto osservabile.

**Sblocco Wine32 / Proton32 verificato PASS con `PR_SET_CHILD_SUBREAPER` sicuro (`rustix`, `0` `unsafe`).** La causa diagnosticata in [ESITO-TEST-LIVE_WINE32-PROTON32-001.md](ESITO-TEST-LIVE_WINE32-PROTON32-001.md) (ri-parentamento WoW64 di `cs-score32.exe` a `systemd --user` sotto `yama.ptrace_scope = 1`) è stata risolta integrando `enable_subreaper()` / `is_subreaper()` / `reap_adopted()` via `rustix` 1.1.6 mantenendo `#![forbid(unsafe_code)]` intatto. Con questa integrazione, sia **Wine32** (`wine-11.23`, `cs-score32.exe`) sia **Proton32** (`Proton Experimental 11.0-20261221`, `0x401000: push ebp`) sono verificati **PASS** completi (`Verified 32-bit pointer width`, disassemblaggio PE32 `push ebp`, modulo PE32 `size 0x5000` + AOB, pointer scan/rescan `["cs-score32.exe"+3004]+0`, bridge Lua live RO/RW) insieme a **Wine x64** e **Proton x64** (`0x140001000: push r15`, `["cs-score.exe"+3008]+0`). Ambito esatto: `PR_SET_CHILD_SUBREAPER` mantiene sotto la nostra discendenza solo i processi orfani del sottoalbero avviato (non aggira Yama per processi esterni, namespace utente separati o target non-dumpable), e `reap_adopted` raccoglie solo zombie già terminati senza segnalare né terminare processi vivi.

**Attività aperte.** Dopo il rilascio **0.8.0** (AppImage `<= GLIBC_2.36` e `THIRD-PARTY.txt` aggiornato con `iced-x86`/`rustix`, archivio sorgente verificato offline, Step 9 CE Lua API parity, watchpoint multi-slot `DR0–DR3` ed esecuzione opt-in `.CT` nella GUI), restano aperti: secondo ambiente Linux pulito, prove su giochi reali oltre alle fixture, input fisico Wayland, beta `0.9.x` ed eventuale server MCP `stdio` opzionale read-only/PID-scoped post-core.

## Perimetro della 1.0

Il traguardo proposto è una prima versione stabile MIT per Linux x86_64. Una persona deve poter aprire una tabella XML, capire quali voci funzionano nel contesto scelto, cercare un valore o una catena di puntatori, ispezionare memoria hex e disassembly, scrivere o congelare valori con opt-in esplicito, eseguire script Lua nel contesto autorizzato, salvare una copia e riaprirla senza perdere dati. Per le voci eseguibili deve poter verificare l’effetto dell’attivazione, disattivarle e ripartire da uno stato noto.

| Contesto | Risultato da dimostrare prima della 1.0 |
|---|---|
| Editor .CT | Conservazione dell’XML sconosciuto, modifiche mirate, gestione di ID duplicati, schede Lua, `<Offsets>` del Pointer Scanner e opzioni. Apertura senza esecuzione automatica. |
| Sessione live autorizzata (Linux e Wine/Proton) | Ricerche in streaming (senza tetto 4 MiB) e `pagemap` >4 GiB, moduli ELF/PE e AOB per modulo, Pointer Scanner con rescan ASLR, Memory Browser Hex + Disassembly x86/x86-64 (`iced-x86`), scrittura opt-in (`AccessMode::ReadWrite`, `WritePolicy::PrivateData`, `PartialWrite`) e `Freezer` concorrente. Diagnosi di valori indisponibili, uscita e cambio di sessione. |
| Immagine e processo cooperativo | Casi ripetibili con valori noti, catene dinamiche e verifica degli effetti. Il figlio espone campi controllati per regressioni deterministiche senza giochi esterni. |
| Lua 5.3 e Auto Assembler (AA) | Esecuzione esplicita offline e live (`Backend::Live`, `--run-lua`, `run_lua`, `LiveBudget`, timeout cooperativo) sul sottoinsieme documentato; Fase 3 Step 7 (AA nativo x86/x86-64, `{$lua}`→AA, patch in-place con rollback `[DISABLE]`) e Step 8 (`ptrace` isolato, `alloc`/code caves ±2 GiB, HW breakpoints `DR0–DR3`). Arresto comprensibile per le operazioni escluse. |
| Distribuzione | Sorgenti e AppImage verificabili (con `THIRD-PARTY.txt` aggiornato a `iced-x86`), secondo ambiente Linux pulito, guide italiana e inglese, matrice di compatibilità aggiornata, procedura per segnalare regressioni. |

**Decisione di prodotto aggiornata (25 dicembre 2026).** Il punto di decisione aperto nella 0.2.x/0.7.1 è stato sciolto a favore delle **capacità live opt-in**, mantenendo la sicurezza per default (`ReadOnly` e apertura `.CT` senza esecuzione automatica) e `#![forbid(unsafe_code)]` nel core (`src/lib.rs`, `src/main.rs`, `0` `unsafe`):
- **Già implementato e verificato live (Linux nativo, Wine x64/x86 e Proton x64/x86 su fixture) e pacchettizzato in `0.8.0`:** `--launch` con Linux `PR_SET_CHILD_SUBREAPER` sicuro via `rustix` (`0` `unsafe`) e `reap_adopted` zombie-only, scrittura memoria live opt-in (`AccessMode::ReadWrite`, `WritePolicy::PrivateData`, `WritePolicy::CodePatch`, `AccessError::PartialWrite`, `DisplayMode::Hex`/`Whole`, zero-padding stringhe), `Freezer` concorrente con barriere e modifica live/`F2` in GUI, esecuzione opt-in `.CT` nella GUI (`src/desktop/scripts.rs`: `[ENABLE]`/`[DISABLE]` + `moActivateChildrenAsWell`/`moDeactivateChildrenAsWell`/`moHideChildren`/`moAlwaysHideChildren` con rollback), parser ELF32/64 e PE32/64 (`Session::modules`) + streaming multi-regione / `aob_scan_module`, bridge Lua 5.3 live (`Backend::Live`, `extended_stdlib`, `LiveBudget`, `allocateMemory`/`deAlloc`) con parità API CE Step 9 (14/17 tabelle a 0 irrisolte, 50 → 18 chiamate irrisolte), Pointer Scanner live e offline (`src/scan/pointers.rs`, `PointerScanner`), Disassembler & Assembler x86/x86-64 (`iced-x86` 1.22, vista Disassembly con **Assembla**, JSONL `disassemble`/`assemble`, Lua `disassemble`/`getInstructionSize`/`splitDisassembledString`/`assemble`), Auto Assembler multi-pass con `{$lua}`→AA, `alloc`/`globalalloc`/`dealloc` (dry-run a zero effetti collaterali e rollback) e patch RIP-guarded (`src/compat/assembler/engine.rs`), crate isolato `crates/cheat-star-ptrace` (`remote_mmap`/`munmap`/`mprotect` e code caves AA live su **Linux nativo, Wine x64 e Proton x64** via selezione thread `CS == 0x33` + `SudGuard` + `MAP_FIXED_NOREPLACE`, con rifiuto pulito `AccessError::Unsupported` su 32-bit WoW64 `Wine32`/`Proton32` preservando `guarded_code_patch`/`patchCode`; watchpoint hardware multi-slot `DR0–DR3` fino a 4 simultanei via `Session::watch_access_multi` e Lua `debug_setBreakpoint`, con `PTRACE_O_TRACECLONE`), finestra desktop **Watchpoint hardware** («Trova cosa scrive/accede») e pacchetti `0.8.0` verificati offline (`AppImage` `<= GLIBC_2.36`, `THIRD-PARTY.txt` con `iced-x86`/`rustix`, archivio sorgente compilabile offline).
- **Ancora aperto prima della 1.0:** verifica su secondo ambiente Linux pulito, prove su giochi reali oltre alle fixture e ciclo beta `0.9.x`.
- **Esplicitamente fuori perimetro / opzionale post-core:** speedhack e tabelle binarie o cifrate `.CETRAINER` restano fuori dalla 1.0 e visibili nella matrice; un eventuale server MCP `stdio` (read-only / PID-scoped) è valutato solo come adattatore opzionale dopo il completamento del core.

## Avanzamento

| Stato | Evidenza | Conseguenza per il lavoro |
|---|---|---|
| 0.1.41–0.1.44 completate | [Figlio e immagini](tests/linux_child.rs), [letture parziali](src/scan/source.rs) e [misure](ROADMAP.md#prestazioni-di-scansione). | I filtri nativi includono interi con segno e virgola fissa. Il percorso compatibile CE tratta gli interi senza segno. Per ±0 il confronto numerico coincide, il confronto dei byte distingue i segni. |
| 0.2.x–0.7.x · base 0.7.2 | [Accesso](src/scan/access.rs), [catene](src/scan/chains.rs), [Windows](tests/windows_child.rs), [CLI](tests/terminal.rs), [matrice](COMPATIBILITY-IT.md), [recupero desktop](src/scanner/flow.rs) e [portale](packaging/portal-check.sh). | Baseline read-only / offline consolidata (17 tabelle, 1.754 voci, 755/755 blocchi Lua compilati, 14/83 miste preparabili, 4/4 Wayland/XWayland, 2/2 Xvfb, 4/4 portale GTK). Restano da registrare il controllo manuale con tastiera fisica e le partite reali. |
| Fase 2 · Step 1–5 completati | Commit `3db34f6` (Step 1–2), `235ce0c` (Step 3), `0844af8` (Step 4) e Step 5 sull’albero corrente: [launch](src/scan/launch.rs), [write](src/scan/write.rs), [freeze](src/scan/freeze.rs), [modules](src/scan/modules.rs), [query](src/scan/query.rs), [backend Lua](src/lua/runtime/backend.rs), [pointers](src/scan/pointers.rs), [GUI PointerScanner](src/scanner/pointers.rs). | Scrittura live opt-in, `Freezer` concorrente, ELF/PE `Session::modules`, streaming multi-regione / `aob_scan_module` (senza limite 4 MiB), bridge Lua 5.3 live (`Backend::Live`, `LiveBudget`, `extended_stdlib`), Pointer Scanner live/offline con rescan ASLR ed export `.CT` `<Offsets>`. Core sempre `#![forbid(unsafe_code)]`. |
| Fase 3 · Step 6 completato | `iced-x86` 1.22 (`0` `unsafe`): [disasm](src/scan/disasm.rs), [vista Disassembly](src/memory/disasm.rs), JSONL `disassemble`, API Lua `disassemble`/`getInstructionSize`/`splitDisassembledString`. Suite correnti: **567** `--all-features` (15 esclusi), **498** CLI (7 esclusi), **65** solo GUI (1 escluso), **32** `linux_child` release (3 esclusi). | Disassembly live x86/x86-64 operativo in Memory Browser (`Follow target`, `Back`, copia, `NOP` opt-in), CLI JSONL e Lua su Linux nativo, Wine x64/x86 e Proton x64/x86. |
| Wine32 / Proton32 · verificati PASS (`PR_SET_CHILD_SUBREAPER`) | `rustix` 1.1.6 (`0` `unsafe`) in [launch.rs](src/scan/launch.rs), [windows_child.rs](tests/windows_child.rs) e [linux_child.rs](tests/linux_child.rs); diagnosi precedente in [ESITO-TEST-LIVE_WINE32-PROTON32-001.md](ESITO-TEST-LIVE_WINE32-PROTON32-001.md). | Sia **Wine32** (`wine-11.23`, `cs-score32.exe`) sia **Proton32** (`Proton Experimental 11.0-20261221`, `0x401000: push ebp`) verificati **PASS** completi (`Verified 32-bit pointer width`, `push ebp`, PE32 `size 0x5000` + AOB, `["cs-score32.exe"+3004]+0`, Lua live RO/RW), insieme a Wine x64 e Proton x64. Copre solo il sottoalbero lanciato; `reap_adopted` raccoglie solo zombie. |
| Fase 3 · Step 7 completato | [scan/asm.rs](src/scan/asm.rs), [assembler/engine.rs](src/compat/assembler/engine.rs), [tests/aa_engine.rs](tests/aa_engine.rs), [memory/disasm.rs](src/memory/disasm.rs) | Assemblatore x86/x86-64 puro Rust, motore AA multi-pass (`define`, `aobscan*`, `assert`, `readmem`, `reassemble`, `label`, `registersymbol`, `{$lua}`→AA), `WritePolicy::CodePatch`, JSONL `assemble`/`auto_assemble*`, Lua `assemble`/`autoAssemble*` e sostituzione inline **Assembla**. Core `#![forbid(unsafe_code)]` intatto. |
| Fase 3 · Step 8 completato | `crates/cheat-star-ptrace`, [scan/remote.rs](src/scan/remote.rs), [scan/watchpoint.rs](src/scan/watchpoint.rs), [memory/watchpoint.rs](src/memory/watchpoint.rs). Suite correnti: **603** `--all-features` (15 esclusi), **531** CLI (7 esclusi), **68** solo GUI (1 escluso), **21** `cheat-star-ptrace`, **40** `linux_child` release (3 esclusi). | `unsafe` confinato nel crate isolato `cheat-star-ptrace` (core sempre `#![forbid(unsafe_code)]` su `src/lib.rs` e `src/main.rs`): Stop-All multi-thread, SUD Linux 6.4+, `remote_mmap`/`munmap`/`mprotect` ±2 GiB con prenotazione atomica del budget, `guarded_code_patch` RIP-checked, AA `alloc`/`globalalloc`/`dealloc` con dry-run a zero effetti collaterali, rollback e rifiuto refusi, Lua `allocateMemory`/`deAlloc`, JSONL `alloc`/`dealloc`/`watch_*`, e HW watchpoints `DR0–DR3` (`PTRACE_O_TRACECLONE`, `PTRACE_O_TRACEEXEC`, `PTRACE_LISTEN`, bitness per-hit da `CS`, GUI asincrona **Watchpoint hardware** «Trova cosa scrive/accede»). |
| 0.8.0 · completata | Step 9 (`src/lua/runtime/custom_aa.rs`, `tests/lua_api_parity.rs`), multi-slot `DR0–DR3` (`Session::watch_access_multi`, `debug_setBreakpoint`), code caves Wine/Proton x64 (`CS == 0x33` + `SudGuard` + `MAP_FIXED_NOREPLACE`), script GUI opt-in (`src/desktop/scripts.rs`) e pacchettizzazione `packaging/build.sh` + `packaging/verify.sh`. | Parità API Lua CE (14/17 tabelle a 0 irrisolte, 50 → 18 chiamate irrisolte), fino a 4 watchpoint hardware simultanei, `alloc`/`remote_mmap`/`remote_mprotect`/`remote_munmap` e code caves AA verificati live su Linux nativo, Wine x64 e Proton x64 (`AccessError::Unsupported` pulito su Wine32/Proton32 WoW64 preservando `guarded_code_patch`/`patchCode`), esecuzione opt-in `.CT` in GUI con opzioni di gruppo e rollback, AppImage `0.8.0` (`<= GLIBC_2.36`, `THIRD-PARTY.txt` con `iced-x86`/`rustix`) e archivio sorgente verificato offline. |
| Step 11 · completato | [persistent.rs](src/lua/runtime/persistent.rs), [host.rs](src/lua/runtime/host.rs), [scripts.rs](src/desktop/scripts.rs), [lua_persistent.rs](tests/lua_persistent.rs). | VM Lua 5.3 live persistente (`PersistentLiveLua`, thread `cs-lua-live-<pid>`) con globali/helper/`AddressList`/`disableInfo` condivisi tra `<LuaScript>` e attivazioni/disattivazioni successive, timer `createTimer` in tempo reale con recupero automatico su errore, ponte UI agnostico `UiPrompt`/`UiAnswer`/`UiBridge` con sospensione del timeout cooperativo durante i dialoghi, modali `egui` (`inputQuery`, `messageDialog`, `showSelectionList`), clipboard, log **Output Lua** nei Dettagli e cleanup garantito (`unpause` + detach watchpoint) su disconnessione/chiusura. |
| Step 12 · completato | [desktop.rs](src/desktop.rs), [scanner.rs](src/scanner.rs), [memory.rs](src/memory.rs), [editor.rs](src/desktop/editor.rs), [scripts.rs](src/desktop/scripts.rs), [watch.rs](src/watch.rs). | Collegamento immediato `ReadOnly` alla selezione del processo (con **Riconnetti** su errore), barra di sessione live sempre visibile con **Browser memoria** (risoluzione automatica del primo indirizzo leggibile/eseguibile), **Abilita scritture** e **Consenti script**, modale di consenso rapido 1-clic per modifica valori dallo scanner/tabella, blocco e attivazione script mantenendo i default sicuri, hit-testing disgiunto per la casella `[ ]`, menu contestuali completi e test headless `egui` a `760×480`. |
| 0.8.x–1.0 · successivo | Secondo ambiente Linux pulito, prove su giochi reali oltre alle fixture, eventuale server MCP `stdio` opzionale (read-only / PID-scoped). | Verifica da secondo ambiente Linux pulito, aggiornamento/rimozione/ripristino, beta `0.9.x` e rilascio stabile `1.0`. |

A ogni chiusura aggiornare questa tabella con versione, prova e attività rimasta aperta. Per riprendere dopo una pausa, leggere prima l’ultima prova fallita e il suo caso minimo. Tenere i risultati storici nel [registro delle misure](ROADMAP.md#registro-delle-misure).

## Prima iterazione

### 0.1.41 · Confronto indipendente dei filtri

1. **Inventario.** Incrociare `Kind` e `Filter` in [value.rs](src/scan/value.rs) con le richieste in [offline.rs](src/scan/offline.rs) e le regole dei [float](src/scan/offline/floating.rs). Indicare per ciascuna combinazione se è equivalente, diversa per definizione o assente. Gli interi con segno e i tipi a virgola fissa richiedono attenzione specifica.
2. **Dati.** Costruire un’immagine dai byte attesi e dagli indirizzi annunciati dal [figlio](tests/fixtures/scan_target.rs). Usare le risposte `READ` per verificare lo stato del figlio. Stabilire gli esiti attesi prima di chiamare i due scanner, così un difetto condiviso non passa inosservato.
3. **Confronto.** Eseguire i due percorsi in Rust con richieste equivalenti. Confrontare, per ogni indirizzo noto, presenza o assenza, valore precedente e corrente. Se un percorso espone solo il valore corrente, conservare il campione precedente nel test. Non contare come errore le copie casuali del dato fuori dagli indirizzi di prova.
4. **Regressioni.** Per ogni differenza produrre il caso minimo, correggere la causa e ripetere entrambi i percorsi. Dare un motivo esplicito alle celle non confrontabili e assegnarle alla fase che le risolverà.
5. **Misure.** Registrare una prima serie ripetibile secondo il [protocollo di misura](#protocollo-di-misura). Separare l’avvio del figlio dai tempi della prima ricerca e degli affinamenti.

| Caso | Preparazione e azione | Risultato atteso |
|---|---|---|
| Variazione positiva | `SET score 40`, prima ricerca, `INC score 2` | Dalla stessa base 40, `Changed`, `Increased`, `Exact 42` e `Between 42…43` includono il campo. `Unchanged` e `Decreased` lo escludono. |
| Variazione negativa | Salvare il risultato a 42, poi `DEC score 3` | `Decreased` restituisce 42 → 39. Il confronto usa l’ultima base confermata. |
| Controllo invariato | Lasciare `reserve` invariato durante le modifiche a `score` | Compare in `Unchanged` e rimane escluso da `Changed`. |
| Limiti numerici | Zero con entrambi i segni, 12.3, estremi interi, scale fisse | Confrontare usando la stessa precisione e regola di arrotondamento. Verificare separatamente byte originali e testo visualizzato. |
| Allineamento e confini | Campo `odd`, fine blocco, intervalli adiacenti e lacune | L’opzione di allineamento cambia solo le posizioni ammissibili. Una lacuna non produce zeri o risultati inventati. |
| Interruzioni | Annullare un affinamento, riprovare, poi inviare `QUIT` | La base valida sopravvive all’annullamento. La sessione conclusa segnala l’errore e non restituisce valori vecchi come correnti. |

**Chiusura della 0.1.41.** Una prova automatica fallisce se si altera un risultato atteso. Tutti i casi equivalenti concordano, le differenze residue sono elencate e il rapporto di misura riporta il comando per riprodurre le prove. Evitare di estendere l’interfaccia durante questa iterazione.

## Motore e compatibilità Linux

### 0.1.42 · Contratto di lettura

Partire dai casi della 0.1.41. Separare enumerazione degli intervalli, lettura puntuale e lettura a blocchi dai criteri di confronto. Definire cosa accade con letture parziali, intervalli scomparsi, indirizzi fuori limite e annullamento. Conservare il comportamento osservabile di `Session` e `MemoryImage`. Introdurre un’interfaccia comune solo per le operazioni effettivamente condivise.

**Prova di uscita.** Eseguire gli stessi casi con immagine, figlio e lettore di prova che restituisce dati parziali. Un errore locale su un watch non invalida gli altri. Verificare esplicitamente le differenze fra segmenti contigui e confini di mappatura.

### 0.1.43 · Ricerche condivise

Portare i criteri già disponibili offline sui dati controllati, una famiglia alla volta. Iniziare da sequenze di byte (AOB) con maschere, testo UTF-8 e UTF-16 e limiti di intervallo. Proseguire con arrotondamenti, confronti relativi, variazioni numeriche e campi di bit. Documentare le semantiche che dipendono dal formato o dalla piattaforma.

**Prova di uscita.** Per ogni famiglia verificare almeno una corrispondenza, una mancata corrispondenza, un caso al confine e un affinamento quando previsto. Il pattern noto del figlio deve essere trovato all’indirizzo annunciato. Leggerlo nel visualizzatore da solo non basta.

### 0.1.44 · Costi di scansione

Ripetere le misure della 0.1.41 su [snapshot e pagine](src/scan/baseline.rs). Identificare quanto costano lettura, confronto, conservazione della cronologia e aggiornamento delle mappe. Valutare raggruppamento delle pagine, riuso dei buffer, parallelismo o memoria su disco soltanto per colli di bottiglia misurati.

**Prova di uscita.** Pubblicare il confronto prima e dopo, inclusi picco di memoria e tempo di annullamento. Accettare una modifica se i risultati restano identici e il beneficio supera la variabilità osservata. Conservare il percorso semplice se nessuna alternativa migliora le misure.

### 0.2.x · Sessioni Linux e architettura

- Distinguere le regioni adatte alla ricerca da quelle consultabili dal visualizzatore e dai watch. Documentare il comportamento di `rw-p`, `r--p`, `rw-s` e delle regioni eseguibili. Indicare per ogni prova se la mappa è reale o simulata.
- Distinguere accesso negato, processo chiuso, identità cambiata, indirizzo assente e modulo ambiguo. Verificare puntatori di 32 e 64 bit, moduli duplicati e percorsi con spazi. Mantenere separati i risultati Linux nativi, Wine e Proton.
- Separare la risoluzione di una catena nota dalla ricerca di possibili catene. Valutare quest’ultima su immagini con percorsi noti, falsi positivi e cicli. Decidere se includerla nella matrice 1.0.
- Mantenere le definizioni specifiche dei giochi nelle tabelle esterne. Valutare la divisione Cargo in motore, adattatore Linux, CLI e GUI in passaggi indipendenti. Conservare la build senza dipendenze grafiche e i comandi documentati.

**Prova di uscita.** Ripetere le prove su una sessione appena aperta e una terminata. Un modulo ambiguo deve restare irrisolto. La CLI deve funzionare senza desktop. Registrare le decisioni sul perimetro e sulle piattaforme ancora da provare.

## Tabelle, Lua e Auto Assembler

### 0.3.x · Ciclo delle voci .CT

Usare le sessioni della 0.2.x e [tabelle sintetiche](tests/table_tabs.rs). Completare il comportamento delle opzioni di gruppo, inclusi `moActivateChildrenAsWell` e `moHideChildren`. Separare la visibilità dall’attivazione. Conservare schede, ordine, ID duplicati, commenti, tipi personalizzati e campi sconosciuti. Provare gli errori di salvataggio senza compromettere l’originale.

**Prova di uscita.** Aprire una tabella con due figli, modificare una sola voce, salvare una copia e riaprirla. Verificare che gli altri segmenti XML siano invariati. Provocare il rifiuto del secondo figlio durante l’attivazione e verificare lo stato del primo, del gruppo e delle risorse acquisite. Ripetere dopo la correzione.

### 0.4.x · Lua 5.3 e stato della sessione

1. Collegare ogni funzione prioritaria a una tabella minima e a un esito osservabile. Partire da indirizzi, simboli, letture tipizzate, ricerche, liste di record e tipi personalizzati. Usare l’[inventario](src/lua/audit.rs) per scegliere i casi che bloccano più voci.
2. Separare nel [runtime](src/lua/runtime.rs) i dati disponibili per immagine, dati locali e sessione cooperativa. Verificare che il contesto scelto sia esplicito, che le funzioni assenti restituiscano un errore chiaro e che nessuno script parta aprendo una tabella.
3. Provare modifica e mantenimento di un valore su dati simulati o campi nominati del figlio. Leggere il risultato dal lato del figlio, cambiare la destinazione con `REPOINT`, interrompere l’attività e verificare che lo stato precedente non continui a influenzare il nuovo bersaglio.
4. Coprire callback, dipendenze, hotkey, timer e limiti di memoria, istruzioni e tempo. Eseguire i cicli con un orologio controllato e verificare il rilascio delle risorse anche dopo errori o chiusura del figlio.

**Prova di uscita.** Per ogni capacità dichiarata eseguire un caso positivo, uno negato e due cicli completi consecutivi. Confrontare risultato, errore e stato finale fra libreria, CLI e AppImage dove la funzione è esposta. Estendere [lua_matrix.rs](tests/lua_matrix.rs) con i casi riproducibili.

### 0.5.x · Auto Assembler e record misti

Conservare il [controllo statico](src/compat/assembler/plan.rs) per la diagnostica. Distinguere riconoscimento di una direttiva, preparazione dei dati ed esecuzione effettiva. Selezionare i casi prioritari fra le 83 voci miste e le 26 solo AA in base al primo ostacolo riproducibile.

- Definire la semantica supportata di sezioni, simboli, `define`, `assert`, etichette, ricerche di pattern e dati locali su immagine. Dichiarare i limiti per le parti generate da Lua.
- Verificare riferimenti in avanti, simboli duplicati, pattern assenti o ambigui e dipendenze cicliche. Segnalare voce, sezione, riga e causa dell’errore.
- Confrontare l’immagine prima, durante e dopo l’attivazione. Un’operazione esclusa deve fermare il caso prima di produrre effetti parziali. Tenere separati i casi che richiedono istruzioni native.

**Prova di uscita.** Almeno una tabella di riferimento per ciascuna famiglia dichiarata supportata completa due cicli con effetti attesi. Una variante volutamente errata fallisce in modo ripetibile e lascia invariato lo stato iniziale.

## Dalla compatibilità alla distribuzione

### 0.6.x · Matrice di compatibilità

Integrare i risultati delle fasi precedenti in una matrice versionata. Conservare il campione iniziale e aggiungere gruppi indipendenti per nuove famiglie di tabelle. Usare esempi sintetici ridistribuibili per riprodurre le anomalie. Non includere nei pacchetti tabelle di terzi o rapporti con percorsi personali.

| Campo da registrare | Regola |
|---|---|
| Caso | Versione di Cheat Star, famiglia, identificatore del caso e voce. Specificare piattaforma, architettura e versione del programma se rilevanti. |
| Contesto | Immagine, dati locali, figlio, Linux nativo, Wine o Proton. Distinguere dati reali e simulati. |
| Esiti separati | Lettura XML, salvataggio e riapertura, risoluzione, compilazione, attivazione, effetto osservato, disattivazione e riattivazione. |
| Stato per esito | Superato, fallito, bloccato, non provato o non applicabile. Allegare test o rapporto e motivo per ogni eccezione. |

**Prova di uscita.** Una voce è dichiarata funzionante in un contesto solo se supera tutte le verifiche applicabili in quel contesto. Una tabella con voci bloccate indica quali funzioni restano utilizzabili. Ogni percentuale riporta numeratore, denominatore e campione. Una prova con il figlio non certifica un gioco o Wine.

### 0.7.x · Interfaccia e flussi completi

Usare la matrice per mostrare cosa è disponibile, cosa richiede una sessione e perché una voce si ferma. Rendere distinguibili valori correnti, dati scaduti e risultati simulati. Separare gli errori del motore dalle traduzioni, riducendo la dipendenza dal testo dei messaggi. Affrontare i file GUI più estesi per flusso di lavoro, mantenendo la logica verificabile senza display.

**Prova di uscita.** Provare in italiano e inglese apertura, ricerca, affinamento, aggiunta alla tabella, monitoraggio, disconnessione, salvataggio e riapertura. Ripetere da tastiera su Wayland e X11. Verificare annullamento, modifiche non salvate e recupero dopo la chiusura del figlio. Registrare separatamente i test grafici manuali.

## Capacità live opt-in (Fase 2 e Fase 3)

### Fase 2 · Completata (Step 1–5)

- **Step 1 (Scrittura live opt-in e `--launch`).** Avvio diretto del processo figlio per mantenere la parentela sotto `ptrace_scope=1` ([launch.rs](src/scan/launch.rs)), `AccessMode::ReadWrite` opt-in esplicito, policy conservativa `WritePolicy::PrivateData` su `rw-p`, `AccessError::PartialWrite`, `DisplayMode::Hex`/`Whole`, zero-padding stringhe ([write.rs](src/scan/write.rs)) e comando JSONL `write`.
- **Step 2 (`Freezer` e modifica live GUI).** Motore `Freezer` concorrente con barriere su indirizzi e catene mobili ([freeze.rs](src/scan/freeze.rs)), edit live e Freeze in tabella, `F2` hex/value edit nel Memory Viewer.
- **Step 3 (Moduli ELF/PE e streaming multi-regione).** Parser header ELF32/64 e PE32/64 (`Session::modules`, [modules.rs](src/scan/modules.rs)), `Session::query` multi-regione in streaming e `aob_scan_module` senza il precedente limite da 4 MiB ([query.rs](src/scan/query.rs)).
- **Step 4 (Bridge Lua 5.3 live).** `Backend::Live` ([backend.rs](src/lua/runtime/backend.rs)), `--run-lua --pid/--launch [--allow-write]` e JSONL `run_lua`, `getOpenedProcessID()` reale, `AOBScanModule`/`AOBScanUnique`/`AOBScanModuleUnique`, `extended_stdlib` sicuro (`setmetatable`, `os.clock`, `bit32`), timeout cooperativo uniforme e budget cumulativo condiviso (`LiveBudget`).
- **Step 5 (Pointer Scanner live e offline).** Ricerca e rescan cross-restart con offset ≠ 0 e radici su moduli statici ELF/PE ([pointers.rs](src/scan/pointers.rs)), export `.CT` `<Offsets>`, JSONL `pointer_scan`/`pointer_rescan`/`pointer_add` e dialog GUI `PointerScanner` ([scanner/pointers.rs](src/scanner/pointers.rs)).

### Fase 3 · Completata (Step 6–8)

- **Step 6 + Subreaper · Completati (Disassembler x86/x86-64 e `PR_SET_CHILD_SUBREAPER`).** Decodifica tramite `iced-x86` 1.22 con `0` `unsafe` ([scan/disasm.rs](src/scan/disasm.rs)), vista Disassembly nel Memory Browser (`Follow target`, `Back`, copia, `NOP` opt-in, [memory/disasm.rs](src/memory/disasm.rs)), comando JSONL `disassemble` e API Lua `disassemble`/`getInstructionSize`/`splitDisassembledString`; supervisione subreaper Linux sicura tramite `rustix` 1.1.6 (`0` `unsafe`) in [scan/launch.rs](src/scan/launch.rs) (`enable_subreaper`, `is_subreaper`, `reap_adopted` zombie-only) collegata a `--launch` e ai test Windows. Verificati **PASS** live su Linux nativo, Wine x64, **Wine32**, Proton x64 e **Proton32**.
- **Step 7 · Completato (Auto Assembler nativo x86/x86-64).** Assemblatore puro Rust su `iced-x86` ([scan/asm.rs](src/scan/asm.rs)), motore AA multi-pass ([assembler/engine.rs](src/compat/assembler/engine.rs)) con `{$lua}`→AA, `autoAssemble`/`autoAssembleCheck`, `WritePolicy::CodePatch`, comandi JSONL `assemble`/`auto_assemble_check`/`auto_assemble` e sostituzione inline **Assembla** nel Memory Browser, mantenendo `#![forbid(unsafe_code)]`.
- **Step 8 · Completato (Crate `ptrace` isolato, code caves e HW watchpoints).** Crate Linux isolato `crates/cheat-star-ptrace` (`unsafe` confinato e documentato, core sempre `#![forbid(unsafe_code)]`) collegato a [scan/remote.rs](src/scan/remote.rs), [scan/watchpoint.rs](src/scan/watchpoint.rs), [assembler/engine.rs](src/compat/assembler/engine.rs), runtime Lua (`allocateMemory`/`deAlloc`), terminale JSONL (`alloc`/`dealloc`/`watch_start`/`watch_hits`/`watch_stop`) e finestra GUI **Watchpoint hardware** ([memory/watchpoint.rs](src/memory/watchpoint.rs)). Verificato su test multi-thread live (code cave `[ENABLE]`/`[DISABLE]` con `DECAY`, rollback senza leak, watchpoint `Write`/`ReadWrite` su thread principale e thread clonato, mutua esclusione `PidGuard`).
- **Step 9 · Completato (Parità API Lua Cheat Engine).** Implementate le API Priority 1 dalle 17 tabelle `.CT` reali (`patchCode`, `compareExchangeInteger`, `process`/`getCEVersion`/`getProcesslist`/`getProcessIDFromProcessName`/`openProcess` scoped/`getAutoAttachList`, `pause`/`unpause` con `SIGSTOP`/`SIGCONT` sicuri e auto-resume RAII, `collectgarbage` sicuro, `load` solo testo sandboxed, `getMemoryViewForm`, `registerCustomTypeAutoAssembler` con validazione `iced-x86` ed emulazione sicura senza esecuzione nativa) e Priority 2 standard CE (14 convertitori `*ByteTable*`, `bAnd..bNot` globali, `fullAccess`, `getPreviousOpcode` live/offline, `debug_setBreakpoint`/`debug_getBreakpointList`/`debug_removeBreakpoint`/`debug_getBreakpointHits` con auto-detach RAII). Audit sulle 17 tabelle: irrisolte scese da **50 → 18** (`14/17` tabelle a `0` irrisolte); `#![forbid(unsafe_code)]` intatto; `packaging/check.sh`, `windows-check.sh wine` e `wine32` tutti **PASS**.

### 0.8.0 · Consolidamento e pacchettizzazione (completata)

- Integrati nel rilascio `0.8.0`: parità API Lua CE Step 9 (14/17 tabelle a 0 irrisolte, 50 → 18 chiamate irrisolte), watchpoint hardware multi-slot `DR0–DR3` (fino a 4 simultanei in `crates/cheat-star-ptrace`, `Session::watch_access_multi` e Lua `debug_setBreakpoint`), allocazione remota `remote_mmap`/`remote_mprotect`/`remote_munmap` e code caves Auto Assembler live su **Linux nativo, Wine x64 e Proton x64** (`CS == 0x33` + `SudGuard` + `MAP_FIXED_NOREPLACE`, con rifiuto pulito `AccessError::Unsupported` su 32-bit WoW64 `Wine32`/`Proton32` lasciando operativo `guarded_code_patch`/`patchCode`), ed esecuzione opt-in `.CT` nella GUI (`src/desktop/scripts.rs`: `[ENABLE]`/`[DISABLE]` + `moActivateChildrenAsWell`/`moDeactivateChildrenAsWell`/`moHideChildren`/`moAlwaysHideChildren` con rollback).
- Verificati end-to-end offline (`CARGO_NET_OFFLINE=true`): `packaging/check.sh`, AppImage `0.8.0` con tetto `<= GLIBC_2.36` e `THIRD-PARTY.txt` aggiornato (`iced-x86`, `rustix`, `epaint_default_fonts`), `tests/lua_matrix.rs` sull’AppImage, `packaging/verify.sh` (incluso controllo byte-a-byte dei file chiave e `cargo metadata --offline --locked --no-deps`), compilazione e test puliti dall’archivio sorgente estratto, e `packaging/windows-check.sh wine` / `wine32`.

### 0.8.x · Prove sul campo e secondo ambiente Linux

- Automatizzare su un secondo ambiente Linux pulito i controlli di [packaging/check.sh](packaging/check.sh) da una copia pulita. Distinguere ambienti che consentono le prove sul figlio e ambienti con restrizioni (incluso il vincolo WoW64 su `ptrace_scope=1`). Un test non eseguito non vale come superato.
- Eseguire prove su giochi reali autorizzati oltre alle fixture. Valutare come estensione opzionale post-core un adattatore MCP `stdio` (read-only / PID-scoped) senza ampliare la superficie predefinita del motore.
- Provare installazione, aggiornamento, rimozione e recupero della versione precedente. Verificare che documenti e preferenze dell’utente restino utilizzabili. Predisporre istruzioni per contribuire, segnalare difetti e riprodurre le prove.

**Prova di uscita.** Un secondo ambiente Linux riproduce i controlli documentati partendo dai sorgenti. La CLI resta compilabile senza GUI. Le funzioni dichiarate hanno test o una procedura manuale ripetibile.

### 0.9.x · Beta e candidata al rilascio

Fissare l’elenco delle capacità promesse e delle piattaforme provate. Preparare una beta con note di rilascio e limiti. Dopo l’autorizzazione alla pubblicazione raccogliere segnalazioni con versione, contesto, esito atteso, esito osservato e caso minimo. Collegare ogni correzione a una prova di regressione.

**Bloccano il rilascio** perdita o corruzione di dati, esecuzione involontaria, uso della sessione errata, valori errati presentati come validi, arresti riproducibili nei flussi promessi e pacchetti non verificabili. Riesaminare gli altri difetti per impatto e documentare quelli accettati. Dopo ogni correzione alla candidata ripetere le verifiche sui pacchetti effettivi.

### 1.0 · Chiusura e manutenzione

- [ ] Tutte le capacità promesse hanno una prova superata nel contesto dichiarato. Le esclusioni e le piattaforme non verificate sono pubblicabili e visibili.
- [ ] Nessun difetto bloccante aperto. Ogni problema residuo ha impatto, stato ed eventuale soluzione temporanea documentati.
- [ ] I percorsi completi della 0.7.x e i controlli della 0.8.x sono stati ripetuti sulla candidata finale. I test esclusi hanno una motivazione.
- [ ] Versione, commit, note, licenze, archivio sorgente, AppImage e checksum corrispondono. Il ritorno alla versione precedente è stato provato.
- [ ] Dopo l’approvazione del responsabile, pubblicare tag, artefatti e documentazione. Scaricare e verificare la distribuzione pubblicata.
- [ ] Archiviare il rapporto finale. Aprire il ciclo 1.0.x per regressioni e manutenzione e assegnare alle richieste rimaste aperte una decisione motivata.

## Protocollo di misura

Preparare dati deterministici di dimensioni crescenti. Come serie iniziale usare 1, 16 e 64 MiB su buffer sintetici, adattando l’insieme alla memoria disponibile. Per le immagini rispettare i limiti del caricatore JSON. Confrontare solo volumi e condizioni equivalenti. Riportare il numero di byte effettivamente esaminati.

Eseguire in release, separando compilazione, avvio, prima scansione, affinamenti e annullamento. Provare risultati assenti, rari e densi. Dopo un riscaldamento eseguire almeno dieci ripetizioni per caso. Registrare commit, CPU, RAM, kernel, versione Rust, configurazione, mediana, intervallo dei tempi, picco RSS e memoria stimata degli snapshot. Specificare a quale processo si riferisce ogni misura. Fissare le soglie di regressione dopo aver valutato la variabilità della prima serie.

La mediana di 51,3 ms della 0.1.40 riguarda l’intera suite di otto test. Usarla soltanto per confrontare la stessa suite nello stesso ambiente.

## Ritmo di lavoro e verifiche

**Unità di lavoro.** Un comportamento osservabile, il suo caso minimo, l’implementazione e la verifica. Mantenere separati correzioni, riorganizzazioni del codice e packaging quando sono verificabili indipendentemente. Suddividere le tappe grandi in più versioni senza anticiparne la chiusura.

**Stime.** Per le prime tre iterazioni registrare il tempo dedicato a codice, prove, correzioni e distribuzione. Al termine della 0.1.43 stimare l’intervallo di lavoro residuo per le attività comparabili. Aggiornare la previsione dopo le decisioni della 0.2.x e la matrice della 0.6.x. Tenere separati i tempi di attesa per ambienti di prova e riscontri della beta.

**Controlli dalla radice del progetto**

```bash
# Durante il lavoro sul motore
cargo test --locked --no-default-features --test linux_child
cargo test --locked --release --no-default-features --test linux_child

# Prima di chiudere una tappa
bash packaging/check.sh
cargo run --locked --example check -- examples/tour.CT
cargo build --locked
python3 packaging/roadmap.py examples/tour.CT
```

Per le misure sulle tabelle locali seguire la [procedura della roadmap](ROADMAP.md#aggiornamento-a-ogni-versione). Per creare una nuova distribuzione seguire [RELEASE.md](RELEASE.md). Conservare i rapporti locali in `target/` e aggiornare i dati aggregati dopo aver verificato l’impronta del campione.

**Passaggio alla sessione successiva.** Lasciare nel registro la versione e il commit verificati, l’ultimo risultato, le prove saltate, il primo ostacolo ancora aperto e il comando o il caso da cui ripartire. Aggiornare la roadmap e questo piano nello stesso intervento quando cambiano priorità o criteri di chiusura.
