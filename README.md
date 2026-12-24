# Cheat Star

[Roadmap e stato del motore](ROADMAP.md) · [Linux releases](RELEASE.md)

A native Linux desktop editor for Cheat Engine tables. Edit UTF-8 XML tables, search a running game for numbers and text and monitor resources in native Dominions 6.40 games. It runs independently of Cheat Engine, Lazarus and Wine.

## AppImage per Linux x86_64

Per avviare la versione portatile, apri un terminale nella cartella del pacchetto. Se hai scaricato entrambi gli archivi e `SHA256SUMS`, verifica i file con `sha256sum -c SHA256SUMS`.

```sh
chmod +x Cheat_Star-0.1.38-x86_64.AppImage
./Cheat_Star-0.1.38-x86_64.AppImage --appimage-extract-and-run
```

Con FUSE puoi anche eseguire il file direttamente. Per aggiungere **Cheat Star** al menu delle applicazioni usa il comando seguente. Installa una copia locale che funziona anche se sposti l’AppImage.

```sh
./Cheat_Star-0.1.38-x86_64.AppImage --appimage-extract-and-run --install-desktop
```

Ripeti il comando per aggiornare la copia. Per rimuoverla sostituisci `--install-desktop` con `--uninstall-desktop`. Le preferenze e le tabelle restano sul disco.

## Primo avvio

La schermata iniziale si apre in italiano. Puoi aprire o creare una tabella, avviare lo scanner o esplorare l’esempio. Con **Area di lavoro** o **Esc** passi all’editor vuoto. Per saltare questa schermata agli avvii successivi, togli la spunta a **Mostra la schermata iniziale all’avvio**. Puoi riattivarla in **Preferenze**.

Usa **⚙** o **Ctrl+,** per aprire **Preferenze** e cambiare lingua, regolare il limite delle istantanee o ripristinare la disposizione dei pannelli. Dal menu **Recenti** puoi riaprire una tabella, rimuoverla dall’elenco con **×** o svuotare la lista. Disattivando **Ricorda le tabelle recenti** si cancellano anche i percorsi già memorizzati. I file restano sul disco.

### Un progetto per ogni gioco

Premi **Ctrl+P**, scrivi il nome del gioco e scegli **Crea progetto**. Se parti senza un progetto attivo, la tabella e la scansione rimangono aperte. Usa **Collega tabella aperta** oppure **Sfoglia…** per aggiungere un collegamento. In **Filtro processo** puoi inserire un nome da cercare, ad esempio `dom6`. La scelta del processo resta manuale.

Al riavvio scegli un gioco in **Progetti recenti** per vedere le sue tabelle. Clicca su un file per aprirlo nel progetto oppure su **Apri progetto** per partire senza tabella. **Senza progetto** mostra i file recenti generali. Le quattro azioni in alto e i file trascinati nella finestra usano sempre l’area di lavoro generale. Ritroverai le opzioni dello scanner, la disposizione dei pannelli e fino a dieci file recenti per gioco. Svuotare i recenti mantiene i collegamenti. Eliminare il progetto lascia i file sul disco.

Prima di cambiare progetto salva una copia delle modifiche che vuoi conservare. Se tenti di cambiare con modifiche in sospeso, puoi annullare il cambio o scartarle. Il cambio chiude la tabella, scollega il processo e cancella i risultati delle scansioni.

### Libreria tabelle

Apri **Libreria** o premi **Ctrl+B** dalla schermata iniziale o dall’editor. Troverai anche le tabelle collegate ai progetti. Con **Importa file…** puoi selezionare più file. **Importa cartella…** cerca i file `.CT` anche nelle sottocartelle, ignorando i collegamenti simbolici. I file restano dove sono. Importa di nuovo la cartella per aggiungere file nuovi.

1. Cerca un file, un progetto o una voce, per esempio `gold`. **Ctrl+F** riporta il cursore nella ricerca. Seleziona un risultato per leggere i conteggi di compatibilità e vedere fino a tre voci trovate. Gli script restano inattivi.
2. Usa la stella per salvare una tabella nelle **Preferite**. Con **Duplicati** puoi confrontare i percorsi di copie identiche. **Errori** mostra le tabelle mancanti o illeggibili. Dopo una modifica esterna scegli **Aggiorna**.
3. **Apri tabella** mantiene il progetto attivo. **Collega al progetto** aggiunge un collegamento al gioco corrente. **Rimuovi dalla libreria** cancella l’importazione e la preferenza, lasciando intatti i file e i collegamenti ai progetti. Per rimuovere un collegamento usa **Ctrl+P**.

### Confrontare due versioni di una tabella

1. Premi **Ctrl+B**, seleziona la versione precedente (A) e scegli **Confronta…**. Seleziona la nuova versione (B) nell’elenco oppure usa **Sfoglia…** per sceglierla dal disco senza importarla.
2. Filtra per **Aggiunte**, **Rimosse** o **Modificate**. Seleziona una voce per leggere i valori di A e B. **Ctrl+F** cerca nelle differenze. **Scambia** inverte la direzione del confronto. **Tabella** raccoglie le modifiche generali come lo script Lua.
3. Controlla **Da verificare** per gli abbinamenti incerti. Ogni voce dubbia di A o B compare separatamente. Il confronto usa prima gli ID univoci e poi i nomi univoci nello stesso gruppo. Un ID riutilizzato può riferirsi a una voce diversa.

Il confronto legge i due file salvati e lascia intatte le modifiche aperte nell’editor. Per confrontare una modifica in corso, salvala prima come copia. Non vengono eseguiti script. I valori lunghi mostrano un estratto attorno alla prima differenza.

### Dalla scansione alla tabella

1. Cerca il gioco per nome o PID. Se resta un solo processo, **Invio** lo seleziona e porta il cursore nel campo del valore.
2. Inserisci il valore e premi **Invio**. Quando cambia nel gioco, usa **Ctrl+L**, digita il nuovo valore e premi **Invio** per restringere i risultati. Il pulsante evidenziato indica la scansione proposta.
3. Spunta una casella e usa **Maiusc+clic** su un’altra per selezionare un intervallo. Con **Tutti** selezioni fino a 256 risultati se l’intero elenco rientra nel limite. Scegli **Aggiungi selezione** e poi **Ctrl+G** per raggruppare le nuove voci.
4. Nella tabella usa **Ctrl+F**, poi **Invio** o **Maiusc+Invio** per scorrere i risultati. Con **Esc** nel campo di ricerca torni alla tabella completa mantenendo visibile la voce selezionata.

### Motore Lua 5.3 offline

- `cheat-star --check-lua tabella.CT` compila lo script della tabella e ogni blocco `{$lua}` senza eseguirli. Il rapporto JSON indica anche le voci miste con Auto Assembler. Le righe degli errori partono da 1 nel campo XML decodificato. La compilazione verifica solo la sintassi.
- `cheat-star --audit-lua tabella.CT` conta le chiamate globali dirette senza eseguire il codice. Il JSON mostra per ogni nome fino a cinque esempi con ID, fase e riga. Con più file, ad esempio `cheat-star --audit-lua *.ct`, ordina i nomi non risolti per numero di chiamate e indica quante tabelle li usano. Ogni file viene analizzato separatamente. La presenza di una funzione non garantisce che l’intero script funzioni.
- La categoria `virtual` distingue le API simulate. `virtual_calls` conta i punti di chiamata che le usano. I controlli Lua, gli appunti e i percorsi dei dialoghi restano nella sessione. Le finestre non appaiono sul desktop.
- Per provare le hotkey Lua usa `cheat-star --run-lua tabella.CT --responses tasti.json --advance-ms 20`. Con `{"keys":[{"at_ms":5,"key":116,"down":true},{"at_ms":20,"key":116,"down":false}]}` il motore preme F5 al millisecondo 5 e lo rilascia al 20. Il tempo parte dopo l’attivazione della voce. A parità di tempo vengono prima i tasti in ordine di file, poi i timer. La tastiera resta interna alla sessione. Il motore non legge né invia input al desktop o al gioco.
- `createHotkey` associa una funzione a una combinazione da uno a cinque tasti. La disattivazione della voce rimuove le sue associazioni. `processMessages()` esegue i timer già scaduti senza avanzare il tempo. `HotkeyCount` e `Hotkey[i].Keys` permettono di consultare le combinazioni salvate nelle voci XML. Per impostazione predefinita le azioni XML restano inattive.
- `cheat-star --check-hotkeys tabella.CT` controlla ogni voce con hotkey, senza eseguire Lua. Il rapporto JSON mostra descrizione, selettore, requisiti e impedimenti per voce. Per distinguere ID duplicati usa il selettore restituito, ad esempio `41@2` per l’ID 41 alla terza posizione della tabella. L’indice parte da zero, comprende gruppi e figli e segue l’ordine originale della sessione. Funziona per la voce principale, `--allow-record` e `--allow-hotkey`. Rigenera i selettori dopo un riordino salvato.
- Se una direttiva AA impedisce la preparazione, `aa_blocker` riporta la prima operazione respinta, fase, riga, motivo e numero di blocchi Lua non vuoti. Le righe partono da 1 all’interno di `AssemblerScript`. `aa_blockers` conta le associazioni interessate per operazione. Una voce con due hotkey contribuisce due volte. Il controllo statico `--check-aa` può riconoscere una direttiva che il runtime offline non esegue.
- Per abilitare le hotkey XML della voce 41 durante una prova usa `cheat-star --run-lua tabella.CT --allow-hotkey 41 --responses tasti.json --advance-ms 20`. L’ID è quello della voce, non della combinazione. La voce parte inattiva. Il motore gestisce attivazione, disattivazione e cambio di stato degli script Lua. Le azioni per impostare, aumentare o diminuire un valore numerico richiedono anche `--memory immagine.json --simulate-writes` e agiscono solo sulla copia temporanea. Se più voci condividono lo stesso ID, specifica anche l’indice. Ogni sessione esegue l’eventuale script iniziale della tabella, quindi usa solo file fidati.
- Per riprodurre le risposte usa `cheat-star --run-lua tabella.CT --responses risposte.json`. Ad esempio, `{"clipboard":"esempio","dialogs":[{"input":"42"},{"message":"no"},"cancel"]}` prepara gli appunti, risponde a una richiesta di testo e a una conferma, poi annulla il terzo dialogo. Le risposte devono seguire l’ordine delle chiamate. Senza file, il motore annulla i dialoghi o risponde negativamente alle conferme.
- `registerCustomTypeLua` registra due funzioni di conversione per un tipo numerico da 1 a 16 byte. `getCustomType` cerca il tipo nella sessione. Le voci `Custom` usano il convertitore dell’omonimo tipo Lua quando è presente. Le letture richiedono un’immagine e le modifiche alla copia privata richiedono anche `--simulate-writes`.
- `createMemoryStream()` crea un flusso privato. Il valore `Memory` identifica solo un buffer virtuale. `copyMemory` richiede un’immagine e una destinazione esplicita. Le funzioni `read…Local` leggono soltanto i flussi di questa esecuzione.
- Nel rapporto di `--audit-lua`, `record_references` associa gli ID letterali alle voci corrispondenti. Durante una prova con `--allow-record`, il campo `dependencies` elenca i cambi di stato avvenuti, inclusi i rilasci automatici. I riferimenti trovati durante l’analisi non autorizzano l’esecuzione di una voce.
- `errorOnLookupFailure(false)` restituisce la modalità precedente e fa restituire zero a `getAddress` per le espressioni non risolte. `getAddressSafe` continua a restituire `nil`. `getNameFromAddress` cerca prima un simbolo esatto, poi un modulo con offset e infine restituisce l’indirizzo esadecimale.
- Con `--memory`, `enumModules()`, `inModule` e `getMemoryRegion` consultano soltanto i metadati dell’immagine. Anche due segmenti adiacenti conservano permessi separati. Un eventuale campo `path` descrive il modulo e non apre alcun file.
- Le funzioni CE accettano anche l’iniziale maiuscola. `showMessage` registra il messaggio nel risultato e `getOpenedProcessID()` restituisce zero nella sessione offline. `rawget` legge campi Lua senza richiamare i metodi del record. `getModuleSize` usa il campo esadecimale facoltativo `size` del modulo nell’immagine. `writeString` richiede la simulazione e accetta anche UTF-16LE.
- `cheat-star --run-lua tabella.CT` esegue solo lo script della tabella. Con un ID decimale, ad esempio `--run-lua tabella.CT 42`, esegue poi i blocchi comuni, di attivazione e di disattivazione della voce scelta. Il risultato JSON raccoglie le stampe e i simboli temporanei.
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
- Per provare le ricerche Lua esegui `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1500`. La demo trova `Nova` all’indirizzo `00001400` sia con `AOBScan` sia con `createMemScan` e `createFoundList`. La ricerca usa solo i segmenti dell’immagine JSON. Il campo facoltativo `protection` indica gli attributi del segmento con le lettere `W`, `X` e `C`. Se manca, nessuno dei tre attributi è attivo. `createStringList()` funziona anche senza immagine. Le scansioni supportano un sottoinsieme dei tipi e delle opzioni di Cheat Engine descritto più avanti.
- Con `--advance-ms 1750` la demo cerca la velocità come `vtSingle`, l’ora come `vtDouble` e cinque bit dell’energia come `vtBinary`. L’ultima riga mostra `1.5`, `12`, la posizione iniziale `6` e il valore `00001`. Aggiungendo `--simulate-writes` si ottiene `01010` sulla copia temporanea. Nelle ricerche decimali passa il numero come stringa per conservare gli zeri finali. La precisione usata per `'3'` e `'3.00'` è diversa.
- Usa l’esecuzione solo con script fidati. Ogni prova ha un ambiente nuovo e limiti di risorse, senza garanzie di isolamento per codice ostile. Puoi leggere le voci e risolvere simboli e indirizzi locali. Lo stato `Active` dura solo per la prova offline. Il motore Lua non accede al processo e non modifica il file XML. Per impostazione predefinita nelle voci miste accetta `define(nome, espressione)` e, con `--memory`, `assert(indirizzo, byte)`. I controlli rispettano l’ordine dei blocchi Lua e vedono le scritture simulate precedenti. Un valore diverso o byte mancanti interrompono la prova. Aprire la tabella nell’editor lascia gli script inattivi.

### Controllo statico Auto Assembler

Esegui `cheat-star --check-aa tabella.CT` per leggere il rapporto JSON. Per ogni script trovi le dichiarazioni, i simboli esportati, le righe di rilascio, le etichette e la posizione relativa dei dati. Le righe partono da 1 nel campo `AssemblerScript` decodificato. Un offset sconosciuto resta `null`. Il controllo non esegue Lua, non genera codice macchina e non apre il gioco.

Con `cheat-star --check-aa tabella.CT --memory immagine.json` puoi verificare anche le sorgenti di `assert` e `readmem`. Il formato è quello di `examples/tour.json`. Entrambe le fasi leggono gli stessi byte originali. Per esempio, `assert("demo"+100,64 ?? 00 00)` trova una corrispondenza nell’immagine di esempio. Senza immagine le verifiche restano `unchecked`.

In `verification` trovi i conteggi delle corrispondenze, delle differenze, degli intervalli leggibili, dei dati mancanti e degli indirizzi irrisolti. Per una differenza, `mismatch_offset` indica il primo byte diverso a partire da zero. Con un’immagine, una verifica fallita o impossibile restituisce codice 1 dopo il rapporto JSON.

`align` calcola il riempimento quando conosce l’indirizzo. Le dichiarazioni `aobscan` e `aobscanmodule` descrivono simboli senza avviare scansioni. In `symbol_links` trovi gli indici delle voci che esportano un nome e delle voci che lo citano direttamente. Le istruzioni rimaste fuori dal parser sono raggruppate in `unsupported_operations`.

Per capire dove si ferma il parser consulta `coverage`. Per ogni fase con righe AA, riporta il totale delle righe, quante sono sconosciute e il numero della prima riga non riconosciuta. Gli offset relativi possono essere negativi. Gli intervalli che iniziano prima di un’allocazione nota o ne superano la fine producono un errore.

`lifecycle` mostra la prima riga di ciascuna sezione, i conteggi e fino a 32 avvisi per voce. Controlla in particolare `missing_dealloc` e `missing_unregister` per individuare dichiarazioni senza rilascio AA esplicito. `dealloc` accetta più nomi separati da spazi o virgole. In `dealloc(pool,8)` anche `8` viene interpretato come nome. Le allocazioni globali sono considerate persistenti.

`lifecycle.lua_symbols` segnala le prime chiamate letterali a `registerSymbol` nella parte comune o di attivazione e a `unregisterSymbol` nella disattivazione. Una chiamata può dipendere da una condizione. Gli avvisi indicano quindi punti da verificare e da soli non modificano il codice di uscita. Il riepilogo della tabella si trova in `lifecycle_warnings`.

Il campo `definitions` elenca le definizioni con fase, riga, espressione e valore numerico quando è calcolabile. `defines_only` vale `true` se tutte le righe AA sono definizioni valide. In quel caso puoi provare i blocchi Lua di una voce fidata con `--run-lua tabella.CT ID`. I nomi sono locali alla voce. Le definizioni comuni restano visibili in entrambe le fasi. Quelle di `[ENABLE]` scadono prima di `[DISABLE]`.

Per le voci miste confronta `mixed_records` con `mixed_partial_records`. Il secondo contatore comprende le voci con errori o righe AA non supportate. Un controllo senza errori non garantisce che una voce sia eseguibile. Usa anche `--check-lua` per la sintassi dei blocchi Lua.

### Verificare insieme Lua e Auto Assembler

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

### Leggere i dati locali da Lua

Prova la [tabella sintetica](tests/fixtures/local-data.xml) dal pacchetto sorgente. L’output contiene i due numeri `1` e `2` separati da una tabulazione.

```sh
cheat-star --run-lua tests/fixtures/local-data.xml 41 --local-data 41@0
```

Ripeti `--local-data ID@INDICE` per ogni voce che deve leggere i propri dati. Sono ammesse la voce principale e le dipendenze indicate con `--allow-record`. Il modello deve essere `ready`. Prima di avviare Lua il motore verifica tutte le voci selezionate. Puoi autorizzare fino a 32 modelli e 8 MiB complessivi, con un massimo di 1 MiB per voce. La modalità esclude `--memory` e `--simulate-writes`.

Usa `readInteger('Item')` oppure `readInteger('Item+4')`. I nomi esportati ignorano maiuscole e minuscole. Gli offset sono in byte, esadecimali oppure decimali con `#`. Un nome invisibile, un indirizzo numerico o una lettura che supera la fine del buffer restituiscono `nil`. Le callback usano i simboli dell’attivazione che le ha installate. Alla disattivazione il motore elimina i buffer. Lua non può modificarli.

### Esplorare le dipendenze senza un gioco

Scegli **Esplora l’esempio**, premi **Ctrl+I** e apri **Grafo**. Il percorso **Lua della tabella → #11 → Energy** mostra un riferimento esplicito a una voce. Clicca sul riquadro di sinistra per leggere lo script, su quello di destra per aprire la voce. Puoi cambiare destinazione con **Indietro**, **Avanti** o il menu centrale. Nella scheda **Lua** puoi cercare anche il nome di una funzione o il numero di riga. I collegamenti sono ricavati dal testo e gli script restano inattivi.

## Preferences and recent tables

The desktop app starts in Italian. Press **Ctrl+,** or click **⚙**, select **English**, then click **Done**. The language changes immediately. This guide uses the English control names. Table content, custom types, module names and script text keep their original spelling. Some technical diagnostics and native file dialogs use the underlying library or system language. Enter decimal numbers with a dot in either language.

- **Recent** lists up to ten successfully opened or saved tables. Hover over a name for its path. Selecting a file uses the usual unsaved changes prompt. **×** removes one entry. **Clear recent tables** clears the list. Turning off **Remember recent tables** clears it and stops recording new paths.
- **Restore window and panel layout** remembers window size, maximization, both dividers, scanner visibility and the Dominions panel. On desktops that report a window position, the app requests a position within the available screen. Wayland normally controls placement. **Reset layout** restores the default size and dividers and shows the scanner.
- **Snapshot limit** shares the scanner's 1–4096 MiB setting. The default is 512 MiB.
- Preferences are saved locally in `$XDG_CONFIG_HOME/cheat-star/settings.json` or `~/.config/cheat-star/settings.json` when the variable is missing or relative. The file is replaced atomically with owner-only permissions. Recent paths are stored in plain text where possible. No process IDs, memory, scan inputs, results, watch bindings or CT contents are saved in preferences. Restarting never reopens a table or attaches to a process automatically.

## Start screen

The last project you used appears as a preview. Select another game to browse its linked tables and recent files. Clicking a file activates its project only after the table loads successfully. **Open project** restores the workspace without opening a table. **No project** shows global recent files. Use **Manage projects** or **Ctrl+P** to organize links.

The quick actions **Open a table** (**Ctrl+O**), **New table** (**Ctrl+N**), **Value scanner** (**Ctrl+L**) and **Explore the example** start outside the previewed project. Dropping a file on the start screen does the same. A valid table path on the command line opens directly. Press **Esc** or choose **Workspace** to skip the start screen. Clear **Show start screen at launch** to skip it permanently. Change this setting at any time in **Preferences**.

## Table library

Open **Library** with **Ctrl+B** from the start screen or editor. The library lists explicitly imported files and links from all projects. The recent file history is separate. **Import files…** supports multiple selections. **Import folder…** recursively collects regular `.ct` files, ignoring case and skipping symlinks. Folder discovery stops after 100,000 directory entries. A failed discovery leaves the previous catalog intact. Keep the dialog open until discovery finishes. Reimport a folder to find new files.

- **Ctrl+F** selects the search field. Search by file path, project name, entry description, ID, type or address. Search is case insensitive. The preview shows up to three matching entries and the compatibility categories used by **Ctrl+I**. Counts come from static analysis of the saved file. They cannot establish that an address works in a running game.
- The star saves a favorite as an explicit import, even for a project link. Removing the star retains the import. **Duplicates** groups different paths with identical SHA-256 digests of the complete file. **×N** gives the group size. The other number on the row is the entry count. **Errors** lists unreadable or invalid tables. **Refresh** rereads the current paths.
- **Open a table** uses the current workspace and its normal unsaved edits prompt. **Link to project** adds a link to the active project. **Remove from library** forgets the explicit import and favorite. A file linked to any project stays visible until its links are removed in **Projects**. These operations never move or delete files.

The app stores up to 4,096 explicit imports in a 4 MiB `library.json` next to `settings.json`. This owner-only file contains a format version, absolute paths and favorites. The app builds the index in a background thread when you open the dialog. Entry text is held only in memory with a 512 KiB budget per table and 32 MiB overall. A **Partial entry index** notice means some entries may be missing from text searches. File paths and compatibility counts remain available. No scripts run and no game connection is required.

## Comparing saved tables

Open **Library** with **Ctrl+B**. Select the baseline (A), choose **Compare…**, then select the second version (B) or use **Browse…**. The second file does not need to be in the library. **Swap** reads the two files again in reverse order. **Select another** keeps A. **Back to library** returns to the previous selection and search. The editor, unsaved edits, recent files and project links stay unchanged.

- **Added** and **Removed** refer to the transition from A to B. **Modified** shows only changed fields. A move between groups counts as a parent change. Reordering siblings alone does not count as a change.
- Matching uses nonempty IDs unique in both tables first. Unmatched entries can pair by an exact, case-sensitive name unique among siblings under corresponding parents. These matches are labeled. Inspect reused IDs carefully, especially when comparing unrelated versions. Changing both ID and name can appear as a removal and an addition.
- **Review** lists unresolved candidates separately on each side. Its count is the number of unpaired rows, not a count of matched pairs. **Table data** groups format version, table Lua and other root XML changes in a separate result.
- **Ctrl+F** searches displayed names, field labels and value excerpts. Typed fields include descriptions, types, addresses, ordered offsets and scripts. Other child elements such as hotkeys are compared as raw XML, where formatting may matter. The comparison ignores per-entry `LastState`, comments between entries and attributes on the entry itself. Use the library duplicate filter to check for identical file contents.

To generate a JSON report offline, run `cheat-star --compare-tables before.CT after.CT`. The output contains `unchanged` and `changes`. Each change includes its kind, title, name-matching flag and before/after fields. Long values use bounded excerpts in both interfaces. Neither interface merges files, runs scripts or connects to a process.

## Game projects

Open **Projects** with **Ctrl+P**. Enter a game name and choose **Create project**. Creating a project from the global workspace keeps the current table and scan, including unsaved edits. Use **Link current table**, **Browse…** or **Link** in **Recent files** to pin a file by path. Clicking a linked file opens it. Hover for its full path. Saving a copy leaves the original link in place. Unlinking a file or deleting a project leaves the files on disk.

Each project remembers its value type, **Exact** or **Between**, alignment, snapshot limit and, when enabled, panel layout. The optional **Process filter** pre-fills the game picker. Choosing a process keeps the range mode and alignment. The language and window geometry apply across projects. The ten most recent files are separate for each project and the global workspace. Disabling **Remember recent tables** clears all histories while preserving explicit links.

Wait for any scan to finish before switching. Switching, leaving or deleting a project closes the table, disconnects the game and clears scan results and watches. Cancel the discard prompt to save a copy first. Every launch starts outside a project. You can also choose a project and open a linked table from **Ctrl+P**.

The catalog lives in `projects.json` next to `settings.json`. Both files use atomic replacement and owner-only permissions. Project names, filters and paths are local and unencrypted. The catalog excludes table contents, scan inputs, results, memory and the selected process ID. If the catalog is unreadable or has an unknown format, the manager reports the problem and leaves the file untouched.

## Run

Use a current stable Rust toolchain, a C linker, a Wayland or X11 desktop with OpenGL, and a desktop file chooser portal for the Open and Save dialogs.

```sh
cargo run --locked
cargo run --locked -- examples/tour.CT
```

Open a table with **Ctrl+O**, drop it on the window, or pass its path as the first argument. The bundled example uses fictional addresses and needs no running game.

The scanner opens above the address table. The left column shows results and entries, and the right column shows scan controls and the selected entry. Drag either divider to resize the panes. Double-click a divider to reset it. Toggle **Scanner** to give the table the full height or bring the results back. Hiding the scanner keeps the current search and any edits.

- Use **Ctrl+F** to filter by description, ID, address or variable type. The counter and arrows navigate direct matches. Parent groups remain visible for context. While the filter is focused, **Enter** and **Shift+Enter** cycle in either direction. **Esc** or **×** clears the filter and expands the selected entry's ancestors. Press **Ctrl+F** again to replace the query.
- Use the triangle or double-click a group to fold it. Select a row to inspect its fields and offsets.
- Press **F2** on a selected entry or double-click a leaf to rename it in the inspector. Right-click a row to rename it, copy its address or live value, or toggle a watch when available.
- Edit existing plain descriptions and addresses in the inspector. **Revert entry** resets the description, address, type and pointer offsets together.
- Use **Ctrl+S** to save under a fresh filename. The copy becomes the current document. Existing files are never replaced.

## Check table compatibility

Press **Ctrl+I** or choose **Compatibility** in the status bar. Cheat Star analyzes the current document, including unsaved edits. The report runs without a process connection and starts no watches. Close and reopen it to analyze later edits.

| Filter | Meaning |
| --- | --- |
| Standalone | The type and address expression are understood and the base can be determined from the table. An address or pointer can still be inaccessible. |
| External | The expression is understood and requires a module or session symbol. A binding can supply a base address, but the game still needs to contain the expected data. |
| Unsupported | The type or expression cannot be interpreted. Hover over the diagnostic to read the full reason. |
| Scripts | Script records are kept for preview and export. Table Lua is indicated separately. |
| Groups | Containers organize child entries and may provide a parent address. |
| Live | This additional filter appears when active watches or the Dominions monitor have sampled values. These rows also count toward their original categories. |

Search the entries by name, ID, address, type or diagnostic. Click a row to reveal it in the inspector, including inside a collapsed group. **Symbols** lists table definitions, unquoted external names and quoted modules separately. Counts include indirect dependencies of successfully compiled entries and count each row once per symbol. Select a name to show its dependent entries. With a process connected, **Bind** and **Unbind** manage unquoted external names for the current session. Bindings never enter the saved XML.

### Auto Assembler declarations

For tables with scripts, **Ctrl+I → Auto Assembler** shows script entries and literal declarations. Search by script description, ID or declared name. Hover over the script title for section markers. Click the title to open its inspector preview, or click a name to see the scripts that declare it and the supported entries using it. Line numbers start at 1 in the decoded script. The index covers the full script even when the preview is truncated.

- The report indexes literal names in single-line `registersymbol` lists and the first argument of `globalalloc` before the disable section. It looks for corresponding `unregistersymbol` lines in `[DISABLE]`, including wildcard cleanup. Names are ASCII case insensitive and repeated declarations within a script count once.
- Links use the compiled external base, including aliases and relative child addresses. Table definitions keep priority and quoted modules stay separate. If multiple scripts declare the same name, all candidates are shown. These links indicate potential dependencies only. The report never assigns an address, starts a watch, activates a script or runs Lua.
- The Auto Assembler index skips comments and delegates embedded Lua blocks to a separate static reader. It does not evaluate conditions, expand macros, load includes or infer dynamically generated symbols. The **!** marker indicates an incomplete index, for example a malformed directive or the 32,768 declaration limit per table. A missing link does not rule out a runtime dependency.

In italiano, apri **Compatibilità → Auto Assembler**. Seleziona un simbolo per vedere le possibili origini e le voci dipendenti. Il numero dopo **L** indica la riga nello script. Gli script restano inattivi.

### Static AA data layout

`cheat-star --check-aa TABLE.CT` returns JSON for every AssemblerScript, including Lua-only records. The engine shares its lexer with the desktop index and Lua checker. Entry indexes start at zero and line numbers at one inside the decoded script. Names are ASCII case insensitive.

- `define(Name, expression)` introduces a case-insensitive expression alias. The `definitions` list records its source line, phase, expression and numeric value when known. Address arithmetic uses hexadecimal by default, `#` for decimal and checked addition, subtraction and multiplication of offsets. Use `#16` or `$10` to specify sixteen unambiguously. The limit is 256 definitions per script and 1,024 bytes per expression. Cycles, duplicate names within a scope, names consisting solely of hex digits and collisions with table definitions are rejected.
- `alloc` and `globalalloc` carry literal sizes in decimal, or hexadecimal with `$` or `0x`. A computed size uses the expression rules above. The report pairs `dealloc` with allocations and `unregistersymbol` with exports. A missing cleanup line is left null. The parser does not reserve memory or evaluate placement hints.
- `label(name)` declares an alias. A declared label followed by a colon records the current relative position. A simple name or a base with a known signed offset followed by a colon starts a new origin. An indirect origin does not establish a layout position. Source checks can follow pointers in a supplied image. For example, after `pool:` and `dq 0`, a declared label starts at byte 8 of pool.
- `db`, `dw`, `dd` and `dq` use widths of 1, 2, 4 and 8 bytes. The parser counts integer literals, typed float and double literals of the matching width, and single-token symbolic expressions. Each reference counts as one element. Lua blocks, section changes and unsupported syntax interrupt position inference. A null position means the base or offset is unknown.
- `assert(source, pattern)` accepts packed or spaced byte pairs, including wildcards such as `??`, `6?` and `?4`. `readmem(source, size)` uses the size rules of `alloc` and advances the destination by that many bytes. Known source and destination ranges are checked against declared allocations. No bytes are copied.
- `align 10 CC` pads to a hexadecimal boundary of 0x10 with a declared fill byte of 0xCC. The default fill is zero. Unknown placement leaves padding and subsequent offsets unknown until an independent origin.
- `aobscan` and `aobscanmodule` record names, module names where applicable and pattern sizes in `pattern_symbols`. No search takes place. `symbol_links` lists candidate provider and consumer entry indexes for exported names used directly by checks, symbolic data or literal `createthread` targets. Multiple providers remain ambiguous. Thread directives remain unsupported.
- Use `--check-aa TABLE.CT --memory IMAGE.json` to check sources against one immutable snapshot for all phases. A quoted module name explicitly selects the image module. Unplaced local names and unresolved exports block fallback to equally named modules. A successful comparison reports `matched`, a readable span reports `readable`, and a difference reports `mismatch` with a zero-based byte offset. An unknown address reports `unresolved` and a missing span reports `missing`. Without an image, checks remain `unchecked`. The top-level `verification` counts these outcomes separately from syntax errors.
- `coverage` gives line counts and the first unsupported line for each phase containing AA. Signed relative positions are valid. The engine checks source and destination ranges against known allocations, following up to 64 levels of placed labels.
- `lifecycle` records the first section lines, counts and up to 32 advisory warnings per script. Warnings cover missing or repeated cleanup, unmatched names, unplaced labels, unexpected phases and repeated or reversed sections. `previous_line` links duplicates to the first occurrence. `lifecycle_warnings` totals the counts across all records. Warnings alone do not change the exit status or partial record count.
- A `dealloc` list uses spaces or commas. Wildcards keep the earliest explicit cleanup line. `dealloc(*)` excludes global allocations. Explicit deallocation of a global gets a warning. A missing AA release can be intentional or managed by Lua.
- `lifecycle.lua_symbols` records the first literal registration outside disable and the first literal unregistration during disable in embedded Lua. Calls never satisfy AA cleanup. Computed names, table-level Lua and conditional execution are outside this check. `lua_index_partial` indicates skipped or incomplete references in the embedded Lua index, including lookups. The report retains at most 32,768 Lua symbol names across records.
- `unsupported_operations` counts every unsupported line by operation per record and across the table. The report includes up to 16 findings per script and keeps the first structural error. Unsupported operations such as native instructions, includes and general text macros count toward `partial_records`. Check `mixed_partial_records` for the mixed subset. The limits are 16,384 scripts and 131,072 nonempty AA lines. Lines over 4,096 bytes and data rows with more than 64 symbolic operands are unsupported.
- Exit status 1 reports a load failure, a limit failure or a structural error such as a duplicate declaration or a data span exceeding the declared size. A mismatch, missing span or unresolved check with an explicit image also returns 1 after the JSON report. Invalid arguments return 2. Unsupported lines alone allow status 0. No script runs and no native code is generated. Check Lua syntax separately with `--check-lua`.

### Mixed record diagnostics

Run `cheat-star --check-mixed TABLE.CT` or call `Table::check_mixed()`. The JSON inventory includes each record containing both AA and a nonempty Lua block, regardless of hotkey bindings. A completed report exits with status 0 even if a record is rejected. File or analysis failures return 1, invalid arguments return 2.

- `entry` is the original zero-based slot. `selector` is `ID@ENTRY` or null for an invalid ID.
- `static_finding` is the earliest AA error or unsupported operation by source line, including bounds errors found during final checks. Null means static analysis found neither. `partial_records` counts rows with a finding.
- `preflight.status` is `prepared`, `aa_rejected`, `lua_error`, `invalid_id` or `plan_error`. The same planner used by the offline runner checks each record independently. AA rejection takes precedence over embedded Lua compilation. The finding identifies the phase, one-based line in the decoded script, operation and code. Use `--check-lua` for compiler messages.
- `prepared_records` counts records that pass planning and compilation in isolation. An AA assertion sets `requires_memory`. The table initializer is compiled separately and reported in `initializer_error`. The check never executes Lua or assembler and never validates addresses, image contents or runtime API availability.

#### Comparing local data with the default preflight

Use `cheat-star --check-mixed TABLE.CT --local-data` or `Table::check_mixed_with_local_data()`. The flag takes no selector in this command. Each ready model is checked as an independent root, with the same planner as `--run-lua`. No allocation is activated and no user code runs.

- The default `preflight` and `prepared_records` remain intact. Each ready model gets a second `local_preflight` result. Inspect the model rejection, allocation class or original finding for the other records.
- `local_prepared_records` counts additional roots that pass planning and Lua compilation. The initializer has its own diagnostic. Successful compilation does not verify runtime globals, callback behavior or compatibility between records.
- The roadmap report groups local outcomes under `mixed_summary.local_preflight`. `totals.mixed_prepared_either` adds the disjoint default and local counts. The default CLI report omits the optional fields.

#### Reading the local API inventory

Each successfully prepared local root has a `local_api` object. It counts direct global call sites in that record, including nested functions, with up to five examples per name. The initializer can supply assignment hints but contributes no calls. A failed compilation produces no partial inventory.

| Field | Availability in the local run |
|---|---|
| `available_calls` | `offline` and `virtual` functions, plus `local_data` readers such as `readInteger` |
| `image_calls` | `memory` functions that require an image, such as `readString` |
| `simulation_calls` | `simulation` functions that require simulated writes on an image |
| `assigned_calls` | `table_assigned` names assigned in the initializer or this record |
| `unresolved_calls` | No matching adapter function or assignment in this root’s scope |

The general `--audit-lua` command uses its original image-based classification for shared readers. The roadmap report compares both scopes. `mixed_summary.local_api.assigned_elsewhere` counts unresolved sites whose names have assignments elsewhere in the same table. These sites remain in the unresolved total. Assignment hints do not establish callability or execution order. Methods and indirect calls are outside the inventory. A known reader can still receive an invalid argument or a symbol that is out of scope.

#### Reviewing local declarations

When `preflight` first rejects `alloc`, `allocation_review` adds an independent, static classification. It neither allocates memory nor changes the strict planner. The analyzer applies these rules in order.

| Class | Evidence |
|---|---|
| `invalid` | The first declaration cannot be indexed, a structural error was found or data exceeds its allocation. |
| `native` | Unsupported operations include a recognized instruction mnemonic. This heuristic does not decode bytes or identify every possible instruction. |
| `opaque` | Other unsupported syntax, global allocations, pattern declarations or `readmem`. |
| `unresolved` | A data position, alignment or named reference cannot be verified locally. |
| `declarations` | No explicit data rows remain to verify. |
| `data` | Every explicit data row fits a known local allocation. |

- `locals` lists declaration lines, sizes and optional `dealloc_line` values. `declared_bytes` sums local sizes only. `data_end` is the largest exclusive end offset of a confirmed data row in that allocation. Overlaps count once toward this maximum. A null value means no confirmed row. Unplaced and out-of-bounds rows have separate counters.
- Symbol counts use distinct names per record from labels, exports, data, checks and indexed opaque references. A unique provider in another record counts as external. Unplaced labels and missing or ambiguous providers count as unresolved. These counts do not inspect arbitrary Lua or instruction operands. `lifecycle_warnings` mirrors the literal AA cleanup checks.
- With a valid first declaration, `next_blocker` reports the first remaining AA rejection after discounting all recognized standalone local `alloc` declarations. It uses the same phase and line numbering as `preflight`. Null means no further AA rejection was found or `first_declaration_valid` is false. This pass cannot establish Lua execution compatibility.

#### Local memory model

For records classified as `data` or `declarations`, `--check-mixed` also reports `local_model`. A ready model contains sizes, value counts and the allocation line, byte offset and lifetime of each exported symbol. A rejection includes a line and reason. Model readiness is independent of `preflight.status`. The default runner rejects `alloc`. Select eligible records explicitly for read-only access.

- The model stores sparse initializers and limits the sum of local allocation sizes to 1 MiB per record. Each activation gets separate zero-filled buffers. Only numeric literals in shared and enable data rows are initialized. Explicit rows must be disjoint, even if overlapping values would be equal.
- `db`, `dw`, `dd` and `dq` store 1, 2, 4 and 8 bytes in little-endian order. Integers default to hexadecimal, with `#` for decimal and optional `$` or `0x` for hexadecimal. Negative integers must fit the signed field. Positive integers may use its entire unsigned range. `dd (float)` and `dq (double)` accept finite values.
- Exports must refer to a byte inside their allocation. Cleanup must unregister exports before releasing their allocation. The model rejects lifecycle warnings, image checks, symbolic initializers and data writes in the disable phase. Native, opaque and unresolved records do not receive a model.
- In Rust, inspect `MixedRecord.local_model` from `Table::check_mixed()`. For `compat::plan::LocalModel::Ready(layout)`, call `layout.activate()` to create a `LocalMemory` instance. `read(name, offset, count)` and `write(name, offset, bytes)` use case-insensitive exported names and byte offsets. The allocation boundary limits access. A failed operation returns `None` without modifying data. `release()` drops all buffers and invalidates every export in that activation. See the [local memory example](examples/local_memory.rs) and [tests](tests/lua_local_memory.rs).

#### Reading local data from Lua

Run `cheat-star --run-lua tests/fixtures/local-data.xml 41 --local-data 41@0` from the source archive. The [fixture](tests/fixtures/local-data.xml) prints 1 and 2. In Rust, use `Table::run_lua_with_local_data(session, selectors)`. Only trusted scripts should run. Blocks share globals, including values they choose to copy.

- Repeat `--local-data ID@ENTRY` for up to 32 distinct selectors already named as the root or with `--allow-record`. The session limit is 8 MiB. Image reads and simulated writes are mutually exclusive with this mode.
- Each activation starts with the complete initialized layout. Blocks see exports only between their registration and removal. Dispatched callbacks read in the installer’s context. Closing a cycle invalidates its access even when the same record immediately restarts.
- `readByte`, `readShortInteger`, `readSmallInteger`, `readInteger`, `readQword`, `readFloat`, `readDouble` and `readBytes` accept an exported name with an optional unsigned byte offset. `Item+10` and `Item+#16` refer to the same position. `readBytes` accepts 1–4096 bytes and raises an error for an invalid count.
- An unknown or expired name, a numeric address or a range outside the allocation returns `nil`. No pointer, string, write or image API is added. Local exports have no numeric address. See the [synthetic tests](tests/lua_local_data.rs).

### Offline Lua 5.3 engine

Lua is built into the executable. Opening, comparing and inspecting tables never runs a script.

- `cheat-star --check-lua TABLE.CT` compiles the table script and each nonempty `{$lua}` block separately without execution. JSON includes mixed record counts and compiler diagnostics. The entry index starts at zero. Lines start at one within the decoded LuaScript or AssemblerScript element. Exit status 1 indicates an error. Successful compilation checks syntax only.
- `cheat-star --run-lua TABLE.CT` runs only the table initializer. Append a unique decimal ID or an `ID@ENTRY` selector to run the initializer if present and then the selected Lua record’s shared, enable and disable sections in order. Blocks share globals within one run. Each block has its own locals. Embedded blocks receive `memrec` and `syntaxcheck = false`. Without `--local-data`, the accepted AA directives are expression definitions and byte assertions against a supplied image. The engine checks the entire record before the initializer runs. Generated assembly remains unsupported. JSON contains the chunk count, captured print output and remaining temporary symbols.
- Read metadata through `getAddressList()`, zero-based `AddressList[i]`, `getMemoryRecordByID` or `getMemoryRecordByDescription`. Ambiguous lookups return nil. Use `getAddress`, `getAddressSafe`, `registerSymbol` and `unregisterSymbol` for offline address expressions. Each invocation starts fresh. The adapter has no process access, freezing or CE windows. Image edits require explicit simulation. An explicit image enables offline reads and pointer lookups.
- **Run only trusted code.** Lua accepts text and exposes selected libraries. Limits include 64 MiB for Lua allocations, a two-million instruction budget, a five-second CLI timeout and up to 256 printed lines or 32 KiB. These limits do not provide secure isolation for hostile scripts.

#### Checking global Lua calls

Run `cheat-star --audit-lua TABLE.CT` or call `Table::audit_lua()` for a JSON-compatible static report. It includes the syntax check and counts direct calls to globals in valid chunks, including nested functions. For each name, `examples` gives up to five locations using the same decoded fields as `--check-lua`. The catalog comes from the bundled offline adapter.

| Availability | Meaning |
| --- | --- |
| `offline` | Function present in a plain session |
| `virtual` | Session-local component, clipboard or dialog model |
| `memory` | Requires an explicit image |
| `simulation` | Requires the image and simulated writes |
| `table_assigned` | The table assigns this global somewhere. Its type and availability at the call are unknown. |
| `unresolved` | No matching function or direct global assignment was found |

Use `cheat-star --audit-lua *.ct` with multiple inputs to rank unresolved names by call count and affected files. Each argument counts separately, including variants of the same table. The `first_table` field indexes `tables` from zero. Run the single-file command for detailed locations. Compiler errors return status 1 with results from valid chunks. Unresolved names alone allow status 0.

The audit reads instructions generated in memory by the bundled Lua 5.3 text compiler. It never runs table scripts. It counts call sites, including unreachable branches. It does not follow local aliases, calls through `pcall`, methods or computed dispatch. A match describes the function name only. The audit cannot verify argument support, activation order, data availability or AA compatibility.

CE functions accept either case for the first letter, such as `ReadInteger` and `readInteger`. Standard Lua names remain case-sensitive. `rawget` reads raw Lua fields without invoking property getters. The offline session has no attached process, so `getOpenedProcessID()` returns zero. `showMessage(text)` logs the last argument with a `[showMessage]` prefix under the same output limits as `print`.

The separate lexical index `record_references` groups literal decimal arguments to `getMemoryRecordByID` in valid chunks, including method calls. Each ID lists up to five source locations, all matching zero-based entry indexes and the subset containing scripts. Empty or multiple matches need review. The reader does not follow variables or prove that a lookup activates the record. `reference_index_partial` indicates compilation errors, a truncated lexical index or skipped arguments in the shared Lua reference reader. Batch results list the number of literal ID lookups and missing or ambiguous IDs per file.

#### Virtual components and dialog replay

`virtual_calls` counts direct calls to virtual APIs. Batch reports also list their frequencies in `virtual_globals`. The counters describe static coverage. Running a trusted script with this adapter can exercise control logic without a graphical session.

- `getMainForm()` and `MainForm` refer to the same virtual form. It has a small set of built-in controls and a menu. `createForm(false)` starts hidden. Constructors include `createPanel`, `createButton`, `createLabel`, `createMemo`, `createEdit`, `createProgressBar` and `createMenuItem`. Controls expose owner and parent relationships, properties, zero-based child access and synchronous callbacks. Most styling properties are stored only. There is no rendering or native event loop.
- `show()`, `hide()`, `close()`, `doClick()` and text assignments can trigger `OnShow`, `OnHide`, `OnClose`, `OnClick` and `OnChange`. Callbacks receive the component in the assigning record’s context. Destroying a component also destroys its owned components and timers. A run allows 512 new components, 32 levels of ownership and 4,096 component events. `virtual_ui` reports creations, events, dialogs and clipboard writes when the adapter is used.
- `writeToClipboard(text)` and `readFromClipboard()` share up to 1 MiB of session-local text. The initial text is empty unless supplied. Desktop clipboard contents are never accessed.
- Without a response file, `inputQuery` returns nil, `showSelectionList` returns `-1, ''`, and the open and save dialogs return false from `execute()`. An unanswered `messageDialog` returns `mrNo` if No is offered without Cancel, otherwise `mrCancel`. It never grants approval by default.

Use `--responses INPUT.json` with `--run-lua` to replay dialogs in call order. The following example provides initial clipboard text and answers six calls.

```json
{
  "clipboard": "sample",
  "dialogs": [
    {"input": "42"},
    {"message": "no"},
    {"selection": 0},
    {"open": "input.txt"},
    {"save": "output.txt"},
    "cancel"
  ]
}
```

The optional file is limited to 1 MiB and 256 replies. A selection is a zero-based StringList index. Message choices must be offered by the script and can be `yes`, `no`, `ok`, `cancel`, `abort`, `retry`, `ignore`, `all`, `notoall` or `yestoall`. The standalone string `"cancel"` declines any dialog. Open and save replies only set the virtual dialog’s `FileName`. They never read or write files. With an explicit file, missing, mismatched and unused replies fail the run. The Rust equivalents are `Responses::parse` and `Table::run_lua_session`.

#### Virtual keyboard and Lua hotkeys

For a trusted table that registers `createHotkey(function() print(getTickCount()) end, VK_F5)`, save this as `keys.json` and run `cheat-star --run-lua TABLE.CT --responses keys.json --advance-ms 20`. The callback prints `5`.

```json
{"keys":[{"at_ms":5,"key":116,"down":true},{"at_ms":20,"key":116,"down":false}]}
```

- The optional `keys` array uses decimal VK codes 1–255 and nondecreasing times in milliseconds after initialization and root activation. An event at zero works without advancing the clock. Events beyond the requested window fail before scripts run. At equal times the engine delivers keys in file order, then timers in creation order. Neither replay nor Lua reads or sends system input.
- `createHotkey(fn, key, ...)` and `createHotkey(fn, {keys...})` accept a function or global function name and one to five distinct codes. Common VK constants include letters, digits, F1–F24, modifiers, arrows and numpad digits. Codes match exactly. Pressing the last required key calls the handler with its hotkey object in the creating record’s context. Holding or repeating a key does not retrigger it. Releasing and pressing again can trigger it after the default 100 ms delay. Change the minimum with `setGlobalDelayBetweenHotkeyActivation(ms)` or set the object’s `DelayBetweenActivate` to a positive override.
- Use `getKeys()`, `setKeys(...)`, `OnHotkey` and `destroy()` to manage bindings. Deactivation destroys bindings created by that record. `keyDown(vk)`, `keyUp(vk)` and `isKeyPressed(vk)` use private session state. Edges emitted inside a hotkey callback wait until all handlers for the current edge have run. The optional JSON field `keyboard` counts creations, state transitions, callbacks and triggers suppressed by the delay. A run accepts 256 registrations, 4,096 submitted key events including repeats and 4,096 hotkey callbacks, subject to VM limits.
- A record exposes `HotkeyCount`, zero-based `Hotkey[i]`, `getHotkey(i)` and `getHotkeyByID(id)`. Each binding exposes its owner, ID, action code, value, description and a one-based copy of `Keys`. The default is metadata access only.

#### Checking XML hotkeys and duplicate IDs

Run `cheat-star --check-hotkeys TABLE.CT` to compile the initializer and check each hotkey owner separately, without running Lua. The JSON lists the count of bindings and owners with their selectors, descriptions, requirements and errors. A successful command means the report was generated. Check `initializer_error`, `prepared` and per-owner `error` for the outcome. A prepared owner may still need an image, simulated writes or runtime dependencies. The check never tests actual addresses.

For an AA rejection, the owner’s `aa_blocker` identifies the first rejected operation in source order. It includes `selector`, `phase`, one-based `line` in the decoded AssemblerScript, `operation`, reason `code` and the number of nonempty `lua_blocks`. The top-level `aa_blockers` counts affected bindings by operation. Owners with syntax, ID or input errors may have an error without an AA finding. A supported static layout in `--check-aa` does not imply execution support.

For the root argument, `--allow-record` and `--allow-hotkey`, supply a unique decimal ID or the full selector. For example, `41@2` requires ID 41 at zero-based entry 2, counting groups and nested children in document order. Both coordinates must match. A bare ambiguous ID fails. Selectors stay attached to their original entry during a session. Regenerate them after editing the file, especially when two entries with the same ID have traded positions. This leaves the XML and ambiguous Lua lookups unchanged.

`Table::run_lua_selected` accepts `lua::Session<'_, lua::RecordSelector>`. Use `"41@2".parse()` to construct a selector. When any selector includes an entry, the dependency log includes `record_entry` and, where available, `caller_entry` in original document order.

#### Enabling XML hotkey actions

`cheat-star --run-lua TABLE.CT --allow-hotkey 41 --responses keys.json --advance-ms 20` enables the stored combinations of **record 41**. A virtual F5 from the example above triggers any matching enabled binding on that record. The table initializer still runs. Use only trusted scripts.

- Select up to 32 distinct owners and 256 bindings. No root is required. The root cannot also be a hotkey target. Add `--allow-record ID` to separately allow explicit script changes through `record.Active`. The Rust equivalent is `Table::run_lua_with_options` with `lua::Session`. An input JSON file cannot grant permissions.
- `Activate`, `Deactivate` and `Toggle Activation` use the Lua record lifecycle, including activation vetoes and reverse cleanup. An enabled binding has `Active`, `OnHotkey`, `OnPostHotkey` and `doHotkey()`. The post callback runs only after a successful action. Direct calls respect `Active` and skip the key delay. Deactivation drops handlers installed by that script. Deletion retires bindings. Duplicated records carry metadata only.
- XML bindings run in original table order before generic Lua hotkeys. They share the global delay. `keyboard.record_actions` counts attempted XML actions, including vetoes, with a limit of 4,096. Successful script transitions appear in `dependencies`.
- `Set Value`, `Increase Value` and `Decrease Value` require `--memory IMAGE.json --simulate-writes`. They update standard integer or floating-point fields in the private image. Integer fields displayed as hex accept hexadecimal operands. Invalid ranges fail without wrapping. Fixed point, text, hexadecimal floats and freeze modes are unsupported. Invalid combinations, unsupported actions and unqualified ambiguous record IDs fail before initialization.

#### Resolving addresses and names

`errorOnLookupFailure(false)` makes `getAddress` return 0 for an unresolved string expression. The function returns the previous boolean, initially true in each run. `getAddressSafe` still returns nil on failure. Symbol registration and simulated writes always resolve addresses strictly. Requests to access the local process remain unavailable.

`getNameFromAddress(address, modules, symbols)` accepts a numeric address or expression. Both optional flags default to true. Exact names are preferred in this order.

1. Lua registrations, preserving the most recent spelling for each key.
2. Active AA definitions, with lowercase names.
3. Unique table symbols, retaining their original spelling.

Within each group, the first ASCII-folded name in lexical order wins. The reverse index is refreshed after registration changes, AA scope changes and simulated writes, including changes to pointers. A run can index up to 131,072 candidate names across rebuilds. If no exact name applies, the function uses a module and hexadecimal offset when possible. Quotes disambiguate module names that would parse as symbols, expressions or hexadecimal numbers. The final fallback is uppercase hexadecimal padded to at least eight digits. Section names are unsupported.

For example, with `examples/tour.json` and no other bindings, `getNameFromAddress(0x1100)` returns `demo+100` and `getAddress('demo+100')` returns 4352.

#### Lua custom types

`registerCustomTypeLua(name, size, decode, encode, isFloat)` installs a numeric converter in the current run. Callbacks can be functions or global function names. The decoder receives one argument per byte followed by the address. The encoder receives the number and address and must return exactly `size` individual bytes. Non-finite results, fractional values in integer mode, invalid bytes and recursive conversions fail. Names are ASCII case insensitive. Registering the same name replaces the callbacks on the same object. The limits are 256 types, 1–16 bytes each and 16 nested conversions.

`getCustomType(name)` returns a Lua registration or nil. The object offers `byteTableToValue(bytes, address)` and `valueToByteTable(value, address)` with a default address of zero. For example, this converter represents tenths as one unsigned byte.

```lua
local tenths = registerCustomTypeLua("Tenths", 1,
  function(b) return b / 10 end,
  function(v) return math.floor(v * 10 + 0.5) end, true)
assert(tenths.byteTableToValue({25}) == 2.5)
assert(tenths.valueToByteTable(2.5)[1] == 25)
```

With an image, `Value` and `NumericalValue` use the matching converter on a custom record. Each callback runs with the declaring record’s context and expression aliases. Built-in fixed-point layouts remain available when no Lua converter matches. Only `--simulate-writes` allows edits of the private snapshot. Native custom type scripts remain unsupported.

#### Session-local MemoryStream

`createMemoryStream()` returns an empty buffer with zero-based `Position`, mutable `Size` and read-only `Memory`. Shrinking clips the cursor and growing fills new bytes with zero. The stream supports `clear`, `destroy`, byte tables via `read` and `write`, little-endian Byte, Word, Dword, Qword, Float and Double methods, fixed-length strings and length-prefixed AnsiString methods. `copyFrom(source, count)` advances both cursors. A count of zero selects the whole source. Out-of-bounds reads fail without advancing. File operations are unavailable.

A stream token plus an offset is valid only for a live buffer in this session. `readBytesLocal`, `readByteLocal`, `readSmallIntegerLocal`, `readIntegerLocal`, `readQwordLocal`, `readPointerLocal`, `readFloatLocal` and `readDoubleLocal` use these virtual offsets. Pointers use eight bytes. No host pointers are exposed.

`copyMemory(source, count, destination, mode)` requires an image and explicit destination. It leaves stream cursors untouched and returns the destination on success or nil for an unavailable span. Modes 0 (default), 1, 2 and 3 mean image to image, image to stream, stream to image and stream to stream respectively. Image destinations require simulated writes and share their existing limits. Overlapping copies read the original bytes first.

Per session, the engine allows 256 stream creations and 8 MiB of live stream contents. Each stream holds up to 2 MiB. Transfers are limited to 1 MiB per operation and 4,096 bytes per Lua byte table. The session budgets are 64 MiB for stream reads, writes and growth combined and 64 MiB for image copy reads.

#### MemoryRecord state and dependencies

Run `cheat-star --run-lua TABLE.CT 42 --allow-record 7 --allow-record 8` to exercise record 42 and let trusted scripts activate 7 and 8. The same command accepts `--memory IMAGE.json`. Omitting the extra IDs keeps execution limited to the initializer and the selected record. The Rust API is `Table::run_lua_with_dependencies(Some(42), image, &[7, 8])`.

- When a dependency changes state, the run includes a `dependencies` list in commit order. Each item reports `caller_id`, `record_id`, the new `active` state and whether it occurred during automatic `cleanup`. The caller is null outside a record. Root changes, vetoes and repeated assignments of the current state are excluded. Cycle errors use the original `ID@ENTRY` slots when the session uses qualified selectors. Plain ID sessions keep the compact ID path.
- The engine validates all specified IDs and compiles every section before running the initializer. Allowed records run only when requested, including requests from the initializer. Every script must meet the same Lua and AA restrictions. No other script is automatically activated through a reference, a parent or a group.
- Scripts read `record.Active` or `record.getActive()`. Assigning a boolean to `Active` or calling `setActive(boolean)` changes an allowed dependency. Repeating the current state does nothing. The engine manages the root record. Data values are read-only by default. Pointer records return the address expression and a one-based copy of the offsets from `getAddress()`.
- Assign functions to `OnActivate` or `OnDeactivate` with arguments `(record, before, currentState)`. The before callback must return true to permit the change. A veto leaves the prior state unchanged. A veto on the root or final cleanup ends the run with an error. Global `onMemRecPreExecute(record, wanted)` and `onMemRecPostExecute(record, wanted, succeeded)` callbacks surround the attempted action.
- Shared and enable blocks run on activation. Disable blocks run on deactivation. The state changes after successful execution. Nested scripts share Lua globals and registered symbols. The engine restores the caller’s `memrec`, `syntaxcheck` and AA aliases after each nested call. On success the root is disabled and any remaining dependencies are disabled in reverse activation order. On failure the entire VM is discarded.
- One run accepts up to 32 explicit dependencies, 4,096 embedded blocks and assertions combined, 16 nested transitions and 256 total transitions. Cyclic requests are rejected. Time, memory and output limits apply to the whole run. JSON `chunks` counts script blocks actually executed.

#### Reading nested Lua errors

Read the message from the outer event to the failing callback. For example, `Timer #1 at 7 ms` → `OnTimer (Record #41@0 Enable block at line 3)` → `Hotkey #1 at 7 ms` → `OnHotkey (Record #41@1 Enable block at line 3)` means that the timer handler installed by the first entry triggered the hotkey installed by the second. Both entries have ID 41. The index refers to the original table order. Times are virtual dispatch times, even when a handler calls `sleep`.

`Cleanup` marks automatic release of a dependency. A failed block keeps its original error when the post-execution notification also fails. The secondary error follows `Also failed`. A script can catch ordinary component errors, but catching a failed transition or timer or hotkey dispatch cannot turn the run into a success. The [diagnostic tests](tests/lua_diagnostics.rs) repeat failed and successful sessions on the same table.

The [integrated lifecycle test](tests/lua_matrix.rs) moves a record before reactivation, then verifies that event ownership and cycle paths still refer to the original entries. For a manual run, use `cheat-star --run-lua tests/fixtures/lifecycle.xml 41@0 --allow-record 41@1 --allow-record 41@2 --advance-ms 5` from the source directory. At 5 ms all three records finish inactive. Using 4 ms deliberately tests early cleanup failure. Using 6 ms triggers a dependency cycle.

#### Activation and callback lifetimes

Each activation attempt has its own lifetime. Its handlers stay available during the disable block and the post-execution callbacks. A successful stop releases them. A vetoed start releases the attempt’s registrations without logging a state transition. A vetoed stop keeps the current activation alive.

- The record that creates a timer or generic hotkey owns the object. The activation that assigns its callback owns that callback. For example, a timer created in the initializer survives a dependency stopping, but an `OnTimer` function installed by the dependency is removed and its pending deadline cancelled.
- Record events, virtual component events, XML hotkey callbacks and Lua custom type registrations expire with their assigning activation. The two global event hooks `onMemRecPreExecute` and `onMemRecPostExecute` are managed properties. Access them by name, as raw table enumeration does not expose them. A later assignment replaces the previous handler. Stopping the previous owner cannot remove a newer assignment. There is no stack of old handlers to restore.
- If a callback disables and reactivates its own record, the rest of that old callback cannot register new handlers or timers for the new activation. Virtual controls, ordinary Lua globals and simulated image edits remain session state. Release does not roll back script side effects or erase references copied into user variables.
- [Cycle regression tests](tests/lua_cycles.rs) check event order, vetoes, alias restoration, replaced handlers, early destruction and automatic cleanup. The package checks replay two activations of a fictional dependency and compare the emitted events and counts.

#### Dynamic AddressList in offline Lua

```lua
local list = getAddressList()
local group = list.createMemoryRecord()
group.Description = 'Stats'
group.IsGroupHeader = true
local energy = list.createMemoryRecord()
energy.Description = 'Energy sample'
energy.Address = '"demo"+100'
energy.appendToEntry(group)
local copy = group.duplicate()
group.destroy()
print(copy.Child[0].Value)
copy.delete()
```

This example uses the fictional memory image. Temporary list edits also work without an image. They expire with the Lua run and never edit the CT or desktop list.

- `createMemoryRecord()` adds a root Dword named `Plugin Address` at address `0`. New records receive distinct IDs that are never reused in a run. Lookup by ID or description returns nil for a missing or ambiguous match. Renaming or deleting a duplicate can restore a unique match.
- Set `IsGroupHeader` or `IsAddressGroupHeader` to make a group. Assign `Parent` or call `appendToEntry(parent)` to move a subtree to the end of another record’s children. Set `Parent = nil` to move it to the root. Cycles are rejected. Relative addresses follow the current parent chain.
- `Index`, `AddressList[i]` and `AddressList.MemoryRecord[i]` use zero-based tree order, with parents before their descendants. `record[i]`, `record.Child[i]` and `getChild(i)` index direct children. Existing references, callbacks and script permissions remain tied to the same records as indexes change.
- Cheat Star adds `record.duplicate()` and `list.duplicateMemoryRecord(record)`. A copy becomes the last sibling and includes children by default. Pass false as the last argument to copy just the record. The copy has independent metadata, offsets, active type settings and local drop-down data. It starts inactive without callbacks or a previous value. Copies pointing at the same bytes share the image.
- `delete()` and `destroy()` remove a record and its descendants. Cheat Star also accepts `list.deleteMemoryRecord(record)`. Removed record handles become invalid. Script records cannot be deleted or duplicated, including inside the affected subtree. Creating a record never grants permission to run a script.
- Legacy calls include `addresslist_createMemoryRecord(list)`, `memoryrecord_appendToEntry(record, parent)` and `memoryrecord_delete(record)`. Limits are 1,024 new records including copies per run and 128 parent levels, subject to the VM resource limits.

#### Temporary MemoryRecord addresses and formats

The following example uses the fictional table and memory image. The CT stores the last offset first. This example follows the pointer at `demo+128`, adds 8, follows the next pointer and adds 32.

```lua
local speed = getMemoryRecordByID(12)
speed:setAddress('"demo"+128', {32, 8})
speed.OffsetText[0] = '#32'
speed.ShowAsHex = true
assert(speed.CurrentAddress == 0x3020)
assert(speed.Value == '3FC00000' and speed.NumericalValue == 1.5)
```

- Assigning `Address` on a data record or group clears its offsets. Strings keep their expression and nonnegative integers become hexadecimal strings. The read-only `AddressString` mirrors the expression. Use `setAddress(expression, offsets)` to replace both at once with a dense one-based list of integers. Invalid argument types, lengths or indexes leave the old chain intact. Expressions resolve on demand, so a script can save a temporary `'0'` or refer to a symbol before registering it.
- `OffsetCount` and `setOffsetCount(n)` preserve the existing prefix and fill new slots with zeros. `Offset[i]`, `OffsetText[i]`, `getOffset(i)` and `setOffset(i, value)` use zero-based indexes. Numeric reads evaluate expressions using the current symbols and AA definitions. Unresolved offsets return nil and prevent address resolution. Save `OffsetText` to preserve expressions. The legacy `memoryrecord_setAddress(record, address, ...)` accepts separate integer offsets. `memoryrecord_getAddress(record)` returns the resolved address and, for pointers, a list containing the resolved base followed by the offsets.
- Each run has private address changes. They affect relative children and subsequent reads in timers and dependencies. Value reads and pointer lookups require an image. Neither the XML nor the image is modified. Address strings are limited to 1,024 bytes and offset strings to 64 bytes. A record can set up to 32 offsets within the overall 64-step resolution limit.
- `ShowAsSigned` changes the interpretation of 1, 2, 4 and 8 byte integers. `ShowAsHex` displays the raw bits of integers, Float and Double with leading zeros. Existing XML hex flags also apply to watch display. `NumericalValue` keeps the underlying number, with all 64 bits represented as a signed Lua integer for Qwords. A display change may trigger `OnValueChanged` on the next read. Scalar record properties remain read-only.

#### MemoryRecord types and strings

Set `Type` or call `setType` with `vtByte`, `vtWord`, `vtDword`, `vtQword`, `vtSingle`, `vtDouble`, `vtString`, `vtByteArray`, `vtBinary` or `vtCustom`. The string properties `VarType` and `VariableType` accept CT names such as `4 Bytes` and `Float`. Reads use the new width at the current address. Type changes do not clear pointer offsets. Groups and scripts cannot be converted. Converting a data record to an assembler script is unsupported.

- `vtPointer` selects a hexadecimal Dword or Qword according to the supplied image. Without an image the assignment fails. Set `CustomTypeName` on a `vtCustom` record to use a registered Lua converter or a built-in fixed-point layout. Unknown names can be stored but value reads fail.
- `String.Size` counts UTF-8 bytes or UTF-16LE code units. A new string starts at one byte. String settings survive temporary type changes. The maximum span is 4,096 bytes. Reads require the full span in the image and stop at the first null character. `String.Unicode` selects UTF-16LE. `String.Codepage` (also `CodePage`) and `Unicode` are mutually exclusive. The type aliases `vtUnicodeString` and `vtCodePageString` select the respective mode and report `vtString`. System code page decoding is unavailable offline and raises a read error.
- The legacy `memoryrecord_setType` and `memoryrecord_string_getSize`, `memoryrecord_string_setSize`, `memoryrecord_string_getUnicode` and `memoryrecord_string_setUnicode` functions use the same properties.

#### Byte arrays and bit fields in offline Lua

- `vtByteArray` uses CT type `Array of byte` with `ByteLength`. Set `record.Aob.Size` to 1–4,096 bytes. `Value` returns space-separated decimal bytes or uppercase two-digit hexadecimal pairs when `ShowAsHex` is true. `NumericalValue` is available for a single byte. It returns nil for longer arrays.
- `vtBinary` reads `BitStart`, `BitLength` and `ShowAsBinary`. `Binary.Startbit` ranges from 0 to 7, starting with the least significant bit. `Binary.Size` ranges from 1 to 64 bits. Values can span up to nine little-endian bytes. `Value` returns unsigned decimal or binary digits. `NumericalValue` preserves the bits in a signed Lua integer. The legacy `memoryrecord_aob_*` and `memoryrecord_binary_*` size and start-bit functions use the same settings.
- Both layouts can follow pointers. Each starts at size one when first selected in Lua. Existing XML sizes and Lua changes survive switching away and back. These layouts apply to offline scripts only.

#### Offline Lua searches

`createStringList()` returns an independent, zero-based list with the same string, text, data and editing methods as a record's drop-down list. Call `destroy()` on owned lists when finished. The scan functions require an explicit `--memory` image. They run synchronously in memory.

```lua
local hits = AOBScan('4E 00 ?? 00 76 00 61 00', '+W-C', fsmAligned, '2')
if hits then
  print(hits.Count, hits[0])
  hits.destroy()
end

local scan = createMemScan()
local found = createFoundList(scan)
scan.firstScan(soValueBetween, vtDword, rtRounded, '90', '110',
  0x1000, 0x1500, '+W-C', fsmAligned, '4', false, false, false, false)
scan.waitTillDone()
found.initialize()
for i = 0, found.Count - 1 do
  print(found.Address[i], found.Value[i])
end
found.destroy()
scan.destroy()
```

- `AOBScan` returns nil for no matches or a StringList of ascending uppercase hexadecimal addresses padded to at least eight digits. Overlapping matches count. Patterns accept compact or spaced hex pairs, `?` and `*` for wildcards, including half bytes such as `A?`. The numeric argument form accepts individual byte values and treats non-byte arguments as wildcards.
- An optional segment field such as `"protection": "WX"` labels writable, executable and copy-on-write bytes with `W`, `X` and `C`. Omission sets no flags. The scanner uses these labels for filtering and the Lua region query reports them as protection flags. A filter such as `+W-C` requires W and excludes C. An empty string or `*X*W*C` accepts all segments. Every byte of a match must be in the requested range and in eligible contiguous segments. The start is inclusive and the stop exclusive. Use 0 and -1 for the entire image.
- `fsmNotAligned` checks every address. `fsmAligned` takes a hexadecimal divisor, and `fsmLastDigits` takes a hexadecimal suffix including leading zeroes. Both apply to absolute addresses.
- `firstScan` accepts the positional CE arguments. Unsigned Byte, Word, Dword and Qword support unknown, exact, inclusive interval, greater and smaller comparisons. Set the hexadecimal input flag for base 16. Use strings for large unsigned integers. Exact scans also support `vtByteArray` patterns and `vtString` with UTF-8 or UTF-16LE. Case-insensitive searches fold ASCII letters only.
- `nextScan` filters previous hits at the same width. For example, `scan.nextScan(soChanged, rtRounded)` compares against the previous successful scan. Unchanged, increased and decreased comparisons are available for integers, floating-point values and binary fields. Integers and floats also support `soIncreasedValueBy` and `soDecreasedValueBy` with a numeric delta. Integer comparisons do not wrap on overflow. `FoundList.Value` reads current bytes including simulated edits. Reinitialize the list after each successful scan. `newScan()` discards results. Set `OnlyOneResult` before scanning to stop at the first match and read its numeric address from `Result`.
- Each run allows up to 256 searches, 16,384 hits per search, 4,096 bytes per pattern, 16 MiB of cumulative result data and a work limit of 67,108,864 units for candidate checks and pattern comparisons. Limit errors leave prior results intact. Grouped, percentage and saved scans are currently unsupported.

#### Floating-point and binary MemScan options

For a working example, run `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1750`.

`vtSingle` and `vtDouble` interpret little-endian 32-bit and 64-bit floats. Use finite decimal inputs with a point or comma. Quoted strings preserve trailing zeroes. The first input determines the precision of both bounds for an interval search. Up to 37 fractional digits are accepted. Exponent notation selects zero fractional digits, as in the local CE scanner. Floating-point comparisons use numeric equality, so changing only the sign of zero leaves a value unchanged.

| Exact scan mode | Example for `'3'` |
| --- | --- |
| `rtRounded` | Round to the nearest integer, breaking ties towards the even integer. Both 2.5 and 3.5 are excluded. |
| `rtExtremerounded` | Search within one unit of the target. Single includes 2 and 4, Double excludes both endpoints. |
| `rtTruncated` | Include 3 and stop just before 4. The lower bound is inclusive even for negative inputs. |

For `'3.00'` one unit is 0.01. The comparison uses the selected storage precision. The delta scans follow CE's Single-precision delta and compare rounded values.

Use `vtBinary` with `soExactValue` and a string of 1–64 bits, most significant digit first. Spaces are ignored. Both `?` and `*` match either bit. Each eligible byte is checked at positions 0 through 7 from least to most significant. A field can occupy up to nine contiguous bytes. Address alignment applies to its starting byte.

```lua
local scan = createMemScan()
local found = createFoundList(scan)
scan.firstScan(soExactValue, vtBinary, rtRounded, '?????', nil,
  0x1100, 0x1104, '', fsmAligned, '4', false, false, false, false)
found.initialize()
for i = 0, found.Count - 1 do
  print(found.Address[i], found.BitStart[i], found.Value[i])
end
found.destroy()
scan.destroy()
```

- Several matches can share one byte address. Cheat Star adds `found.BitStart[i]`, `found.getBitStart(i)` and `scan.ResultBit` for the starting bit. The last property requires `OnlyOneResult`. These extensions return nil for non-binary results.
- Binary strings retain leading zeroes. Set the twelfth positional argument of `firstScan` to true to use unsigned numeric input and decimal output. The eleventh flag selects hexadecimal input in this mode. Numeric first scans use the shortest representation, with one bit for zero. For `nextScan` these flags are the sixth and fifth arguments respectively. Numeric refinements retain the field width.
- Binary refinements compare the selected field only. Neighboring bits do not affect `soChanged`. An exact pattern must keep the original width. A failed request preserves the last successful results.

#### Temporary image writes

```sh
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1000 --simulate-writes
```

The option requires an image. It sets `cheatStarSimulation` in Lua and enables edits on a private copy shared by the initializer, selected records and timers. All reads and pointer lookups see prior edits. The input JSON and XML stay unchanged even on error. From Rust, call `Table::run_lua_simulated(id, &image, allowed_ids, advance_ms)`. Other run methods remain read-only.

- Assign `Value` or use `setValue` or `memoryrecord_setValue` for byte arrays and bit fields. Arrays require exactly one token per byte in the selected radix. A token of `?` or `??` preserves that byte. Bit fields accept digits in the display radix or a decimal assignment to `NumericalValue`. Only the selected bits change. As with other reads, `OnValueChanged` fires on the next observed change.
- `writeString(address, text, wide)` writes bytes up to the first NUL, without adding a terminator. A true third argument converts UTF-8 input to UTF-16LE. The input before NUL and the encoded span must each occupy 1–4,096 bytes. The function returns true on success.
- `writeBytes(address, ...)` accepts separate bytes or a dense one-based list and returns the byte count. `writeByte` (also `writeShortInteger`), `writeSmallInteger`, `writeInteger`, `writeQword`, `writePointer`, `writeFloat` and `writeDouble` encode little-endian values and return true on success. An invalid edit raises a Lua error and leaves the full span untouched. Writes cannot fill gaps or extend the image.
- A run allows 4,096 operations and 1 MiB of writes in total, subject to VM limits. The JSON report counts successful operations and bytes in `writes`, including overlapping spans. The copy is discarded after the run. The demo changes five bits spanning two bytes and reports one operation.

#### Drop-down lists

Use `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 750` to see the third callback read a UTF-16LE name and find the label for energy 100.

- `DropDownList.Text` contains lines in `value:description` format. Only the first colon separates the fields. Blank lines are retained. The list accepts LF, CRLF or CR, and returns one line ending per item, LF by default. Change `LineBreak` to select another of those endings. Limits are 16,384 lines and 1 MiB per list with normalized LF endings.
- List indexes start at zero. Use `Count`, `String[i]`, `list[i]` or integer `Data[i]`. Methods include `add`, `addText`, `clear`, `delete`, `indexOf`, `insert`, `remove`, `getCount`, and get/set methods for text, strings and data. There is no file access.
- `DropDownCount`, `DropDownValue[i]` and `DropDownDescription[i]` expose the effective choices. `DropDownReadOnly`, `DropDownDescriptionOnly` and `DisplayAsDropDownListItem` are metadata. They do not change `Value` or restrict Lua edits to the list.
- XML `DropDownListLink` or the combination of `DropDownLinkedMemrec` and `DropDownLinked = true` selects another record by unique description. Effective choices and flags follow the link. Each record keeps its own editable `DropDownList`. Missing, ambiguous and cyclic links yield no effective choices. All changes expire with the run.

#### Virtual timers and per-run metadata

Run the fictional demo from the source directory.

```sh
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 250
```

- `getTickCount()` starts at zero. `--advance-ms N` advances the virtual clock after initialization and root activation, before deactivation and cleanup. The default is zero. Positive durations add `timers.elapsed_ms` and `timers.callbacks` to the JSON report. From Rust, call `Table::run_lua_for(id, image, allowed_ids, advance_ms)`.
- `createTimer(nil, enabled)` returns a periodic timer, enabled by default with a 1,000 ms interval. Set `OnTimer` to a function receiving the timer. The `Enabled`, `Interval` and `OnTimer` properties also have get and set methods. An interval of zero pauses delivery. `destroy()` cancels the timer. `createTimer(delay, fn, ...)` runs once after a positive delay, passes the supplied arguments and destroys itself.
- Deadlines include the end of the requested interval. Ties use creation order. Changing a timer restarts its interval at the current virtual time. Callbacks see the creating record and its AA definitions. Deactivating that record cancels its timers. Each run permits up to 256 timer creations and 4,096 callbacks, subject to the same VM limits as other Lua code. Only `sleep(ms)` advances virtual time inside a script or callback. It accepts 0–4,294,967,295 ms and never waits or invokes callbacks itself. Scheduled dispatch begins after activation when a positive duration or replay events are supplied. During setup, `processMessages()` runs already due timers without advancing time or consuming replay input. Nested pumps and pumps during final cleanup are ignored. Late callbacks within the window observe the current time. A sleep can carry elapsed time beyond the window without extending the deadline. Positive elapsed time adds the timer report even without dispatch. Timers accept live virtual components as owners. Real-time waits and background polling are unsupported.
- Changes to `Description`, `Color` and `NoCheckbox` exist only in the current Lua run. Name lookups update immediately and return nil on ambiguity. With a memory image, `IsReadable` reflects the last value read and starts false. After the first successful read, `OnValueChanged(record, old, new)` receives the two strings when another successful read observes a different value. A timer can request such reads. The image and XML remain unchanged.

#### Expression definitions and byte assertions in offline Lua

For a mixed record, `defines_only` in the AA report indicates that the AA part passes the definition check. Lua syntax and API availability are separate checks. The offline adapter makes preceding aliases available through `getAddress`, `getAddressSafe`, record addresses and image reads. It never substitutes text into Lua, adds Lua globals or exports aliases as registered symbols. Shared definitions apply to both phases. Phase-local names are discarded at the next phase. The table initializer sees no record definitions.

A mixed Lua record can also include `assert(address, pattern)` when an image is supplied. Up to 256 assertions per record are checked for syntax before initialization. The runtime compares the bytes in source order using the aliases visible at each line. Assertions observe prior simulated writes. Missing bytes or mismatches abort the run. The separate `--check-aa` report always tests the original image, and its `defines_only` flag stays false for records containing assertions. Other assembly operations remain unavailable to the Lua runner.

For example, the following AssemblerScript checks and reads the fictional energy value 100 with `--memory examples/tour.json`.

```text
define(Stride,#16)
[ENABLE]
define(Energy,"demo"+Stride*#16)
assert(Energy,64 00 ?? 00)
{$lua}
print(readInteger("Energy"))
{$asm}
[DISABLE]
{$lua}
assert(getAddressSafe("Energy") == nil)
```

#### Replaying reads with an offline memory image

Run `cheat-star --run-lua TABLE.CT [ID] --memory IMAGE.json`. The caller provides all bytes before execution. Lua cannot select files or attach to a PID. Use [tour.json](examples/tour.json) and [tour.CT](examples/tour.CT) together for a complete example.

- Set `pointer_size` to 4 or 8 bytes. The optional `modules` list maps case-insensitive filenames to hex base addresses. Add an optional hex string such as `"size": "2000"` for `getModuleSize(name)`. An unknown module or omitted size returns nil. Declared sizes do not fill holes in the image. Each item in `segments` has a hex `address` and a `bytes` string containing little-endian hex pairs. Adjacent spans join. Overlaps, null addresses and duplicate module names are errors. The file limit is 8 MiB with at most 1,024 modules and 16,384 segments. Addresses are positive and fit in an unsigned 32-bit or signed 64-bit integer.
- `enumModules()` returns fresh tables in ascending base order. Each has `Name`, `Address` and `Is64Bit` derived from the image. Optional `Size` and `PathToFile` come from `size` and `path`. A path is display text only, at most 4,096 bytes with no NUL. No files are opened. Only an omitted PID or zero is accepted.
- `inModule(address)` uses declared module intervals, including gaps in the captured bytes. With no size only the base matches. At overlaps, reverse lookup chooses the highest matching base and breaks ties in favor of the last matching declaration.
- `getMemoryRegion(address)` returns nil for a hole. Otherwise `BaseAddress` and `RegionSize` describe one original segment, even when a read can span adjacent segments. `Protect` is 0x02 for readable, 0x04 for writable and 0x08 for copy-on-write. Executable segments use 0x20, 0x40 and 0x80 respectively. C takes precedence over W. Optional segment `type` values `private`, `mapped` and `image` correspond to `Type` values 0x20000, 0x40000 and 0x1000000. Omission returns 0 for unknown.
- `readShortInteger`, `readSmallInteger` and `readInteger` read 1, 2 and 4 bytes. Pass true as the second argument for signed values. `readQword` preserves all 64 bits as a signed Lua integer. `readPointer` follows the image width. `targetIs64Bit()`, `readFloat` and `readDouble` are also available.
- `readBytes(address, count, asTable)` returns individual bytes or a one-based table. The default count is 1 and the maximum is 4,096. Scalar and byte reads return nil on gaps. `readString(address, limit, wide)` stops at a null terminator, the end of the contiguous data or the byte limit (default 50, maximum 65,536). Set wide to true for UTF-16LE.
- `CurrentAddress`, `Value`, `getValue()` and `NumericalValue` use the table’s address chain and display layout. Numeric conversion uses decimal text independently of hexadecimal display. Missing data or unsupported record layouts raise errors on value access. Use `pcall` for optional entries. Registered symbols work as address bases and numeric offsets within the current run. They never enter desktop watches or the XML.

### Lua references and dependency graph

Open **Ctrl+I → Lua** for table-level Lua and embedded Lua blocks in Auto Assembler. Each recognized call shows the script, function, line and target. Click its source for a preview or the target to open **Graph**. The report scans beyond the inspector’s 8 KiB preview limit. Line numbers are relative to the decoded script element, including the surrounding assembler lines for embedded Lua.

- The reader indexes simple literal calls to `registerSymbol`, `unregisterSymbol`, `getAddress`, `getAddressSafe` and decimal `getMemoryRecordByID`. It accepts a bare name or quoted module in a short Lua string, optionally with one pair of brackets and a hex offset. A quoted module and a bare symbol have separate nodes.
- **Graph** shows one target at a time. Search by name or `#ID`, select from the menu, or step through the filtered targets. Each side shows up to four nodes per page. Click an outer node to inspect it. Click a central symbol with a compatibility entry for its details. **View graph** returns to the graph from that entry.
- For symbols the left side lists table definitions or candidate declarations and the right side lists compiled CT entries and Lua references. Table definitions take priority. Registrations in disable sections are excluded as sources. For IDs the left side shows Lua references and the right side shows all matching entries. Ambiguous sources or IDs and missing IDs are flagged. Nothing is selected automatically to resolve a conflict.
- This is a lexical index. Calls in branches or function bodies may never execute. Comments and string contents are opaque. Dynamic arguments, escaped names, long strings and unsupported expressions are skipped. The skipped count covers recognized calls with unsupported arguments. The reader does not resolve variables or run code. A partial index can indicate incomplete input or the 32,768-call limit per table.

## Edit a value and its pointers

Select one supported data entry and press **Ctrl+E** or click **Edit type & pointer** in the inspector. The dialog also works on unsaved scan results and manually added addresses.

1. Choose one of the 15 value types. For text, specify the length in UTF-8 bytes or UTF-16LE code units. The limit is 4096 encoded bytes.
2. Enter the base expression. Use **Add offset** for each pointer read. Enter signed offsets or numeric expressions in the order the game data is read, starting at the base. Use **Up**, **Down** or **Remove** to adjust the chain.
3. Check the preview. With base `player` and steps `8`, `-20`, it shows `[[player]+8]-20`. The inspector and saved CT show offsets in the reverse order used by Cheat Engine.
4. Choose **Apply** to validate and save the draft in the current document. Invalid expressions leave the dialog open. **Cancel** or **Esc** discards the draft. **Ctrl+Z** undoes an applied edit in one step.

Editing the entry changes how its data is read. It never writes to the game. Watches stop if their read plan changes. The editor checks expressions without connecting to a process. A valid expression can still refer to an unavailable symbol or inaccessible memory.

Groups, scripts, unsupported types and addresses with protected markup have no type editor. A type conversion replaces the old type-specific flags. Changes to pointers alone preserve the imported type, including supported custom names. Cheat Star rejects edits that would discard attributes or nested markup inside the fields being replaced.

## Organize a table

Use **Organize** above the list, or right-click a selected row. The wider layout also shows **Group** and **Undo edit** directly on the toolbar.

| Action | How to use it |
| --- | --- |
| Select several rows | **Ctrl+click** toggles a row. **Shift+click** extends a range over visible rows. **Ctrl+A** selects all visible rows when no text field has focus. |
| Duplicate | **Ctrl+D** or **Duplicate** inserts a copy after each selected entry or group and selects the copies. Each copied entry gets a fresh ID. |
| Create a group | **New group** creates an empty group at the top level. Type its name in the inspector. Use **F2** to rename it later. |
| Group selected rows | **Ctrl+G** wraps the selection in a new group at the first selected sibling. If the rows have different parents the new group goes at the top level. |
| Reorder | **Alt+Up** or **Alt+Down** moves the selection one position among siblings. Relative order is preserved. |
| Change parent | **Move to** lists destination groups with their IDs. Choose a group or **Top level** to append the selection there. |
| Undo a table edit | **Ctrl+Z** or **Undo edit** restores the previous state. Search and scanner fields keep their own text editing shortcuts. |

A selected parent carries its entire subtree, including hidden descendants. Selecting both a parent and a child moves or duplicates the subtree once. Copies include pending edits and retain hotkeys and script text verbatim. Check references to the original IDs before using a copy with another program. Watches are not duplicated. After a structural change the filter clears and the selection is revealed. A new group can be removed with **Remove new entry** once it is empty.

Relative addresses depend on their ancestors. Moving them to a different parent can change their meaning. Watches follow their entries through a reorder. A watch stops when its address expression resolves through a different chain. Check the new location before starting that watch again.

Undo covers grouping, moving, duplicating, adding records, removing unsaved leaves, renaming, changing addresses, types and offsets, and reverting entries. Continuous typing in a field counts as one edit. The history holds up to 64 edits and is shortened for large tables. Opening a document, starting a new one or successfully saving a copy starts a fresh history. Session bindings and watch controls are outside the undo history.

## From a scan to a table

- Choose a game in **Process** and run a search. Double-click a result address or value to add it to the table. For a batch, tick a checkbox, then **Shift+click** another checkbox to check or uncheck the range. **All** selects the complete list when it has at most 256 results. Larger ranges are rejected as a whole. Choose **Add selected**. The batch arrives selected in the table so **Ctrl+G** can group it immediately. Failed additions keep your checks. The results stay visible. The editor appends top-level entries to the open table, or creates one if needed. The selection uses the completed scan's type and encoded length. Changing the controls does not reinterpret existing hits.
- To enter an address yourself, use **Add address** above the address list. Use a hexadecimal address with or without the `0x` prefix. Choose the type and, for strings, the length in UTF-8 bytes or UTF-16 code units. A text entry can occupy up to 4096 bytes.
- **New** or **Ctrl+N** starts a blank table. **Remove new entry** discards one unsaved addition. **Save a copy** creates a fresh XML file. Only the address and metadata are saved. The process, watch state and observed values are never embedded in new records.
- Absolute addresses are session-specific. Verify them after restarting or reloading a game.

### Watch addresses and pointers

Choose the game in **Process**, click **Use for table**, then select **Watch value** in the inspector or the row menu. Watches refresh once per second. Click **Resolved** or use **Copy resolved address** to copy the current hexadecimal location. **Copy address** keeps the expression as written in the table.

The following forms work with the supported numeric and text types.

| Table expression | How it is read |
| --- | --- |
| `1234ABCD` or `0x1234ABCD` | Absolute hexadecimal address |
| `"game.bin"+100` | Unique mapped filename at file offset zero, plus hexadecimal 100 |
| `player+10-4` | A table symbol from `UserdefinedSymbols`, a session binding or an unquoted module name, with hexadecimal offsets |
| `[[base]+8]-20` | Read a pointer at `base`, add 8, read the next pointer, subtract hexadecimal 20 |
| `[player+(#3*stride)]-8` | Add three times the numeric table definition `stride`, read a pointer, then subtract eight |
| `base+($20+#12)*2` | Add 88 decimal bytes to the base |
| `+10` or `-18` | Offset from the nearest ancestor with an address, after its pointer chain |

Numbers default to hexadecimal. Use `0x` or `$` for explicit hexadecimal and `#` for decimal. Numeric offsets in addresses and XML pointer steps support parentheses, addition, subtraction and multiplication with checked integer arithmetic. Multiplication has higher precedence. Offset symbols must expand to numeric constants. A numeric base may also be a checked product such as `(#2048 + 8)*2`, which resolves to 0x1010. The product must be positive and fit the address width. An address can use one base followed by offsets and pointer reads. Products of module addresses or pointer reads, arbitrary code and function calls remain unsupported.

Both `UserdefinedSymbols` and `UserDefinedSymbols` are read. Definitions can reference other table symbols. Duplicate, incomplete or cyclic definitions produce a diagnostic. Address parsing is bounded to 128 terms, with 1024 bytes per expression and 64 bytes per XML offset.

Cheat Engine stores XML offsets in reverse traversal order. For offsets listed as `20`, `8`, the equivalent expression is `[[base]+8]+20`. Each refresh follows the chain again. Both pointer reads and final values must fit inside eligible private game data. Pointer width follows the Linux executable's little-endian ELF class (32 or 64 bits). A 32-bit Windows game hosted in a 64-bit process may need a different width. Resolution is limited to 32 nesting levels and 64 operations. Module and symbol names use ASCII case-insensitive matching. Quote filenames that contain spaces or hyphens. Plain hexadecimal numbers take precedence over names.

For an unquoted name normally provided by a script, enter a known hexadecimal base address under **Session symbol** and click **Bind**. For `[base]`, supply the address that holds the pointer. The binding applies throughout this table. **Unbind** removes it. No script runs and no binding, resolved address or sampled value is added to the XML. Ambiguous modules, missing symbols, null pointers and inaccessible memory produce per-entry diagnostics.

Opening a file never starts generic watches. Newly added direct addresses are watched automatically while connected, up to 256 watches. **Stop watching** and **Stop all** stop polling. Editing an address stops its watch and invalidates dependent watches. Switching processes, disconnecting or opening another table clears watches and session bindings.

## Memory viewer

Select a game in **Process** and click **Use for table** or complete a scan. Click **Memory** beside the process or press **Ctrl+M**. Enter a hexadecimal address and press **Enter** or **Go**. To start at an existing location, right-click a scan result address or a table row and choose **Browse memory**. For symbolic or pointer entries, start **Watch value** first and wait for a resolved address. Dominions 6 profile entries require the scanner to be connected to the same process.

- The viewer shows 12 rows of 16 bytes. Click a byte in the hex or ASCII column. The highlighted range follows the selected type. **Previous page** and **Next page** move by 192 bytes. **Go** centers the view around the entered address.
- **Auto · 1 s** refreshes once per second. Turn it off to inspect a snapshot or use **Refresh** for one sample. Amber marks changes since the previous read of this page. Switching games or disconnecting clears the viewer.
- Select an integer, floating-point, fixed-point or text type to interpret the selected bytes. Numbers use little-endian order. Text previews stop at a null terminator, at 16 bytes or at the end of readable data. Click the value to copy it. **Copy address** copies the selected location.
- **Add to table** creates an absolute record with the selected type and preview length. A pointer entry opens at its resolved location at that moment. The viewer stays there even if the pointer later changes. Open the source entry again to follow the new location.
- The viewer uses the scanner's read-only session and its mapping restrictions. Unreadable bytes are shown as `??`. Values spanning a mapping or page boundary are unavailable. If a number reaches beyond the page, use **Go** to reposition the view.

## Value scanner

Open the **Process** menu above the results. Type a name or PID to filter the list and choose a local game. **Refresh** updates the list while the menu is open. If a nonempty filter leaves one process, **Enter** selects it and focuses the value field. Selecting a process alone does not attach or start a scan.

**Ctrl+L** shows the idle scanner and selects the current value for replacement. It focuses the minimum for **Between** and switches comparisons or an unknown initial value to **Exact**. Comparison modes hide unused value fields. To restart from a comparison, choose **Exact**, **Between** or **Unknown initial value**.

The highlighted button shows the suggested scan. In the value field, **Enter** runs **Next scan** when the current results can be filtered. Otherwise it runs **First scan**. Use **First scan** explicitly to start over.

1. Choose a type. Select **Exact** for one value or **Between** for an inclusive numeric interval. If the number is unknown, tick **Unknown initial value** and check the suggested snapshot limit. Click **First scan**.
2. Change the value in the game. Choose **Changed**, **Unchanged**, **Increased** or **Decreased** and click **Next scan**. Use **Exact** or **Between** to narrow results by the current value. Comparisons use the last successful or restored scan.
3. Repeat to narrow the results. Click an address to copy it in hexadecimal. The value columns show snapshots. Addresses can change between runs.

### Intervals and alignment

For a score around 100, select **Between**, enter 95 as the minimum and 105 as the maximum, and click **First scan**. Both endpoints match. Use **Next scan** with a narrower range or switch to **Exact**. The bounds use the selected numeric type, including signed integers and fixed-point decimals. An invalid bound or reversed interval keeps the previous results. Floating-point NaN samples never match an interval.

By default, numbers start at addresses aligned to their storage width. If a number may be stored in a packed structure, tick **Unaligned** before **First scan**. This checks every byte, including overlapping values and values spanning consecutive reads within one mapping. It can take longer and produce many more results. To refine a scan, keep the same type and alignment. Text and single-byte values already use every byte.

### Scan history

- **Undo** restores the previous completed scan, even after starting over with **First scan**. **History** lists earlier scans for the selected process, newest first. Selecting a scan restores its results, type, input fields and alignment, then discards later steps. An unknown baseline opens with **Changed** ready for the next scan.
- Restoring a scan uses the recorded values in RAM. It does not read or change the game. **Next scan** compares the game with that snapshot. Checked rows are cleared whenever the results change.
- **Cancel** and failed scans leave history intact. **Clear history** keeps the displayed result. Switching processes or disconnecting clears all snapshots. No search history is written to disk.
- Cheat Star keeps up to 12 earlier scans. The most recent one is always available for undo. Older snapshots share an estimated 128 MiB budget. Shared pages count toward each snapshot's estimate, so large scans can shorten history.

### Value types

- Signed and unsigned 1, 2, 4 and 8 byte integers use decimal input. Float and Double use a decimal point. Numeric searches use little-endian values. Exact and change detection compare bytes, so rounded on-screen floats may differ from stored values. Increased and Decreased compare numeric values.
- UTF-8 and UTF-16LE searches match case-sensitive substrings, including spaces, at any byte offset. No terminator is required. Input length is 1–4096 encoded bytes. Text supports **Exact**, **Changed** and **Unchanged**. Exact refinements need the original encoded length. Use a new first scan for a different length.

### Memory and limits

The scanner runs on a worker thread and reads private, readable and writable non-executable mappings. It skips device paths under `/dev/`. Only processes owned by the current user are listed. Linux may deny a read even when the game is visible. Use only with games you are authorized to inspect. No process memory is modified.

The snapshot limit defaults to 512 MiB and can be set up to 4096 MiB. **Unknown initial value** counts all eligible mappings and suggests a size based on the current process. **Between** counts pages containing matches when building a page snapshot. A narrow interval can therefore work even in a game with large mappings. The limit covers candidate data per snapshot. The current search, history, overlapping bytes and bookkeeping require additional RAM. The scanner shares unchanged and zero-filled pages when possible. A running game can change its mappings or values during a scan.

Numeric searches with more than one million candidates keep a compact set of matching slots. Use further filters to see individual rows. Exact numeric searches support up to 4 GiB of pages containing matches. Text searches stop at one million matches, with a 64 MiB limit on text content per refinement. Failed scans keep the previous results. Unreadable bytes and unavailable candidates are reported separately.

### Fixed-point values

The scanner and **Add address** offer three signed fixed-point types. Enter the displayed decimal value using a dot. For example, to search for 12.345 with **Fixed 32 · x1000**, enter `12.345`. The scanner looks for the integer 12345. It rejects excess decimal places and out-of-range values. All conversions and comparisons use integer arithmetic, including at the limits of 64-bit precision.

| Scanner type | New CT entry type | Decimal places | Range |
| --- | --- | ---: | --- |
| Fixed 64 · x100000 | `Fixed point (x100000)` | 5 | −92233720368547.75808 to 92233720368547.75807 |
| Fixed 32 · x100000 | `Fixed point 32 (x100000)` | 5 | −21474.83648 to 21474.83647 |
| Fixed 32 · x1000 | `Fixed point 32 (x1000)` | 3 | −2147483.648 to 2147483.647 |

New records use the Linux port's type names. Existing entries keep their original type declarations until you convert them. For imported `Custom` entries, Cheat Star recognizes these specific names without running table scripts.

- `CK3 Decimal` and `CK3 Decimal (4 Bytes)` use x100000 with 64-bit and 32-bit storage respectively.
- `CK3 Whole Number`, `CK3 Whole Number (4 Bytes)` and `Stellaris Integer8 (x100000)` show the whole part, truncating toward zero. The underlying value can have a fraction. The first and last use 64 bits, the 4-byte variant uses 32.
- `CK3 Percent (4 Bytes)` uses x1000 with 32-bit storage.

For these fixed-point records, `ShowAsHex` displays the full raw bit pattern. Otherwise the values are signed even if `ShowAsSigned` is zero. Only the active type determines storage width. Saved Windows metadata in a Linux table is preserved. Symbols created by game-specific scripts may still need a session binding. Other custom types remain available for XML editing.

## Dominions 6 live monitor

Open **Dominions 6** on the toolbar, select a running Linux instance and click **Connect**. The panel updates gold, fire gems, air gems and blood slaves once a second. Choose a nation when multiple human players are present. Closing the panel or clicking **Disconnect** releases the read-only game handle.

No table is required. With a compatible table open, the same values appear beside direct 4-byte entries using `dp6_nation`, `dp6_nation+F04`, `dp6_nation+F08` and `dp6_nation+F24`. The inspector shows the resolved location of each supported resource. Live values are never written to the table.

This profile checks the native x86-64 ELF build ID and only reads the supported fields and controller flags from the selected game. Access is subject to Linux process permissions. Other builds are unsupported by this profile. The generic scanner works independently. When connected to the same game, the scanner labels matching resource addresses for the selected nation.

For a one-time check, supply the game PID and optionally four expected decimal values in the order shown above. The opt-in UI test requires a single running game with a human player and a compatible table.

```sh
cargo run --locked --example dom6 -- "$PID"
DOM6_TABLE=/path/to/table.ct cargo test --locked --bin cheat-star live_dominions_table -- --ignored
# Open read-only viewer pages around the four resource addresses and compare the bytes.
DOM6_PID="$PID" cargo test --locked --bin cheat-star live_memory_viewer -- --ignored --nocapture
# Compare module and table-symbol resolution with the four known resource fields.
DOM6_PID="$PID" cargo test --locked --lib verify_module_watches -- --ignored --nocapture
# Requires a single human nation with four nonzero resources.
DOM6_PID="$PID" cargo test --locked --lib verify_independent_numeric_scans -- --ignored --nocapture
# Search every byte for a narrow interval around gold and refine to its exact value.
DOM6_PID="$PID" cargo test --locked --lib verify_unaligned_gold_interval -- --ignored --nocapture
# Optional unknown baseline with a 3072 MiB data limit.
DOM6_PID="$PID" cargo test --locked --lib verify_unknown_gold -- --ignored --nocapture
```

## Compatibility

The editor keeps the source XML in memory. It escapes changes to field contents and reuses the original XML of each moved entry. Comments and extension nodes between entries keep their positions in the original container. New groups use the Cheat Engine `GroupHeader` format. The result is parsed again before writing. Unknown tags, hotkeys, embedded data and scripts outside the edited fields keep their original bytes. Fields containing nested markup or attributes are read-only.

Lua and Auto Assembler previews display up to 8 KiB. The desktop app never executes scripts. Only an explicit `--run-lua` command evaluates Lua. Encrypted and binary tables are outside the current scope. Input limits are 64 MiB, one million XML nodes and 128 nested entry levels. DTDs are disabled.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo run --locked --example check -- examples/tour.CT
```

Pass additional local table paths to `check` to test import, byte-identical unmodified export and an in-memory edit. It also adds a UTF-16 record in memory, reopens the XML and verifies the existing entries. It verifies the compatibility categories and symbol references, duplicates and reopens every subtree, edits the type and offsets of one eligible record per table, counts parsed address expressions and fixed-point records, checks a grouped export and verifies that undo restores the original bytes. This offline count does not establish that symbols exist in a running game. The command writes no tables. Keep third-party tables outside source control.

- `src/scan.rs` and `src/scanner.rs` implement value searches and their GUI.
- `src/scan/memory.rs` and `src/memory.rs` implement bounded reads and the hex viewer.
- `src/record.rs` and `src/watch.rs` handle direct addresses, XML additions and watch state.
- `src/scan/resolve/expression.rs` compiles address expressions and `src/scan/resolve.rs` samples resolved locations.
- `src/compat/lua.rs` recognizes literal Lua calls. `src/compat/graph.rs` connects these to the CT report, and `src/report/graph.rs` draws the interactive graph.
- `src/compat/assembler.rs` indexes literal Auto Assembler declarations. `src/compat/assembler/plan.rs` computes static data layouts and diagnostics.
- `src/compat.rs` builds the compatibility and symbol report displayed by `src/report.rs`.
- `src/edit.rs` and `src/value_editor.rs` handle duplication, value settings and the pointer editor.
- `src/tree.rs` and `src/organize.rs` handle hierarchy changes, multi-selection and table undo.
- `src/lib.rs` contains the XML model, search and file operations.
- `src/dom6.rs` and `src/live.rs` implement the read-only game profile and monitor.
- `src/compare.rs` matches saved entries and produces the comparison report. `src/settings/library/comparison.rs` displays it in the library.
- `src/settings.rs` handles local preferences and recent files. `src/settings/projects.rs` stores game projects and manages the project dialog. Its `home.rs` module provides the start screen. `src/settings/library.rs` handles imports and background analysis. `src/i18n.rs` provides Italian and English UI text.
- `src/main.rs` and `src/workspace.rs` contain the egui/eframe application, resizable panes and headless GUI tests.
- `tests/tables.rs` exercises the document model and save behavior.

## Release status

Cheat Star 0.1.38 is a development preview under the [MIT license](LICENSE). See [Linux releases](RELEASE.md) for the AppImage, desktop integration, offline table checks and build instructions. Dependencies, fonts and the AppImage runtime have their own licenses. The source archive includes a fictional demo table and synthetic test data. No permission to redistribute third-party tables is implied.
