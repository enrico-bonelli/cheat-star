# Cheat Star · Matrice di compatibilità

[README](README.md) · [Guida all’uso](GUIDA.md) · [English matrix](COMPATIBILITY.md)

Questa pagina riporta che cosa è stato provato con la versione 0.9.4 su Linux x86_64, al 30 dicembre 2026.

**In breve:** ricerca, scrittura, puntatori, script con code cave, watchpoint e velocità del gioco superano i test automatici sotto Wine 11.23 e Proton Experimental, a 64 e 32 bit. Su Linux nativo a 64 bit altri test coprono le stesse aree, tranne la velocità, che lì non è supportata. Quattro tabelle sono state usate in tre giochi reali. Solo una era una tabella per Cheat Engine su Windows non modificata: alcune tabelle possono quindi richiedere adattamenti.

Ogni riga riguarda solo il contesto indicato. **S** significa superato, **B** bloccato dal limite indicato, **N** non provato, **—** non applicabile. Una prova negativa passa quando il motore rifiuta l'operazione attesa. Il rifiuto resta un limite per chi usa la tabella.

## Casi riproducibili

| Caso e contesto | XML | Copia e riapertura | Risoluzione | Compilazione Lua | Avvio | Effetto | Arresto | Riavvio | Prova e limite |
|---|---|---|---|---|---|---|---|---|---|
| Gruppo 10, figli 11@1 e 11@2, offline | S | S | S | S | S | S | S | S | [Gruppo](tests/lua_matrix.rs) dopo la modifica del secondo figlio. Prima della modifica il veto annulla l'avvio e rilascia il primo figlio. |
| Dipendenze 41@0…2, orologio virtuale | S | — | S | S | S | S | S | S | [Lifecycle](tests/lua_matrix.rs) a 5 ms. Errori previsti a 4 e 6 ms. |
| Pool e Item, 41@0, memoria locale | S | — | S | S | S | S | S | S | [Dati locali](tests/lua_local_data.rs). Le etichette esportate danno accesso in lettura solo durante il ciclo autorizzato. |
| Bytes 41, AA e Lua, immagine | S | — | S | S | S | S | S | S | [XML](tests/fixtures/bytes.xml) e [immagine](tests/fixtures/bytes.json). Due cicli 40 → 42 → 40, verificati con libreria, CLI e AppImage. |
| Bytes 42, solo AA, immagine | S | — | S | — | S | S | S | S | Stesse prove con due `db`, due `assert` e zero blocchi Lua nella voce. |
| Bytes 41 senza permesso di simulazione | S | — | S | — | B | — | — | — | [Piani errati](tests/lua_matrix.rs). Rifiuto prima dell'inizializzatore, come per pattern assente o ambiguo, ciclo di alias e istruzioni native. |
| Punteggio e riserva, figlio Linux | S | S | S | — | — | S | — | — | [Scansione e monitoraggio](tests/linux_child.rs) e [terminale](tests/terminal.rs). Il processo resta in sola lettura. |
| Timer 8 e puntatore, figlio cooperativo | S | — | S | S | S | S | S | S | [Prova cooperativa](tests/linux_child.rs). Il test legge il risultato dalla copia e inoltra solo il valore del campo nominato al figlio. Due cicli per destinazione, con `REPOINT`. |
| Gruppo annidato, attivazione senza disattivazione automatica | S | — | — | S | B | S | S | — | [Veto](tests/lua_matrix.rs) intenzionale sul fratello. Il discendente viene rilasciato anche se il genitore ha la sola attivazione. Due tentativi indipendenti. |
| Records 14, immagine e scritture simulate | S | S | S | S | S | S | S | S | [Records](tests/fixtures/records.xml). Due figli, ID ripetuto, tipo personalizzato, due schede, simbolo e AOB. La coppia 40 e 163 passa a 42 e 42, poi ai valori iniziali. Rifiutati 256 e destinazioni sovrapposte senza scritture parziali. |
| Layout 50, AA e Lua su immagine | S | S | S | S | S | S | S | S | [Layout](tests/fixtures/layout.xml). Modulo con nome, etichetta, due parole e un intero. Lettura di 42 e ripristino di 40. |
| Layout 51, solo AA su immagine | S | S | S | — | S | S | S | S | Una riga `dq`, quattro byte e un intero. Confronto di tutti i byte iniziali e finali su due cicli. |
| Layout, varianti errate | S | — | B | — | B | — | — | — | Etichette duplicate, prive di posizione o di origine, dimensioni errate e istruzioni escluse si fermano prima dell'inizializzatore. |
| Cooperative 8, Linux e campo nominato | S | — | S | S | S | S | S | S | [Tabella](tests/fixtures/cooperative.xml) e [protocollo](tests/linux_child.rs). Lua su quattro byte simulati. Il test applica il valore col protocollo del figlio. Due callback, due cicli per campo, due processi. A 0 ms e con la voce 9 in errore nessun valore è consegnato al figlio. |
| Hotkey 41, tasto A, copia simulata | S | — | S | S | S | S | S | S | [Due invii indipendenti](tests/lua_matrix.rs) con esito 42. Rifiuto senza consenso alla simulazione. |
| Score 41, Wine 11.23 x64 | S | S | S | S | S | S | S | — | [Figlio Windows](tests/windows_child.rs), puntatore 64-bit, disassemblaggio `push r15`, modulo PE `size 0xd000` + AOB, pointer scan & rescan `["cs-score.exe"+3008]+0`, bridge Lua live RO/RW, code cave AA `[ENABLE]`/`[DISABLE]` live (`alloc`/`dealloc`, `cave_hits == 3`), `createThread`, speedhack, Lua `allocateMemory`/`deAlloc`, due cicli 40 → 42 → 40 e uscita. |
| Score 41, Wine 11.23 x86 (WoW64) | S | S | S | S | S | S | S | — | [Figlio Windows](tests/windows_child.rs) con `PR_SET_CHILD_SUBREAPER` (`rustix`, `0` `unsafe`): `cs-score32.exe`, larghezza puntatore 32-bit, disassemblaggio PE32 `push ebp`, modulo PE32 `size 0x9000` + AOB, pointer scan & rescan `["cs-score32.exe"+3004]+0`, bridge Lua live RO/RW, code cave AA live (`cave < 0x8000_0000`, percorso `int 0x80`), `createThread`, speedhack, una cave accanto a 4035 MiB di memoria di gioco, Lua `allocateMemory`/`deAlloc`, due cicli e uscita. |
| Score 41, Proton Experimental 11.0-20261221 x64 | S | S | S | S | S | S | S | — | [Figlio Windows](tests/windows_child.rs) nel prefisso temporaneo Proton: `cs-score.exe`, larghezza puntatore 64-bit, disassemblaggio `0x140001000: push r15`, modulo PE `size 0xd000` + AOB, pointer scan & rescan `["cs-score.exe"+3008]+0`, bridge Lua live RO/RW, code cave AA `[ENABLE]`/`[DISABLE]` live (`alloc`/`dealloc`, `cave_hits == 3`), `createThread`, speedhack, Lua `allocateMemory`/`deAlloc`, due cicli e uscita. |
| Score 41, Proton Experimental 11.0-20261221 x86 (WoW64) | S | S | S | S | S | S | S | — | [Figlio Windows](tests/windows_child.rs) con `PR_SET_CHILD_SUBREAPER` (`rustix`, `0` `unsafe`): `cs-score32.exe`, larghezza puntatore 32-bit, disassemblaggio PE32 `0x401000: push ebp`, modulo PE32 `size 0x9000` + AOB, pointer scan & rescan `["cs-score32.exe"+3004]+0`, bridge Lua live RO/RW, code cave AA live (`cave < 0x8000_0000`, percorso `int 0x80`), `createThread`, speedhack, una cave accanto a 4033 MiB di memoria di gioco, Lua `allocateMemory`/`deAlloc`, due cicli e uscita. |
| Programma Mono, Linux nativo e Proton Experimental x64/x86 | — | — | S | S | S | S | S | — | [Test live](tests/mono_live.rs) su un [piccolo programma C#](tests/fixtures/mono.cs): classi, campi, dati statici, oggetti, Lua `mono_*` e un hook su `Class:Method`, attivato e disattivato. IL2CPP e il Mono di Unity non sono coperti da un test automatico. Il 26 dicembre 2026 l'utente ha confermato a mano che assembly e classi sono elencati in Plague Inc: Evolved (Unity Mono, Linux nativo) e Dawn of War IV (IL2CPP, Proton x64). Valori, hook e script `mono_*` non facevano parte di quella verifica. |
| Dominions 6, Linux nativo (prova manuale) | S | N | S | S | S | S | S | S | Prima tabella `.CT` reale eseguita in partita; ciclo enable→effetto→disable→re-enable confermato dall'utente. Prova manuale, non un test automatico del repo. |
| Dawn of War IV, Proton x64 (prova manuale) | S | N | S | S | S | S | S | S | `DawnOfWar4_Proton.ct`, `GameAssembly.dll` PE64 (Unity IL2CPP, gioco recente): 23 coppie `alloc`/`dealloc` AA nativi + code cave remote ±2 GiB, `registersymbol`/`label`, asm x86-64; cave intra-modulo + `patchCode`/`permissions`. Ciclo completo verificato. Tabella tagliata per Cheat Star (build-locked SHA256/timestamp). |
| Dawn of War IV, tabella Windows non modificata (prova manuale) | S | — | S | S | S | S | — | — | `Dawn of War IV Cheat TableV9.ct`, fatta per Cheat Engine su Windows e usata senza modifiche: 400 KB di Lua della tabella, un controllo di build, record misti Lua e AA che si attivano a vicenda. L'utente ha confermato il 26 dicembre 2026 che funziona in gioco. L'arresto e il ripristino dei byte originali sono stati verificati solo in un processo separato con la stessa `GameAssembly.dll`. I record che esportano un file di testo non funzionano, perché gli script non possono scrivere file. |
| Prototype, Proton x86 (prova manuale) | S | N | S | S | S | S | S | S | `Prototype_Proton.ct`, `prototypeenginef.dll` PE32 (~2012): code injection via cave intra-modulo + `patchCode` (questa tabella non usa alloc remoto). Ciclo completo verificato. Dimostra code injection 32-bit; le cave remote 32-bit sono ora disponibili anche (vedi le righe Score 41 x86). |

Le righe Dominions 6, `DawnOfWar4_Proton.ct` e Prototype qui sopra sono **prove manuali su giochi reali** (25 dicembre 2026, confermate dall'utente incluso il ciclo disable/re-enable), distinte dai test automatici su fixture e dall'audit statico del campione. Le tabelle sono tagliate per Cheat Star (build-locked, asserzioni in italiano, alcune API Lua come `patchCode`/`permissions`); la parte AA nativa (`alloc`/`registersymbol`/`label`/asm) è sintassi CE standard. La riga `Dawn of War IV Cheat TableV9.ct` è la prima **tabella CE di terzi non modificata** provata live (26 dicembre 2026); la breadth su tabelle arbitrarie non modificate resta da stabilire. Una voce "Proton" nel campione statico indica soltanto il nome della variante, non una prova live.

Le tabelle devono essere in XML in chiaro. I formati binari o cifrati (`.CETRAINER`) restano esclusi. La [guida](GUIDA.md) e il [riferimento](RIFERIMENTO.md) descrivono le funzioni. I template di iniezione sono stati provati dal vivo solo su Linux nativo. I pacchetti vengono verificati offline, vedi [RELEASE.md](RELEASE.md).

Il test delle intestazioni PE32 e PE32+ usa entrambi i binari compilati. Attivando Linux `PR_SET_CHILD_SUBREAPER` tramite `rustix` sicuro (`0` `unsafe`, `#![forbid(unsafe_code)]` intatto), i processi discendenti orfani generati nel sottoalbero avviato (come `cs-score32.exe` sotto WoW64) restano adottati da Cheat Star anziché da `systemd --user` o PID 1, mantenendo la discendenza richiesta da Yama `ptrace_scope = 1`: sia **Wine32** (`wine-11.23`) sia **Proton32** (`Proton Experimental 11.0-20261221`) sono verificati **PASS** completi (puntatore 32-bit, disassemblaggio `push ebp`, PE32 AOB, pointer scan `["cs-score32.exe"+3004]+0`, Lua live RO/RW, code cave AA live, `createThread`, speedhack) insieme ai corrispondenti percorsi **Wine x64** e **Proton x64**. `PR_SET_CHILD_SUBREAPER` copre soltanto il sottoalbero avviato con `--launch` o dal test: non aggira Yama per processi già avviati esternamente, namespace utente separati o processi non-dumpable. Al termine della sessione `reap_adopted` raccoglie individualmente solo gli zombie già terminati (`state == 'Z'`, `waitpid(Some(pid), NOHANG)`), senza inviare segnali né terminare processi adottati ancora attivi.

I test Windows usano esclusivamente [score.c](tests/fixtures/score.c) e [prefissi temporanei](packaging/windows-check.sh) (`wine`, `proton`, `both`, `wine32`, `proton32`, `all`). Il test avvia il caricatore Wine o il caricatore incluso in Proton con `PR_SET_CHILD_SUBREAPER` attivo e verifica il PID e il percorso del PE. Nessuna modifica alle autorizzazioni del sistema. Il lancio tramite Steam e i giochi restano fuori dai risultati.

[La suite di confronto](tests/lua_matrix.rs) esegue per due volte le famiglie di riferimento con libreria, CLI e AppImage. Confronta i rapporti JSON o gli errori completi e l'assenza di un rapporto parziale. Copre anche timer, limiti di memoria, istruzioni, dipendenze, veto e riattivazione. I risultati riguardano le combinazioni registrate.

## Filtri e letture

Le colonne confrontano i filtri di `first` e `next` con `query` sulla stessa sequenza di byte, a parità di intervallo e allineamento. **E** indica semantica equivalente, **D** una differenza da considerare, **A** un tipo assente in `query`, **—** un filtro escluso per quel tipo. `Unknown` serve solo per iniziare. I quattro filtri relativi richiedono una base precedente. La [suite Linux](tests/linux_child.rs) usa il protocollo del figlio per controllare i campi noti e i valori attesi. La tabella descrive le regole, senza implicare una prova separata per ogni combinazione.

| Tipo nativo | Unknown | Exact | Between | Changed / Unchanged | Increased / Decreased |
|---|---|---|---|---|---|
| U8, U16, U32, U64 | E | E | E | E | E |
| I8, I16, I32, I64 | A | A | A | A | A |
| Fixed32x1000, Fixed32x100000, Fixed64x100000 | A | A | A | A | A |
| F32, F64 | E | D | D | D | E per valori finiti |
| Utf8, Utf16 | — | D | — | E | — |

- Gli interi con segno e le scale fisse richiedono il percorso nativo. Il percorso per intervallo usa interi senza segno. Non interpretare automaticamente uno come l'altro.
- Il percorso nativo confronta i valori numerici esatti e i limiti inclusivi nel tipo di origine. Il percorso per intervallo segue le [regole di arrotondamento](src/scan/offline/floating.rs). Da −0 a +0 i byte cambiano e il valore numerico rimane uguale. `Changed` rileva la differenza solo nel percorso nativo.
- La ricerca testuale nativa confronta i byte. Per confrontarla con `query` usare `case_sensitive` e la stessa codifica e lunghezza. Maschere AOB, campi di bit e filtri per variazione di una quantità specifica sono disponibili tramite `query`. Il [percorso nativo](src/scan/source.rs) separa le regioni adiacenti. La ricerca per intervallo sull'immagine può unire segmenti contigui compatibili. Nessun percorso riempie le lacune.
- Il figlio Linux fornisce mappe reali `rw-p` per la ricerca e una pagina `r--p` per la consultazione. Il test `executable_range_uses_real_mapping_flags` controlla `+X-W` sul figlio. Le [mappe simulate](src/scan/tests.rs) coprono `rw-s`, `rwxp` e l'esclusione di `/dev/`. Le [ricerche per intervallo](src/scan/query.rs) su processo live leggono in streaming più mappature leggibili senza il vecchio limite a singola regione da 4 MiB.

## Campione storico di terzi

Il [rapporto statico](packaging/roadmap.py) verifica 17 tabelle. L'impronta è `62dda5e6091581f1fdbdcd4d74e478a3597dae1183897d5bf1a697488cbad98e`. Ogni famiglia ha superato la lettura XML e la compilazione dei blocchi indicati. Questo audit è **statico**: non esegue effetti live. Prove live manuali separate (25–26 dicembre 2026) esistono per Dawn of War IV (Proton x64, tagliata e `Cheat TableV9.ct` non modificata), Prototype (Proton x86) e Dominions 6 (nativo) — vedi «Casi riproducibili». Per le altre famiglie del campione gli effetti e i cicli live restano **N**. I dati dei singoli file rimangono in locale. [La prova su disco](examples/check.rs) ha salvato una copia di ciascuna tabella, ha verificato la riapertura, il rifiuto della sovrascrittura e una modifica in un secondo file temporaneo. Tutte le 17 prove sono passate.

`--capabilities` restituisce per ogni indice e ID una famiglia, gli esiti XML, la compilazione, le chiamate dirette, i vincoli delle hotkey e le fasi non provate. `--memory` aggiunge la risoluzione delle voci e il controllo del piano con e senza simulazione. Il [riepilogo](packaging/matrix.py) sul campione senza immagine distingue 316 gruppi, 1.019 valori e 419 script. Nel motore `46d8563` la prima classificazione indicava 48 possibili modelli locali e 47 blocchi. Dopo la correzione il preflight verifica anche la compilazione Lua e il piano locale completo. Sullo stesso campione risultano 1.000 letture predisposte, 316 gruppi, 311 compilazioni offline, 32 richieste di immagine, **13 modelli locali preparati e 82 voci bloccate**. Le 35 voci riclassificate si fermavano al primo `alloc`. Le 393 voci con Lua contengono i 755 blocchi compilati.

| Famiglia e varianti del campione | File | Blocchi compilati | Miste preparate / miste | Hotkey preparate / hotkey |
|---|---:|---:|---:|---:|
| BG3, inclusa Proton | 2 | 156 | 0 / 1 | 34 / 42 |
| CK3 1.20.1.1 e 1.20.1.2, due Linux | 3 | 286 | 13 / 36 | — |
| Dawn of War IV, inclusa Proton | 2 | 73 | 0 / 15 | — |
| Tabella Linux nativa del campione | 1 | 43 | 0 / 5 | — |
| Mortal Shell II, inclusa Proton | 2 | 86 | — | 4 / 5 |
| Prototype, inclusa Proton | 2 | 14 | — | — |
| RDR2, Lua e Proton | 3 | 19 | — | 6 / 6 |
| Stellaris 4.5.2, Linux e Steam | 2 | 78 | 1 / 26 | — |
| **Totale** | **17** | **755 / 755** | **14 / 83** | **44 / 53** |

La preparazione standard avviene senza immagine, con un secondo tentativo per i dati locali. Le 69 miste rimanenti richiedono altre operazioni, tra cui istruzioni native, origini o simboli non risolti. Otto hotkey incontrano prima `aobscanmodule` e una `alloc`. Il percorso con immagine richiede una verifica per ciascuna voce. Le prove live del 25–26 dicembre 2026 usano tabelle tagliate per Cheat Star (DoW4, Prototype, Dominions 6) più una tabella CE di terzi non modificata (`Dawn of War IV Cheat TableV9.ct`); la breadth su tabelle CE arbitrarie di terzi non modificate resta da stabilire. Per distinguere l'ostacolo iniziale dalla compilazione usare `--capabilities`, `--check-mixed --local-data` e `--check-hotkeys` come illustrato nel [riferimento](RIFERIMENTO.md#comandi).

## Desktop

La [prova da tastiera](src/scanner/flow.rs) usa il ciclo grafico di eframe. Dopo la prima riapertura termina il figlio, verifica che le letture siano scadute e che il documento sia intatto, sceglie un nuovo PID, esegue un'altra scansione, aggiunge il risultato e riapre dal disco la seconda copia. La prova X11 indipendente usa [XTest](packaging/x11-keys.py) sul server Xvfb privato e attende gli eventi consegnati da winit. Le altre prove simulano i tasti della finestra principale in egui. Il test di annullamento usa eventi deterministici.

| Procedura | Wayland IT / EN | XWayland IT / EN | X11 indipendente IT / EN |
|---|---|---|---|
| [Flusso completo](packaging/desktop-check.sh) con percorsi di prova e KWin virtuale | S / S | S / S | — |
| [Flusso con Xvfb](packaging/x11-check.sh) | — | — | S / S |
| [Selettore GTK tramite portale](packaging/portal-check.sh) con annullamento, tre chiamate di apertura e due salvataggi | S / S | — | S / S |
| Tastiera fisica e controllo visivo manuale | N / N | N / N | N / N |

Il portale GTK gira su Xvfb privato in entrambe le configurazioni, mentre la finestra principale usa il backend indicato. GTK ha segnalato di non poter associare il dialogo alla finestra principale. Il test verifica i file e i risultati. La posizione della finestra e il focus fisico restano da controllare manualmente con la [sequenza di tasti](GUIDA.md#scorciatoie-da-tastiera). Per ripetere i controlli consultare [RELEASE.md](RELEASE.md).