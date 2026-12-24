# Cheat Star 0.7.0 · Matrice di compatibilità

Linux x86_64, 24 dicembre 2026, motore `c2673fb`. Ogni riga riguarda solo il contesto indicato. **S** significa superato, **B** bloccato dal limite indicato, **N** non provato, **—** non applicabile. Una prova negativa passa quando il motore rifiuta l’operazione attesa. Il rifiuto resta un limite per chi usa la tabella.

## Casi riproducibili

| Caso e contesto | XML | Copia e riapertura | Risoluzione | Compilazione Lua | Avvio | Effetto | Arresto | Riavvio | Prova e limite |
|---|---|---|---|---|---|---|---|---|---|
| Gruppo 10, figli 11@1 e 11@2, offline | S | S | S | S | S | S | S | S | [Gruppo](tests/lua_matrix.rs) dopo la modifica del secondo figlio. Prima della modifica il veto annulla l’avvio e rilascia il primo figlio. |
| Dipendenze 41@0…2, orologio virtuale | S | — | S | S | S | S | S | S | [Lifecycle](tests/lua_matrix.rs) a 5 ms. Errori previsti a 4 e 6 ms. |
| Pool e Item, 41@0, memoria locale | S | — | S | S | S | S | S | S | [Dati locali](tests/lua_local_data.rs). Le etichette esportate danno accesso in lettura solo durante il ciclo autorizzato. |
| Bytes 41, AA e Lua, immagine | S | — | S | S | S | S | S | S | [XML](tests/fixtures/bytes.xml) e [immagine](tests/fixtures/bytes.json). Due cicli 40 → 42 → 40, verificati con libreria, CLI e AppImage. |
| Bytes 42, solo AA, immagine | S | — | S | — | S | S | S | S | Stesse prove con due `db`, due `assert` e zero blocchi Lua nella voce. |
| Bytes 41 senza permesso di simulazione | S | — | S | — | B | — | — | — | [Piani errati](tests/lua_matrix.rs). Rifiuto prima dell’inizializzatore, come per pattern assente o ambiguo, ciclo di alias e istruzioni native. |
| Punteggio e riserva, figlio Linux | S | S | S | — | — | S | — | — | [Scansione e monitoraggio](tests/linux_child.rs) e [terminale](tests/terminal.rs). Il processo resta in sola lettura. |
| Timer 8 e puntatore, figlio cooperativo | S | — | S | S | S | S | S | S | [Prova cooperativa](tests/linux_child.rs). Il test legge il risultato dalla copia e inoltra solo il valore del campo nominato al figlio. Due cicli per destinazione, con `REPOINT`. |
| Dominions 6 live, Linux nativo | N | N | N | N | N | N | N | N | I sette test opzionali richiedono un gioco aperto e dati di partita. |
| Giochi sotto Wine o Proton | N | N | N | N | N | N | N | N | Nessuna partita provata. Una voce “Proton” nel campione indica soltanto il nome della variante. |

Il runtime opera su XML in chiaro. Formati binari o cifrati, patch su processi, freeze live, debugger, iniezione, istruzioni native e assembler restituito da Lua sono esclusi. La ricerca di catene candidate resta sperimentale. La risoluzione di catene note è disponibile.

## Filtri e letture

Le colonne confrontano i filtri di `first` e `next` con `query` sulla stessa sequenza di byte, a parità di intervallo e allineamento. **E** indica semantica equivalente, **D** una differenza da considerare, **A** un tipo assente in `query`, **—** un filtro escluso per quel tipo. `Unknown` serve solo per iniziare. I quattro filtri relativi richiedono una base precedente. La [suite Linux](tests/linux_child.rs) usa il protocollo del figlio per controllare i campi noti e i valori attesi. La tabella descrive le regole, senza implicare una prova separata per ogni combinazione.

| Tipo nativo | Unknown | Exact | Between | Changed / Unchanged | Increased / Decreased |
|---|---|---|---|---|---|
| U8, U16, U32, U64 | E | E | E | E | E |
| I8, I16, I32, I64 | A | A | A | A | A |
| Fixed32x1000, Fixed32x100000, Fixed64x100000 | A | A | A | A | A |
| F32, F64 | E | D | D | D | E per valori finiti |
| Utf8, Utf16 | — | D | — | E | — |

- Gli interi con segno e le scale fisse richiedono il percorso nativo. Il percorso per intervallo usa interi senza segno. Non interpretare automaticamente uno come l’altro.
- Il percorso nativo confronta i valori numerici esatti e i limiti inclusivi nel tipo di origine. Il percorso per intervallo segue le [regole di arrotondamento](src/scan/offline/floating.rs). Da −0 a +0 i byte cambiano e il valore numerico rimane uguale. `Changed` rileva la differenza solo nel percorso nativo.
- La ricerca testuale nativa confronta i byte. Per confrontarla con `query` usare `case_sensitive` e la stessa codifica e lunghezza. Maschere AOB, campi di bit e filtri per variazione di una quantità specifica sono disponibili tramite `query`. Il [percorso nativo](src/scan/source.rs) separa le regioni adiacenti. La ricerca per intervallo sull’immagine può unire segmenti contigui compatibili. Nessun percorso riempie le lacune.
- Il figlio Linux fornisce mappe reali `rw-p` per la ricerca e una pagina `r--p` per la consultazione. Le [mappe simulate](src/scan/tests.rs) coprono anche le esclusioni `rw-s`, `rwxp` e `/dev/`. Una [ricerca per intervallo](src/scan/query.rs) sul processo richiede una sola mappatura ammessa e fino a 4 MiB.

## Campione storico di terzi

Il [rapporto statico](packaging/roadmap.py) verifica 17 tabelle. L’impronta è `62dda5e6091581f1fdbdcd4d74e478a3597dae1183897d5bf1a697488cbad98e`. Ogni famiglia ha superato la lettura XML e la compilazione dei blocchi indicati. Tutti gli effetti e i cicli sui giochi restano **N**. I dati dei singoli file rimangono in locale.

| Famiglia e varianti del campione | File | Blocchi compilati | Miste preparate / miste | Hotkey preparate / hotkey |
|---|---:|---:|---:|---:|
| BG3, inclusa Proton | 2 | 156 | 0 / 1 | 34 / 42 |
| CK3 1.20.1.1 e 1.20.1.2, due Linux | 3 | 286 | 13 / 36 | — |
| Dawn of War IV, inclusa Proton | 2 | 73 | 0 / 15 | — |
| Dominions 6.37 Linux | 1 | 43 | 0 / 5 | — |
| Mortal Shell II, inclusa Proton | 2 | 86 | — | 4 / 5 |
| Prototype, inclusa Proton | 2 | 14 | — | — |
| RDR2, Lua e Proton | 3 | 19 | — | 6 / 6 |
| Stellaris 4.5.2, Linux e Steam | 2 | 78 | 1 / 26 | — |
| **Totale** | **17** | **755 / 755** | **14 / 83** | **44 / 53** |

La preparazione standard avviene senza immagine, con un secondo tentativo per i dati locali. Le 69 miste rimanenti richiedono altre operazioni, tra cui istruzioni native, origini o simboli non risolti. Otto hotkey incontrano prima `aobscanmodule` e una `alloc`. Il percorso con immagine richiede una verifica per ciascuna voce. Nessuno script di terzi è stato eseguito. Per distinguere l’ostacolo iniziale dalla compilazione usare `--capabilities`, `--check-mixed --local-data` e `--check-hotkeys` come illustrato nella [guida](GUIDA.md).

## Desktop

La [prova da tastiera](src/scanner/flow.rs) usa il vero ciclo grafico di eframe. Il test immette gli eventi in egui e fornisce i percorsi temporanei scelti per apertura e salvataggio. Il figlio è reale. Ripetere con `bash packaging/desktop-check.sh` da una sessione che offra entrambi i backend. La verifica finale è stata eseguita con KWin virtuale, Wayland e XWayland.

| Flusso | Wayland IT | Wayland EN | X11 via XWayland IT | X11 via XWayland EN |
|---|---|---|---|---|
| Apertura, scelta PID, prima ricerca, annullamento, affinamento, aggiunta, lettura, modifiche non salvate, disconnessione, salvataggio, riapertura e uscita del figlio | S | S | S | S |
| Tastiera fisica, selettore del desktop e controllo visivo manuale | N | N | N | N |

Per la prova manuale seguire la [sequenza di tasti](GUIDA.md#scorciatoie-e-sessioni). Controllare anche ridimensionamento, testo troncato, ritorno del focus e annullamento nel selettore. Un server Xorg autonomo resta da provare.
