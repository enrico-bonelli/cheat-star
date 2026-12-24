# Cheat Star · Roadmap

**Versione di riferimento — 0.1.40, 24 dicembre 2026.** Cheat Star è una preview MIT per Linux x86_64. Questa pagina riassume il percorso verso la 1.0 e conserva le misure di ogni versione. La [pianificazione operativa](pianificazione.md) contiene le attività, le dipendenze, le prove di accettazione e le decisioni aperte.

**Prossimo traguardo — [0.1.41](pianificazione.md#prima-iterazione).** Applicare gli stessi filtri numerici a valori noti nell’immagine e nel figlio di prova. Confrontare indirizzi, valori precedenti e correnti con risultati attesi indipendenti. Misurare il costo della scansione separatamente dall’avvio del processo.

**Ordine delle priorità.** Prima rendere affidabili letture e ricerche. Poi completare il ciclo delle voci .CT, Lua e la parte supportata di Auto Assembler. Usare questi risultati per definire la compatibilità dichiarata, rifinire l’interfaccia e preparare la distribuzione. L’analisi statica resta un controllo di regressione. La classificazione degli argomenti Lua riprenderà solo se servirà a risolvere un caso di esecuzione concreto.

## Stato del progetto

- **Disponibile** — editor XML, organizzazione delle tabelle, scanner, visualizzatore di memoria, monitoraggio in lettura di indirizzi e puntatori, distribuzione locale AppImage e sorgenti.
- **Disponibile offline** — esecuzione esplicita di Lua da riga di comando, immagini di memoria, scritture simulate, timer, eventi, dipendenze e hotkey virtuali. Con `--local-data` Lua può leggere i dati locali delle voci selezionate. Per le voci miste il runtime predefinito accetta `define` e, con un’immagine, `assert`.
- **Limiti attuali** — l’editor non esegue script. Il runtime Lua non si collega ai processi. Restano fuori dalla compatibilità dichiarata le tabelle binarie o cifrate, l’esecuzione di assembler nativo e il congelamento dei valori nel gioco.

## Tappe e criteri di verifica

La 1.0 punta a un flusso completo sulle tabelle dichiarate compatibili. Il [perimetro della 1.0](pianificazione.md#perimetro-della-10) distingue i requisiti dalle richieste ancora da valutare. Le versioni future indicano l’ordine proposto. Ogni fase si chiude con prove ripetibili.

| Versione | Obiettivo | Quando considerarlo completato |
|---|---|---|
| 0.1.28–0.1.32 · completata | Identità delle voci, eventi e dipendenze Lua | ID duplicati selezionabili senza ambiguità. Test ripetibili per chiamate annidate, veto, errore, disattivazione e riattivazione, senza callback residue. |
| 0.1.33–0.1.38 · conclusa | Diagnostica degli script misti | Esiti separati per analisi, compilazione e disponibilità delle funzioni. |
| 0.1.39 · completata | Correttezza dello scanner, XML e build CLI | Regressioni numeriche coperte, schede Lua indipendenti e test superati anche senza GUI. |
| 0.1.40 · completata | Letture ripetibili senza gioco | Anteprime numeriche e catena di puntatori confrontate tra immagine e figlio. Test di annullamento, intervalli mancanti e uscita. |
| 0.1.41 · prossima | Parità dei filtri numerici | Stessi indirizzi e valori attesi sui dati comuni. Differenze di tipo esplicite e prime misure del costo per scansione. |
| 0.1.42–0.1.44 | Lettura condivisa, ricerche e prestazioni | Un contratto per immagini e sessioni. AOB, testo, intervalli e arrotondamenti verificati sul figlio. Costi e annullamento misurati. |
| 0.2.x | Linux e separazione del motore | Politiche di lettura distinte, moduli e puntatori verificabili, errori comprensibili. Motore testabile senza GUI né profili di gioco. |
| 0.3.x | Ciclo delle voci .CT | Modifica, salvataggio, riapertura, attivazione e disattivazione su tabelle di prova, con gestione degli errori. |
| 0.4.x | Lua 5.3 e dati di sessione | Le funzioni dichiarate passano prove di esecuzione, limiti e rilascio delle risorse. Effetti verificati con un bersaglio cooperativo. |
| 0.5.x | Auto Assembler e voci miste | Sottoinsieme dichiarato verificato da attivazione a disattivazione su immagini. Rifiuto preventivo delle operazioni non supportate. |
| 0.6.x | Compatibilità sul campo | Matrice per famiglia di tabelle, piattaforma e capacità. Ogni esito rimanda a una prova o a un limite documentato. |
| 0.7.x | Flussi desktop e CLI | Percorsi del motore utilizzabili da interfaccia e terminale, con recupero dagli errori e prove Wayland e X11. |
| 0.8.x | Preparazione della distribuzione | Build pulita, prove automatiche senza gioco, prestazioni confrontabili, pacchetti e documentazione verificati. |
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
- **Build.** Il comando `bash packaging/check.sh` verifica entrambe le configurazioni. La suite completa supera 414 test e ne esclude 7 legati a Dominions. Il sottoinsieme senza GUI supera 362 test e ne esclude 5. I totali non vanno sommati. Il test automatico `scan_child_game` usa già un processo figlio controllato e verifica anche la scadenza del monitor.
- **Limiti.** Il motore offline e la lettura Linux hanno ancora percorsi distinti. La configurazione predefinita dello scanner rimane `rw-p`. Scrittura su processi, freeze, debugger e assembler nativo restano fuori dalle capacità dichiarate. Il nuovo confine di build consente di provare il motore senza dipendenze grafiche. La suddivisione in crate separati verrà valutata dopo le prove di parità.

### Processo di prova nella 0.1.40

- Il [binario di prova](tests/fixtures/scan_target.rs) sostituisce il precedente test con figlio incorporato. La [suite Linux](tests/linux_child.rs) comprende sette test con figlio e uno su un’immagine sparsa. I test specifici per Dominions rimangono separati. La suite completa supera 421 test e ne esclude 7, quella senza GUI ne supera 369 e ne esclude 5.
- `MemoryImage` e la sessione Linux condividono la logica di lettura delle pagine e di risoluzione delle voci monitorate. I confronti coprono tipi numerici, zeri con segno e cambio del puntatore intermedio. I test Linux verificano anche le ricerche testuali, l’allineamento, le variazioni di valore e la riapertura di una voce XML.
- La pagina reale `r--p` resta esclusa dal visualizzatore Linux. Le mappe `rw-s` e `rwxp` sono simulate nei test unitari. Il pattern di byte viene controllato nel visualizzatore. La ricerca AOB live resta fuori da questa versione.
- Dieci esecuzioni locali dei soli otto test in modalità release senza GUI, con un thread di test e compilazione esclusa, hanno richiesto una mediana di 51,3 ms. Il picco RSS rilevato con `RUSAGE_CHILDREN` è stato di 15.216 KiB. La misura include l’avvio dei processi e non stima il costo di una scansione su un gioco.
- I rapporti sulle 17 tabelle sono invariati rispetto alla 0.1.39, salvo la versione.

## Aggiornamento a ogni versione

1. Eseguire i comandi seguenti dalla radice dei sorgenti. Usare lo stesso insieme di file per il confronto e tenere i rapporti locali in `target/`.
2. Confrontare `corpus_sha256` tra i rapporti. Se cambia, misurare separatamente il nuovo campione. Per la 0.1.40 l’impronta è `62dda5e6091581f1fdbdcd4d74e478a3597dae1183897d5bf1a697488cbad98e`.
3. Aggiornare le misure e indicare i test esclusi. Spiegare le regressioni e aggiungere un esempio sintetico per ogni correzione significativa.
4. Aggiornare il prossimo traguardo e lo [stato delle attività](pianificazione.md#avanzamento). Seguire la [verifica dei pacchetti](RELEASE.md). Controllare il rapporto anche con il binario distribuito.

```bash
bash packaging/check.sh
cargo build --locked
cargo run --locked --offline -- --check-mixed tests/fixtures/local-data.xml --local-data
python3 packaging/roadmap.py examples/tour.CT
# Per il campione locale impostare CT_DIR sulla directory delle tabelle.
cargo run --locked --offline --example local_memory -- "$CT_DIR"/*.ct
python3 packaging/roadmap.py "$CT_DIR"/*.ct > target/roadmap-0.1.40.json
python3 packaging/roadmap.py --binary dist/Cheat_Star-0.1.40-x86_64.AppImage \
  --appimage "$CT_DIR"/*.ct > target/roadmap-appimage-0.1.40.json
cmp target/roadmap-0.1.40.json target/roadmap-appimage-0.1.40.json
```

Il rapporto usa solo `--audit-lua`, `--check-aa`, `--check-mixed` e `--check-hotkeys`. Contiene nomi di file e diagnostica. Prima di condividerlo controllare che questi dati siano pubblicabili. Per una guida alle prove offline consultare la [guida italiana](GUIDA.md#motore-lua-53-offline).
