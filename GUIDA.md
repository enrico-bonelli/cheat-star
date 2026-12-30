# Cheat Star · Guida italiana

[README](README.md) · [English guide](GUIDE.md)

## AppImage per Linux x86_64

Per avviare la versione portatile, apri un terminale nella cartella del pacchetto. Se hai scaricato entrambi gli archivi e `SHA256SUMS`, verifica i file con `sha256sum -c SHA256SUMS`.

```sh
chmod +x Cheat_Star-0.9.4-x86_64.AppImage
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run
```

Con FUSE puoi anche eseguire il file direttamente. Per aggiungere **Cheat Star** al menu delle applicazioni usa il comando seguente. Installa una copia locale che funziona anche se sposti l’AppImage.

```sh
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --install-desktop
```

Ripeti il comando per aggiornare la copia. Per rimuoverla sostituisci `--install-desktop` con `--uninstall-desktop`. Le preferenze e le tabelle restano sul disco.

## Primo avvio

La schermata iniziale si apre in italiano se è la lingua del sistema, altrimenti in inglese. In **Preferenze** puoi scegliere **Automatica**, **English** o **Italiano**. Puoi aprire o creare una tabella, avviare lo scanner o esplorare l’esempio. Con **Area di lavoro** o **Esc** passi all’editor vuoto. Per saltare questa schermata agli avvii successivi, togli la spunta a **Mostra la schermata iniziale all’avvio**. Puoi riattivarla in **Preferenze**.

Usa **⚙** o **Ctrl+,** per aprire **Preferenze** e cambiare lingua, regolare il limite delle istantanee o ripristinare la disposizione dei pannelli. Dal menu **Recenti** puoi riaprire una tabella, rimuoverla dall’elenco con **×** o svuotare la lista. Disattivando **Ricorda le tabelle recenti** si cancellano anche i percorsi già memorizzati. I file restano sul disco.

### Un progetto per ogni gioco

Premi **Ctrl+P**, scrivi il nome del gioco e scegli **Crea progetto**. Se parti senza un progetto attivo, la tabella e la scansione rimangono aperte. Usa **Collega tabella aperta** oppure **Sfoglia…** per aggiungere un collegamento. In **Filtro processo** puoi inserire un nome da cercare. La scelta del processo resta manuale.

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

Il confronto legge i due file salvati e lascia intatte le modifiche aperte nell’editor. Per confrontare una modifica in corso, salvala prima come copia. Non vengono eseguiti script. I valori lunghi mostrano un estratto attorno alla prima differenza. Da terminale `cheat-star --compare-tables prima.CT dopo.CT` produce lo stesso confronto in JSON e `cheat-star --check-table tabella.CT` controlla una tabella senza aprire l’interfaccia.

### Dalla scansione alla tabella

1. Apri **Processo** nella barra in alto e cerca il gioco per nome o PID. Se resta un solo processo, **Invio** lo seleziona, si collega subito in sola lettura e porta il cursore nel campo del valore (senza avviare la scansione). Se l’accesso fallisce, usa **Riconnetti**. La barra di sessione in alto resta visibile anche nascondendo lo scanner con accesso rapido a **Browser memoria** (**Ctrl+M**), **Abilita scritture** e **Consenti script**.
2. Inserisci il valore e premi **Invio**. Quando cambia nel gioco, usa **Ctrl+L**, digita il nuovo valore e premi **Invio** per restringere i risultati. Il pulsante evidenziato indica la scansione proposta.
3. Spunta una casella e usa **Maiusc+clic** su un’altra per selezionare un intervallo. Con **Tutti** selezioni fino a 256 risultati se l’intero elenco rientra nel limite. Scegli **Aggiungi selezione** e poi **Ctrl+G** per raggruppare le nuove voci.
4. Nella tabella usa **Ctrl+F**, poi **Invio** o **Maiusc+Invio** per scorrere i risultati. Con **Esc** nel campo di ricerca torni alla tabella completa mantenendo visibile la voce selezionata.

### Esplora memoria e modifica i valori

Dopo una scansione, la colonna **Attuale** rilegge una volta al secondo le righe visibili. Il colore ambra indica una differenza rispetto a **Alla scansione**. Quando c’è spazio, **Prima** mostra il valore della scansione precedente. La nuova lettura lascia invariata la base che verrà usata da **Successiva**.

1. Fai doppio clic sul valore nella colonna **Attuale** (oppure scegli **Modifica valore** nella barra dei risultati o nel menu contestuale) per modificarlo subito: in sola lettura una conferma rapida ti consente di abilitare le scritture e aprire l’editor in un solo passaggio. Premi **Browser memoria** nella barra di sessione, **Memoria** o **Ctrl+M** per aprire il visualizzatore (senza indirizzo selezionato si posiziona automaticamente su un indirizzo leggibile/eseguibile del processo). Su una voce della tabella, fai clic destro e scegli **Esplora memoria**; per puntatori e simboli avvia il monitoraggio e attendi la risoluzione dell’indirizzo.
2. Inserisci un indirizzo esadecimale e premi **Vai**. La pagina iniziale è di 4 KiB. Puoi scegliere da 1 a 64 KiB, scorrere le righe o cambiare pagina. **Offset** indica la distanza esadecimale con segno dall’indirizzo di partenza. I byte illeggibili appaiono come `??`.
3. Scegli un byte nella griglia esadecimale o ASCII. Un clic nella colonna dell’indirizzo seleziona il primo byte della riga. Cambia tipo per vedere l’anteprima. Usa **Copia indirizzo** oppure **Ctrl+C** con la griglia attiva.
4. **Aggiungi alla tabella** salva l’indirizzo assoluto, il tipo e la lunghezza dell’anteprima. Con **Aggiungi come…** o un doppio clic sul byte puoi indicare descrizione, tipo e lunghezza del testo. Il browser resta aperto per altre aggiunte. Per conservare una catena di puntatori usa invece lo scanner puntatori.
5. Le scritture richiedono **Abilita scritture** sul processo collegato. Con **F2** modifichi un byte esadecimale. Per un numero o una stringa usa il campo **Valore**. Conferma con **Invio** o con il pulsante di scrittura corrispondente. **Esc** ripristina il campo in modifica. Il testo è limitato alla lunghezza dell’anteprima, al massimo 16 byte. Per un campo più lungo imposta la dimensione in tabella.
6. Nella barra superiore passa tra **Esadecimale** e **Disassemblaggio** per decodificare istruzioni x86/x86-64 in modo asincrono dall’indirizzo corrente (`Indirizzo`, `Byte`, `Istruzione`, `Destinazione / Simbolo`). Seleziona una riga per usare **Copia istruzione**, **Copia byte**, **Segui destinazione** (con cronologia **Indietro**), **Sostituisci con NOP** o **Assembla** quando le scritture sono abilitate (le patch sul disassemblatore usano `WritePolicy::CodePatch` con controllo RIP per modificare in sicurezza anche pagine codice `r-xp`).
   - Passa il puntatore sulla riga per leggere l’istruzione completa. Il disassemblatore attraversa le regioni leggibili contigue e si ferma al primo intervallo inaccessibile. Una riga `db` rossa indica un byte non valido (`valid: false` in JSONL). Non puoi sostituirlo con NOP. Le istruzioni incomplete alla fine della lettura vengono omesse.
   - **Pagina prima** torna all’inizio di una pagina già decodificata. **Indietro** resta disponibile anche se la lettura fallisce. **Modifica valore** nello scanner apre il campo del valore in modalità **Esadecimale**.
   - Prima della scrittura, il visualizzatore ricontrolla i byte selezionati. Se sono cambiati, aggiorna la vista e chiede di selezionare di nuovo l’istruzione. Il controllo non è atomico. La pausa sospende solo il campionamento e il processo può ancora modificare la memoria.
7. Spunta la casella di una riga per attivare uno script o bloccare un valore. Per agire su più righe selezionale con **Ctrl+clic**, **Maiusc+clic** o **Ctrl+A** e usa la barra sotto l’elenco: **Attiva**, **Disattiva**, **Modifica valori…**, **Gruppo**, **Duplica**, **Elimina**. Un clic sulla casella di una riga selezionata vale per tutte. Dalla tastiera scorri con le frecce, estendi con **Maiusc+frecce** e attiva o disattiva con **Spazio**. Gli script partono uno alla volta dall’alto e si fermano in ordine inverso. Se uno non riesce, gli altri proseguono e un messaggio lo indica. Disattiva gli script prima di eliminarli. Anche **Ctrl+Z** non annulla le modifiche a uno script finché è attivo.

   I valori delle righe visibili compaiono da soli appena colleghi il gioco. Se leggi **Non disponibile**, passa il puntatore sulla riga per vederne il motivo. Fai doppio clic nella colonna **Valore** della tabella o scegli **Modifica valore** dal menu contestuale per aprire la finestra del nuovo valore, con l’opzione **Blocca valore** (confermando le scritture nella finestra rapida se la sessione è in sola lettura). Puoi modificare e bloccare anche voci basate su simboli registrati dagli script (incluse le cave allocate da `alloc`/`globalalloc`), righe **Array di byte**, **Binario** e **Puntatore**, nonché valori da **menu a tendina** (`DropDownList` / `DropDownListLink`). Selezionando più righe (`Ctrl+clic`, `Maiusc+clic`, `Ctrl+A`) puoi modificare, bloccare, sbloccare, monitorare o eliminare tutte le voci selezionate insieme (con annullamento `Ctrl+Z` anche per le voci già salvate).
8. **Editor script, Dissezione strutture e Scorciatoie globali:**
   - Scegli **Modifica script** (`Ctrl+E` su uno script), **Organizza → Nuovo script** oppure **Modifica Table Lua** per aprire l’editor ridimensionabile con validazione sintattica e salvataggio XML senza perdita.
   - Dal menu contestuale di una riga risolta o dal Browser memoria, scegli **Disseziona struttura** per ispezionare strutture live (riconoscimento automatico tipi, espansione puntatori fino a 4 livelli, confronto fino a 4 indirizzi affiancati, modifica inline e aggiunta diretta di campi o catene di puntatori alla tabella).
   - Fai clic destro su una voce o premi **Scorciatoie** nei Dettagli per registrare e modificare `<Hotkeys>`. Le scorciatoie restano inattive finché non abiliti **Scorciatoie** nella barra di sessione su un processo scrivibile; una volta attive, girano autonomamente su un thread dedicato (`/dev/input/event*` su Wayland/X11 se l’utente è nel gruppo `input`, oppure `x11rb` su X11/XWayland, con fallback sulla finestra attiva) anche a finestra minimizzata o coperta dal gioco, e vengono soppresse automaticamente mentre digiti nei campi di Cheat Star. Attivano anche gli script Lua e i gruppi con i loro figli. Uno script che chiede un dato attende che tu riapra la finestra.
   - Lo scanner numerico esegue le prime scansioni ≥ 8 MiB in parallelo fino a 8 thread; le ricerche `Float`/`Double` usano per default il confronto **Arrotondato** in stile Cheat Engine (disattivabile con la relativa casella) e rispettano il limite di memoria configurato in modo condiviso tra tutti i thread.
9. Su qualsiasi sessione Linux live, fai clic destro su un risultato dello scanner, oppure su una voce risolta della tabella e poi su **Memoria**, e scegli **Trova cosa scrive a questo indirizzo** oppure **Trova cosa accede a questo indirizzo** per aprire la finestra non bloccante **Watchpoint hardware**. Basato sui registri di debug multi-slot `DR0–DR3` in `cheat-star-ptrace` (fino a 4 watchpoint simultanei tramite `Session::watch_access_multi` e Lua `debug_setBreakpoint`), raccoglie gli eventi su tutti i thread correnti e futuri, risolve istruzione e offset del modulo, mostra i **Registri** della riga selezionata e offre **Apri nel disassemblatore**, **Copia** e **Ferma**. Chiudere la finestra, disconnettersi o cambiare processo azzera automaticamente i registri di debug e si scollega in modo pulito.
   - **Trova a quali indirizzi accede questa istruzione** è nel menu contestuale di un evento del watchpoint o di una riga del disassemblatore. Ogni indirizzo usato dall’istruzione diventa una riga con conteggio, valore del registro base e valore attuale. È attiva una sola finestra di watchpoint alla volta: avviarne una ferma l’altra. `lea` e `nop` non accedono alla memoria e le istruzioni gather o scatter usano più indirizzi insieme, quindi vengono rifiutate.
   - Seleziona fino a quattro righe e scegli **Disseziona struttura** per confrontarle affiancate. **Usa base** parte dal registro base invece che dal campo.
   - Per distinguere il giocatore dai nemici, segna le righe come **Gruppo 1** e **Gruppo 2** e scegli **Cerca differenze**. Se segni un solo gruppo, le altre righe formano l’altro. La finestra elenca registri e campi che separano i gruppi e propone un `cmp` da incollare in uno script. Segna almeno due righe per gruppo: con una sola quasi ogni differenza sembra costante. Un avviso segnala le strutture illeggibili o più corte della dimensione scelta.
   - **Template iniezione AOB** e **Template iniezione codice**, negli stessi menu, aprono nell’editor uno script già pronto. Il tuo codice va sotto `newmem:`. Ogni template registra un nome proprio, ad esempio `INJECT_game_1A2B`, quindi più template possono essere attivi insieme. Se non esiste una firma univoca, lo script usa l’indirizzo fisso con un `assert` e lo indica in un commento. Un’istruzione a meno di cinque byte dalla fine della funzione viene rifiutata, perché il salto sovrascriverebbe la funzione successiva.
10. **Esecuzione opt-in degli script `.CT` e VM Lua live persistente nella GUI:** aprire una tabella non avvia mai gli script automaticamente e il collegamento parte sempre in sola lettura con gli script disattivati. Fai clic sulla casella della riga, fai clic destro e scegli **Attiva script**, oppure attiva **Consenti script** nella barra di sessione o nei Dettagli: se la sessione è in sola lettura o gli script non sono ancora consentiti, una conferma rapida ti permette di abilitare le scritture e attivare lo script in un solo passaggio (senza mai eseguire nulla prima della conferma). Le voci script (`[ENABLE]`/`[DISABLE]`) e le opzioni di gruppo (`moActivateChildrenAsWell`, `moDeactivateChildrenAsWell`, `moHideChildren`, `moAlwaysHideChildren`) girano in modo asincrono con rollback automatico in ordine inverso su errore. Gli script Lua e misti condividono una sola VM Lua 5.3 live persistente (`PersistentLiveLua`) per `(sessione, tabella)`, conservando gli inizializzatori `<LuaScript>`, le variabili globali, le funzioni di supporto, lo stato `AddressList`, `disableInfo` e i timer `createTimer` in tempo reale (che continuano a funzionare sul thread worker anche con la finestra minimizzata o coperta dal gioco), con finestre interattive per `inputQuery`, `messageDialog` e `showSelectionList` (sospendendo il timeout cooperativo durante l’attesa dell’utente), ponte clipboard e log **Output Lua** nei Dettagli. Disconnessione, cambio processo, ritorno a sola lettura, disattivazione di **Consenti script** o ricaricamento della tabella chiudono subito eventuali finestre aperte e arrestano in modo pulito la VM (ripristinando eventuali processi in pausa e scollegando i watchpoint hardware).
11. **Tabelle per un’altra versione del gioco:** prima di attivare uno script con indirizzi fissi, Cheat Star confronta il codice del gioco con le istruzioni originali indicate dallo script (`[DISABLE]` e `assert`). Se non coincidono non scrive nulla e mostra le differenze. **Cerca i nuovi indirizzi**, oppure **Organizza → Ripara per questa versione del gioco…**, ritrova il codice spostato e propone le correzioni: quelle certe sono già selezionate, quelle probabili le scegli tu. Il file cambia solo quando salvi una copia. Cerca anche i puntatori (per esempio Salute): carica prima una partita, perché nel menu iniziale di solito non portano a nulla, e confronta il valore mostrato con quello del gioco. I modelli `aobscan` non si riparano. Da terminale: `cheat-star --repair-table tabella.CT --pid PID` oppure `--exe GIOCO.exe`, con `--output NUOVA.CT` per salvare. Chiudere la finestra interrompe la ricerca.
12. **`luacall(comando)`** in uno script Auto Assembler esegue una riga del Lua della tabella. Parte per ultima, quando gli `assert` sono riusciti e patch, cave, thread e simboli sono già al loro posto, ovunque si trovi la riga. Se il comando fallisce durante l’attivazione, lo script viene annullato: tornano i byte e i simboli originali e le sue cave vengono liberate. Le cave restano se lo script ha avviato un thread o se un comando aveva già modificato il gioco, perché potrebbero essere ancora in uso. Non si annulla ciò che hanno fatto i comandi stessi, né uno script che ha anche liberato memoria con `dealloc`. In `[DISABLE]` il codice originale resta ripristinato.

   Quando uno script autorizzato registra un simbolo, la GUI monitora in sola lettura le righe che lo usano, fino al limite complessivo di 256 voci. Tipo e offset provengono dalla tabella. Le associazioni manuali hanno la precedenza. Se cambia l’indirizzo, la GUI aggiorna i valori senza riavviare il monitoraggio interrotto dall’utente. Quando il simbolo viene rimosso o la sessione termina, le relative voci automatiche smettono di essere monitorate.

   In **Dettagli**, **Copia errore** copia il messaggio completo. Se la VM interrompe un comando, il messaggio distingue tempo scaduto, limite di istruzioni e annullamento. Indica la fase (inizializzazione, `[ENABLE]`, `[DISABLE]` o timer) e, per le voci, `#ID@indice` con indice a partire da zero. Il limite predefinito è di 5 secondi per comando. Il tempo trascorso include le attese nei dialoghi. Il tempo conteggiato le esclude e include `sleep`. Nella finestra esclude anche fino a 60 secondi di ricerche in memoria come `AOBScan`, che in un gioco grande sono lente.

   In **Preferenze → Tempo limite Lua** puoi scegliere da 1 a 60 secondi. **Predefinito** ripristina i 5 secondi. La preferenza è globale e viene salvata. Vale per l’inizializzazione della VM, i comandi e i cicli dei timer. La modifica si applica ai comandi successivi senza riavviare la VM. I comandi in corso o già in coda conservano il limite precedente. Il limite di istruzioni rimane invariato: 100 milioni per comando.

   Il riepilogo divide il tempo conteggiato tra preparazione ed esecuzione. Il tempo passato in `sleep` è già incluso nell’esecuzione. La VM misura la durata effettiva anche se interrompe l’attesa e conta le chiamate per distinguere una pausa lunga da più pause brevi. Il numero di istruzioni è una stima a intervalli di 1.000 e include il codice Lua interno. I contatori ripartono da zero a ogni comando e a ogni ciclo di elaborazione dei timer.

   Quando è disponibile, espandi **Traccia delle chiamate Lua** per vedere la riga dello script e le funzioni chiamate. **Copia errore** include la traccia anche se è chiusa.

   Se scade il tempo, si raggiunge il limite di istruzioni o si annulla il comando, espandi **Tempi API native**. Per ogni funzione Rust della tabella interna `host` invocata durante il comando o il ciclo dei timer, trovi il numero di chiamate, il tempo totale e la durata massima in millisecondi. Le righe sono ordinate per tempo totale decrescente. **Copia errore** include il rapporto anche quando la sezione è chiusa.

   Il nome della funzione interna può differire da quello usato nello script. Per esempio, `sleep` richiama `liveSleep`. La misura include le chiamate interrotte, le eventuali chiamate annidate e, per `uiPrompt`, il tempo di attesa della risposta. I tempi possono quindi sovrapporsi. Il profilo raccoglie solo nomi e statistiche, senza salvare argomenti o risultati.

   In **Dettagli → Profiler Lua** puoi consultare anche le esecuzioni riuscite. La cronologia conserva gli ultimi 20 comandi della sessione, inclusa l’inizializzazione, e separatamente l’ultimo ciclo di timer riuscito e l’ultimo fallito. I cicli vuoti vengono ignorati. Scegli un profilo per tenerlo in vista, oppure **Ultimo comando** per seguire le nuove esecuzioni. **Copia JSON** ed **Esporta JSON** usano il profilo selezionato. La cronologia si azzera alla chiusura della VM.

   Per ogni API, μ indica la durata media. P50, P95 e P99 sono le durate entro cui terminano rispettivamente il 50%, il 95% e il 99% delle chiamate. Il calcolo usa il rango arrotondato per eccesso. Oltre 16.384 chiamate alla stessa API, le durate vengono raggruppate e i percentili sono contrassegnati con `~` (`approximate_percentiles` nel JSON), con errore di raggruppamento inferiore allo 0,8%. La percentuale usa il tempo reale di esecuzione, dialoghi inclusi e preparazione esclusa. Le chiamate annidate possono far superare il 100% complessivo.

   Su Linux il profiler misura la CPU del solo thread Lua per l’intera esecuzione e per ciascuna API. **CPU utente** indica il tempo trascorso in spazio utente, compresi l’interprete e il codice Rust. **CPU kernel** indica il tempo trascorso nel kernel per conto del thread. Le attese in cui il thread è sospeso rientrano nel tempo reale.

   Il totale CPU usa l’orologio ad alta risoluzione del thread. Le due componenti provengono da una lettura separata di `getrusage(RUSAGE_THREAD)` in microsecondi. La somma può differire leggermente dal totale. Su chiamate molto brevi una componente può risultare zero e il costo delle misurazioni può incidere sui tempi. Un dato non disponibile compare come `—` nel profiler e `null` nel JSON. Nel JSON i campi sono `execution_cpu_user_ms` e `execution_cpu_kernel_ms` per l’esecuzione, `cpu_user_ms` e `cpu_kernel_ms` per ciascuna API.

   Nella GUI, `writeToClipboard` copia testo negli appunti di sistema. A ogni chiamata di `readFromClipboard` si apre un campo vuoto. Usa **Incolla** o **Ctrl+V**, controlla il testo e premi **Condividi**. **Annulla** restituisce una stringa vuota.

   Le spunte seguono anche le modifiche avviate da Lua e dai timer. Se un’attivazione fallisce, la VM esegue `[DISABLE]` per ogni altra voce appena attivata, dalla più recente, poi ne chiude i timer. Se il `[DISABLE]` di una voce fallisce, la sua spunta resta. Le modifiche della voce fallita possono persistere. Prima di aprire un’altra tabella, cambiare progetto o processo, disconnetterti, passare alla sola lettura o chiudere la finestra, Cheat Star propone di disattivare le voci ancora attive. Se vuoi eseguire i blocchi `[DISABLE]`, disattiva le voci prima di revocare **Consenti script**. La revoca chiude la VM senza eseguire altro codice della tabella e segnala le voci rimaste attive.

### Scorciatoie e sessioni

1. Apri una tabella con **Ctrl+O**. Con **Ctrl+K** apri la scelta del processo, digita il PID e premi **Invio** quando resta un solo risultato.
2. **Ctrl+L** seleziona il valore. **F5** avvia una ricerca e **F6** affina l’ultima base valida. **Esc** annulla il lavoro in corso. Ripeti dopo un cambio di valore.
3. **Ctrl+Invio** aggiunge alla tabella le righe spuntate o l’unica corrispondenza. Il valore alla scansione resta una fotografia. Il monitoraggio aggiorna il valore corrente una volta al secondo.
4. Prova **Ctrl+N** e annulla con **Esc** per conservare le modifiche. **Ctrl+Maiusc+D** scollega il processo. Salva una copia con **Ctrl+S** e riaprila con **Ctrl+O**. Dopo l’uscita del processo le letture scadono. Scegli di nuovo il processo per ripartire.
5. **Ctrl+R** apre la ricerca per intervallo su un processo collegato o su un’immagine JSON. Inserisci in esadecimale il primo indirizzo incluso e il primo escluso, oppure usa **Moduli** per scegliere un modulo del processo o un modulo dell’immagine con dimensione dichiarata. **Regioni** elenca le mappature leggibili del processo collegato. Le ricerche live scorrono più mappature leggibili senza il limite di 4 MiB. In **Protezione** sono disponibili scelte rapide (`Qualsiasi`, `+X`, `+X-W`, `+W`) e filtri personalizzati come `+X-W`. Fai clic sul risultato per copiare l’indirizzo. Su un processo puoi anche aprire il visualizzatore o aggiungere una voce. Per AOB e bit la voce rappresenta il primo byte. Le immagini restano separate. La rotella scorre la pagina di memoria senza cambiare la selezione.

La ricerca ordinaria legge le mappature scrivibili, comprese `rwxp` e `rw-s`. Il visualizzatore, i valori monitorati e la ricerca per intervallo ammettono anche `r--p` e `r-xp`. Restano esclusi i percorsi sotto `/dev/`. Per una scansione iniziale con valore sconosciuto che supera il limite scelto, il motore consulta `pagemap` e salta solo le pagine anonime private assenti sia dalla RAM sia dallo swap. Conteggia i byte saltati e applica il limite alle pagine rimaste, incluse tutte le mappature ammesse condivise o associate a file.

Nell’ispettore, **Verifica voce** controlla un gruppo o uno script senza eseguirlo. Da terminale usa `cheat-star --capabilities tabella.CT`. I risultati distinguono una lettura, un gruppo, la compilazione offline, la necessità di un’immagine, un possibile modello locale o un blocco. Un requisito iniziale soddisfatto può far emergere un altro limite.

Per una sessione da terminale avvia `cheat-star --session --image tests/fixtures/bytes.json` dalla cartella dei sorgenti. Per la sola lettura di un processo autorizzato usa `cheat-star --session --pid PID` oppure `cheat-star --session --launch -- PROGRAMMA [ARGOMENTI...]` per avviare un figlio diretto: su Linux `--launch` attiva `PR_SET_CHILD_SUBREAPER` tramite `rustix` sicuro (`0` `unsafe`) così eventuali discendenti orfani del sottoalbero avviato (come i processi Wine/Proton WoW64 a 32 bit) restano sotto la discendenza di Cheat Star con Yama `ptrace_scope = 1`; non aggira Yama per processi avviati esternamente, namespace utente separati o target non-dumpable, e alla chiusura/disconnessione `reap_adopted` raccoglie individualmente solo gli zombie già terminati (`Z`, `waitpid(Some(pid), NOHANG)`) senza segnalare né terminare processi adottati ancora attivi. Aggiungi `--allow-write` sui processi Linux per abilitare esplicitamente `{"op":"write",...}` (`address` + `kind` + `value`, `address` + `hex` o `entry` + `value`), `{"op":"freeze","entry":0,"value":"777"}` e `{"op":"unfreeze"}` (con `"entry"` facoltativo); le immagini `--image` restano in sola lettura. Per impostazione predefinita le scritture live interessano solo mappature scrivibili private e non eseguibili (`rw-p`), escludendo `rwxp` e `rw-s` salvo scelta esplicita via libreria (`WritePolicy::AllWritable`). Le scritture di testo sulle voci (`Utf8` / `Utf16`) rifiutano i caratteri NUL interni, verificano che il testo rientri nella lunghezza dichiarata della voce e azzerano i byte finali inutilizzati fino all’intera ampiezza fissa dello slot, così una stringa più corta non lascia caratteri residui. `{"op":"watch","entry":0}` restituisce `address`, `value` (formattato per la visualizzazione) ed `editable` (il valore di input senza perdita per `write` e `freeze`, con la precisione completa dei numeri a virgola fissa nei formati interi e senza i byte NUL finali nelle stringhe a larghezza fissa). Ogni riga è un comando JSON e riceve una risposta. Esempio sull’immagine di prova con un nome di destinazione nuovo.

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

Gli indici partono da zero. Ogni risposta elenca fino a 256 righe. Le basi dense richiedono un affinamento prima dell’aggiunta. Ometti `value` per un valore iniziale ignoto. Con `high` ottieni un intervallo inclusivo. I filtri sono `exact`, `between`, `changed`, `unchanged`, `increased` e `decreased`. Una richiesta errata conserva la base confermata. Salva prima di `quit` o della fine dell’input. Una sessione scollegata permette di salvare il documento.

Per cercare la sequenza di byte iniziale sull’immagine invia `{"op":"query","request":{"range":{"start":4096,"end":4100},"vartype":8,"option":1,"low":"A? 71 ?? C4"}}`. Gli estremi JSON sono numeri decimali e sui processi Linux la ricerca scorre più mappature leggibili senza limite di 4 MiB. L’opzione `"refine":true` accanto a `"op"` filtra i risultati sullo stesso intervallo rileggendo solo i candidati. Mantieni protezione e allineamento della prima ricerca. Ogni risultato deve rientrare per intero nelle regioni ancora ammesse. Per cambiare i filtri avvia una nuova ricerca. Usa `{"op":"modules"}` per elencare i moduli ELF/PE/mappati, `{"op":"disassemble","address":4096,"count":16}` (`count` facoltativo, predefinito `16`, massimo `512`) per disassemblare istruzioni x86/x86-64 da un processo live o da un’immagine offline, `{"op":"assemble","address":4096,"instruction":"mov eax, #999"}` per assemblare una singola istruzione x86/x86-64 (`bytes` e `hex`), `{"op":"auto_assemble_check","script":"...","enable":true}` (`enable` e `allow_code_patch` facoltativi) per verificare a secco uno script Auto Assembler senza scritture, `{"op":"auto_assemble","script":"...","enable":true,"allow_code_patch":true}` su una sessione live scrivibile per applicare patch Auto Assembler (`allow_code_patch: true` abilita `WritePolicy::CodePatch` per pagine private `r-xp`/`rwxp`/`rw-p`, patch protette da controllo RIP e code caves `alloc`/`globalalloc`/`dealloc` tracciate sulla sessione tra chiamate successive; in sola lettura restituisce `"code": "read_only"`), `{"op":"alloc","size":4096,"near":4198400,"allow_code_patch":true}` (`near` facoltativo) e `{"op":"dealloc","address":...,"size":4096,"allow_code_patch":true}` (`size` facoltativo per le allocazioni tracciate) per la memoria remota RWX (operativi live su **Linux nativo, Wine x64 e Proton x64** tramite selezione thread `CS == 0x33` + `SudGuard` + `MAP_FIXED_NOREPLACE`; su 32-bit WoW64 `Wine32`/`Proton32` restituiscono in modo pulito `"code": "unsupported"` preservando `guarded_code_patch` / `patchCode`), `{"op":"watch_start","address":...,"kind":"write","size":4}` (`kind`: `"write"`, `"read_write"`, `"execute"`), `{"op":"watch_hits"}` e `{"op":"watch_stop"}` per watchpoint hardware x86-64 non bloccanti (`DR0`–`DR3`, con ereditarietà sui nuovi thread tramite `PTRACE_O_TRACECLONE`; restituiscono `"code": "busy"` se un altro watchpoint o operazione ptrace è attivo), `{"op":"aob_module","module":"gioco.exe","pattern":"A? 71 ?? C4","protection":"+X"}` (`protection` facoltativo) per una ricerca AOB sull’intero modulo, e `{"op":"run_lua","record":"10","allow_records":["11"],"advance_ms":10}` (tutti i campi tranne `op` facoltativi) per eseguire lo script Lua della tabella aperta sul processo live collegato (in sola lettura senza `--allow-write`; sono esposte anche `allocateMemory(size[, baseAddress])` e `deAlloc(address[, size])`, che richiedono sessione scrivibile con `WritePolicy::CodePatch`) o sull’immagine offline, ricevendo il rapporto JSON dell’esecuzione (`chunks`, `output`, `symbols`, `writes`, `timers`, `dependencies`). Una nuova ricerca riuscita sostituisce la base precedente. Solo `first` e `next` producono righe per `add`. La [guida inglese](GUIDE.md#keyboard-and-terminal-sessions) elenca i codici e la [matrice](COMPATIBILITY-IT.md) distingue le prove automatiche e manuali.

In una sessione live `{"op":"watch_instruction_start","address":4198400}` registra gli indirizzi a cui accede un’istruzione. Leggili con `watch_instruction_hits` e termina con `watch_instruction_stop`. Finché è attivo `watch_start` risponde `busy`, e viceversa. `{"op":"commonality_scan","source":"RCX","group1":[268435456],"group2":[268439552],"size":1024}` confronta le strutture a quelle basi. Sono facoltativi `start_offset`, `follow_pointers`, `sub_size`, `include_disjoint` e `max_results`. La risposta riporta `compared_size` e il numero di strutture escluse. `{"op":"injection_template","address":4198400,"kind":"aob"}` restituisce lo script, anche su un’immagine. `kind` può essere `aob` o `code`, `symbol` e `alloc_size` sono facoltativi. Controlla `kind` nella risposta: vale `code` se non esiste una firma univoca.

### Riprendere una sessione

Dopo la chiusura del processo il documento resta aperto. Con **Ctrl+K** scegli il nuovo PID e con **F5** avvia una ricerca. I valori monitorati nella vecchia sessione scadono. Aggiungi il nuovo risultato con **Ctrl+Invio** e salva un’altra copia con **Ctrl+S**.

Da terminale `{"op":"status"}` riporta contesto, PID, stato scrivibile, conteggio `frozen`, `freeze_fatal`, `freeze_errors`, numero di voci, modifiche, basi disponibili e conteggio `pointers`. `{"op":"connect","pid":1234}` oppure `{"op":"connect","image":"tests/fixtures/bytes.json"}` cambia sorgente mantenendo il documento e i risultati della scansione puntatori (così puoi ricollegarti dopo un riavvio ed eseguire `pointer_rescan`). Se il collegamento riesce, le basi di scansione valori/intervallo e gli eventuali blocchi attivi vengono azzerati. Se fallisce, la sessione precedente resta utilizzabile finché è valida. Gli errori riportano un codice stabile e il messaggio.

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

Con `--capabilities tabella.CT --memory immagine.json` controlli anche la risoluzione delle voci e la preparazione con e senza simulazione. La matrice separa compilazione, chiamate dirette, permessi, hotkey, dati locali e operazioni non provate. `prepared` indica che è stato costruito un piano. Nessuno script viene avviato.

### Motore Lua 5.3 offline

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
- **Parità API Lua CE (Step 9):** sono sempre disponibili i 14 convertitori `byteTableTo*` / `*ToByteTable` (indicizzazione 1-based, segno opzionale, offset opzionale, UTF-16LE), gli operatori bitwise globali `bAnd`, `bOr`, `bXor`, `bShl`, `bShr`, `bNot`, i metadati processo (`process`, `getCEVersion()`, `getProcesslist()`, `getProcessIDFromProcessName`, `openProcess`/`OpenProcess` limitato al solo processo già autorizzato, `getAutoAttachList()` con `strings_*`), `getMemoryViewForm()` virtuale, `collectgarbage` sicuro (rifiuta `"stop"`/`"setpause"`/`"setstepmul"`) e `load` testuale sandboxed (rifiuta bytecode `\x1bLua` e modalità binarie, massimo 256 KiB). Su immagine o sessione live: `getPreviousOpcode(address)` e, con permessi di scrittura (`--simulate-writes` o sessione live `ReadWrite`), `patchCode` (`CodePatch`, con verifica byte attesi), `compareExchangeInteger`, `fullAccess` (`CodePatch`), `pause()`/`unpause()` (`SIGSTOP`/`SIGCONT` con ripresa automatica garantita anche in caso di errore o timeout), e in live le API hardware watchpoint multi-slot `DR0–DR3` (`debug_setBreakpoint` con `bpmDebugRegister`, `bptExecute`/`bptAccess`/`bptWrite`, fino a 4 watchpoint simultanei via `Session::watch_access_multi`, `debug_getBreakpointList`, `debug_removeBreakpoint` e `debug_getBreakpointHits`) con distacco automatico garantito in chiusura o errore. Nell’audit sulle 17 tabelle del campione, le chiamate irrisolte scendono da 50 a 18 (14/17 tabelle a 0 irrisolte).
- `createMemoryStream()` crea un flusso privato. Il valore `Memory` identifica solo un buffer virtuale. `copyMemory` richiede un’immagine e una destinazione esplicita. Le funzioni `read…Local` leggono soltanto i flussi di questa esecuzione.
- Nel rapporto di `--audit-lua`, `record_references` associa gli ID letterali alle voci corrispondenti. Durante una prova con `--allow-record`, il campo `dependencies` elenca i cambi di stato avvenuti, inclusi i rilasci automatici. I riferimenti trovati durante l’analisi non autorizzano l’esecuzione di una voce.
- `errorOnLookupFailure(false)` restituisce la modalità precedente e fa restituire zero a `getAddress` per le espressioni non risolte. `getAddressSafe` continua a restituire `nil`. `getNameFromAddress` cerca prima un simbolo esatto, poi un modulo con offset e infine restituisce l’indirizzo esadecimale.
- Con `--memory`, `enumModules()`, `inModule` e `getMemoryRegion` consultano soltanto i metadati dell’immagine. Anche due segmenti adiacenti conservano permessi separati. Un eventuale campo `path` descrive il modulo e non apre alcun file.
- `splitDisassembledString(line)` restituisce il campo extra, l’opcode, i byte e l’indirizzo in maiuscolo. Con un’immagine o una sessione live può mostrare i valori a indirizzi statici, inclusi gli operandi relativi a RIP, e risolvere i nomi delle destinazioni. Il riconoscimento di testo e numeri in virgola mobile è euristico. Se mancano informazioni, ad esempio il valore di un registro, conserva il campo extra originale. In Lua `disassemble` e `getInstructionSize` segnalano un errore per istruzioni non valide o troncate.
- Le funzioni CE accettano anche l’iniziale maiuscola. `showMessage` registra il messaggio nel risultato e `getOpenedProcessID()` restituisce zero nella sessione offline. `rawget` legge campi Lua senza richiamare i metodi del record. `getModuleSize` usa il campo esadecimale facoltativo `size` del modulo nell’immagine. `writeString` richiede la simulazione e accetta anche UTF-16LE.
- `cheat-star --run-lua tabella.CT` esegue solo lo script della tabella. Con un ID decimale, ad esempio `--run-lua tabella.CT 42`, esegue poi i blocchi comuni, di attivazione e di disattivazione della voce scelta. Il risultato JSON raccoglie le stampe e i simboli temporanei. Per eseguire uno script fidato su un processo Linux o Wine reale aggiungi `--pid PID` oppure `--launch -- PROGRAMMA [ARGOMENTI...]` (su Linux `--launch` attiva `PR_SET_CHILD_SUBREAPER` tramite `rustix` sicuro, `0` `unsafe`, per mantenere i discendenti orfani del sottoalbero avviato nella nostra discendenza sotto `ptrace_scope = 1`, senza aggirare Yama per processi esterni, namespace utente separati o target non-dumpable; alla chiusura raccoglie il figlio diretto e, via `reap_adopted`, i soli zombie adottati già terminati senza toccare processi vivi) oppure invia `{"op":"run_lua",...}` in una sessione JSONL `--session` (in sola lettura per impostazione predefinita; aggiungi `--allow-write` per consentire scritture live e righe AA `db`/`dw`/`dd`/`dq` entro `WritePolicy::PrivateData`). Nelle sessioni live `getOpenedProcessID()` restituisce il PID collegato, `AOBScanModule`, `AOBScanUnique` e `AOBScanModuleUnique` (con gli alias `aobScan*`) affiancano `AOBScan`/`createMemScan`, `disassemble`, `getInstructionSize` e `splitDisassembledString` forniscono il disassemblatore x86/x86-64 compatibile con Cheat Engine (anche su immagini `--memory`, mentre `splitDisassembledString` funziona anche offline senza immagine), `assemble`, `autoAssembleCheck` e `autoAssemble` (più il ritorno di stringhe AA da `{$lua}` quando un backend memoria/live è attivo) forniscono l’assemblatore x86/x86-64 e il motore Auto Assembler multi-pass con rollback (nel browser memoria della GUI è disponibile anche la sostituzione inline **Assembla** con riempimento NOP), e sono disponibili le estensioni Lua 5.3 sicure (`setmetatable`, `getmetatable`, `rawset`, `rawlen`, `bit32` inclusi `lrotate`/`rrotate`, e `os.clock()` monotono, senza accesso a shell, file o `require`). Le opzioni live non sono combinabili con `--memory`, `--simulate-writes` o `--local-data`.
- I comandi JSONL `auto_assemble_check` e `auto_assemble` non eseguono Lua. Per gli script con `{$lua}` usa le API Lua di una tabella fidata. Durante la preparazione di un gruppo di modifiche AA, Lua può leggere valori e restituire testo da assemblare. Il motore blocca le modifiche ai simboli, la registrazione di callback e le esecuzioni AA annidate. Le funzioni `write*` e `sleep` funzionano quando lo script viene eseguito davvero, non durante i controlli. Le stampe e le modifiche agli oggetti Lua condivisi restano fuori dal ripristino. Conserva il `disableInfo` originale per riusare le etichette private e rimuovere con `unregistersymbol(*)` i simboli della singola attivazione.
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
- Per provare le ricerche Lua esegui `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1500`. La demo trova `Nova` all’indirizzo `00001400` sia con `AOBScan` sia con `createMemScan` e `createFoundList`. La ricerca usa solo i segmenti dell’immagine JSON. Il campo facoltativo `protection` indica gli attributi del segmento con le lettere `W`, `X` e `C`. Se manca, nessuno dei tre attributi è attivo. `createStringList()` funziona anche senza immagine. Le scansioni supportano un sottoinsieme dei tipi e delle opzioni di Cheat Engine descritto più avanti.
- Con `--advance-ms 1750` la demo cerca la velocità come `vtSingle`, l’ora come `vtDouble` e cinque bit dell’energia come `vtBinary`. L’ultima riga mostra `1.5`, `12`, la posizione iniziale `6` e il valore `00001`. Aggiungendo `--simulate-writes` si ottiene `01010` sulla copia temporanea. Nelle ricerche decimali passa il numero come stringa per conservare gli zeri finali. La precisione usata per `'3'` e `'3.00'` è diversa.
- Usa l’esecuzione solo con script fidati. Ogni prova ha un ambiente nuovo e limiti di risorse, senza garanzie di isolamento per codice ostile. Puoi leggere le voci e risolvere simboli e indirizzi locali. Lo stato `Active` dura solo per la prova. Il motore Lua non modifica mai il file XML e valuta gli script solo con `--run-lua` o con il comando JSONL `run_lua`. Per impostazione predefinita nelle voci miste accetta `define(nome, espressione)` e, con `--memory` o processo live, `assert(indirizzo, byte)`. I controlli rispettano l’ordine dei blocchi Lua e vedono le scritture precedenti. Un valore diverso o byte mancanti interrompono la prova. Aprire la tabella nell’editor desktop lascia sempre gli script inattivi.

### Dati AA su immagine

Esegui `cheat-star --run-lua tests/fixtures/bytes.xml 41 --memory tests/fixtures/bytes.json --simulate-writes` per osservare 42 all’attivazione e 40 alla disattivazione. La voce 42 usa solo AA. La prova richiede file fidati. L’inizializzatore della tabella, se presente, parte anche per una voce solo AA.

`aobscan` e `aobscanmodule` richiedono una sola corrispondenza nell’immagine iniziale e, per il modulo, una dimensione esplicita. Le dichiarazioni condivise valgono in entrambe le fasi. I nomi definiti durante Enable valgono solo in quella fase salvo esportazione esplicita con `registersymbol`. Usa `unregistersymbol` per ritirare il simbolo nella stessa sessione su immagine. Usa `Score: db 2A 00` o un’origine su una riga separata. Le direttive `db`, `dw`, `dd` e `dq` accettano interi di 1, 2, 4 e 8 byte in ordine little-endian. Il formato predefinito è esadecimale. Usa `#` per il decimale. Il cursore avanza dopo ogni riga e viene azzerato al cambio di sezione o blocco Lua. `label(Cell)` dichiara un nome da posizionare con `Cell:` prima dell’uso nella stessa fase. Vedi [layout.xml](tests/fixtures/layout.xml). Sono ammessi da 1 a 4096 byte in Enable o Disable, soltanto nella copia simulata. I dati locali con etichette richiedono la modalità separata `--local-data`. Le istruzioni native e il testo AA prodotto da Lua restano esclusi.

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

## Provare lo scanner senza un gioco

Dalla cartella dei sorgenti puoi eseguire i [test Linux](tests/linux_child.rs) sia durante lo sviluppo sia con le ottimizzazioni attive.

```sh
cargo test --locked --no-default-features --test linux_child
cargo test --locked --release --no-default-features --test linux_child
```

Cargo compila [cheat-star-fixture](tests/fixtures/scan_target.rs), incluso nei sorgenti ed escluso dall’AppImage. Ogni prova live avvia un figlio dedicato. La prima riga JSON riporta PID, dimensione dei puntatori e indirizzi esadecimali. Ogni comando riceve una risposta prima del passo successivo.

`READ score` restituisce il valore decimale. `SET score 40`, `INC`, `DEC` e `TOUCH` cambiano il punteggio nel figlio. `REPOINT` alterna la destinazione della catena di puntatori tra `score` e `reserve`. `QUIT` chiude il processo. I comandi di modifica rispondono con `OK` o `ERR`.

Le sessioni aprono il processo in sola lettura per impostazione predefinita; le scritture live e il blocco dei valori richiedono l’attivazione esplicita (il pulsante **Abilita scritture** nell’interfaccia desktop oppure `--allow-write` con `--pid` o `--launch` da terminale, limitati per impostazione predefinita alle mappature private non eseguibili `rw-p`). Se Linux impedisce al test di leggere la memoria del proprio figlio tramite `/proc`, la verifica segnala un errore.

## Velocità del gioco e ricerca di gruppo

- **Velocità** nella ricerca valori accelera o rallenta gli orologi del gioco (da 0 a 1000×). Funziona con i giochi Windows a 64 e 32 bit sotto Wine e Proton e richiede le scritture abilitate. In Lua usa `speedhack_setSpeed(2)`, in una sessione da terminale `{"op":"speed","speed":2,"allow_code_patch":true}`. I giochi che misurano il tempo in altro modo, per esempio con `rdtsc`, non reagiscono. Riporta la velocità a 1 prima di scollegarti. Non usarla nei giochi online.
- **Ricerca per intervallo → Gruppo** trova più valori vicini, con la sintassi di Cheat Engine, per esempio `4:100 F:1.5 W:8 2R:1-50`. La tabella completa dei simboli è in [GUIDE.md](GUIDE.md#group-scan).

## Debugger passo passo

Il debugger ferma il gioco a un’istruzione e lo fa avanzare un passo alla volta.

1. Collega il gioco e apri **Browser memoria → Disassemblaggio**. Seleziona un’istruzione e premi **Breakpoint**. Puoi anche fare clic destro su un’istruzione trovata con **Trova cosa scrive a questo indirizzo** e scegliere **Metti un breakpoint**.
2. Fai nel gioco ciò che esegue quell’istruzione. Il gioco si ferma per intero e vedi il codice, i registri e lo stack di quel momento.
3. Prosegui con questi comandi:
   - **Entra** (**F7**) esegue un’istruzione, entrando nelle funzioni chiamate.
   - **Passa oltre** (**F8**) esegue per intero la funzione chiamata.
   - **Esci dalla funzione** (**Maiusc+F8**) va avanti finché la funzione corrente ritorna.
   - **Esegui fin qui** (**F4**) arriva all’istruzione selezionata.
   - **Continua** (**F9**) lascia andare il gioco fino al prossimo breakpoint.

Fai doppio clic su un’istruzione, o un clic sul suo bordo sinistro, per mettere o togliere un breakpoint. Sono al massimo tre, senza condizioni. Usano i registri di debug del processore, quindi il codice del gioco non cambia.

I registri cambiati dall’ultima pausa sono gialli. Fai clic su un valore per modificarlo: serve **Abilita scritture**. Nello stack, ↩ indica dove ritorna una funzione.

Usa il gioco in finestra: a schermo intero, in pausa, può trattenere il mouse. Se chiudi il debugger il gioco riprende. Finché è aperto, watchpoint e script non possono intervenire sul gioco e segnalano che è occupato.

## Classi dei giochi Mono e IL2CPP

Quasi tutti i giochi Unity usano Mono o IL2CPP. Cheat Star può chiedere al gioco in esecuzione le sue classi.

1. Collegati al gioco e abilita le scritture.
2. Nella ricerca valori scegli **Classi del gioco**, poi **Leggi le classi**.
3. **Cerca in** parte dal codice del gioco, che Unity tiene in `Assembly-CSharp`. Le librerie di Unity e .NET sono in fondo a quell’elenco. Scrivi una parte del nome e scegli la classe a sinistra.

- **Campi** mostra nomi, tipi e valori attuali. Quelli unici per tutto il gioco si aggiungono subito alla tabella. Per quelli di ogni oggetto usa prima **Trova oggetti**, poi scorri gli oggetti con le frecce. Un oggetto con valori senza senso è un falso risultato.
- **Metodi**: un clic mostra il codice. Il menu del tasto destro copia l’indirizzo o il nome per gli script.
- Negli script Auto Assembler puoi scrivere `Classe:Metodo` al posto di un indirizzo, e `aobscanregion(nome,inizio,fine,byte)` cerca tra due indirizzi. In Lua chiama prima `LaunchMonoDataCollector()`, poi le funzioni `mono_*` di Cheat Engine.
- Non funziona con i programmi .NET di Microsoft (CoreCLR e .NET Framework), con i giochi Linux nativi a 32 bit e con quelli che nascondono i nomi delle funzioni. `mono_invoke_method` non è disponibile. Non usarlo nei giochi online.

I dettagli sono in [GUIDE.md](GUIDE.md#classes-of-mono-and-il2cpp-games).

## Creare una tabella con un agente AI

`cheat-star --mcp` è un server per il Model Context Protocol (MCP). Con questo un agente AI può esaminare un gioco in esecuzione e scrivere una tabella mentre tu giochi. Può lavorare nella finestra aperta di Cheat Star, dove vedi che cosa fa, oppure da solo senza finestra. Decidi tu se può modificare il gioco.

Aggiungi il server al tuo agente. Per Claude Code:

```sh
claude mcp add cheat-star -- /percorso/Cheat_Star-x86_64.AppImage --appimage-extract-and-run --mcp
```

Gli altri agenti richiedono lo stesso programma e gli stessi argomenti nelle loro impostazioni MCP. Poi avvia il gioco e chiedi, per esempio: «Crea una tabella per la mia salute in questo gioco». L’agente cerca, ti chiede di farti colpire, affina la ricerca, trova l’istruzione che cambia il valore, scrive uno script, controlla che si possa assemblare e salva un nuovo file `.CT`.

### Lavorare insieme nella finestra

1. Apri il gioco in Cheat Star, e una tabella se vuoi ampliarla.
2. Fai clic su **AI** in alto e scegli **Può solo leggere il gioco** o **Può modificare il gioco**. Nello stesso menu c’è un pulsante che copia il comando di configurazione per Claude Code.
3. Chiedi all’agente.

L’agente usa allora il gioco e la tabella aperti nella finestra. Le sue ricerche, le nuove voci e gli script attivi compaiono lì come i tuoi, e **Annulla modifica** annulla anche le sue modifiche alla tabella. Funziona anche con la finestra minimizzata o dietro al gioco.

Una riga in basso mostra che cosa sta facendo l’agente. **Ferma** lo scollega subito e interrompe le sue ricerche e il suo codice Lua. Una singola scrittura già iniziata può ancora concludersi. Puoi cambiare livello in ogni momento, e Cheat Star parte ogni volta da **Spento**. Se riporti il gioco in sola lettura o non consenti più gli script, anche l’agente può solo leggere.

Solo tu puoi scegliere un altro gioco. Se la tabella ha modifiche non salvate, l’agente non può aprirne un’altra. Gli script attivi e i valori bloccati restano come sono quando l’agente se ne va, così puoi continuare a usarli. Una sola finestra alla volta può accettare agenti.

Se nessuna finestra ha AI acceso, l’agente lavora da solo e vale il resto di questa sezione.

### Che cosa può fare l’agente

Sempre:

- cercare valori, gruppi di valori e sequenze di byte, e annullare l’ultima ricerca;
- leggere memoria, strutture e codice macchina;
- trovare le istruzioni che usano un indirizzo e gli indirizzi usati da un’istruzione;
- confrontare due gruppi di strutture, per esempio giocatore e nemici;
- trovare puntatori e ricontrollarli dopo un riavvio;
- leggere un’intera tabella, con gli script, i commenti dell’autore e i nomi nei menu a discesa, e spiegartela;
- creare uno script e controllare che si possa assemblare;
- aprire, modificare, confrontare, riparare e salvare tabelle, con gruppi, tasti rapidi e Lua.

Solo se scegli **Può modificare il gioco** nella finestra oppure, senza finestra, aggiungi `--allow-write` dopo `--mcp`:

- scrivere e congelare valori;
- attivare e disattivare gli script della tabella;
- eseguire codice Lua;
- cambiare la velocità del gioco;
- usare il debugger: fermare il gioco a un’istruzione, seguire il codice passo passo, leggere e modificare i registri;
- elencare le classi dei giochi Unity, con campi, oggetti e metodi. È qui perché avvia un thread di supporto nel gioco.

L’agente può allora provare i propri script, e uno sbagliato può far chiudere il gioco. Prima salva la partita. Senza finestra, quando l’agente si disconnette, o apre un altro gioco, Cheat Star disattiva gli script attivi, smette di congelare i valori e riporta la velocità alla normalità. I valori scritti una volta e ciò che il codice Lua ha cambiato direttamente restano. Se invece il server viene terminato a forza, script e velocità restano modificati finché non riavvii il gioco.

### Da sapere

- **Giochi:** senza finestra, l’agente può aprire solo programmi sotto Wine e Proton. Per un gioco Linux nativo aggiungi il nome del suo programma dopo `--mcp`, per esempio `--process miogioco`. Puoi ripetere l’opzione. Così l’agente resta lontano dal browser e dagli altri programmi.
- **Permesso negato:** molti sistemi Linux non lasciano che un programma ne legga un altro. `sudo sysctl kernel.yama.ptrace_scope=0` lo consente fino al riavvio del computer, e vale per tutti i tuoi programmi.
- **Privacy:** ciò che l’agente legge dal gioco e dalle tabelle arriva all’azienda che gestisce il modello AI.
- **File:** l’agente apre e salva solo file `.CT` e non ne sovrascrive mai uno. Per riparare una tabella può leggere anche un file `.exe` o `.dll` del gioco. Dalla finestra salva una copia: la tua tabella lì resta non salvata finché non la salvi tu.
- **Osservazione:** per vedere quale codice usa un valore, l’agente ferma per un attimo i thread del gioco e usa i loro registri di debug. Può farlo anche con **Può solo leggere il gioco**. Nel gioco non cambia nulla, ma un gioco protetto dai debugger può chiudersi.
- **Debugger:** quando l’agente mette in pausa il gioco, questo si ferma per intero, quindi usalo in finestra. Se l’agente non fa nulla per 2 minuti il gioco riprende. Riprende anche quando l’agente se ne va, quando premi **Ferma** o quando togli il permesso. Osservazione, script, Lua, velocità e classi Unity devono aspettare che l’agente chiuda il debugger.
- **Limiti:** uno script assemblato non dimostra di fare ciò che l’agente afferma. Salva la partita prima di provarlo. Gli script con Lua non si possono controllare senza attivarli, e senza la finestra di Cheat Star nessuno vede le finestre che aprono: le domande ricevono la risposta predefinita o vengono annullate. Mentre l’agente osserva un indirizzo il gioco è più lento e la finestra di Cheat Star non può usarvi i watchpoint.
- Non usarlo nei giochi online.

Il server usa MCP 2026-07-28 e le versioni precedenti 2025-11-25, 2025-06-18 e 2024-11-05, su input e output standard. Non apre porte di rete. Raggiunge la finestra tramite un socket in `$XDG_RUNTIME_DIR` che solo il tuo utente può aprire.
