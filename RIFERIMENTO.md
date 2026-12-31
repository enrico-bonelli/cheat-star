# Cheat Star · Riferimento per terminale e script

[README](README.md) · [Guida all’uso](GUIDA.md) · [English reference](REFERENCE.md) · [Compatibilità](COMPATIBILITY-IT.md)

Per l’app desktop vedi la [guida all’uso](GUIDA.md). La [versione inglese](REFERENCE.md) contiene in più il dettaglio delle singole funzioni Lua offline.

## Indice

- [Comandi](#comandi)
- [Sessioni da terminale](#sessioni-da-terminale): [comandi](#comandi-di-sessione), [ricerca per intervallo](#ricerca-per-intervallo), [puntatori](#scansione-puntatori)
- [Lua su un gioco in esecuzione](#lua-su-un-gioco-in-esecuzione)
- [Lua offline](#motore-lua-53-offline): [dati AA su immagine](#dati-aa-su-immagine), [dati locali](#leggere-i-dati-locali-da-lua)
- [Controllo Auto Assembler](#controllo-statico-auto-assembler) e [script misti](#verificare-insieme-lua-e-auto-assembler)
- [Provare lo scanner senza un gioco](#provare-lo-scanner-senza-un-gioco)

## Comandi

`cheat-star [TABELLA.CT]` apre l’app desktop. I comandi seguenti non richiedono un desktop. Con un AppImage usa il suo percorso al posto di `cheat-star`.

| Comando | Scopo | Esegue script |
| --- | --- | :---: |
| `--check-table TABELLA.CT` | Conta voci supportate, script e dipendenze | no |
| `--capabilities TABELLA.CT [--memory IMMAGINE.json]` | Indica che cosa serve a ogni voce | no |
| `--check-lua TABELLA.CT` | Compila tutto il Lua | no |
| `--audit-lua TABELLA.CT...` | Elenca le funzioni Lua usate e quelle mancanti | no |
| `--check-aa TABELLA.CT [--memory IMMAGINE.json]` | Controlla dichiarazioni, dati e rilasci Auto Assembler | no |
| `--check-mixed TABELLA.CT [--local-data]` | Controlla gli script con Auto Assembler e Lua | no |
| `--check-hotkeys TABELLA.CT` | Controlla le scorciatoie salvate | no |
| `--compare-tables PRIMA.CT DOPO.CT` | Elenca le differenze tra due tabelle | no |
| `--repair-table TABELLA.CT (--pid PID \| --exe GIOCO.exe) [--output NUOVA.CT]` | [Cerca i nuovi indirizzi](GUIDA.md#tabelle-per-unaltra-versione-del-gioco) dopo un aggiornamento | no |
| `--run-lua TABELLA.CT [ID[@INDICE]] ...` | Esegue Lua [offline](#motore-lua-53-offline) o su un [gioco](#lua-su-un-gioco-in-esecuzione) | **sì** |
| `--session ...` | [Sessione da terminale](#sessioni-da-terminale) con righe JSON | su richiesta |
| `--mcp [--allow-write] [--process NOME]...` | [Server per agenti AI](GUIDA.md#creare-una-tabella-con-un-agente-ai) | su richiesta |
| `--version`, `--help` | Versione e uso | no |

I risultati sono in JSON, tranne quelli di `--check-table`. Il codice di uscita 0 indica un comando concluso, 1 un errore e 2 argomenti non validi. Un rapporto concluso può comunque segnalare problemi: leggine i campi. I rapporti possono contenere indirizzi e parti di script, quindi controllali prima di condividerli.

`CHEAT_STAR_LUA_TIMEOUT` imposta il tempo limite di Lua in secondi, da 1 a 3600. Il valore predefinito è 5.

## Sessioni da terminale

Una sessione legge un comando JSON per riga e scrive una risposta JSON per riga.

| Avvio | Destinazione |
| --- | --- |
| `cheat-star --session --pid PID` | Un programma in esecuzione, in sola lettura |
| `cheat-star --session --launch -- PROGRAMMA [ARGOMENTI...]` | Un programma avviato da Cheat Star |
| `cheat-star --session --image IMMAGINE.json` | Un’immagine di memoria offline, sempre in sola lettura |

Aggiungi `--allow-write` dopo `--pid PID` o `--launch` per consentire modifiche al gioco.

Con `--launch` i programmi avviati a loro volta dal primo, come i giochi a 32 bit sotto Wine, restano sotto Cheat Star nell’albero dei processi e si possono leggere anche con `kernel.yama.ptrace_scope = 1`. Non vale per programmi avviati altrove, namespace utente separati o processi non-dumpable.

Prova dalla cartella dei sorgenti con `cheat-star --session --image tests/fixtures/bytes.json`, usando un nome di file nuovo:

```jsonl
{"op":"first","kind":"I32","value":"40"}
{"op":"next","filter":"unchanged"}
{"op":"add","row":0,"name":"Punteggio"}
{"op":"watch","entry":0}
{"op":"disconnect"}
{"op":"save","path":"copia.CT"}
{"op":"open","path":"copia.CT"}
{"op":"quit"}
```

Gli indici partono da zero. Ogni risposta elenca fino a 256 righe. Le basi dense richiedono un affinamento prima dell’aggiunta. Ometti `value` per un valore iniziale ignoto. Con `high` ottieni un intervallo inclusivo. I filtri sono `exact`, `between`, `changed`, `unchanged`, `increased` e `decreased`. Una richiesta errata conserva la base confermata. Salva prima di `quit` o della fine dell’input. Una sessione scollegata permette di salvare il documento. I tipi sono `I8`, `U8`, `I16`, `U16`, `I32`, `U32`, `I64`, `U64`, `F32`, `F64`, `Fixed32x1000`, `Fixed32x100000`, `Fixed64x100000`, `Utf8` e `Utf16`.

### Comandi di sessione

Gli indirizzi sono numeri decimali. I campi tra parentesi quadre sono facoltativi.

| `op` | Campi | Effetto |
| --- | --- | --- |
| `status` | | Contesto, PID, `writable`, `frozen`, errori di blocco, documento, basi e `pointers` |
| `connect` | `pid` o `image` | Cambia destinazione. Azzera scansioni e blocchi, conserva i puntatori |
| `disconnect`, `quit` | | Scollega, chiude la sessione |
| `open`, `save` | `path` | Apre una tabella, salva in un file nuovo |
| `first` | `kind`, [`value`, `high`] | Prima scansione |
| `next` | `filter`, [`value`, `high`] | Affina la scansione |
| `add` | `row`, `name` | Aggiunge un risultato alla tabella |
| `query` | `request`, [`refine`] | [Ricerca per intervallo](#ricerca-per-intervallo) |
| `aob_module` | `module`, `pattern`, [`protection`] | Cerca una sequenza di byte in un modulo |
| `watch` | `entry` | Legge una voce: `address`, `value` ed `editable` |
| `write` | `address`, `kind`, `value` | Scrive un valore |
| `write` | `address`, `hex` | Scrive byte |
| `write` | `entry`, `value` | Scrive su una voce della tabella |
| `freeze`, `unfreeze` | `entry`, `value`; [`entry`] | Blocca un valore, ne sblocca uno o tutti |
| `modules` | | Elenca i moduli con `name`, `base`, `size`, `format` e `pointer_width` |
| `disassemble` | `address`, [`count`] | Decodifica istruzioni: 16 se non indicato, al massimo 512 |
| `assemble` | `address`, `instruction` | Codifica un’istruzione, per esempio `mov eax, #999` |
| `auto_assemble_check` | `script`, [`enable`, `allow_code_patch`] | Controlla uno script senza scrivere |
| `auto_assemble` | `script`, [`enable`, `allow_code_patch`] | Applica uno script |
| `alloc` | `size`, [`near`, `allow_code_patch`] | Alloca memoria eseguibile nel gioco |
| `dealloc` | `address`, [`size`, `allow_code_patch`] | La libera. `size` serve solo per memoria non allocata da questa sessione |
| `injection_template` | `address`, [`kind`, `symbol`, `alloc_size`] | Crea uno script. `kind` è `aob` o `code` |
| `watch_start` | `address`, `kind`, `size` | Watchpoint hardware. `kind` è `write`, `read_write` o `execute` |
| `watch_hits`, `watch_stop` | | Ne legge gli eventi, lo termina |
| `watch_instruction_start` | `address` | Registra gli indirizzi usati da un’istruzione |
| `watch_instruction_hits`, `watch_instruction_stop` | | Li legge, termina |
| `commonality_scan` | `group1`, `group2`, [`source`, `start_offset`, `size`, `follow_pointers`, `sub_size`, `include_disjoint`, `max_results`] | Confronta due gruppi di strutture |
| `pointer_scan`, `pointer_rescan`, `pointer_add`, `chains` | | Vedi [Scansione puntatori](#scansione-puntatori) |
| `speed` | [`speed`, `allow_code_patch`] | Legge o cambia la [velocità del gioco](GUIDA.md#velocità-del-gioco) |
| `run_lua` | [`record`, `allow_records`, `advance_ms`] | Esegue il Lua della tabella aperta |

- **Scrivere** richiede `--allow-write`, altrimenti la risposta riporta `"code":"read_only"`. I singoli valori si scrivono solo nella memoria privata non eseguibile (`rw-p`). L’app desktop ammette anche `rwxp`, dove i vecchi giochi sotto Wine tengono i dati. Il testo deve rientrare nella lunghezza della voce, non può contenere NUL e viene completato con zeri. `editable` nella risposta di `watch` è il testo esatto da usare con `write` e `freeze`.
- **Modificare il codice** richiede anche `"allow_code_patch":true` nel comando: `auto_assemble`, `alloc`, `dealloc` e `speed`. `alloc` funziona nei giochi a 64 e a 32 bit, nativi e sotto Wine e Proton.
- **I watchpoint** coprono i thread esistenti e quelli nuovi. Finché uno è attivo, avviarne un altro risponde `"code":"busy"`.
- **`injection_template`** funziona anche su un’immagine. Controlla `kind` nella risposta: vale `code` se non esiste una firma univoca.
- **Quando il programma termina** collegati al nuovo PID e ripeti la ricerca. Il documento resta aperto. Se `connect` fallisce, la destinazione precedente resta collegata finché è valida.

### Ricerca per intervallo

Per cercare la sequenza di byte iniziale sull’immagine invia `{"op":"query","request":{"range":{"start":4096,"end":4100},"vartype":8,"option":1,"low":"A? 71 ?? C4"}}`. Gli estremi JSON sono numeri decimali e sui processi Linux la ricerca scorre più mappature leggibili senza limite di 4 MiB. L’opzione `"refine":true` accanto a `"op"` filtra i risultati sullo stesso intervallo rileggendo solo i candidati. Mantieni protezione e allineamento della prima ricerca. Ogni risultato deve rientrare per intero nelle regioni ancora ammesse. Per cambiare i filtri avvia una nuova ricerca. Una nuova ricerca riuscita sostituisce la base precedente. Solo `first` e `next` producono righe per `add`. I codici di `vartype`, `option` e `rounding` sono nel [riferimento inglese](REFERENCE.md#range-queries).

### Scansione puntatori

Usa `pointer_scan` su un processo Linux o Wine oppure su un’immagine offline. Solo `target` è obbligatorio. Il terminale accetta indirizzi e offset numerici in decimale. Nella finestra **Scanner puntatori** inseriscili in esadecimale.

```json
{"op":"pointer_scan","target":123456,"max_depth":4,"max_offset":4096,"static_only":true,"max_results":10000,"max_edges":4000000,"max_visits":2000000,"unaligned":false}
```

L’esempio mostra le opzioni predefinite. La profondità ammessa è 1–7 e l’offset massimo per passo è 0–1048576 byte. Per includere anche le radici dinamiche imposta `static_only` a `false`. Con `unaligned:true` o **Controlla ogni byte** la scansione esamina ogni posizione sia a 32 sia a 64 bit.

I risultati privilegiano le radici statiche, poi la profondità minore e la somma degli offset più bassa. A parità contano gli offset dalla radice alla destinazione, poi l’indirizzo della radice. La risposta indica `width`, `edges_indexed`, il numero di catene conservate in `count` e le prime 256 in `paths`. Ogni percorso include `module`, `base_offset`, `root`, `offsets`, `base` ed `expression`.

| Opzione | Intervallo | Avviso se il risultato è parziale |
|---|---|---|
| `max_edges` | 1–8000000 | `truncated_edges` indica che l’indice ha escluso dei puntatori. |
| `max_visits` | 1–16000000 | `truncated_search` indica che restano collegamenti da esaminare. Il conteggio comprende tutte le profondità e i cicli scartati. |
| `max_results` | 1–100000 | `truncated_results` indica che sono state conservate solo le migliori catene tra quelle trovate. |

La GUI mostra prima l’avanzamento dell’indicizzazione, poi la percentuale del limite di ricerca utilizzata. Una ricerca parziale con zero risultati può aver saltato catene valide.

- `{"op":"pointer_rescan","target":654321}` rivaluta solo i percorsi conservati, anche dopo `connect`. Una radice statica deve rientrare per intero nel modulo corrente. Nelle immagini offline specifica la dimensione del modulo con `size`.
- `{"op":"pointer_add","index":0,"name":"Punteggio","kind":"I32"}` aggiunge il percorso alla tabella con gli offset in ordine Cheat Engine.

Gli avvisi restano disponibili in `status` e `pointer_rescan` anche se nessun percorso sopravvive. Una nuova scansione riuscita li sostituisce. `disconnect` li azzera insieme ai percorsi.

Su due immagini della stessa larghezza, con il campo spostato, prova `{"op":"chains","roots":[4096,4100],"target":8192,"other":"dopo.json","moved":12288,"depth":2}`. I numeri sono decimali. Sono ammesse 1–4096 radici e 1–16 letture per catena. Restano solo le radici che raggiungono entrambe le destinazioni allo stesso livello tramite puntatori esatti. Cicli e lacune vengono scartati. Non vengono dedotti offset.

## Lua su un gioco in esecuzione

```sh
cheat-star --run-lua TABELLA.CT [ID[@INDICE]] --pid PID [--allow-write]
cheat-star --run-lua TABELLA.CT [ID[@INDICE]] --launch [--allow-write] -- PROGRAMMA [ARGOMENTI...]
```

In una sessione usa `run_lua`. Senza `--allow-write` il gioco resta in sola lettura. Le opzioni live non si combinano con `--memory`, `--simulate-writes` o `--local-data`. Un programma avviato con `--launch` viene chiuso alla fine del comando.

| Scopo | Funzioni |
| --- | --- |
| Processo e moduli | `getOpenedProcessID`, `enumModules`, `process`, `openProcess` (solo il programma collegato) |
| Ricerca | `AOBScan`, `AOBScanModule`, `AOBScanUnique`, `AOBScanModuleUnique`, `createMemScan` |
| Disassemblare e assemblare | `disassemble`, `getInstructionSize`, `getPreviousOpcode`, `splitDisassembledString`, `assemble` |
| Auto Assembler | `autoAssembleCheck` controlla senza scrivere, `autoAssemble` applica |
| Memoria | `allocateMemory`, `deAlloc`, `fullAccess`, `patchCode`, `compareExchangeInteger` |
| Controllo | `pause`, `unpause`, `debug_setBreakpoint` e funzioni collegate, `speedhack_setSpeed`, `speedhack_getSpeed` |
| Unity | [funzioni `mono_*`](GUIDA.md#classi-dei-giochi-mono-e-il2cpp) |
| Lua | `setmetatable`, `getmetatable`, `rawset`, `rawlen`, `bit32`, `os.clock`, `os.date`, `os.time`, `os.difftime` |

- `io`, `os.execute`, `require`, `loadfile` e `dofile` non sono disponibili. `load` accetta solo testo, fino a 256 KiB.
- Allocazioni e modifiche al codice funzionano nei giochi a 64 e a 32 bit sotto Wine e Proton e nei giochi Linux nativi a 64 bit. I giochi a 64 bit sotto Wine e Proton richiedono Linux 6.4 o successivo.
- **`luacall(comando)`** in uno script Auto Assembler esegue una riga del Lua della tabella. Parte per ultima, quando gli `assert` sono riusciti e patch, cave, thread e simboli sono già al loro posto, ovunque si trovi la riga. Se il comando fallisce durante l’attivazione, lo script viene annullato: tornano i byte e i simboli originali e le sue cave vengono liberate. Le cave restano se lo script ha avviato un thread o se un comando aveva già modificato il gioco, perché potrebbero essere ancora in uso. Non si annulla ciò che hanno fatto i comandi stessi, né uno script che ha anche liberato memoria con `dealloc`. In `[DISABLE]` il codice originale resta ripristinato.
- `createThread(indirizzo)` avvia codice dello script su un nuovo thread del gioco dopo tutte le patch. Il gioco deve essere in esecuzione: se è fermo, lo script fallisce entro tre secondi e viene annullato. `createThreadAndWait` non è supportata.
- Le finestre create con `createForm` sono al massimo 32 insieme. `showModal`, `Anchors`, le immagini e il disegno su `Canvas` non sono supportati.
- I comandi JSONL `auto_assemble_check` e `auto_assemble` non eseguono Lua. Per gli script con `{$lua}` usa le API Lua di una tabella fidata. Durante la preparazione di un gruppo di modifiche AA, Lua può leggere valori e restituire testo da assemblare. Il motore blocca le modifiche ai simboli, la registrazione di callback e le esecuzioni AA annidate. Le funzioni `write*` e `sleep` funzionano quando lo script viene eseguito davvero, non durante i controlli. Le stampe e le modifiche agli oggetti Lua condivisi restano fuori dal ripristino. Conserva il `disableInfo` originale per riusare le etichette private e rimuovere con `unregistersymbol(*)` i simboli della singola attivazione.
- `splitDisassembledString(line)` restituisce il campo extra, l’opcode, i byte e l’indirizzo in maiuscolo. Con un’immagine o una sessione live può mostrare i valori a indirizzi statici, inclusi gli operandi relativi a RIP, e risolvere i nomi delle destinazioni. Il riconoscimento di testo e numeri in virgola mobile è euristico. Se mancano informazioni, ad esempio il valore di un registro, conserva il campo extra originale. In Lua `disassemble` e `getInstructionSize` segnalano un errore per istruzioni non valide o troncate.

## Motore Lua 5.3 offline

Cheat Star legge le schede `LuaScriptEntry` in ordine. Il controllo compila ogni scheda non vuota separatamente. La prova esplicita con `--run-lua` parte solo dopo che tutte le schede e le voci selezionate hanno superato la compilazione. Le schede condividono le variabili globali. Le variabili locali rimangono nella scheda di origine. I numeri di riga seguono l’anteprima unita con un ritorno a capo tra le schede.

Con `moActivateChildrenAsWell` indica ogni figlio diretto con `--allow-record ID@INDICE`. Un veto annulla le nuove attivazioni in ordine inverso. Con `moDeactivateChildrenAsWell` vengono fermati soltanto figli già ammessi. `moBindActivation` abilita entrambi. `moHideChildren` chiude il gruppo all’apertura. Puoi espanderlo nell’editor senza avviare script. Nel runtime `Collapsed` segue lo stato del gruppo, salvo `moAlwaysHideChildren`. Le opzioni di apertura manuale consentono di modificare `Collapsed` senza attivare i figli. Il padre risulta attivo quando partono i figli. In disattivazione il motore ferma i figli in ordine di tabella, poi il padre. In una simulazione `moRecursiveSetValue` salta gli script e le conversioni incompatibili. Applica anche i convertitori personalizzati. Una destinazione mancante o sovrapposta blocca la scrittura.

Il protocollo per i campi nominati rimane nei [test Linux](tests/linux_child.rs). Lua riceve una copia di quattro byte. Il test invia il risultato al figlio dopo la disattivazione.

Per `--run-lua` e per il comando JSONL `run_lua` puoi impostare `CHEAT_STAR_LUA_TIMEOUT` da 1 a 3600 secondi. Il valore predefinito è 5. Con `--simulate-writes` puoi assegnare numeri frazionari ai record decimali e in virgola mobile. Gli interi esadecimali accettano un solo prefisso facoltativo `$`, `0x` o `0X`. Le stringhe devono rientrare nella lunghezza dichiarata. I byte residui vengono azzerati.

- `cheat-star --check-lua tabella.CT` compila lo script della tabella e ogni blocco `{$lua}` senza eseguirli. Il rapporto JSON indica anche le voci miste con Auto Assembler. Le righe degli errori partono da 1 nel campo XML decodificato. La compilazione verifica solo la sintassi.
- `cheat-star --audit-lua tabella.CT` conta le chiamate globali dirette senza eseguire il codice. Il JSON mostra per ogni nome fino a cinque esempi con ID, fase e riga. Con più file, ad esempio `cheat-star --audit-lua *.ct`, ordina i nomi non risolti per numero di chiamate e indica quante tabelle li usano. Ogni file viene analizzato separatamente. La presenza di una funzione non garantisce che l’intero script funzioni.
- La categoria `virtual` distingue le API simulate. `virtual_calls` conta i punti di chiamata che le usano. I controlli Lua, gli appunti e i percorsi dei dialoghi restano nella sessione. Nelle esecuzioni offline le finestre non appaiono. Con un processo collegato, invece, l’app apre le finestre create dalla tabella con `createForm`.
- Per provare le hotkey Lua usa `cheat-star --run-lua tabella.CT --responses tasti.json --advance-ms 20`. Con `{"keys":[{"at_ms":5,"key":116,"down":true},{"at_ms":20,"key":116,"down":false}]}` il motore preme F5 al millisecondo 5 e lo rilascia al 20. Il tempo parte dopo l’attivazione della voce. A parità di tempo vengono prima i tasti in ordine di file, poi i timer. La tastiera resta interna alla sessione. Il motore non legge né invia input al desktop o al gioco.
- `createHotkey` associa una funzione a una combinazione da uno a cinque tasti. La disattivazione della voce rimuove le sue associazioni. `processMessages()` esegue i timer già scaduti senza avanzare il tempo. `HotkeyCount` e `Hotkey[i].Keys` permettono di consultare le combinazioni salvate nelle voci XML. Per impostazione predefinita le azioni XML restano inattive.
- `cheat-star --check-hotkeys tabella.CT` controlla ogni voce con hotkey, senza eseguire Lua. Il rapporto JSON mostra descrizione, selettore, requisiti e impedimenti per voce. Per distinguere ID duplicati usa il selettore restituito, ad esempio `41@2` per l’ID 41 alla terza posizione della tabella. L’indice parte da zero, comprende gruppi e figli e segue l’ordine originale della sessione. Funziona per la voce principale, `--allow-record` e `--allow-hotkey`. Rigenera i selettori dopo un riordino salvato.
- Se una direttiva AA impedisce la preparazione, `aa_blocker` riporta la prima operazione respinta, fase, riga, motivo e numero di blocchi Lua non vuoti. Le righe partono da 1 all’interno di `AssemblerScript`. `aa_blockers` conta le associazioni interessate per operazione. Una voce con due hotkey contribuisce due volte. Il controllo statico `--check-aa` può riconoscere una direttiva che il runtime offline non esegue.
- Per abilitare le hotkey XML della voce 41 durante una prova usa `cheat-star --run-lua tabella.CT --allow-hotkey 41 --responses tasti.json --advance-ms 20`. L’ID è quello della voce, non della combinazione. La voce parte inattiva. Il motore gestisce attivazione, disattivazione e cambio di stato degli script Lua. Le azioni per impostare, aumentare o diminuire un valore numerico richiedono anche `--memory immagine.json --simulate-writes` e agiscono solo sulla copia temporanea. Se più voci condividono lo stesso ID, specifica anche l’indice. Ogni sessione esegue l’eventuale script iniziale della tabella, quindi usa solo file fidati.
- Per riprodurre le risposte usa `cheat-star --run-lua tabella.CT --responses risposte.json`. Ad esempio, `{"clipboard":"esempio","dialogs":[{"input":"42"},{"message":"no"},"cancel"]}` prepara gli appunti, risponde a una richiesta di testo e a una conferma, poi annulla il terzo dialogo. Le risposte devono seguire l’ordine delle chiamate. Senza file, il motore annulla i dialoghi o risponde negativamente alle conferme.
- `registerCustomTypeLua` registra due funzioni di conversione per un tipo numerico da 1 a 16 byte. `registerCustomTypeAutoAssembler(script)` analizza `TypeName`, `ByteSize`, `UsesFloat` e convalida `ConvertRoutine`/`ConvertBackRoutine` tramite `iced-x86` senza mai eseguire codice nativo nell’host, emulando i pattern sicuri comuni (identità, byte-swap, scala fissa `x1000`/`x100000`) e registrando i metadati per gli altri routine valide. `getCustomType` cerca il tipo nella sessione. Le voci `Custom` usano il convertitore dell’omonimo tipo quando è presente. Le letture richiedono un’immagine e le modifiche alla copia privata richiedono anche `--simulate-writes`.
- **Funzioni Lua di Cheat Engine:** sono sempre disponibili i 14 convertitori `byteTableTo*` / `*ToByteTable` (indicizzazione 1-based, segno opzionale, offset opzionale, UTF-16LE), gli operatori bitwise globali `bAnd`, `bOr`, `bXor`, `bShl`, `bShr`, `bNot`, i metadati processo (`process`, `getCEVersion()`, `getProcesslist()`, `getProcessIDFromProcessName`, `openProcess`/`OpenProcess` limitato al solo processo già autorizzato, `getAutoAttachList()` con `strings_*`), `getMemoryViewForm()` virtuale, `collectgarbage` sicuro (rifiuta `"stop"`/`"setpause"`/`"setstepmul"`) e `load` testuale sandboxed (rifiuta bytecode `\x1bLua` e modalità binarie, massimo 256 KiB). Su immagine o sessione live: `getPreviousOpcode(address)` e, con permessi di scrittura (`--simulate-writes` o sessione live `ReadWrite`), `patchCode` (`CodePatch`, con verifica byte attesi), `compareExchangeInteger`, `fullAccess` (`CodePatch`), `pause()`/`unpause()` (`SIGSTOP`/`SIGCONT` con ripresa automatica garantita anche in caso di errore o timeout), e in live le API hardware watchpoint multi-slot `DR0–DR3` (`debug_setBreakpoint` con `bpmDebugRegister`, `bptExecute`/`bptAccess`/`bptWrite`, fino a 4 watchpoint simultanei via `Session::watch_access_multi`, `debug_getBreakpointList`, `debug_removeBreakpoint` e `debug_getBreakpointHits`) con distacco automatico garantito in chiusura o errore.
- `createMemoryStream()` crea un flusso privato. Il valore `Memory` identifica solo un buffer virtuale. `copyMemory` richiede un’immagine e una destinazione esplicita. Le funzioni `read…Local` leggono soltanto i flussi di questa esecuzione.
- Nel rapporto di `--audit-lua`, `record_references` associa gli ID letterali alle voci corrispondenti. Durante una prova con `--allow-record`, il campo `dependencies` elenca i cambi di stato avvenuti, inclusi i rilasci automatici. I riferimenti trovati durante l’analisi non autorizzano l’esecuzione di una voce.
- `errorOnLookupFailure(false)` restituisce la modalità precedente e fa restituire zero a `getAddress` per le espressioni non risolte. `getAddressSafe` continua a restituire `nil`. `getNameFromAddress` cerca prima un simbolo esatto, poi un modulo con offset e infine restituisce l’indirizzo esadecimale.
- Con `--memory`, `enumModules()`, `inModule` e `getMemoryRegion` consultano soltanto i metadati dell’immagine. Anche due segmenti adiacenti conservano permessi separati. Un eventuale campo `path` descrive il modulo e non apre alcun file.
- Le funzioni CE accettano anche l’iniziale maiuscola. `showMessage` registra il messaggio nel risultato e `getOpenedProcessID()` restituisce zero nella sessione offline. `rawget` legge campi Lua senza richiamare i metodi del record. `getModuleSize` usa il campo esadecimale facoltativo `size` del modulo nell’immagine. `writeString` richiede la simulazione e accetta anche UTF-16LE.
- `cheat-star --run-lua tabella.CT` esegue solo lo script della tabella. Con un ID decimale, ad esempio `--run-lua tabella.CT 42`, esegue poi i blocchi comuni, di attivazione e di disattivazione della voce scelta. Il risultato JSON raccoglie le stampe e i simboli temporanei.
- Con `--memory` e `--simulate-writes`, i record CT accettano anche istruzioni native e un’origine restituita da Lua seguita da una riga di dati. Questa estensione dei record riguarda solo la simulazione. Ogni modifica all’immagine può occupare al massimo 4.096 byte. L’esecuzione Lua ammette 4.096 scritture per un totale di 1 MiB. Il motore verifica l’intero gruppo prima di applicarlo. Se una scrittura fallisce, tenta il ripristino in ordine inverso. Una scrittura parziale o un ripristino fallito interrompono l’esecuzione. Un processo attivo può modificare la propria memoria fra due operazioni.
- Se la voce 42 usa `getMemoryRecordByID(7).Active = true`, esegui `cheat-star --run-lua tabella.CT 42 --allow-record 7`. Ripeti `--allow-record` per ogni altro script fidato che vuoi rendere disponibile. L’opzione consente l’attivazione su richiesta. Il motore verifica tutti gli script indicati prima di eseguire il primo blocco.
- Per provare le letture senza aprire un gioco, esegui `cheat-star --run-lua examples/tour.CT --memory examples/tour.json` dalla cartella dei sorgenti. Lo script legge l’energia (100) direttamente e la velocità (1,5) attraverso due puntatori. Il file JSON contiene solo dati fittizi. Senza `--memory` lo script di esempio non stampa nulla.
- Se usi i selettori `ID@INDICE`, la diagnosi di un ciclo mostra gli indici originali anche dopo uno spostamento delle voci. La [prova integrata](tests/lua_matrix.rs) verifica il comportamento con tre voci di ID 41.
- Gli errori delle callback indicano la voce con `ID@INDICE`, la fase e il blocco che ha registrato il gestore. Per timer e hotkey l’orario è quello di inizio dell’evento. Se anche la notifica finale fallisce, la causa iniziale resta in primo piano e la seconda compare sotto `Also failed`.
- Ogni attivazione ha un ciclo indipendente. Quando una voce si disattiva, il motore elimina i timer e le hotkey Lua creati dalla voce, scollega le sue callback e rimuove i convertitori registrati nel ciclo. Un veto all’attivazione annulla queste registrazioni. Un veto alla disattivazione lascia la voce attiva. Le variabili Lua ordinarie rimangono disponibili nella sessione. Le prove sono in [tests/lua_cycles.rs](tests/lua_cycles.rs).
- Per provare i timer aggiungi `--advance-ms 250` al comando con `tour.json`. Dopo 250 millisecondi virtuali la demo rinomina temporaneamente la voce e stampa `250`, `Energy sample` e `100`. Senza questa opzione i timer non vengono eseguiti. La funzione `sleep(ms)` avanza solo l’orologio virtuale. Il programma non attende il tempo reale.
- Con `--advance-ms 500` il secondo timer ricostruisce la catena della velocità partendo dal secondo puntatore. `Value` mostra i bit in esadecimale (`3FC00000`) e `NumericalValue` restituisce `1.5`. Le modifiche a indirizzi, offset e formati valgono solo per la prova corrente.
- Con `--advance-ms 750` il terzo timer legge il nome fittizio `Nova` in UTF-16LE. Poi interpreta l’energia come un byte e ricava l’etichetta `Full` per il valore `100` da `DropDownList`. Le liste e i cambi di tipo restano nella sessione Lua.
- Per provare le scritture su una copia temporanea, esegui `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1000 --simulate-writes`. La demo mostra i byte dell’energia (`64 00 00 00`), modifica cinque bit a partire dal bit 6 e legge `676`. Senza `--simulate-writes` i dati restano in sola lettura. Il JSON originale contiene sempre `100`.
- Per provare la lista dinamica esegui `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1250`. La demo crea un gruppo, vi sposta una copia del record del nome e duplica il gruppo. Dopo aver eliminato il primo gruppo, legge `Nova` dalla copia e la elimina. Il risultato finale `1250`, `Nova`, `5` conferma che restano le cinque voci iniziali.
- Per provare le ricerche Lua esegui `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1500`. La demo trova `Nova` all’indirizzo `00001400` sia con `AOBScan` sia con `createMemScan` e `createFoundList`. La ricerca usa solo i segmenti dell’immagine JSON. Il campo facoltativo `protection` indica gli attributi del segmento con le lettere `W`, `X` e `C`. Se manca, nessuno dei tre attributi è attivo. `createStringList()` funziona anche senza immagine. Le scansioni supportano un sottoinsieme dei tipi e delle opzioni di Cheat Engine descritto nel [riferimento inglese](REFERENCE.md#offline-lua-searches).
- Con `--advance-ms 1750` la demo cerca la velocità come `vtSingle`, l’ora come `vtDouble` e cinque bit dell’energia come `vtBinary`. L’ultima riga mostra `1.5`, `12`, la posizione iniziale `6` e il valore `00001`. Aggiungendo `--simulate-writes` si ottiene `01010` sulla copia temporanea. Nelle ricerche decimali passa il numero come stringa per conservare gli zeri finali. La precisione usata per `'3'` e `'3.00'` è diversa.
- Usa l’esecuzione solo con script fidati. Ogni prova ha un ambiente nuovo e limiti di risorse, senza garanzie di isolamento per codice ostile. Puoi leggere le voci e risolvere simboli e indirizzi locali. Lo stato `Active` dura solo per la prova. Il motore Lua non modifica mai il file XML e valuta gli script solo con `--run-lua` o con il comando JSONL `run_lua`. Per impostazione predefinita nelle voci miste accetta `define(nome, espressione)` e, con `--memory` o processo live, `assert(indirizzo, byte)`. I controlli rispettano l’ordine dei blocchi Lua e vedono le scritture precedenti. Un valore diverso o byte mancanti interrompono la prova. Aprire la tabella nell’editor desktop lascia sempre gli script inattivi.

### Dati AA su immagine

Esegui `cheat-star --run-lua tests/fixtures/bytes.xml 41 --memory tests/fixtures/bytes.json --simulate-writes` per osservare 42 all’attivazione e 40 alla disattivazione. La voce 42 usa solo AA. La prova richiede file fidati. L’inizializzatore della tabella, se presente, parte anche per una voce solo AA.

`aobscan` e `aobscanmodule` richiedono una sola corrispondenza nell’immagine iniziale e, per il modulo, una dimensione esplicita. Le dichiarazioni condivise valgono in entrambe le fasi. I nomi definiti durante Enable valgono solo in quella fase salvo esportazione esplicita con `registersymbol`. Usa `unregistersymbol` per ritirare il simbolo nella stessa sessione su immagine. Usa `Score: db 2A 00` o un’origine su una riga separata. Le direttive `db`, `dw`, `dd` e `dq` accettano interi di 1, 2, 4 e 8 byte in ordine little-endian. Il formato predefinito è esadecimale. Usa `#` per il decimale. Il cursore avanza dopo ogni riga e viene azzerato al cambio di sezione o blocco Lua. `label(Cell)` dichiara un nome da posizionare con `Cell:` prima dell’uso nella stessa fase. Vedi [layout.xml](tests/fixtures/layout.xml). Sono ammessi da 1 a 4096 byte in Enable o Disable, soltanto nella copia simulata. I dati locali con etichette richiedono la modalità separata `--local-data`. Le istruzioni native e il testo AA prodotto da Lua restano esclusi.

### Leggere i dati locali da Lua

Prova la [tabella sintetica](tests/fixtures/local-data.xml) dal pacchetto sorgente. L’output contiene i due numeri `1` e `2` separati da una tabulazione.

```sh
cheat-star --run-lua tests/fixtures/local-data.xml 41 --local-data 41@0
```

Ripeti `--local-data ID@INDICE` per ogni voce che deve leggere i propri dati. Sono ammesse la voce principale e le dipendenze indicate con `--allow-record`. Il modello deve essere `ready`. Prima di avviare Lua il motore verifica tutte le voci selezionate. Puoi autorizzare fino a 32 modelli e 8 MiB complessivi, con un massimo di 1 MiB per voce. La modalità esclude `--memory` e `--simulate-writes`.

Usa `readInteger('Item')` oppure `readInteger('Item+4')`. I nomi esportati ignorano maiuscole e minuscole. Gli offset sono in byte, esadecimali oppure decimali con `#`. Un nome invisibile, un indirizzo numerico o una lettura che supera la fine del buffer restituiscono `nil`. Le callback usano i simboli dell’attivazione che le ha installate. Alla disattivazione il motore elimina i buffer. Lua non può modificarli.

### Preparazione delle voci con un’immagine

Con `--capabilities tabella.CT --memory immagine.json` controlli anche la risoluzione delle voci e la preparazione con e senza simulazione. La matrice separa compilazione, chiamate dirette, permessi, hotkey, dati locali e operazioni non provate. `prepared` indica che è stato costruito un piano. Nessuno script viene avviato.

## Controllo statico Auto Assembler

Esegui `cheat-star --check-aa tabella.CT` per leggere il rapporto JSON. Per ogni script trovi le dichiarazioni, i simboli esportati, le righe di rilascio, le etichette e la posizione relativa dei dati. Le righe partono da 1 nel campo `AssemblerScript` decodificato. Un offset sconosciuto resta `null`. Il controllo non esegue Lua, non genera codice macchina e non apre il gioco.

Con `cheat-star --check-aa tabella.CT --memory immagine.json` puoi verificare anche le sorgenti di `assert` e `readmem`. Il formato è quello di `examples/tour.json`. Entrambe le fasi leggono gli stessi byte originali. Per esempio, `assert("demo"+100,64 ?? 00 00)` trova una corrispondenza nell’immagine di esempio. Senza immagine le verifiche restano `unchecked`.

In `verification` trovi i conteggi delle corrispondenze, delle differenze, degli intervalli leggibili, dei dati mancanti e degli indirizzi irrisolti. Per una differenza, `mismatch_offset` indica il primo byte diverso a partire da zero. Con un’immagine, una verifica fallita o impossibile restituisce codice 1 dopo il rapporto JSON.

`align` calcola il riempimento quando conosce l’indirizzo. Le dichiarazioni `aobscan` e `aobscanmodule` descrivono simboli senza avviare scansioni. In `symbol_links` trovi gli indici delle voci che esportano un nome e delle voci che lo citano direttamente. Le istruzioni rimaste fuori dal parser sono raggruppate in `unsupported_operations`.

Per capire dove si ferma il parser consulta `coverage`. Per ogni fase con righe AA, riporta il totale delle righe, quante sono sconosciute e il numero della prima riga non riconosciuta. Gli offset relativi possono essere negativi. Gli intervalli che iniziano prima di un’allocazione nota o ne superano la fine producono un errore.

`lifecycle` mostra la prima riga di ciascuna sezione, i conteggi e fino a 32 avvisi per voce. Controlla in particolare `missing_dealloc` e `missing_unregister` per individuare dichiarazioni senza rilascio AA esplicito. `dealloc` accetta più nomi separati da spazi o virgole. In `dealloc(pool,8)` anche `8` viene interpretato come nome. Le allocazioni globali sono considerate persistenti.

`lifecycle.lua_symbols` segnala le prime chiamate letterali a `registerSymbol` nella parte comune o di attivazione e a `unregisterSymbol` nella disattivazione. Una chiamata può dipendere da una condizione. Gli avvisi indicano quindi punti da verificare e da soli non modificano il codice di uscita. Il riepilogo della tabella si trova in `lifecycle_warnings`.

Il campo `definitions` elenca le definizioni con fase, riga, espressione e valore numerico quando è calcolabile. `defines_only` vale `true` se tutte le righe AA sono definizioni valide. In quel caso puoi provare i blocchi Lua di una voce fidata con `--run-lua tabella.CT ID`. I nomi sono locali alla voce. Le definizioni comuni restano visibili in entrambe le fasi. Quelle di `[ENABLE]` scadono prima di `[DISABLE]`.

Per le voci miste confronta `mixed_records` con `mixed_partial_records`. Il secondo contatore comprende le voci con errori o righe AA non supportate. Un controllo senza errori non garantisce che una voce sia eseguibile. Usa anche `--check-lua` per la sintassi dei blocchi Lua.

## Verificare insieme Lua e Auto Assembler

`cheat-star --check-mixed tabella.CT` esamina le voci che contengono sia AA sia Lua, comprese quelle prive di hotkey. Per ogni selettore `ID@INDICE`, `static_finding` identifica il primo limite o errore dell’analisi statica in ordine di riga. `preflight` mostra invece se il motore può preparare la voce come radice singola. Per esempio, una dichiarazione `alloc` può essere leggibile dall’analizzatore e fermare la preparazione prima della prima istruzione sconosciuta.

`prepared_records` conta le voci che superano la preparazione individuale. Verifica a parte `initializer_error` e `requires_memory`. Il controllo compila senza eseguire gli script e non convalida indirizzi o dati di gioco. Le righe partono da 1 nel testo XML decodificato, gli indici da 0 nell’ordine originale.

Per provare anche i modelli locali pronti, esegui `cheat-star --check-mixed tabella.CT --local-data`. In questo comando l’opzione non richiede un ID. Il controllo esamina ogni candidata separatamente. Non attiva le voci e non esegue Lua.

- `preflight` e `prepared_records` conservano il risultato predefinito.
- `local_preflight` mostra l’esito aggiuntivo per i soli modelli `ready`. Un errore Lua indica fase, riga e codice. Per le voci escluse consulta `local_model`, `allocation_review` o `preflight`.
- `local_prepared_records` conta le voci aggiuntive che completano preparazione e compilazione. Puoi sommarlo a `prepared_records`. Le due modalità vengono provate separatamente.

Per ogni voce preparata in modalità locale, `local_api` elenca le chiamate globali dirette nei suoi blocchi. `available_calls` conta i punti in cui il nome è disponibile, incluse le letture `local_data`. `image_calls` e `simulation_calls` richiedono rispettivamente un’immagine e la simulazione delle scritture, entrambe escluse in modalità locale. `assigned_calls` indica nomi assegnati dall’inizializzatore o dalla voce stessa. `unresolved_calls` conta i nomi senza una definizione rilevata in questo contesto, una volta per punto di chiamata.

In `globals` trovi fino a cinque esempi per nome con selettore, fase e riga. Il controllo include le funzioni annidate e i rami che potrebbero non essere mai eseguiti. Non verifica argomenti o indirizzi. Nel rapporto di `packaging/roadmap.py`, `mixed_summary.local_api.assigned_elsewhere` segnala le chiamate irrisolte per cui la stessa tabella contiene un’assegnazione esterna alla voce. Tale assegnazione potrebbe non avvenire durante la prova.

Prova `cheat-star --check-mixed tests/fixtures/local-data.xml --local-data` dalla cartella dei sorgenti. Il risultato atteso è zero voci preparate in modalità predefinita e una con dati locali. I cinque punti di chiamata includono tre letture locali.

Se il primo rifiuto è `alloc`, `allocation_review` riassume le dichiarazioni locali, le dimensioni in byte, i simboli e le righe di rilascio. `next_blocker` indica la prima operazione che resterebbe incompatibile considerando soltanto le dichiarazioni locali `alloc` riconosciute come già verificate. Il controllo statico usa le regole predefinite.

`data` identifica dati collocabili entro i limiti locali, `declarations` una voce senza righe di dati. `native` segnala la presenza di mnemonici noti. `unresolved` indica posizioni o simboli da risolvere, `opaque` altri costrutti esclusi e `invalid` errori di struttura o dimensioni non verificabili. Un rilascio esplicito mancante richiede una verifica separata, perché uno script Lua potrebbe gestirlo.

Per le categorie `data` e `declarations`, `local_model` indica se il motore Rust ha costruito un modello di dati locale. Lo stato `ready` descrive soltanto i dati. `preflight` continua a indicare separatamente se è possibile preparare lo script Lua. Lo stato `rejected` riporta riga e causa del rifiuto. Il rapporto omette i nomi dei simboli e i valori iniziali del modello.

Per provare isolamento, limiti e rilascio nei buffer Rust, esegui `cargo run --locked --offline --example local_memory -- tabella.CT`. L’esempio lavora su copie locali, senza avviare Lua o aprire processi.

## Provare lo scanner senza un gioco

Dalla cartella dei sorgenti puoi eseguire i [test Linux](tests/linux_child.rs) sia durante lo sviluppo sia con le ottimizzazioni attive.

```sh
cargo test --locked --no-default-features --test linux_child
cargo test --locked --release --no-default-features --test linux_child
```

Cargo compila [cheat-star-fixture](tests/fixtures/scan_target.rs), incluso nei sorgenti ed escluso dall’AppImage. Ogni prova live avvia un figlio dedicato. La prima riga JSON riporta PID, dimensione dei puntatori e indirizzi esadecimali. Ogni comando riceve una risposta prima del passo successivo.

`READ score` restituisce il valore decimale. `SET score 40`, `INC`, `DEC` e `TOUCH` cambiano il punteggio nel figlio. `REPOINT` alterna la destinazione della catena di puntatori tra `score` e `reserve`. `QUIT` chiude il processo. I comandi di modifica rispondono con `OK` o `ERR`.

Le sessioni aprono il processo in sola lettura per impostazione predefinita; le scritture live e il blocco dei valori richiedono l’attivazione esplicita (il pulsante **Abilita scritture** nell’interfaccia desktop oppure `--allow-write` con `--pid` o `--launch` da terminale, limitati per impostazione predefinita alle mappature private non eseguibili `rw-p`). Se Linux impedisce al test di leggere la memoria del proprio figlio tramite `/proc`, la verifica segnala un errore.
