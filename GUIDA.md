# Cheat Star · Guida all’uso

[README](README.md) · [Riferimento per terminale e script](RIFERIMENTO.md) · [English guide](GUIDE.md) · [Compatibilità](COMPATIBILITY-IT.md) · [Novità (in inglese)](CHANGELOG.md)

Questa guida riguarda l’app desktop. I rapporti da terminale, le sessioni JSON e i dettagli di Lua e Auto Assembler sono nel [riferimento](RIFERIMENTO.md). Usa Cheat Star solo con giochi per giocatore singolo.

## Indice

**Primi passi:** [Installazione](#installazione) · [La prima ricerca](#la-prima-ricerca) · [Scorciatoie da tastiera](#scorciatoie-da-tastiera) · [Problemi comuni](#problemi-comuni)

**Trovare valori:** [Scanner valori](#scanner-valori) · [Scansione puntatori](#scansione-puntatori) · [Dalla scansione alla tabella](#dalla-scansione-alla-tabella) · [Tipo e puntatori di una voce](#tipo-e-puntatori-di-una-voce)

**Guardare dentro il gioco:** [Browser memoria](#browser-memoria) · [Trovare il codice che usa un valore](#trovare-il-codice-che-usa-un-valore) · [Debugger](#debugger-passo-passo) · [Classi Mono e IL2CPP](#classi-dei-giochi-mono-e-il2cpp)

**Lavorare con le tabelle:** [Script](#script-di-una-tabella) · [Scorciatoie nel gioco](#scorciatoie-nel-gioco) · [Organizzare una tabella](#organizzare-una-tabella) · [Altra versione del gioco](#tabelle-per-unaltra-versione-del-gioco) · [Compatibilità](#controllare-la-compatibilità)

**Altro:** [Velocità del gioco](#velocità-del-gioco) · [Agenti AI](#creare-una-tabella-con-un-agente-ai) · [Schermata iniziale e preferenze](#schermata-iniziale-e-preferenze) · [Progetti](#un-progetto-per-ogni-gioco) · [Libreria](#libreria-tabelle) · [Confronto](#confrontare-due-versioni-di-una-tabella)

## Installazione

Servono Linux x86_64, un desktop Wayland o X11 con OpenGL e un portale per le finestre di scelta dei file. Se nella pagina [Releases](https://github.com/enrico-bonelli/cheat-star/releases) c’è un AppImage, scaricalo insieme a `SHA256SUMS`. Altrimenti [compila dai sorgenti](#compilare-dai-sorgenti).

### AppImage

Nella cartella dei file scaricati:

```sh
sha256sum -c --ignore-missing SHA256SUMS
chmod +x Cheat_Star-*-x86_64.AppImage
./Cheat_Star-*-x86_64.AppImage
```

Se compare un errore di FUSE aggiungi `--appimage-extract-and-run` come primo argomento. Per aggiungere **Cheat Star** al menu delle applicazioni usa `--install-desktop`. Installa una copia locale, che funziona anche se sposti l’AppImage. Ripeti il comando per aggiornarla. `--uninstall-desktop` la rimuove e lascia preferenze e tabelle sul disco.

### Compilare dai sorgenti

Servono Git, Rust 1.95 o successivo e un compilatore C.

```sh
git clone https://github.com/enrico-bonelli/cheat-star.git
cd cheat-star
cargo run --release --locked -- examples/tour.CT
```

Il programma resta in `target/release/cheat-star`. La tabella di esempio usa indirizzi inventati e non richiede un gioco.

## La prima ricerca

Questo esempio cerca un numero visibile nel gioco, come il denaro.

1. Avvia il gioco e carica una partita. In Cheat Star premi **Ctrl+K**, scrivi una parte del nome del gioco e sceglilo. Il collegamento è in sola lettura.
2. Premi **Ctrl+L**, scrivi il numero che vedi nel gioco e premi **Invio**.
3. Fai cambiare il numero nel gioco, per esempio comprando qualcosa. Premi **Ctrl+L**, scrivi il nuovo numero e premi **Invio**. Ripeti finché restano pochi risultati.
4. Fai doppio clic sull’indirizzo di un risultato per aggiungerlo alla tabella.
5. Fai doppio clic nella colonna **Valore** della voce per scrivere un altro numero. Cheat Star chiede una volta se può scrivere nel gioco. **Blocca valore** impedisce al numero di cambiare.
6. Premi **Ctrl+S** per salvare la tabella.

L’indirizzo vale solo fino al riavvio del gioco. Per ritrovare il valore in seguito cerca un [puntatore](#scansione-puntatori) o scrivi uno [script](#trovare-il-codice-che-usa-un-valore).

Se il valore si vede solo come barra, spunta **Valore sconosciuto**, parti dal tipo **Float** e poi usa **Diminuito**, **Aumentato** e **Invariato**.

## Scorciatoie da tastiera

| Tasti | Azione |
| --- | --- |
| **Ctrl+O**, **Ctrl+N**, **Ctrl+S** | Apre una tabella, ne crea una nuova, salva una copia |
| **Ctrl+K** | Sceglie il processo |
| **Ctrl+Maiusc+D** | Scollega il processo |
| **Ctrl+L** | Va al campo del valore |
| **F5**, **F6**, **Esc** | Prima scansione, scansione successiva, annulla la scansione in corso |
| **Ctrl+Invio** | Aggiunge alla tabella i risultati spuntati, o l’unico trovato, e li monitora |
| **Ctrl+R** | Ricerca per intervallo, sequenze di byte e gruppi |
| **Ctrl+M** | Browser memoria |
| **Ctrl+F** | Cerca nella tabella |
| **Ctrl+E** | Modifica tipo e puntatore della voce, o il suo script |
| **F2** | Rinomina la voce. Nel browser memoria modifica un byte |
| **Spazio** | Attiva o disattiva le righe selezionate |
| **Ctrl+A**, **Ctrl+D**, **Ctrl+G**, **Canc** | Seleziona tutto, duplica, raggruppa, elimina |
| **Alt+Su**, **Alt+Giù** | Sposta le righe selezionate |
| **Ctrl+Z** | Annulla una modifica alla tabella |
| **Ctrl+I** | Rapporto di compatibilità |
| **Ctrl+B**, **Ctrl+P**, **Ctrl+,** | Libreria, progetti, preferenze |
| **F7**, **F8**, **Maiusc+F8** | Debugger: entra, passa oltre, esci dalla funzione |
| **F4**, **F9** | Debugger: esegui fin qui, continua |

## Problemi comuni

| Problema | Che cosa fare |
| --- | --- |
| **Accesso alla memoria negato** | Molte distribuzioni non lasciano che un programma ne legga un altro. `sudo sysctl kernel.yama.ptrace_scope=0` lo consente fino al riavvio del computer, e vale per tutti i tuoi programmi. In alternativa fai avviare il programma da una sessione da terminale con [`--launch`](RIFERIMENTO.md#sessioni-da-terminale). |
| Il gioco non è nell’elenco | Compaiono solo i processi del tuo utente. Premi **Aggiorna** nel menu **Processo**. Un gioco Windows ha spesso più processi: scegli quello con il nome del suo `.exe`, non il launcher. |
| Un valore è **Non disponibile** | Passa il puntatore sulla riga per leggere il motivo. I puntatori spesso non portano a nulla finché non carichi una partita. |
| Nessun risultato | Controlla il tipo. Prova **Float** o **Double** per i numeri che possono avere decimali e **Non allineata** per i dati compatti. |
| La tabella non funziona più dopo un aggiornamento | Vedi [Tabelle per un’altra versione del gioco](#tabelle-per-unaltra-versione-del-gioco). |
| Uno script supera il tempo limite | Alza **Preferenze → Tempo limite Lua** e vedi [Errori Lua e profiler](#errori-lua-e-profiler). |
| Compare **occupato** o `busy` | Watchpoint, debugger e script non possono intervenire insieme sul gioco. Chiudi la finestra del watchpoint o il debugger. |
| La finestra di scelta dei file non si apre | Installa un portale per il tuo desktop, per esempio `xdg-desktop-portal-gtk`. |

## Scanner valori

1. Apri **Processo** nella barra in alto e cerca il gioco per nome o PID. Se resta un solo processo, **Invio** lo seleziona e si collega in sola lettura. Se l’accesso fallisce, usa **Riconnetti**.
2. Scegli il tipo e poi **Esatto** per un valore o **Intervallo** per un minimo e un massimo, entrambi inclusi. Se non conosci il numero spunta **Valore sconosciuto**. Premi **Prima scansione**.
3. Fai cambiare il valore nel gioco e restringi con **Successiva**. Oltre a **Esatto** e **Intervallo** puoi usare **Variato**, **Invariato**, **Aumentato** e **Diminuito**, che confrontano con l’ultima scansione. **Invio** nel campo del valore preme il pulsante evidenziato.

La colonna **Attuale** rilegge una volta al secondo le righe visibili. Il colore ambra indica una differenza rispetto a **Alla scansione**. Quando c’è spazio, **Prima** mostra il valore della scansione precedente. Queste letture non cambiano la base usata da **Successiva**.

**Indietro** ripristina la scansione precedente. La cronologia conserva fino a 12 scansioni in memoria, mai su disco. Le scansioni annullate o fallite lasciano intatti i risultati.

### Tipi di valore

- **Interi** con e senza segno da 1, 2, 4 e 8 byte. **Float** e **Double** usano il punto decimale e per impostazione predefinita il confronto **Arrotondato** di Cheat Engine: `100` trova i valori da 99.5 a meno di 100.5. Togli la spunta per il confronto esatto.
- **Testo** UTF-8 e UTF-16LE, da 1 a 4096 byte, con distinzione tra maiuscole e minuscole.
- **Virgola fissa**: alcuni giochi salvano i decimali come interi moltiplicati. Scrivi il numero come appare nel gioco.

| Tipo | Decimali | Intervallo |
| --- | ---: | --- |
| Fisso 64 · x100000 | 5 | da −92233720368547.75808 a 92233720368547.75807 |
| Fisso 32 · x100000 | 5 | da −21474.83648 a 21474.83647 |
| Fisso 32 · x1000 | 3 | da −2147483.648 a 2147483.647 |

I numeri vengono cercati a indirizzi multipli della loro dimensione. **Non allineata** controlla ogni byte: è più lenta e dà più risultati. Per affinare una ricerca mantieni tipo e allineamento.

### Ricerca per intervallo

**Ctrl+R** apre la ricerca per intervallo su un processo collegato o su un’immagine JSON. Inserisci in esadecimale il primo indirizzo incluso e il primo escluso, oppure usa **Moduli** per scegliere un modulo del processo o un modulo dell’immagine con dimensione dichiarata. **Regioni** elenca le mappature leggibili del processo collegato. Le ricerche live scorrono più mappature leggibili senza il limite di 4 MiB. In **Protezione** sono disponibili scelte rapide (`Qualsiasi`, `+X`, `+X-W`, `+W`) e filtri personalizzati come `+X-W`. Fai clic sul risultato per copiare l’indirizzo. Su un processo puoi anche aprire il visualizzatore o aggiungere una voce. Per AOB e bit la voce rappresenta il primo byte. Le immagini restano separate. La rotella scorre la pagina di memoria senza cambiare la selezione.

### Ricerca di gruppo

Per trovare più valori vicini apri **Ricerca per intervallo → Gruppo** e scrivili con la sintassi di Cheat Engine, per esempio `4:100 F:1.5 W:8 2R:1-50`.

| Elemento | Significato |
| --- | --- |
| `1:` `2:` `4:` `8:` | Intero di quel numero di byte, decimale oppure esadecimale dopo `0x` |
| `F:` `D:` | Float e Double, entro un’unità dell’ultima cifra scritta |
| `S:'testo'` `SU:'testo'` | Testo UTF-8 e UTF-16LE, senza distinguere le maiuscole |
| `4:*` `W:8` | Qualsiasi valore di quel tipo, 8 byte qualsiasi |
| `4R:1-50` | Valore in un intervallo |
| `4P:100` | Aggiunge alla tabella solo i valori segnati con `P`. Senza segni li aggiunge tutti |
| `BA:4` | Allineamento del gruppo, 4 se non indicato |
| `BS:64` `OOO:` | Valori in qualsiasi ordine entro 64 byte. `OOO:A` solo in posizioni allineate |

**Successiva** accetta un altro gruppo con la stessa dimensione e lo stesso allineamento. I puntatori (`P:`) e i tipi personalizzati non sono supportati.

### Memoria e limiti

La ricerca ordinaria legge le mappature scrivibili, comprese `rwxp` e `rw-s`. Il visualizzatore, i valori monitorati e la ricerca per intervallo ammettono anche `r--p` e `r-xp`. Restano esclusi i percorsi sotto `/dev/`. Per una scansione iniziale con valore sconosciuto che supera il limite scelto, il motore consulta `pagemap` e salta solo le pagine anonime private assenti sia dalla RAM sia dallo swap. Conteggia i byte saltati e applica il limite alle pagine rimaste, incluse tutte le mappature ammesse condivise o associate a file. Il limite predefinito è di 512 MiB e arriva a 4096 MiB. Con più di un milione di candidati affina la ricerca per vedere le singole righe.

## Scansione puntatori

L’indirizzo di un valore di solito cambia a ogni avvio del gioco. La scansione puntatori cerca catene che partono da un punto fisso del programma e arrivano al valore.

1. Trova il valore con lo scanner. Fai clic destro e scegli **Trova puntatori all’indirizzo**, oppure apri **Scansione puntatori** nello scanner.
2. Parti dalla profondità e dall’offset massimo predefiniti. Aumentali se non trovi nulla di utile. In questa finestra indirizzi e offset sono esadecimali.
3. Riavvia il gioco, ritrova il valore e ricontrolla le catene con il nuovo indirizzo. Restano solo quelle ancora valide. Ripeti se sono molte.
4. Aggiungi una catena alla tabella.

Vengono prima le catene con partenza fissa, poi le più corte e quelle con offset più piccoli. **Controlla ogni byte** serve se i puntatori possono trovarsi in posizioni non allineate. Un avviso segnala i risultati parziali: una ricerca parziale senza risultati può aver saltato catene valide. I limiti sono nel [riferimento](RIFERIMENTO.md#scansione-puntatori).

## Dalla scansione alla tabella

- Il doppio clic su un risultato lo aggiunge alla tabella. Per aggiungerne molti spunta una casella e usa **Maiusc+clic** su un’altra. **Tutti** seleziona fino a 256 risultati. Poi scegli **Aggiungi selezione** e **Ctrl+G** per raggruppare le nuove voci.
- **Aggiungi** sopra l’elenco inserisce un indirizzo a mano. Il prefisso `0x` è facoltativo.
- I valori delle righe visibili si aggiornano una volta al secondo. **Monitora valore** continua a leggere una riga anche quando esce dalla vista, fino a 256 voci.
- La casella di una riga blocca un valore o attiva uno script.
- In **Tipo**, oltre ai numeri e ai testi, una voce può essere **Array di byte**, **Binario** o **Puntatore**, e può avere un menu a tendina di valori.
- **Ctrl+S** salva sempre in un file nuovo. I file esistenti non vengono mai sovrascritti. Processo e valori letti non finiscono nella tabella.

### Come scrivere un indirizzo

| Espressione | Significato |
| --- | --- |
| `1234ABCD` o `0x1234ABCD` | Indirizzo esadecimale |
| `"gioco.exe"+100` | Inizio del modulo più 100 esadecimale |
| `player+10-4` | Simbolo della tabella, di uno script o associato a mano, con offset |
| `[[base]+8]-20` | Legge il puntatore in `base`, aggiunge 8, legge il puntatore successivo, sottrae 20 |
| `+10` o `-18` | Distanza dalla voce superiore che ha un indirizzo |

I numeri sono esadecimali. Usa `#` per il decimale. Metti tra virgolette i nomi di modulo con spazi o trattini. Se un nome è normalmente fornito da uno script, puoi scrivere l’indirizzo in **Simbolo di sessione** e premere **Associa**. L’associazione vale fino alla disconnessione e non viene salvata.

## Tipo e puntatori di una voce

Seleziona una voce e premi **Ctrl+E**, oppure **Tipo e puntatore** nei **Dettagli**.

1. Scegli il tipo. Per i testi indica la lunghezza.
2. Scrivi l’espressione di base. Usa **Aggiungi offset** per ogni lettura di puntatore, nell’ordine in cui si seguono partendo dalla base. **Su**, **Giù** e **Rimuovi** correggono la catena.
3. Controlla l’anteprima. Con base `player` e passi `8` e `-20` mostra `[[player]+8]-20`. I Dettagli e il file CT elencano gli offset nell’ordine inverso, quello di Cheat Engine.
4. **Applica** salva la modifica nella tabella aperta, **Ctrl+Z** la annulla.

La modifica cambia il modo in cui la voce viene letta e non scrive nel gioco. Gruppi, script e tipi non supportati non hanno questo editor.

## Browser memoria

Apri il browser con **Browser memoria** nella barra di sessione, con **Ctrl+M** o dal menu contestuale di una riga. Senza un indirizzo selezionato si apre su un punto leggibile del gioco.

- Inserisci un indirizzo esadecimale e premi **Vai**. La pagina iniziale è di 4 KiB. Puoi scegliere da 1 a 64 KiB, scorrere le righe o cambiare pagina. **Offset** indica la distanza esadecimale con segno dall’indirizzo di partenza. I byte illeggibili appaiono come `??`.
- Scegli un byte nella griglia esadecimale o ASCII. Un clic nella colonna dell’indirizzo seleziona il primo byte della riga. Cambia tipo per vedere l’anteprima. Usa **Copia indirizzo** oppure **Ctrl+C** con la griglia attiva.
- **Aggiungi alla tabella** salva l’indirizzo assoluto, il tipo e la lunghezza dell’anteprima. Con **Aggiungi come…** o un doppio clic sul byte puoi indicare descrizione, tipo e lunghezza del testo. Il browser resta aperto per altre aggiunte. Per conservare una catena di puntatori usa invece lo scanner puntatori.
- Le scritture richiedono **Abilita scritture** sul processo collegato. Con **F2** modifichi un byte esadecimale. Per un numero o una stringa usa il campo **Valore**. Conferma con **Invio** o con il pulsante di scrittura corrispondente. **Esc** ripristina il campo in modifica. Il testo è limitato alla lunghezza dell’anteprima, al massimo 16 byte. Per un campo più lungo imposta la dimensione in tabella.
- Nella barra superiore passa tra **Esadecimale** e **Disassemblaggio** per decodificare istruzioni x86/x86-64 in modo asincrono dall’indirizzo corrente (`Indirizzo`, `Byte`, `Istruzione`, `Destinazione / Simbolo`). Seleziona una riga per usare **Copia istruzione**, **Copia byte**, **Segui destinazione** (con cronologia **Indietro**), **Sostituisci con NOP** o **Assembla** quando le scritture sono abilitate, anche nelle pagine di codice in sola lettura (`r-xp`). Un’istruzione più lunga dell’originale viene rifiutata.
  - Passa il puntatore sulla riga per leggere l’istruzione completa. Il disassemblatore attraversa le regioni leggibili contigue e si ferma al primo intervallo inaccessibile. Una riga `db` rossa indica un byte non valido (`valid: false` in JSONL). Non puoi sostituirlo con NOP. Le istruzioni incomplete alla fine della lettura vengono omesse.
  - **Pagina prima** torna all’inizio di una pagina già decodificata. **Indietro** resta disponibile anche se la lettura fallisce. **Modifica valore** nello scanner apre il campo del valore in modalità **Esadecimale**.
  - Prima della scrittura, il visualizzatore ricontrolla i byte selezionati. Se sono cambiati, aggiorna la vista e chiede di selezionare di nuovo l’istruzione. Il controllo non è atomico. La pausa sospende solo il campionamento e il processo può ancora modificare la memoria.

### Dissezione strutture

Dal menu contestuale di una riga risolta o dal Browser memoria scegli **Disseziona struttura**. La finestra riconosce i tipi dei campi, espande i puntatori fino a 4 livelli, confronta fino a 4 indirizzi affiancati, permette di modificare i valori e aggiunge campi o catene di puntatori alla tabella.

## Trovare il codice che usa un valore

Fai clic destro su un risultato, oppure su una voce risolta e poi su **Memoria**, e scegli **Trova cosa scrive a questo indirizzo** o **Trova cosa accede a questo indirizzo**. Poi fai cambiare il valore nel gioco. La finestra **Watchpoint hardware** elenca le istruzioni che hanno usato l’indirizzo, con il modulo e i **Registri** di quel momento. **Apri nel disassemblatore** mostra il codice intorno. Chiudere la finestra, disconnettersi o cambiare processo rimuove il watchpoint.

Funziona su tutti i thread, anche nuovi, e usa i registri di debug del processore (`DR0–DR3`): il codice del gioco non cambia. Gli script Lua possono usarne fino a quattro insieme con `debug_setBreakpoint`.

- **Trova a quali indirizzi accede questa istruzione** è nel menu contestuale di un evento del watchpoint o di una riga del disassemblatore. Ogni indirizzo usato dall’istruzione diventa una riga con conteggio, valore del registro base e valore attuale. È attiva una sola finestra di watchpoint alla volta: avviarne una ferma l’altra. `lea` e `nop` non accedono alla memoria e le istruzioni gather o scatter usano più indirizzi insieme, quindi vengono rifiutate.
- Seleziona fino a quattro righe e scegli **Disseziona struttura** per confrontarle affiancate. **Usa base** parte dal registro base invece che dal campo.
- Per distinguere il giocatore dai nemici, segna le righe come **Gruppo 1** e **Gruppo 2** e scegli **Cerca differenze**. Se segni un solo gruppo, le altre righe formano l’altro. La finestra elenca registri e campi che separano i gruppi e propone un `cmp` da incollare in uno script. Segna almeno due righe per gruppo: con una sola quasi ogni differenza sembra costante. Un avviso segnala le strutture illeggibili o più corte della dimensione scelta.
- **Template iniezione AOB** e **Template iniezione codice**, negli stessi menu, aprono nell’editor uno script già pronto. Il tuo codice va sotto `newmem:`. Ogni template registra un nome proprio, ad esempio `INJECT_game_1A2B`, quindi più template possono essere attivi insieme. Se non esiste una firma univoca, lo script usa l’indirizzo fisso con un `assert` e lo indica in un commento. Un’istruzione a meno di cinque byte dalla fine della funzione viene rifiutata, perché il salto sovrascriverebbe la funzione successiva.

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

## Script di una tabella

Aprire una tabella non avvia mai i suoi script e il collegamento parte sempre in sola lettura. **Esegui solo script di cui ti fidi.** I limiti imposti agli script non proteggono da una tabella ostile.

1. Collega il gioco e salva la partita.
2. Fai clic sulla casella dello script. Se serve, una finestra chiede di abilitare le scritture e consentire gli script. Nulla parte prima della conferma.
3. Togli la spunta per fermare lo script. La parte `[DISABLE]` ripristina il codice del gioco.

- **Modifica script** (**Ctrl+E** su uno script), **Organizza → Nuovo script** e **Modifica Table Lua** aprono l’editor con controllo della sintassi.
- I gruppi possono attivare, disattivare e nascondere i figli come in Cheat Engine. Se uno fallisce, quelli appena avviati si fermano in ordine inverso.
- Gli script Lua e misti condividono un solo motore Lua 5.3 per gioco e tabella. Variabili, funzioni e timer `createTimer` restano attivi mentre accendi e spegni gli script, anche a finestra minimizzata.
- Le finestre e le domande di uno script (`createForm`, `inputQuery`, `messageDialog`, `showSelectionList`) compaiono come finestre vere. Il testo stampato è in **Output Lua**, nei **Dettagli**.
- `writeToClipboard` copia testo negli appunti di sistema. A ogni chiamata di `readFromClipboard` si apre un campo vuoto. Usa **Incolla** o **Ctrl+V**, controlla il testo e premi **Condividi**. **Annulla** restituisce una stringa vuota.
- Disconnessione, cambio processo, ritorno alla sola lettura, revoca di **Consenti script** e ricaricamento della tabella chiudono il motore Lua, riavviano un gioco in pausa e tolgono i watchpoint.

Quando uno script autorizzato registra un simbolo, la GUI monitora in sola lettura le righe che lo usano, fino al limite complessivo di 256 voci. Tipo e offset provengono dalla tabella. Le associazioni manuali hanno la precedenza. Se cambia l’indirizzo, la GUI aggiorna i valori senza riavviare il monitoraggio interrotto dall’utente. Quando il simbolo viene rimosso o la sessione termina, le relative voci automatiche smettono di essere monitorate.

Le spunte seguono anche le modifiche avviate da Lua e dai timer. Se un’attivazione fallisce, la VM esegue `[DISABLE]` per ogni altra voce appena attivata, dalla più recente, poi ne chiude i timer. Se il `[DISABLE]` di una voce fallisce, la sua spunta resta. Le modifiche della voce fallita possono persistere. Prima di aprire un’altra tabella, cambiare progetto o processo, disconnetterti, passare alla sola lettura o chiudere la finestra, Cheat Star propone di disattivare le voci ancora attive. Se vuoi eseguire i blocchi `[DISABLE]`, disattiva le voci prima di revocare **Consenti script**. La revoca chiude la VM senza eseguire altro codice della tabella e segnala le voci rimaste attive.

Funzioni Lua e comandi Auto Assembler sono descritti nel [riferimento](RIFERIMENTO.md#lua-su-un-gioco-in-esecuzione).

### Errori Lua e profiler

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

## Scorciatoie nel gioco

Fai clic destro su una voce o premi **Scorciatoie** nei **Dettagli** per registrare una combinazione di tasti. Può attivare o disattivare una voce, oppure impostare, aumentare o diminuire un valore.

Le scorciatoie restano inattive finché non abiliti **Scorciatoie** nella barra di sessione, con le scritture abilitate. Poi funzionano anche a finestra minimizzata o coperta dal gioco, e si sospendono mentre scrivi nei campi di Cheat Star. Uno script che chiede un dato attende che tu riapra la finestra.

Su Wayland, fuori dalla finestra di Cheat Star, serve l’accesso in lettura a `/dev/input/event*`: in molte distribuzioni significa appartenere al gruppo `input`. Quel gruppo può leggere ogni tasto premuto, in tutti i programmi. Su X11 non servono altri permessi.

## Organizzare una tabella

Usa **Organizza** sopra l’elenco oppure il menu contestuale di una riga selezionata.

| Azione | Come |
| --- | --- |
| Selezionare più righe | **Ctrl+clic** aggiunge o toglie una riga, **Maiusc+clic** estende, **Ctrl+A** seleziona tutte le righe visibili |
| Scorrere | Frecce, **Pag su**, **Pag giù**, **Inizio** e **Fine**, con **Maiusc** per estendere. **Sinistra** e **Destra** chiudono e aprono un gruppo |
| Attivare o disattivare | **Spazio** |
| Duplicare | **Ctrl+D**. Ogni copia riceve un nuovo ID |
| Raggruppare | **Ctrl+G** racchiude la selezione. **Nuovo gruppo** crea un gruppo vuoto |
| Riordinare | **Alt+Su** e **Alt+Giù** |
| Cambiare gruppo | **Sposta in**, poi un gruppo o **Livello principale** |
| Annullare | **Ctrl+Z** o **Annulla modifica**, fino a 64 modifiche |

- La barra sotto l’elenco agisce su tutte le righe selezionate: **Attiva**, **Disattiva**, **Modifica valori…**, **Gruppo**, **Duplica**, **Elimina**. Anche un clic sulla casella di una riga selezionata vale per tutte.
- Gli script partono uno alla volta dall’alto e si fermano in ordine inverso. Se uno non riesce, gli altri proseguono e un messaggio lo indica.
- Disattiva gli script prima di eliminarli. Finché uno script è attivo, **Ctrl+Z** non annulla le sue modifiche.
- Un gruppo porta con sé tutto il suo contenuto, anche nascosto.
- Un indirizzo relativo dipende dalla voce superiore: se la sposti in un altro gruppo può cambiare significato.

## Tabelle per un’altra versione del gioco

Prima di attivare uno script con indirizzi fissi, Cheat Star confronta il codice del gioco con le istruzioni originali indicate dallo script (`[DISABLE]` e `assert`). Se non coincidono non scrive nulla e mostra le differenze. **Cerca i nuovi indirizzi**, oppure **Organizza → Ripara per questa versione del gioco…**, ritrova il codice spostato e propone le correzioni: quelle certe sono già selezionate, quelle probabili le scegli tu. Il file cambia solo quando salvi una copia. Cerca anche i puntatori (per esempio Salute): carica prima una partita, perché nel menu iniziale di solito non portano a nulla, e confronta il valore mostrato con quello del gioco. I modelli `aobscan` non si riparano. Da terminale: `cheat-star --repair-table tabella.CT --pid PID` oppure `--exe GIOCO.exe`, con `--output NUOVA.CT` per salvare. Chiudere la finestra interrompe la ricerca.

## Velocità del gioco

**Velocità** nella ricerca valori accelera o rallenta gli orologi del gioco (da 0 a 1000×). Funziona con i giochi Windows a 64 e 32 bit sotto Wine e Proton e richiede le scritture abilitate. In Lua usa `speedhack_setSpeed(2)`, in una sessione da terminale `{"op":"speed","speed":2,"allow_code_patch":true}`. I giochi che misurano il tempo in altro modo, per esempio con `rdtsc`, non reagiscono. Riporta la velocità a 1 prima di scollegarti. Non usarla nei giochi online.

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

## Controllare la compatibilità

Premi **Ctrl+I** o scegli **Compatibilità** nella barra di stato. Il rapporto analizza la tabella aperta, comprese le modifiche non salvate, senza collegarsi al gioco e senza eseguire script.

| Filtro | Significato |
| --- | --- |
| Autonome | Tipo e indirizzo si ricavano dalla sola tabella. L’indirizzo può comunque essere illeggibile |
| Esterne | Serve un modulo del gioco o un simbolo, di solito registrato da uno script |
| Non supportate | Tipo o espressione non interpretabili. Passa il puntatore per leggere il motivo |
| Script | Voci con uno script |
| Gruppi | Contenitori di altre voci |
| Attive | Voci monitorate che hanno già un valore |

- Fai clic su una riga per trovarla nella tabella.
- **Auto Assembler** elenca i nomi dichiarati dagli script. Seleziona un nome per vedere quali script lo dichiarano e quali voci lo usano. Il numero dopo **L** è la riga nello script.
- **Verifica voce** nei **Dettagli** controlla una sola voce.

### Esplorare le dipendenze senza un gioco

Scegli **Esplora l’esempio**, premi **Ctrl+I** e apri **Grafo**. Il percorso **Lua della tabella → #11 → Energy** mostra un riferimento esplicito a una voce. Clicca sul riquadro di sinistra per leggere lo script, su quello di destra per aprire la voce. Puoi cambiare destinazione con **Indietro**, **Avanti** o il menu centrale. Nella scheda **Lua** puoi cercare anche il nome di una funzione o il numero di riga. I collegamenti sono ricavati dal testo e gli script restano inattivi.

## Schermata iniziale e preferenze

La schermata iniziale si apre in italiano se è la lingua del sistema, altrimenti in inglese. In **Preferenze** puoi scegliere **Automatica**, **English** o **Italiano**. Puoi aprire o creare una tabella, avviare lo scanner o esplorare l’esempio. Con **Area di lavoro** o **Esc** passi all’editor vuoto. Per saltare questa schermata agli avvii successivi, togli la spunta a **Mostra la schermata iniziale all’avvio**. Puoi riattivarla in **Preferenze**.

Usa **⚙** o **Ctrl+,** per aprire **Preferenze** e cambiare lingua, regolare il limite delle istantanee o ripristinare la disposizione dei pannelli. Dal menu **Recenti** puoi riaprire una tabella, rimuoverla dall’elenco con **×** o svuotare la lista. Disattivando **Ricorda le tabelle recenti** si cancellano anche i percorsi già memorizzati. I file restano sul disco.

## Un progetto per ogni gioco

Premi **Ctrl+P**, scrivi il nome del gioco e scegli **Crea progetto**. Se parti senza un progetto attivo, la tabella e la scansione rimangono aperte. Usa **Collega tabella aperta** oppure **Sfoglia…** per aggiungere un collegamento. In **Filtro processo** puoi inserire un nome da cercare. La scelta del processo resta manuale.

Al riavvio scegli un gioco in **Progetti recenti** per vedere le sue tabelle. Clicca su un file per aprirlo nel progetto oppure su **Apri progetto** per partire senza tabella. **Senza progetto** mostra i file recenti generali. Le quattro azioni in alto e i file trascinati nella finestra usano sempre l’area di lavoro generale. Ritroverai le opzioni dello scanner, la disposizione dei pannelli e fino a dieci file recenti per gioco. Svuotare i recenti mantiene i collegamenti. Eliminare il progetto lascia i file sul disco.

Prima di cambiare progetto salva una copia delle modifiche che vuoi conservare. Se tenti di cambiare con modifiche in sospeso, puoi annullare il cambio o scartarle. Il cambio chiude la tabella, scollega il processo e cancella i risultati delle scansioni.

## Libreria tabelle

Apri **Libreria** o premi **Ctrl+B** dalla schermata iniziale o dall’editor. Troverai anche le tabelle collegate ai progetti. Con **Importa file…** puoi selezionare più file. **Importa cartella…** cerca i file `.CT` anche nelle sottocartelle, ignorando i collegamenti simbolici. I file restano dove sono. Importa di nuovo la cartella per aggiungere file nuovi.

1. Cerca un file, un progetto o una voce, per esempio `gold`. **Ctrl+F** riporta il cursore nella ricerca. Seleziona un risultato per leggere i conteggi di compatibilità e vedere fino a tre voci trovate. Gli script restano inattivi.
2. Usa la stella per salvare una tabella nelle **Preferite**. Con **Duplicati** puoi confrontare i percorsi di copie identiche. **Errori** mostra le tabelle mancanti o illeggibili. Dopo una modifica esterna scegli **Aggiorna**.
3. **Apri tabella** mantiene il progetto attivo. **Collega al progetto** aggiunge un collegamento al gioco corrente. **Rimuovi dalla libreria** cancella l’importazione e la preferenza, lasciando intatti i file e i collegamenti ai progetti. Per rimuovere un collegamento usa **Ctrl+P**.

## Confrontare due versioni di una tabella

1. Premi **Ctrl+B**, seleziona la versione precedente (A) e scegli **Confronta…**. Seleziona la nuova versione (B) nell’elenco oppure usa **Sfoglia…** per sceglierla dal disco senza importarla.
2. Filtra per **Aggiunte**, **Rimosse** o **Modificate**. Seleziona una voce per leggere i valori di A e B. **Ctrl+F** cerca nelle differenze. **Scambia** inverte la direzione del confronto. **Tabella** raccoglie le modifiche generali come lo script Lua.
3. Controlla **Da verificare** per gli abbinamenti incerti. Ogni voce dubbia di A o B compare separatamente. Il confronto usa prima gli ID univoci e poi i nomi univoci nello stesso gruppo. Un ID riutilizzato può riferirsi a una voce diversa.

Il confronto legge i due file salvati e lascia intatte le modifiche aperte nell’editor. Per confrontare una modifica in corso, salvala prima come copia. Non vengono eseguiti script. I valori lunghi mostrano un estratto attorno alla prima differenza. Da terminale `cheat-star --compare-tables prima.CT dopo.CT` produce lo stesso confronto in JSON e `cheat-star --check-table tabella.CT` controlla una tabella senza aprire l’interfaccia.
