# Cheat Star · Pianificazione fino alla 1.0

**Base di lavoro — 0.7.2, 24 dicembre 2026.** La [roadmap](ROADMAP.md#verifica-della-072) riporta i risultati. La parità operativa resta aperta per tutte le tappe dalla 0.2.x alla 0.7.x. Per ogni voce vanno distinti lettura XML, compilazione, preparazione ed esecuzione con effetto osservabile.

**Ultima prova bloccata.** `bash packaging/windows-check.sh wine32` e `bash packaging/windows-check.sh proton32` avviano il PE x86 in un processo distinto. Il sistema nega l’accesso alla memoria. Il controllo sulle intestazioni compilate è passato. Restano da verificare i cicli dal vivo in un ambiente autorizzato.

**Attività aperte.** Completare la separazione fra diagnostica del motore e traduzione, verificare gli input del compositor Wayland e le tabelle reali autorizzate, ampliare l’editing XML e il supporto ai formati, verificare gli offset delle catene e la risoluzione dei simboli ELF. Restano separati i controlli in un secondo ambiente Linux pulito.

## Perimetro della 1.0

Il traguardo proposto è una prima versione stabile MIT per Linux x86_64. Una persona deve poter aprire una tabella XML, capire quali voci funzionano nel contesto scelto, cercare un valore, seguirne i cambiamenti, salvare una copia e riaprirla senza perdere dati. Per le voci eseguibili deve poter verificare l’effetto dell’attivazione, disattivarle e ripartire da uno stato noto.

| Contesto | Risultato da dimostrare prima della 1.0 |
|---|---|
| Editor .CT | Conservazione dell’XML sconosciuto, modifiche mirate, gestione di ID duplicati, schede Lua e opzioni. Apertura senza esecuzione automatica. |
| Sessione Linux autorizzata | Ricerche, affinamenti, visualizzazione e monitoraggio in lettura. Diagnosi di valori indisponibili, uscita e cambio di sessione. |
| Immagine e processo cooperativo | Casi ripetibili con valori noti, catene dinamiche e verifica degli effetti. Il figlio cambia i propri campi tramite protocollo. |
| Lua 5.3 e Auto Assembler (AA) | Esecuzione esplicita sul sottoinsieme documentato, con dati e contesti dichiarati per ogni prova. Arresto comprensibile per le operazioni escluse. |
| Distribuzione | Sorgenti e AppImage verificabili, guide italiana e inglese, matrice di compatibilità, procedura per segnalare regressioni. |

**Decisione di prodotto confermata per il perimetro della 0.7.1.** La review indica come obiettivo più ampio la parità operativa con Cheat Engine. Questa pianificazione distingue la prima stabile da quell’obiettivo. Scrittura diretta su processi di gioco, freeze live, esecuzione AA nativa, iniezione di codice e debugger con breakpoint restano esigenze aperte. Le prove cooperative non ne dimostrano il funzionamento. Se una di queste capacità diventa indispensabile alla 1.0, aggiornare perimetro, rischi, stime e prove prima di fissare la beta. Lo stesso vale per le tabelle cifrate o binarie. Ogni capacità esclusa resta visibile nella matrice finale.

## Avanzamento

| Stato | Evidenza | Conseguenza per il lavoro |
|---|---|---|
| 0.1.41–0.1.44 completate | [Figlio e immagini](tests/linux_child.rs), [letture parziali](src/scan/source.rs) e [misure](ROADMAP.md#prestazioni-di-scansione). | I filtri nativi includono interi con segno e virgola fissa. Il percorso compatibile CE tratta gli interi senza segno. Per ±0 il confronto numerico coincide, il confronto dei byte distingue i segni. |
| 0.2.x | [Accesso](src/scan/access.rs), [catene](src/scan/chains.rs), [Windows](tests/windows_child.rs) e [CLI](tests/terminal.rs). | Un pacchetto Cargo, GUI facoltativa e profilo `dom6` escluso dalla build minima. Catene note e verifica esplicita di radici su due immagini. Nessuna ricerca generale degli offset. |
| 0.3.x | [Veto e cicli annidati](tests/lua_matrix.rs) e [copie su disco](examples/check.rs) per 17/17 tabelle. | Un veto ripristina le transizioni dei discendenti. Verificate le modifiche ricorsive su dati numerici privati. |
| 0.4.x | [Campo cooperativo](tests/fixtures/cooperative.rs) e [figlio](tests/linux_child.rs). Timer, callback, simboli, liste, letture, conversioni, hotkey, limiti e riavvio. | Il test invia il risultato della simulazione al figlio dopo la chiusura del ciclo. Nessun accesso di Lua ai processi. |
| 0.5.x | [Cicli di prova](tests/lua_matrix.rs) su dati locali e immagini, con e senza Lua. | Origini, etichette, pattern univoci e dati interi. Istruzioni native e AA generato restano esclusi. |
| 0.6.x | [Matrice](COMPATIBILITY.md), 1.754 voci, 755/755 blocchi compilati, 14/83 miste preparabili. | Linux, Wine e caricatore Proton verificati su programmi di prova. Partite reali non provate. |
| 0.7.x | [Recupero desktop](src/scanner/flow.rs) e [portale](packaging/portal-check.sh) in italiano e inglese. Sessioni CLI riconnettibili. | Prove automatizzate passate. Registrare separatamente il controllo manuale con tastiera fisica, focus e posizionamento dei dialoghi. |
| Prossima, 0.8.x | Il secondo ambiente Linux è da verificare. | Eseguire i controlli da una copia pulita, verificare aggiornamento, rimozione e ripristino. |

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
- Isolare i profili dei giochi, a partire da [Dominions](src/dom6.rs). Valutare la divisione Cargo in motore, adattatore Linux, CLI e GUI in passaggi indipendenti. Conservare la build senza dipendenze grafiche e i comandi documentati.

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

### 0.8.x · Preparazione del rilascio open source

- Automatizzare su Linux i controlli di [packaging/check.sh](packaging/check.sh) da una copia pulita. Distinguere ambienti che consentono le prove sul figlio e ambienti con restrizioni. Un test non eseguito non vale come superato.
- Ripetere i test dall’archivio estratto e verificare l’AppImage con un profilo temporaneo. Controllare versione, dipendenze, licenza MIT, attribuzioni, guide, checksum e assenza di dati privati.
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
