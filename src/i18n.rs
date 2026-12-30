//! Only application UI strings are translated. CT data and process names stay verbatim.
use std::cell::Cell;
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    English,
    Italian,
}
thread_local! {static LANGUAGE:Cell<Language>=const{Cell::new(Language::English)};}
pub fn with_language<R>(lang: Language, draw: impl FnOnce() -> R) -> R {
    let old = LANGUAGE.replace(lang);
    let result = draw();
    LANGUAGE.set(old);
    result
}
pub fn italian() -> bool {
    LANGUAGE.get() == Language::Italian
}
macro_rules! localized_format {
    ($en:literal, $it:literal $(,$arg:expr)* $(,)?) => {
        if crate::desktop::i18n::italian(){format!($it $(,$arg)*)}else{format!($en $(,$arg)*)}
    };
}

pub fn tr(s: &str) -> &str {
    if !italian() {
        return s;
    }
    match s {
        "Unsupported image operation at line" => {
            "Operazione non supportata sull’immagine alla riga"
        }
        "No readable mappings" => "Nessuna regione leggibile",
        "No writable regions" => "Nessuna regione scrivibile",
        "Session is read-only. Enable writes explicitly." => {
            "Sessione in sola lettura. Abilita esplicitamente le scritture."
        }
        "Permission denied reading game memory" => "Accesso alla memoria negato",
        "Game no longer available" => "Processo terminato",
        "Process changed. Select the game again." => {
            "Il processo è cambiato. Selezionalo di nuovo."
        }
        "Scan cancelled" => "Scansione annullata",
        "Writable" => "Scrivibile",
        "Off" => "Spento",
        "AI agent" => "Agente AI",
        "Let an AI agent such as Claude Code work in this window, on the open game and table." => {
            "Consenti a un agente AI, come Claude Code, di lavorare in questa finestra, sul gioco e sulla tabella aperti."
        }
        "Only read the game" => "Può solo leggere il gioco",
        "Can change the game" => "Può modificare il gioco",
        "The agent can write values and run scripts. Save your game first." => {
            "L’agente può scrivere valori ed eseguire script. Prima salva la partita."
        }
        "What it reads goes to the provider of the AI model." => {
            "Ciò che legge arriva al fornitore del modello AI."
        }
        "Copy setup for Claude Code" => "Copia configurazione per Claude Code",
        "Needed once. Paste the command into a terminal." => {
            "Serve una volta sola. Incolla il comando in un terminale."
        }
        "AI agent can change the game" => "L’agente AI può modificare il gioco",
        "AI agent only reads the game" => "L’agente AI legge soltanto il gioco",
        "Last:" => "Ultimo:",
        "Connected" => "Collegato",
        "Waiting for an agent" => "In attesa di un agente",
        "Disconnect the agent. Active scripts and frozen values stay as they are." => {
            "Scollega l’agente. Gli script attivi e i valori bloccati restano come sono."
        }
        "Attaching…" => "Collegamento…",
        "Enable writes" => "Abilita scritture",
        "Switch to read-only" => "Torna a sola lettura",
        "Re-attach read-only and stop active freezes" => {
            "Ricollega in sola lettura e interrompi i blocchi attivi"
        }
        "Re-attach with write access to edit or freeze live values" => {
            "Ricollega in scrittura per modificare o bloccare i valori attivi"
        }
        "Unfreeze all" => "Sblocca tutto",
        "Write" => "Scrivi",
        "Freeze" => "Blocca",
        "Freeze value" => "Blocca valore",
        "Unfreeze" => "Sblocca",
        "New value" => "Nuovo valore",
        "Enable writes on the connected process first" => {
            "Abilita prima le scritture sul processo collegato"
        }
        "Allow scripts" => "Consenti script",
        "Allow executing Auto Assembler and Lua scripts on the connected process" => {
            "Consenti l’esecuzione di script Auto Assembler e Lua sul processo collegato"
        }
        "Click to enable writes and allow scripts on the connected process" => {
            "Clicca per abilitare le scritture e consentire gli script sul processo collegato"
        }
        "Click to select a process and activate" => "Clicca per selezionare un processo e attivare",
        "Click to enable scripts and activate" => "Clicca per abilitare gli script e attivare",
        "Enable writes and scripts?" => "Abilitare scritture e script?",
        "Enable scripts?" => "Abilitare gli script?",
        "Enable writes?" => "Abilitare le scritture?",
        "Enable & activate" => "Abilita e attiva",
        "Enable writes & scripts" => "Abilita scritture e script",
        "Enable writes & edit" => "Abilita scritture e modifica",
        "Enable writes & freeze" => "Abilita scritture e blocca",
        "Double-click to change value" => "Doppio clic per modificare il valore",
        "Reconnect" => "Riconnetti",
        "Retry attaching to the selected process" => "Riprova a collegarti al processo selezionato",
        "Scripts enabled" => "Script abilitati",
        "Read-only session" => "Sessione in sola lettura",
        "Running script…" => "Esecuzione script…",
        "Script execution in progress" => "Esecuzione di uno script in corso",
        "Could not start script worker" => "Impossibile avviare il worker degli script",
        "Script worker stopped unexpectedly" => {
            "Il worker degli script si è interrotto in modo imprevisto"
        }
        "Connect a process in Scanner first" => "Collega prima un processo nello scanner",
        "Enable Allow scripts in the Inspector first" => {
            "Abilita prima Consenti script nei Dettagli"
        }
        "Activate script" => "Attiva script",
        "Deactivate script" => "Disattiva script",
        "Activate" => "Attiva",
        "Deactivate" => "Disattiva",
        "Running…" => "In esecuzione…",
        "Error" => "Errore",
        "1 script active" => "1 script attivo",
        "Script error" => "Errore script",
        "Leads to a value" => "Porta a un valore",
        "Probably found: compare the value with the game" => {
            "Probabile: confronta il valore con il gioco"
        }
        "Not found: load a saved game and search again" => {
            "Non trovato: carica una partita e cerca di nuovo"
        }
        "Cannot be checked: there is no pointer to follow" => {
            "Non verificabile: non c’è un puntatore da seguire"
        }
        "Already right for this version" => "Già giusto per questa versione",
        "Found" => "Trovato",
        "Probably found: several places have the same code" => {
            "Probabile: più punti hanno lo stesso codice"
        }
        "Not found" => "Non trovato",
        "Found, but the game’s code has changed there" => {
            "Trovato, ma lì il codice del gioco è cambiato"
        }
        "Cannot be checked: the original code is not known" => {
            "Non verificabile: il codice originale non è noto"
        }
        "Repair the table for this version" => "Ripara la tabella per questa versione",
        "Looking for the original code in the game…" => "Cerco il codice originale nel gioco…",
        "The search stopped unexpectedly" => "La ricerca si è interrotta in modo imprevisto",
        "Made for another version of the game?" => "Fatto per un’altra versione del gioco?",
        "Script expects" => "Lo script si aspetta",
        "Game has" => "Il gioco ha",
        "Look for the new addresses" => "Cerca i nuovi indirizzi",
        "Activate anyway" => "Attiva comunque",
        "Nothing here uses a fixed address in this game, so there is nothing to repair." => {
            "Nessuna voce usa un indirizzo fisso di questo gioco, quindi non c’è nulla da riparare."
        }
        "Choose what to update. Your file does not change until you save a copy." => {
            "Scegli cosa aggiornare. Il tuo file non cambia finché non salvi una copia."
        }
        "Deactivate the active scripts first." => "Prima disattiva gli script attivi.",
        "Repair for this game version…" => "Ripara per questa versione del gioco…",
        "Find where the scripts and pointers of this table lead in this game" => {
            "Trova dove portano in questo gioco gli script e i puntatori della tabella"
        }
        "Select a process first" => "Prima seleziona un processo",
        "Not activated: made for another version of the game" => {
            "Non attivato: fatto per un’altra versione del gioco"
        }
        "Copy error" => "Copia errore",
        "Lua profiler" => "Profiler Lua",
        "Copy JSON" => "Copia JSON",
        "Export JSON" => "Esporta JSON",
        "Latest command" => "Ultimo comando",
        "Timers" => "Timer",
        "Initialization" => "Inizializzazione",
        "Cancelled" => "Annullato",
        "Instruction limit" => "Limite di istruzioni",
        "Time limit" => "Tempo scaduto",
        "Profile saved" => "Profilo salvato",
        "CPU user" => "CPU utente",
        "Execution wall time" => "Tempo reale di esecuzione",
        "Preparation" => "Preparazione",
        "Memory search" => "Ricerca in memoria",
        "Dialog wait" => "Attesa dialoghi",
        "Total" => "Totale",
        "Mean" => "Media",
        "Inclusive times in ms. Percentages use execution wall time." => {
            "Tempi inclusivi in ms. Percentuali sul tempo reale di esecuzione."
        }
        "μ = mean in ms · % of execution wall time" => {
            "μ = media in ms · % sul tempo reale di esecuzione"
        }
        "Native API timings" => "Tempi API native",
        "API | calls | total ms | max ms" => "API | chiamate | totale ms | max ms",
        "Lua stack trace" => "Traccia delle chiamate Lua",
        "Script input" => "Input script",
        "Session ended without running [DISABLE]. Script effects may remain." => {
            "Sessione chiusa senza eseguire [DISABLE]. Gli effetti dello script potrebbero persistere."
        }
        "Share text with Lua" => "Condividi testo con Lua",
        "Paste only the text you want to share with this script." => {
            "Incolla solo il testo che vuoi condividere con questo script."
        }
        "Text exceeds 1 MiB" => "Il testo supera 1 MiB",
        "Paste" => "Incolla",
        "Share" => "Condividi",
        "Script message" => "Messaggio script",
        "Warning" => "Avviso",
        "Confirm" => "Conferma",
        "Select item" => "Seleziona elemento",
        "OK" => "OK",
        "Yes" => "Sì",
        "No" => "No",
        "Abort" => "Interrompi",
        "Retry" => "Riprova",
        "Ignore" => "Ignora",
        "No to all" => "No a tutti",
        "Yes to all" => "Sì a tutti",
        "Help" => "Aiuto",
        "Lua output" => "Output Lua",
        "Timer error" => "Errore timer",
        "1 timer" => "1 timer",
        "No items to select." => "Nessun elemento da selezionare.",
        "Table structure changed while scripts are active; deactivate active scripts to reload Lua" => {
            "La struttura della tabella è cambiata con script attivi; disattiva gli script attivi per ricaricare Lua"
        }
        "Activates children" => "Attiva figli",
        "Deactivates children" => "Disattiva figli",
        "Hides children when inactive" => "Nasconde i figli se inattivo",
        "Always hides children" => "Nasconde sempre i figli",
        "Enter a value first" => "Inserisci prima un valore",
        "Enter or watch a value first" => "Inserisci o monitora prima un valore",
        "Byte" => "Byte",
        "Write byte" => "Scrivi byte",
        "Write value" => "Scrivi valore",
        "Typed value" => "Valore tipizzato",
        "Expected hexadecimal byte" => "Inserisci un byte esadecimale",
        "Expected hexadecimal byte pairs" => "Inserisci coppie di cifre esadecimali",
        "Expected at least one byte" => "Inserisci almeno un byte",
        "Hexadecimal input requires an integer record" => {
            "L’input esadecimale richiede un tipo intero"
        }
        "Invalid hexadecimal value" => "Valore esadecimale non valido",
        "Hexadecimal value exceeds record width" => {
            "Il valore esadecimale supera la dimensione della voce"
        }
        "Text value cannot contain embedded NUL" => {
            "Il testo non può contenere caratteri NUL interni"
        }
        "Freeze limit reached" => "Limite di valori bloccati raggiunto",
        "Freezer is stopped" => "Blocco valori interrotto",
        "No populated pages" => "Nessuna pagina presente o in swap",
        "Offline scan work limit exceeded" => "Limite di lavoro della ricerca superato",
        "Offline scan exceeds 16384 results" => "La ricerca supera 16384 risultati",
        "Keep the original protection and alignment" => {
            "Mantieni protezione e allineamento della prima scansione"
        }
        "Refine the original target and interval" => {
            "Mantieni il processo e l’intervallo della prima scansione"
        }
        "Incomplete scan protection" => "Protezione di ricerca incompleta",
        "Conflicting scan protection" => "Protezioni di ricerca in conflitto",
        "Expected X, W or C protection flag" => "Usa X, W o C per la protezione",
        "Modules" => "Moduli",
        "Select module" => "Scegli modulo",
        "Regions" => "Regioni",
        "Select region" => "Scegli regione",
        "Protection" => "Protezione",
        "Any" => "Qualsiasi",
        "+X (code)" => "+X (codice)",
        "+X-W (code)" => "+X-W (codice)",
        "+W (writable)" => "+W (scrivibile)",
        "Custom" => "Personalizzata",
        "Sampling worker stopped" => "Lettura in background interrotta",
        "More than one million matches. Choose a less common value." => {
            "Più di un milione di risultati. Scegli un valore meno comune."
        }
        "Too many long text matches to keep. Choose a more specific string." => {
            "Troppi risultati lunghi da conservare. Scegli una sequenza più specifica."
        }
        "Values that lie next to each other in memory, as type:value.\n1 2 4 8 = integers · F D = floats · S SU = text · W = skip bytes\nR = range (4R:1-50) · P = add only these to the table (4P:100)\nBA:4 = alignment · BS:64 = block size · OOO: = any order" => {
            "Valori vicini in memoria, come tipo:valore.\n1 2 4 8 = interi · F D = decimali · S SU = testo · W = salta byte\nR = intervallo (4R:1-50) · P = aggiungi solo questi alla tabella (4P:100)\nBA:4 = allineamento · BS:64 = dimensione del blocco · OOO: = ordine qualsiasi"
        }
        "Speed" => "Velocità",
        "Speed of the game's clocks" => "Velocità degli orologi del gioco",
        "Enable writes to change the speed of the game." => {
            "Abilita le scritture per cambiare la velocità del gioco."
        }
        "Game classes" => "Classi del gioco",
        "Read classes" => "Leggi le classi",
        "For games made with Unity or another program that uses Mono or IL2CPP. Cheat Star starts a small helper thread in the game to read its classes." => {
            "Per i giochi fatti con Unity o con un altro programma che usa Mono o IL2CPP. Cheat Star avvia nel gioco un piccolo thread di servizio per leggerne le classi."
        }
        "Enable writes to read the classes of the game." => {
            "Abilita le scritture per leggere le classi del gioco."
        }
        "Find a class" => "Cerca una classe",
        "Fields" => "Campi",
        "Methods" => "Metodi",
        "Find objects" => "Trova oggetti",
        "No objects found" => "Nessun oggetto trovato",
        "Searches the memory for objects of exactly this class. Some may no longer be in use, and some games move them." => {
            "Cerca in memoria gli oggetti di questa esatta classe. Alcuni potrebbero non essere più in uso, e certi giochi li spostano."
        }
        "The game has not used this class yet." => "Il gioco non ha ancora usato questa classe.",
        "Find an object first." => "Trova prima un oggetto.",
        "Show the code" => "Mostra il codice",
        "Copy name for scripts" => "Copia il nome per gli script",
        "Search cancelled" => "Ricerca annullata",
        "This game does not use Mono or IL2CPP, or hides its functions" => {
            "Questo gioco non usa Mono o IL2CPP, oppure ne nasconde le funzioni"
        }
        "The game's runtime refused the helper thread" => {
            "Mono o IL2CPP ha rifiutato il thread di servizio"
        }
        "The method has no code" => "Il metodo non ha codice",
        "Too many objects of this class" => "Troppi oggetti di questa classe",
        "The game's class list is damaged" => "L’elenco delle classi del gioco è danneggiato",
        "The game's class data is damaged" => "I dati delle classi del gioco sono danneggiati",
        "The game's assembly list is damaged" => "L’elenco degli assembly del gioco è danneggiato",
        "The game could not create the thread" => "Il gioco non è riuscito a creare il thread",
        "the helper thread has ended" => "il thread di servizio è terminato",
        "the helper thread did not start" => "il thread di servizio non è partito",
        "the game does not answer. Resume it and try again" => {
            "il gioco non risponde. Riprendilo e riprova"
        }
        "Look in" => "Cerca in",
        "Code of the game" => "Codice del gioco",
        "Other parts" => "Altri componenti",
        "Unity and .NET" => "Unity e .NET",
        "Classes" => "Classi",
        "No class has this name here." => "Nessuna classe qui ha questo nome.",
        "Choose a class on the left to see its fields and methods." => {
            "Scegli una classe a sinistra per vederne campi e metodi."
        }
        "Based on" => "Deriva da",
        "Click a method to see its code. Right-click it to copy its address or its name for scripts." => {
            "Fai clic su un metodo per vederne il codice. Con il tasto destro copi l’indirizzo o il nome per gli script."
        }
        "Shared by the whole game" => "Unici per tutto il gioco",
        "In every object of this class" => "In ogni oggetto di questa classe",
        "The values appear when you choose an object." => {
            "I valori compaiono quando scegli un oggetto."
        }
        "Constants" => "Costanti",
        "Range scan" => "Ricerca per intervallo",
        "Pointer scan" => "Scansione puntatori",
        "Pointer scanner" => "Scanner puntatori",
        "Find pointers to address" => "Trova puntatori all’indirizzo",
        "Find what writes to this address" => "Trova cosa scrive a questo indirizzo",
        "Find what accesses this address" => "Trova cosa accede a questo indirizzo",
        "Find out what addresses this instruction accesses" => {
            "Trova a quali indirizzi accede questa istruzione"
        }
        "Find accessed addresses" => "Trova indirizzi acceduti",
        "Accessed addresses" => "Indirizzi acceduti",
        "Display" => "Formato",
        "Base" => "Base",
        "Use base" => "Usa base",
        "Waiting for instruction executions…" => "In attesa dell’esecuzione dell’istruzione…",
        "No accessed addresses recorded." => "Nessun indirizzo acceduto registrato.",
        "Address table truncated (unique address limit reached)." => {
            "Tabella indirizzi troncata (limite indirizzi univoci raggiunto)."
        }
        "Select up to 4 addresses (Ctrl+click / Shift+click) to compare structures side by side" => {
            "Seleziona fino a 4 indirizzi (Ctrl+clic / Maiusc+clic) per confrontare le strutture affiancate"
        }
        "Open Structure Dissect at the base register address instead of the field offset" => {
            "Apri Disseziona struttura sull’indirizzo del registro base invece che sull’offset del campo"
        }
        "Grp" => "Grp",
        "Group 1" => "Gruppo 1",
        "Group 2" => "Gruppo 2",
        "Mark as Group 1" => "Segna come Gruppo 1",
        "Mark as Group 2" => "Segna come Gruppo 2",
        "Clear group" => "Rimuovi gruppo",
        "Clear groups" => "Azzera gruppi",
        "Mark selected rows as Group 1 (e.g. player)" => {
            "Segna le righe selezionate come Gruppo 1 (es. giocatore)"
        }
        "Mark selected rows as Group 2 (e.g. enemies)" => {
            "Segna le righe selezionate come Gruppo 2 (es. nemici)"
        }
        "Scan for commonalities" => "Cerca differenze tra gruppi",
        "Mark at least one row as Group 1 (and optionally others as Group 2; unmarked rows are used as Group 2 automatically)" => {
            "Segna almeno una riga come Gruppo 1 (e opzionalmente altre come Gruppo 2; le righe non segnate entrano automaticamente nel Gruppo 2)"
        }
        "Commonality scanner" => "Scanner differenze tra gruppi",
        "Registers & pointers" => "Registri e puntatori",
        "Analyzing registers…" => "Analisi registri…",
        "Follow pointers" => "Segui puntatori",
        "Also compare offsets inside sub-structures pointed to at depth 2" => {
            "Confronta anche gli offset nelle sotto-strutture puntate (profondità 2)"
        }
        "Include disjoint" => "Includi disgiunti",
        "Also include offsets whose values do not overlap between groups even if not constant" => {
            "Includi anche offset i cui valori non si sovrappongono tra i gruppi pur non essendo costanti"
        }
        "Filter" => "Filtro",
        "Constant only" => "Solo costanti",
        "Constant" => "Costante",
        "G1 const" => "G1 cost.",
        "G2 const" => "G2 cost.",
        "Disjoint" => "Disgiunto",
        "Match" => "Esito",
        "Scanning structures…" => "Scansione strutture…",
        "No separating offsets found in this range. Try another register, larger size, or Follow pointers." => {
            "Nessun offset discriminante trovato in questo intervallo. Prova un altro registro, una dimensione maggiore o Segui puntatori."
        }
        "Select a pointer register (*) above and click Scan." => {
            "Seleziona un registro puntatore (*) sopra e clicca Scansiona."
        }
        "Invalid hexadecimal start offset" => "Offset iniziale esadecimale non valido",
        "Copy cmp" => "Copia cmp",
        "Needs a register as source and a constant value that fits in a cmp" => {
            "Serve un registro come sorgente e un valore costante adatto a un cmp"
        }
        "With a single item in a group almost every difference looks constant." => {
            "Con un solo elemento in un gruppo quasi ogni differenza sembra costante."
        }
        "Preparing injection template…" => "Preparazione del template di iniezione…",
        "No readable structure in one of the two groups" => {
            "Nessuna struttura leggibile in uno dei due gruppi"
        }
        "Dissect G1 vs G2" => "Disseziona G1 vs G2",
        "Open Structure Dissect comparing up to 2 Group 1 and 2 Group 2 base addresses side by side" => {
            "Apri Disseziona struttura confrontando fino a 2 indirizzi base del Gruppo 1 e 2 del Gruppo 2 affiancati"
        }
        "Browse G1 field" => "Esplora campo G1",
        "(truncated)" => "(troncato)",
        "AOB Injection" => "Iniezione AOB",
        "AOB Injection template" => "Template iniezione AOB",
        "Code Injection template" => "Template iniezione codice",
        "Generate a unique AOB Injection Auto Assembler template in the Script Editor" => {
            "Genera un template Auto Assembler con firma AOB univoca nell’Editor script"
        }
        "Hardware watchpoint" => "Watchpoint hardware",
        "Debugger" => "Debugger",
        "Breakpoint" => "Breakpoint",
        "Set breakpoint" => "Metti un breakpoint",
        "Pause the game when it reaches this instruction, and go on step by step" => {
            "Ferma il gioco quando raggiunge questa istruzione e procedi passo passo"
        }
        "Step into" => "Entra",
        "Step over" => "Passa oltre",
        "Step out" => "Esci dalla funzione",
        "Run to here" => "Esegui fin qui",
        "Continue" => "Continua",
        "Pause" => "Pausa",
        "Run until the current function returns · Shift+F8" => {
            "Esegui finché la funzione corrente non ritorna · Maiusc+F8"
        }
        "Run one instruction, and a called function as a whole · F8" => {
            "Esegui un’istruzione, e per intero la funzione chiamata · F8"
        }
        "Run one instruction, also into a called function · F7" => {
            "Esegui un’istruzione, entrando nella funzione chiamata · F7"
        }
        "Run until the selected instruction · F4" => "Esegui fino all’istruzione selezionata · F4",
        "Let the game run until the next breakpoint · F9" => {
            "Lascia andare il gioco fino al prossimo breakpoint · F9"
        }
        "Stop the game wherever it is" => "Ferma il gioco nel punto in cui si trova",
        "A step is running…" => "Passo in corso…",
        "The game is running" => "Il gioco è in esecuzione",
        "Paused at a breakpoint" => "In pausa a un breakpoint",
        "Paused" => "In pausa",
        "Add" => "Aggiungi",
        "The agent has paused the game" => "L’agente ha messo in pausa il gioco",
        "Remove this breakpoint" => "Togli questo breakpoint",
        "Enter a hexadecimal number" => "Inserisci un numero esadecimale",
        "The game pauses as a whole when it reaches a breakpoint. Do in it what makes the instruction run." => {
            "Quando raggiunge un breakpoint, il gioco si ferma per intero. Fai nel gioco ciò che esegue l’istruzione."
        }
        "Use a windowed game: a paused full-screen game may keep the mouse. Closing this window lets the game go on." => {
            "Usa il gioco in finestra: a schermo intero, in pausa, può trattenere il mouse. Chiudendo questa finestra il gioco riprende."
        }
        "Click to select. Double-click, or click at the left edge, to set or remove a breakpoint." => {
            "Clic per selezionare. Doppio clic, o clic sul bordo sinistro, per mettere o togliere un breakpoint."
        }
        "Click to change it. Changed ones are yellow." => {
            "Clic per modificarlo. Quelli cambiati sono gialli."
        }
        "Stack" => "Stack",
        "The debugger could not start" => "Impossibile avviare il debugger",
        "The debugger is open. Close it, or stop the AI agent that uses it" => {
            "Il debugger è aperto. Chiudilo, o ferma l’agente AI che lo usa"
        }
        "This thread cannot be stopped right now" => "Questo thread ora non può essere fermato",
        "Writes" => "Scritture",
        "Accesses" => "Accessi",
        "Execute" => "Esecuzione",
        "Active" => "Attivo",
        "Stopped" => "Fermato",
        "Stopping…" => "Arresto…",
        "Stop" => "Ferma",
        "Count" => "Conteggio",
        "Registers" => "Registri",
        "Open in Disassembly" => "Apri nel disassemblatore",
        "Waiting for matching instructions…" => "In attesa di istruzioni corrispondenti…",
        "No matching instructions recorded." => "Nessuna istruzione corrispondente registrata.",
        "Watchpoint worker stopped unexpectedly" => {
            "Il worker del watchpoint si è interrotto in modo imprevisto"
        }
        "Select a hit row to inspect registers." => {
            "Seleziona una riga per ispezionare i registri."
        }
        "Hit table truncated (unique RIP limit reached)." => {
            "Tabella risultati troncata (limite RIP univoci raggiunto)."
        }
        "Target (hex)" => "Destinazione (hex)",
        "Max depth" => "Profondità max",
        "Max offset (hex)" => "Offset max (hex)",
        "Static module roots only" => "Solo radici in moduli statici",
        "Scan" => "Scansiona",
        "Rescan" => "Riscansiona",
        "Copy" => "Copia",
        "Connect a process to scan or rescan pointers." => {
            "Collega un processo per scansionare o riscansionare i puntatori."
        }
        "Previous pointer results preserved across reconnect. Enter the new target and click Rescan." => {
            "I risultati precedenti restano disponibili dopo la riconnessione. Inserisci il nuovo indirizzo e scegli Riscansiona."
        }
        "No pointer paths found." => "Nessun percorso puntatore trovato.",
        "Check every byte" => "Controlla ogni byte",
        "Indexing pointers" => "Indicizzazione puntatori",
        "Search budget used" => "Limite di ricerca utilizzato",
        "Search budget exhausted" => "Limite di ricerca raggiunto, risultati parziali",
        "Max visits must be 1–16000000" => "Il limite di ricerca deve essere tra 1 e 16000000",
        "Results truncated" => "Risultati troncati",
        "Edge index truncated" => "Indice dei puntatori troncato",
        "Invalid target address" => "Indirizzo di destinazione non valido",
        "Max depth must be 1–7" => "La profondità massima deve essere tra 1 e 7",
        "Max offset exceeds 1 MiB" => "L’offset massimo supera 1 MiB",
        "Max results must be 1–100000" => {
            "Il numero massimo di risultati deve essere tra 1 e 100000"
        }
        "Max edges must be 1–8000000" => {
            "Il numero massimo di collegamenti deve essere tra 1 e 8000000"
        }
        "No pointer scan results" => "Nessun risultato della scansione puntatori",
        "Invalid hexadecimal offset" => "Inserisci un offset esadecimale",
        "Start (hex)" => "Inizio (hex)",
        "End (exclusive)" => "Fine (esclusa)",
        "Expected hexadecimal address" => "Inserisci un indirizzo esadecimale",
        "End must exceed start." => "La fine deve superare l’inizio.",
        "Open image…" => "Apri immagine…",
        "Unload" => "Rimuovi",
        "Use an image or connect a process." => "Apri un’immagine o collega un processo.",
        "Rounded" => "Arrotondato",
        "Extreme" => "Estremo",
        "Truncated" => "Troncato",

        "Preview only" => "Solo anteprima",
        "Check entry" => "Verifica voce",
        "Select results or narrow the scan to one match." => {
            "Seleziona i risultati o restringi la ricerca a una corrispondenza."
        }
        "Group · allow each child explicitly in the CLI." => {
            "Gruppo · autorizza ogni figlio esplicitamente da terminale."
        }
        "Group · folding does not activate children." => {
            "Gruppo · espandere le voci non le attiva."
        }
        "Compiled · offline CLI only. Execution untested." => {
            "Compilata · solo da terminale offline. Esecuzione non provata."
        }
        "Session expired. Select a process again." => {
            "Sessione scaduta. Seleziona di nuovo un processo."
        }

        "Show start screen at launch" => "Mostra la schermata iniziale all’avvio",
        "Workspace" => "Area di lavoro",
        "Recent projects" => "Progetti recenti",
        "Manage projects" => "Gestisci progetti",
        "Open project" => "Apri progetto",
        "No project" => "Senza progetto",
        "New table" => "Nuova tabella",
        "Open a table" => "Apri tabella",
        "Group your tables by game and save your scanner settings." => {
            "Organizza le tabelle per gioco e salva le impostazioni dello scanner."
        }
        "Drop a .CT file here" => "Trascina qui un file .CT",
        "or click to browse" => "oppure clicca per cercarlo",
        "Open this project to link your first table." => {
            "Apri il progetto per collegare la prima tabella."
        }
        "Library" => "Libreria",
        "Matching entries" => "Voci trovate",
        "Compare…" => "Confronta…",
        "Compare tables" => "Confronta tabelle",
        "Choose the second table" => "Scegli la seconda tabella",
        "Back to library" => "Torna alla libreria",
        "Select another" => "Cambia tabella",
        "Swap" => "Scambia",
        "Search changes" => "Cerca nelle differenze",
        "All changes" => "Tutte",
        "Added" => "Aggiunte",
        "Removed" => "Rimosse",
        "Modified" => "Modificate",
        "Review" => "Da verificare",
        "Table data" => "Tabella",
        "Table version" => "Versione tabella",
        "Other XML" => "Altri dati XML",
        "Custom type" => "Tipo personalizzato",
        "Parent group" => "Gruppo padre",
        "Assembler script" => "Script assembler",
        "No changes detected." => "Nessuna differenza rilevata.",
        "No matching changes." => "Nessuna differenza corrispondente.",
        "Matched by name in the same group" => "Abbinate per nome nello stesso gruppo",
        "Ambiguous match. Entries are shown separately." => {
            "Abbinamento incerto. Le voci sono mostrate separatamente."
        }
        "Saved files only. Long values show an excerpt." => {
            "Solo file salvati. Per i valori lunghi viene mostrato un estratto."
        }
        "No other tables. Choose a file from disk." => {
            "Nessun’altra tabella. Scegli un file dal disco."
        }
        "Choose a different file." => "Scegli un file diverso.",
        "Comparing…" => "Confronto in corso…",
        "Table library" => "Libreria tabelle",
        "Import files…" => "Importa file…",
        "Import folder…" => "Importa cartella…",
        "Includes .CT files in subfolders" => "Include i file .CT nelle sottocartelle",
        "No .CT files found." => "Nessun file .CT trovato.",
        "Analysis interrupted." => "Analisi interrotta.",
        "File, folder, project, entry or address" => "File, cartella, progetto, voce o indirizzo",
        "All tables" => "Tutte",
        "Favorites" => "Preferite",
        "Duplicates" => "Duplicati",
        "Errors" => "Errori",
        "Favorite" => "Preferita",
        "Add to favorites" => "Aggiungi alle preferite",
        "Remove from library" => "Rimuovi dalla libreria",
        "Remove this import only. Files and project links stay intact." => {
            "Rimuove solo l’importazione. File e collegamenti ai progetti restano intatti."
        }
        "Link to project" => "Collega al progetto",
        "Only project links remain. Manage them in Projects." => {
            "Gestisci i collegamenti in Progetti."
        }
        "Import files or a folder to start." => "Importa file o una cartella per iniziare.",
        "No matching tables." => "Nessuna tabella corrispondente.",
        "Static analysis. Scripts stay inactive." => {
            "Analisi statica. Gli script restano inattivi."
        }
        "Partial entry index" => "Indice delle voci parziale",
        "Identical files" => "File identici",
        "Analyzing…" => "Analisi in corso…",
        "Cannot read the library. The file was left unchanged." => {
            "Impossibile leggere la libreria. Il file è rimasto invariato."
        }
        "Projects" => "Progetti",
        "Game projects" => "Progetti di gioco",
        "No projects yet." => "Nessun progetto.",
        "New game name" => "Nome del gioco",
        "Choose a unique name." => "Scegli un nome univoco.",
        "Create project" => "Crea progetto",
        "One workspace per game" => "Uno spazio per ogni gioco",
        "Choose a project or create one from the current workspace." => {
            "Scegli un progetto o creane uno dalla sessione corrente."
        }
        "Link tables and keep separate recent files, scanner options and panel layouts." => {
            "Collega le tabelle e conserva per ogni gioco i file recenti, le opzioni dello scanner e la disposizione dei pannelli."
        }
        "Projects never save scan values, memory or process IDs." => {
            "I progetti non salvano valori cercati, dati in memoria o PID."
        }
        "Projects not saved" => "Progetti non salvati",
        "Cannot read projects. The file was left unchanged." => {
            "Impossibile leggere i progetti. Il file è rimasto invariato."
        }
        "Delete this project?" => "Eliminare questo progetto?",
        "This removes links and history. Table files stay on disk." => {
            "I collegamenti e la cronologia verranno rimossi. Le tabelle resteranno sul disco."
        }
        "Delete project" => "Elimina progetto",
        "Delete" => "Elimina",
        "Leave project" => "Esci dal progetto",
        "Process filter" => "Filtro processo",
        "Optional game name" => "Nome del gioco facoltativo",
        "Scanner options and panels are saved automatically." => {
            "Le opzioni dello scanner e i pannelli vengono salvati automaticamente."
        }
        "Linked tables" => "Tabelle collegate",
        "Recent files" => "File recenti",
        "Link current table" => "Collega tabella aperta",
        "Open or save a table first." => "Prima apri o salva una tabella.",
        "Browse…" => "Sfoglia…",
        "Link" => "Collega",
        "Unlink" => "Scollega",
        "No linked tables." => "Nessuna tabella collegata.",
        "Wait for the scan to finish before changing projects." => {
            "Attendi la fine della scansione per cambiare progetto."
        }
        "Switching or leaving closes the table, disconnects the game and clears scan results." => {
            "Se cambi progetto o esci, la tabella si chiude, il gioco viene scollegato e i risultati vengono cancellati."
        }
        "Preferences" => "Preferenze",
        "Recent" => "Recenti",
        "No recent tables" => "Nessuna tabella recente",
        "Remove from list" => "Rimuovi dall’elenco",
        "Clear recent tables" => "Svuota l’elenco dei recenti",
        "Restore window and panel layout" => "Ricorda dimensioni e disposizione dei pannelli",
        "Reset layout" => "Ripristina disposizione",
        "Lua timeout" => "Tempo limite Lua",
        "Default" => "Predefinito",
        "Applies to the next Lua command or timer pulse. Dialog waits are excluded." => {
            "Vale dal prossimo comando Lua o ciclo dei timer. Le attese nei dialoghi sono escluse."
        }
        "Snapshot limit" => "Limite per istantanea",
        "Remember recent tables" => "Ricorda le tabelle recenti",
        "Only file paths are remembered. Games and tables never reopen automatically." => {
            "Si salvano solo i percorsi dei file. Giochi e tabelle non si riaprono automaticamente."
        }
        "Done" => "Fine",
        "Preferences · Ctrl+," => "Preferenze · Ctrl+,",
        "Untitled.CT" => "Senza titolo.CT",
        "Not yet saved" => "Non ancora salvata",
        "Save a copy" => "Salva copia",
        "Open table" => "Apri",
        "New" => "Nuova",
        "New table · Ctrl+N" => "Nuova tabella · Ctrl+N",
        "Show or hide the scanner" => "Mostra o nascondi lo scanner",
        "Compatibility" => "Compatibilità",
        "Check entries and symbols · Ctrl+I" => "Verifica voci e simboli · Ctrl+I",
        "Unsaved" => "Non salvata",
        "Dismiss" => "Chiudi",
        "Address table" => "Indirizzi",
        "New group" => "Nuovo gruppo",
        "Add address" => "Aggiungi",
        "Add scan results or drop a .CT file here." => {
            "Aggiungi risultati o trascina qui un file .CT."
        }
        "Explore the example" => "Esplora l’esempio",
        "Inspector" => "Dettagli",
        "Select a table entry to view its address, type and live value." => {
            "Seleziona una voce per vedere indirizzo, tipo e valore attuale."
        }
        "Scripts are still active" => "Ci sono script ancora attivi",
        "Running [DISABLE]…" => "Esecuzione di [DISABLE]…",
        "A script could not be disabled." => "Uno script non si è disattivato.",
        "Disable them now to undo their changes. Otherwise the game keeps those changes and Cheat Star can no longer undo them." => {
            "Disattivali ora per annullare le loro modifiche. Altrimenti restano nel gioco e Cheat Star non potrà più annullarle."
        }
        "Disable and continue" => "Disattiva e continua",
        "Leave active" => "Lascia attivi",
        "Discard unsaved edits?" => "Scartare le modifiche non salvate?",
        "Cancel to save a copy first." => "Per salvare prima una copia, scegli Annulla.",
        "Cancel" => "Annulla",
        "Discard edits" => "Scarta modifiche",
        "Entry" => "Voce",
        "Table Lua" => "Lua della tabella",
        "Find   Ctrl+F" => "Cerca  Ctrl+F",
        "Clear" => "Pulisci",
        "Expand all" => "Espandi tutto",
        "Collapse all" => "Comprimi tutto",
        "Description" => "Descrizione",
        "Address" => "Indirizzo",
        "Type" => "Tipo",
        "Value" => "Valore",
        "Add scan results or enter an address." => "Aggiungi risultati o inserisci un indirizzo.",
        "No matching entries." => "Nessuna voce corrispondente.",
        "(unnamed)" => "(senza nome)",
        "Browse memory" => "Esplora memoria",
        "Rename" => "Rinomina",
        "Copy address" => "Copia indirizzo",
        "Copy instruction" => "Copia istruzione",
        "Copy bytes" => "Copia byte",
        "Hex" => "Esadecimale",
        "Disassembly" => "Disassemblaggio",
        "Bytes" => "Byte",
        "Instruction" => "Istruzione",
        "Target / Symbol" => "Destinazione / Simbolo",
        "Follow target" => "Segui destinazione",
        "Back" => "Indietro",
        "Invalid instruction" => "Istruzione non valida",
        "Instruction changed. Select it again before writing." => {
            "Istruzione cambiata. Selezionala di nuovo prima di scrivere."
        }
        "NOP instruction" => "Sostituisci con NOP",
        "Replace the selected instruction bytes with 0x90 (NOP)" => {
            "Sostituisce i byte dell’istruzione selezionata con 0x90 (NOP)"
        }
        "Assemble" => "Assembla",
        "e.g. mov eax, 1" => "es. mov eax, 1",
        "Assemble replacement instruction (shorter code is NOP-padded)" => {
            "Assembla l’istruzione sostitutiva (il codice più corto viene riempito con NOP)"
        }
        "No instructions decoded at this address." => {
            "Nessuna istruzione decodificata a questo indirizzo."
        }
        "Click an instruction to select it. Follow jumps or calls with Follow target." => {
            "Fai clic su un’istruzione per selezionarla. Segui salti o chiamate con Segui destinazione."
        }
        "No instruction bytes available" => "Nessun byte di istruzione disponibile",
        "Instruction count must be 1–512" => "Il numero di istruzioni deve essere tra 1 e 512",
        "NOP size must be 1–15 bytes" => "La dimensione NOP deve essere tra 1 e 15 byte",
        "Copy value" => "Copia valore",
        "Copy resolved address" => "Copia indirizzo risolto",
        "No entry selected." => "Nessuna voce selezionata.",
        "Edit type & pointer" => "Tipo e puntatore",
        "Remove new entry" => "Rimuovi voce",
        "Delete entry" => "Elimina voce",
        "Edit script" => "Modifica script",
        "Script editor" => "Editor script",
        "New script" => "Nuovo script",
        "Create a new Auto Assembler or Lua script entry" => {
            "Crea una nuova voce script Auto Assembler o Lua"
        }
        "Edit Table Lua" => "Modifica Table Lua",
        "Auto Assemble script" => "Script Auto Assemble",
        "Script description" => "Descrizione script",
        "Deactivate this script before applying changes." => {
            "Disattiva questo script prima di applicare le modifiche."
        }
        "AA template" => "Modello AA",
        "Lua template" => "Modello Lua",
        "Validate" => "Verifica",
        "Valid Lua syntax" => "Sintassi Lua valida",
        "Format" => "Formato",
        "Standard" => "Standard",
        "Array of byte" => "Array di byte",
        "Binary" => "Binario",
        "Start bit" => "Bit iniziale",
        "Bit length" => "Lunghezza bit",
        "Show as binary" => "Mostra in binario",
        "Pointer" => "Puntatore",
        "Preset" => "Elenco",
        "Select option" => "Seleziona opzione",
        "Choose a value from the dropdown list" => "Scegli un valore dall’elenco a tendina",
        "Freeze all at this value" => "Blocca tutti su questo valore",
        "Change values…" => "Modifica valori…",
        "Automatic" => "Automatica",
        "Use the bar under the list to change them together." => {
            "Usa la barra sotto l’elenco per modificarle insieme."
        }
        "Run the scripts and freeze the values · Space" => {
            "Esegue gli script e blocca i valori · Spazio"
        }
        "Stop the scripts and release the values · Space" => {
            "Ferma gli script e sblocca i valori · Spazio"
        }
        "Keep only the last row selected" => "Lascia selezionata solo l’ultima riga",
        "Use the language of the system" => "Usa la lingua del sistema",
        "Structure dissect" => "Disseziona struttura",
        "Dissect structure" => "Disseziona struttura",
        "Size" => "Dimensione",
        "Guess types" => "Indovina tipi",
        "Compare hex address" => "Confronta indirizzo hex",
        "Add column" => "Aggiungi colonna",
        "Reading structure…" => "Lettura struttura…",
        "Actions" => "Azioni",
        "Added to table" => "Aggiunto alla tabella",
        "Edit" => "Modifica",
        "Hotkeys" => "Scorciatoie",
        "Edit hotkeys" => "Modifica scorciatoie",
        "Add hotkey" => "Aggiungi scorciatoia",
        "Press keys… (Esc to cancel)" => "Premi tasti… (Esc per annullare)",
        "Hotkeys only run while enabled in the live session bar." => {
            "Le scorciatoie funzionano solo quando abilitate nella barra di sessione."
        }
        "No hotkeys configured for this entry." => {
            "Nessuna scorciatoia configurata per questa voce."
        }
        "Enable writes to activate table hotkeys" => {
            "Abilita le scritture per attivare le scorciatoie della tabella"
        }
        "Enable global & in-app table hotkeys for this session" => {
            "Abilita le scorciatoie globali e in-app della tabella per questa sessione"
        }
        "Global (X11)" => "Globali (X11)",
        "Window only" => "Solo finestra",
        "(none)" => "(nessuno)",
        "Toggle Activation" => "Attiva / Disattiva",
        "Set Value" => "Imposta valore",
        "Increase Value" => "Incrementa valore",
        "Decrease Value" => "Decrementa valore",
        "e.g. 100" => "es. 100",
        "Offsets in table order" => "Offset in ordine di tabella",
        "Revert entry" => "Ripristina voce",
        "Read-only preview • first 8 KiB" => "Anteprima in sola lettura • primi 8 KiB",
        "Read-only preview" => "Anteprima in sola lettura",
        "Duplicate" => "Duplica",
        "Group selection" => "Raggruppa selezione",
        "Move up" => "Sposta su",
        "Move down" => "Sposta giù",
        "Move to" => "Sposta in",
        "Top level" => "Livello principale",
        "Group" => "Gruppo",
        "Organize" => "Organizza",
        "Undo edit" => "Annulla modifica",
        "Create an empty top-level group" => "Crea un gruppo vuoto al livello principale",
        "Ctrl+click to toggle rows · Shift+click for a range" => {
            "Ctrl+clic per singole voci · Maiusc+clic per un intervallo"
        }
        "Group selection · Ctrl+G" => "Raggruppa selezione · Ctrl+G",
        "Unavailable" => "Non disponibile",
        "Watch limit reached. Other entries are saved without monitoring." => {
            "Limite raggiunto. Le altre voci vengono salvate senza monitoraggio."
        }
        "Stop all" => "Ferma tutto",
        "Stop watching" => "Interrompi",
        "Watch value" => "Monitora valore",
        "Stop a watch to free a slot" => "Interrompi un monitoraggio per liberare un posto",
        "Unbind" => "Scollega",
        "Session symbol" => "Simbolo di sessione",
        "Hex base address" => "Base esadecimale",
        "Bind" => "Associa",
        "Use this address for this symbol across the current table until disconnect" => {
            "Usa questo indirizzo per il simbolo in tutta la tabella fino alla disconnessione"
        }
        "Select a process in Scanner to watch this address." => {
            "Seleziona un processo nello scanner per monitorare l’indirizzo."
        }
        "Absolute addresses can change when a game restarts." => {
            "Gli indirizzi assoluti possono cambiare al riavvio del gioco."
        }
        "Optional" => "Facoltativa",
        "Hexadecimal address" => "Indirizzo esadecimale",
        "e.g. 0x1234ABCD" => "es. 0x1234ABCD",
        "Length in UTF-16 units" => "Lunghezza in unità UTF-16",
        "Length in bytes" => "Lunghezza in byte",
        "Add to table" => "Aggiungi alla tabella",
        "Address too high to display a full row" => {
            "Indirizzo troppo alto per mostrare una riga intera"
        }
        "Read only" => "Sola lettura",
        "Refresh" => "Aggiorna",
        "Changed" => "Variato",
        "??  Unavailable" => "??  Non disponibile",
        "Hex address" => "Indirizzo esadecimale",
        "Go" => "Vai",
        "Previous page" => "Pagina prima",
        "Next page" => "Pagina dopo",
        "Enter a hexadecimal address or right-click a scan result or table row and choose Browse memory." => {
            "Inserisci un indirizzo esadecimale o fai clic destro su un risultato o una voce e scegli Esplora memoria."
        }
        "(empty)" => "(vuoto)",
        "Add this absolute address and type to the current table" => {
            "Aggiungi l’indirizzo assoluto e il tipo alla tabella corrente"
        }
        "Selected byte unavailable. Choose a readable mapping." => {
            "Byte non disponibile. Scegli una regione leggibile."
        }
        "The value crosses a page or mapping boundary. Choose Go to center the page here." => {
            "Il valore attraversa più pagine o regioni. Scegli Vai per centrare qui la pagina."
        }
        "Text preview · up to 16 bytes or the first null terminator. Click the value to copy." => {
            "Anteprima testo · fino a 16 byte o al primo byte nullo. Clic sul valore per copiarlo."
        }
        "Little-endian · Select a byte in either column. Click the value to copy." => {
            "Little-endian · Seleziona un byte in una colonna. Clic sul valore per copiarlo."
        }
        "Memory browser" => "Browser memoria",
        "Change value" => "Modifica valore",
        "Edit byte · F2" => "Modifica byte · F2",
        "Written" => "Scrittura eseguita",
        "Add address…" => "Aggiungi indirizzo…",
        "Add as…" => "Aggiungi come…",
        "Add result" => "Aggiungi risultato",
        "Select an address or check rows to add them." => {
            "Seleziona un indirizzo o spunta le righe da aggiungere."
        }
        "Select a scan result first" => "Seleziona prima un risultato della scansione",
        "Current" => "Attuale",
        "Offset" => "Offset",
        "Memory viewer" => "Esplora memoria",
        "Length" => "Lunghezza",
        "code units" => "unità",
        "Base address" => "Indirizzo base",
        "Hex address, module or symbol" => "Indirizzo esadecimale, modulo o simbolo",
        "Pointer chain" => "Catena di puntatori",
        "Add offset" => "Aggiungi offset",
        "No extra reads. The base expression gives the final address." => {
            "L’espressione di base indica direttamente l’indirizzo finale."
        }
        "Read each pointer, then add its offset. Use hex or #decimal." => {
            "A ogni puntatore si somma l’offset in esadecimale o #decimale."
        }
        "e.g. 20, -10 or stride*2" => "es. 20, -10 o stride*2",
        "Up" => "Su",
        "Down" => "Giù",
        "Remove" => "Rimuovi",
        "Apply" => "Applica",
        "Find a script or declared symbol" => "Cerca uno script o un simbolo dichiarato",
        "No literal declarations" => "Nessuna dichiarazione esplicita",
        "Partial index" => "Indice parziale",
        "1 row" => "1 voce",
        "1 dependent row" => "1 voce dipendente",
        "Ambiguous" => "Ambiguo",
        "Table definition" => "Definizione CT",
        "Possible source · Scripts remain inactive." => {
            "Possibile origine · Gli script restano inattivi."
        }
        "Multiple scripts declare this name. None is selected automatically." => {
            "Più script dichiarano questo nome. La scelta resta manuale."
        }
        "The table definition takes priority over these script declarations." => {
            "La definizione nella tabella ha precedenza su queste dichiarazioni."
        }
        "Symbol" => "Simbolo",
        "Graph" => "Grafo",
        "Prev" => "Indietro",
        "Next" => "Avanti",
        "View graph" => "Mostra grafo",
        "Sources" => "Origini",
        "Uses" => "Utilizzi",
        "Static links · No execution" => "Analisi statica · Nessuna esecuzione",
        "Missing ID" => "ID mancante",
        "Entry ID" => "ID voce",
        "No indexed source" => "Nessuna origine rilevata",
        "No indexed use" => "Nessun utilizzo rilevato",
        "Find a script, call or target" => "Cerca uno script, una chiamata o una destinazione",
        "Find a symbol, module or #ID" => "Cerca un simbolo, un modulo o un #ID",
        "No matching symbols or IDs." => "Nessun simbolo o ID corrispondente.",
        "Select the source for a preview or the target for the graph." => {
            "Seleziona l’origine per l’anteprima o la destinazione per il grafo."
        }
        "No matching literal calls." => "Nessuna chiamata con valori espliciti corrispondente.",
        "CT compatibility" => "Compatibilità CT",
        "Entries" => "Voci",
        "Close" => "Chiudi",
        "Table Lua inactive" => "Lua inattivo",
        "No matching symbols." => "Nessun simbolo corrispondente.",
        "Select a symbol to inspect its dependencies and session binding." => {
            "Seleziona un simbolo per vedere voci dipendenti e associazione di sessione."
        }
        "Quoted module" => "Modulo tra virgolette",
        "Session binding" => "Associazione di sessione",
        "Symbol or module" => "Simbolo o modulo",
        "Select a process in Scanner to enable session bindings." => {
            "Seleziona un processo nello scanner per associare i simboli."
        }
        "Quoted filenames require a unique mapped module." => {
            "Il nome tra virgolette deve indicare un solo modulo caricato."
        }
        "Rows with a current value from an active watch" => {
            "Voci con un valore attuale dal monitoraggio"
        }
        "Select an entry to open it in the inspector." => {
            "Seleziona una voce per aprirne i dettagli."
        }
        "Live" => "Attive",
        "Find a symbol or definition" => "Cerca un simbolo o una definizione",
        "Find an entry, address or diagnostic" => "Cerca una voce, un indirizzo o un errore",
        "Standalone" => "Autonome",
        "External" => "Esterne",
        "Unsupported" => "Non supportate",
        "Scripts" => "Script",
        "Groups" => "Gruppi",
        "Exact" => "Esatto",
        "Between" => "Intervallo",
        "Unchanged" => "Invariato",
        "Increased" => "Aumentato",
        "Decreased" => "Diminuito",
        "Restore a scan and discard later steps" => {
            "Ripristina una scansione e scarta i passaggi successivi"
        }
        " · unaligned" => " · non allineata",
        "Clear history" => "Svuota cronologia",
        "Select a game first" => "Seleziona prima un gioco",
        "Scan already running" => "Scansione già in corso",
        "Switching process access mode" => "Cambio modalità di accesso in corso",
        "Use the same type and alignment for Next scan" => {
            "Mantieni tipo e allineamento per la scansione successiva"
        }
        "Unknown" => "Sconosciuto",
        "Run a first scan" => "Esegui una prima scansione",
        "Scan cancelled. Previous results kept." => {
            "Scansione annullata. I risultati precedenti sono disponibili."
        }
        "Scan worker stopped unexpectedly" => "La scansione si è interrotta in modo imprevisto",
        "Process" => "Processo",
        "Select a game" => "Seleziona gioco",
        "Game name or PID" => "Nome del gioco o PID",
        "No matching process" => "Nessun processo corrispondente",
        "Memory" => "Memoria",
        "Open memory viewer · Ctrl+M" => "Esplora memoria · Ctrl+M",
        "Disconnect" => "Disconnetti",
        "Value scanner" => "Scanner valori",
        "Limit" => "Limite",
        "MiB of address space per snapshot. Undo and the current search may coexist." => {
            "MiB di memoria per istantanea. La cronologia richiede memoria aggiuntiva."
        }
        "of matching pages" => "di pagine con risultati",
        "Choose Exact or Between for a first scan, or narrow existing matches" => {
            "Scegli Esatto o Intervallo per iniziare, oppure filtra i risultati"
        }
        "Minimum" => "Minimo",
        "Maximum" => "Massimo",
        "Exact value · e.g. 1.125" => "Valore esatto · es. 1.125",
        "Exact value · e.g. 1.00025" => "Valore esatto · es. 1.00025",
        "Search text" => "Testo da cercare",
        "Exact value" => "Valore esatto",
        "Unknown initial value" => "Valore sconosciuto",
        "Unaligned" => "Non allineata",
        "Check every byte. This may find more results and take longer." => {
            "Controlla ogni byte. Può trovare più risultati e richiedere più tempo."
        }
        "Match values that round to the typed decimal precision (Cheat Engine default)" => {
            "Trova i valori che si arrotondano ai decimali inseriti (predefinito di Cheat Engine)"
        }
        "Case sensitive" => "Distingui maiuscole e minuscole",
        "First scan" => "Prima scansione",
        "Start over with an exact value, inclusive interval or unknown value" => {
            "Ricomincia con valore esatto, intervallo inclusivo o valore sconosciuto"
        }
        "Next scan" => "Successiva",
        "Filter the previous results" => "Filtra i risultati precedenti",
        "Undo" => "Indietro",
        "Scan results" => "Risultati",
        "Searching…" => "Ricerca in corso…",
        "Select a process above to start scanning." => "Seleziona un processo per iniziare.",
        "Run First scan to see matching addresses." => {
            "Avvia Prima scansione per trovare gli indirizzi."
        }
        "1 match" => "1 risultato",
        "Restore the previous type and alignment to refine, or start a new scan." => {
            "Ripristina tipo e allineamento per filtrare o avvia una nuova scansione."
        }
        "Snapshot ready. Use Next scan to narrow the results." => {
            "Istantanea pronta. Scegli Successiva per filtrare i risultati."
        }
        "No matches. Undo or run a new first scan." => {
            "Nessun risultato. Torna indietro o avvia una nuova scansione."
        }
        "Previous" => "Prima",
        "At scan" => "Alla scansione",
        "Select for table · Shift+click for a range" => {
            "Seleziona per la tabella · Maiusc+clic per un intervallo"
        }
        "Find entries · Ctrl+F" => "Cerca voci · Ctrl+F",
        "Clear filter · Esc" => "Rimuovi filtro · Esc",
        "Previous match · Shift+Enter" => "Precedente · Maiusc+Invio",
        "Next match · Enter" => "Seguente · Invio",
        "Focus value · Ctrl+L" => "Seleziona valore · Ctrl+L",
        "Enter to select this process" => "Invio per scegliere il processo",
        "Capture a baseline, then change the value in game." => {
            "Crea un’istantanea e cambia il valore nel gioco."
        }
        "Compare with the last scan. No value needed." => {
            "Confronto con l’ultima scansione, senza inserire valori."
        }
        "Choose Exact, Between or Unknown to start over." => {
            "Per ricominciare scegli Esatto, Intervallo o valore sconosciuto."
        }
        "All" => "Tutti",
        "Select all results" => "Seleziona tutti i risultati",
        "Narrow the results to 256 or fewer to select all." => {
            "Riduci i risultati a 256 o meno per selezionarli tutti."
        }
        "Select up to 256 results at a time." => {
            "Puoi selezionare fino a 256 risultati alla volta."
        }
        "1 byte · signed" => "1 byte · con segno",
        "1 byte · unsigned" => "1 byte · senza segno",
        "2 bytes · signed" => "2 byte · con segno",
        "2 bytes · unsigned" => "2 byte · senza segno",
        "4 bytes · signed" => "4 byte · con segno",
        "4 bytes · unsigned" => "4 byte · senza segno",
        "8 bytes · signed" => "8 byte · con segno",
        "8 bytes · unsigned" => "8 byte · senza segno",
        "Text · UTF-8" => "Testo · UTF-8",
        "Text · UTF-16LE" => "Testo · UTF-16LE",
        "Fixed 64 · x100000" => "Fisso 64 · x100000",
        "Fixed 32 · x100000" => "Fisso 32 · x100000",
        "Fixed 32 · x1000" => "Fisso 32 · x1000",
        "whole part" => "parte intera",
        "raw hex" => "esadecimale grezzo",
        "to" => "a",
        "Unsupported type" => "Tipo non supportato",
        "Unsupported value type" => "Tipo di valore non supportato",
        "Auto Assembler · preserved, never executed" => {
            "Auto Assembler · conservato senza esecuzione"
        }
        "Minimum exceeds maximum" => "Il minimo supera il massimo",
        "Invalid minimum" => "Minimo non valido",
        "Invalid maximum" => "Massimo non valido",
        "Enter a hexadecimal address" => "Inserisci un indirizzo esadecimale",
        "Address exceeds 64 bits" => "L’indirizzo supera 64 bit",
        "Invalid address range" => "Intervallo di indirizzi non valido",
        "Invalid length" => "Lunghezza non valida",
        "Text must occupy 1–4096 bytes" => "Il testo deve occupare da 1 a 4096 byte",
        "No parent address" => "Indirizzo della voce superiore mancante",
        "Missing or oversized address" => "Indirizzo mancante o troppo lungo",
        "Address too long" => "Indirizzo troppo lungo",
        "Address chain too long" => "Catena di indirizzi troppo lunga",
        "Missing address base" => "Indirizzo di base mancante",
        "Null base address" => "Indirizzo base nullo",
        "Unknown target pointer width" => "Dimensione dei puntatori sconosciuta",
        "Unsupported address expression" => "Espressione di indirizzo non supportata",
        "Unexpected address suffix" => "Suffisso dell’indirizzo non valido",
        "Unexpected relative address suffix" => "Suffisso dell’indirizzo relativo non valido",
        "Unclosed pointer bracket" => "Parentesi quadra non chiusa",
        "Unclosed module name" => "Nome modulo senza virgolette di chiusura",
        "Unclosed address group" => "Parentesi non chiusa nell’indirizzo",
        "Unclosed numeric group" => "Parentesi non chiusa nell’espressione numerica",
        "Missing symbol name" => "Nome del simbolo mancante",
        "Symbol name is interpreted as a number" => {
            "Il nome del simbolo viene interpretato come numero"
        }
        "Expected a module filename" => "Inserisci il nome del file del modulo",
        "Expected hexadecimal digits" => "Inserisci cifre esadecimali",
        "Expected decimal digits after #" => "Inserisci cifre decimali dopo #",
        "Missing offset" => "Offset mancante",
        "Offset too long" => "Offset troppo lungo",
        "Offset too large" => "Offset troppo grande",
        "Offset overflow" => "Offset fuori intervallo",
        "Unexpected offset suffix" => "Suffisso dell’offset non valido",
        "Invalid address after offset" => "Indirizzo non valido dopo l’offset",
        "Address overflow" => "Indirizzo fuori intervallo",
        "Address expression too complex" => "Espressione di indirizzo troppo complessa",
        "Address nested too deeply" => "Troppi livelli di annidamento nell’indirizzo",
        "Too many relative entries" => "Troppe voci relative",
        "Script addresses are unsupported" => "Indirizzi definiti da script non supportati",
        "Enter a decimal number using a dot" => "Usa il punto come separatore decimale",
        "Enter a finite float" => "Inserisci un numero finito a precisione singola",
        "Enter a finite double" => "Inserisci un numero finito a doppia precisione",
        "Enter between 1 and 4096 encoded bytes" => "Inserisci da 1 a 4096 byte codificati",
        "Snapshot limit must be 1–4096 MiB" => {
            "Il limite dell’istantanea deve essere tra 1 e 4096 MiB"
        }
        "All candidate addresses are unavailable" => "Nessun indirizzo candidato disponibile",
        "Game exited or replaced its address space" => "Gioco chiuso o spazio di memoria cambiato",
        "No region could be read" => "Nessuna regione leggibile",
        "Select at least one result" => "Seleziona almeno un risultato",
        "Choose a group" => "Scegli un gruppo",
        "Choose a new file name in a writable directory" => {
            "Scegli un nuovo nome in una cartella scrivibile"
        }
        "Expected a UTF-8 XML table" => "È richiesta una tabella XML in UTF-8",
        "File exceeds 64 MiB" => "Il file supera 64 MiB",
        "Expected a CheatTable root" => "L’elemento radice deve essere CheatTable",
        "Missing configuration directory" => "Cartella di configurazione non disponibile",
        "Unknown project format" => "Formato dei progetti sconosciuto",
        "Invalid or duplicate project name" => "Nome del progetto non valido o duplicato",
        "Invalid process filter" => "Filtro dei processi non valido",
        "Missing settings directory" => "Cartella delle preferenze non disponibile",
        "Unknown library format" => "Formato della libreria sconosciuto",
        "Invalid library paths" => "Percorsi della libreria non validi",
        "Invalid favorite" => "Preferito non valido",
        "Settings file too large" => "File delle preferenze troppo grande",
        _ => s,
    }
}

mod diagnostics;
pub use diagnostics::{
    diagnostic, engine, lua_diagnostic, native_profile_rows, split_native_profile,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_profile_keeps_trace_and_measurements() {
        let detail =
            "Lua execution cancelled · timers · elapsed 15 ms\nstack traceback:\n\tExample:12";
        let rows = "liveSleep | 2 | 10.245 | 5.138\nprint | 1 | 0.001 | 0.001";
        let message = format!("{detail}\nNative APIs (calls | total ms | max ms)\n{rows}");
        assert_eq!(split_native_profile(&message), (detail, rows));
        assert_eq!(split_native_profile(detail), (detail, ""));
        with_language(Language::Italian, || {
            assert_eq!(
                lua_diagnostic(&message),
                format!(
                    "Esecuzione Lua annullata · timer · tempo trascorso 15 ms\nstack traceback:\n\tExample:12\nAPI native (chiamate | totale ms | max ms)\n{rows}"
                )
            );
        });
        with_language(Language::English, || {
            assert_eq!(lua_diagnostic(&message), message)
        });
    }

    #[test]
    fn cpu_breakdown_is_localized_without_altering_stack_frames() {
        let message = "Lua execution cancelled · timers · execution CPU 3.000 ms · CPU user 2.000 ms · CPU kernel 1.000 ms\nstack traceback:\n\tExample · CPU user 17\nNative APIs (calls | total ms | max ms)\nprint | 1 | 2.000 | 2.000\n  CPU 1.000 ms · CPU user 0.750 ms · CPU kernel 0.250 ms";
        with_language(Language::Italian, || {
            let text = lua_diagnostic(message);
            assert!(text.contains(
                "CPU di esecuzione 3.000 ms · CPU utente 2.000 ms · CPU kernel 1.000 ms"
            ));
            assert!(text.contains("Example · CPU user 17"));
            assert!(text.ends_with("CPU utente 0.750 ms · CPU kernel 0.250 ms"));
        });
        with_language(Language::English, || {
            assert_eq!(lua_diagnostic(message), message)
        });
    }

    #[test]
    fn watchdog_diagnostics_keep_entry_id_and_times() {
        let message = "Lua wall time limit exceeded · [ENABLE] #73@2 · elapsed 5200 ms · limit 5000 ms · UI wait 190 ms · counted 5010 ms";
        with_language(Language::Italian, || {
            assert_eq!(
                lua_diagnostic(message),
                "Tempo limite Lua superato · [ENABLE] #73@2 · tempo trascorso 5200 ms · limite 5000 ms · attesa dialoghi 190 ms · tempo conteggiato 5010 ms"
            );
            assert_eq!(
                lua_diagnostic(
                    "Timer #2: Lua execution cancelled · timers · preparation 2 ms · execution 20 ms · sleep 15 ms · sleep calls 3 · instructions <1000\nstack traceback:\n\tExample · elapsed 12 ms"
                ),
                "Timer #2: Esecuzione Lua annullata · timer · preparazione 2 ms · esecuzione 20 ms · sleep 15 ms · chiamate a sleep 3 · istruzioni <1000\nstack traceback:\n\tExample · elapsed 12 ms"
            );
            let script = "Example · elapsed 5200 ms";
            assert_eq!(lua_diagnostic(script), script);
        });
        with_language(Language::English, || {
            assert_eq!(lua_diagnostic(message), message)
        });
    }

    #[test]
    fn translation_scope_keeps_data_and_technical_names() {
        with_language(Language::Italian, || {
            assert_eq!(tr("Open table"), "Apri");
            assert_eq!(
                diagnostic("/tmp/a — b: Open table — Unknown library format"),
                "/tmp/a — b: Open table — Formato della libreria sconosciuto"
            );
            assert_eq!(
                diagnostic("/tmp/p — Invalid process filter"),
                "/tmp/p — Filtro dei processi non valido"
            );
            assert_eq!(
                diagnostic("Invalid minimum: Invalid value for 4 bytes · signed"),
                "Minimo non valido: Valore non valido per 4 byte · con segno"
            );
            assert_eq!(
                diagnostic("4 bytes · unsigned · symbol or module base"),
                "4 byte · senza segno · simbolo o modulo base"
            );
            let partial = anyhow::Error::new(cheat_star::scan::AccessError::Closed).context(
                cheat_star::scan::AccessError::PartialWrite {
                    address: 0x1000,
                    written: 3,
                    total: 8,
                },
            );
            assert_eq!(
                engine(&partial),
                "Scrittura parziale a 1000: scritti 3 di 8 byte"
            );
            assert_eq!(
                diagnostic(&format!("{partial:#}")),
                "Scrittura parziale a 1000: scritti 3 di 8 byte: Processo terminato"
            );
            assert_eq!(
                with_language(Language::English, || tr("Open table")),
                "Open table"
            );
            assert_eq!(tr("Open table"), "Apri");
        });
        assert_eq!(tr("Open table"), "Open table");
    }
}
