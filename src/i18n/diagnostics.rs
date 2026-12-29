use super::{italian, tr};
/// Translate diagnostics emitted by the core without touching CT contents.
pub fn diagnostic(message: &str) -> String {
    if !italian() {
        return message.to_owned();
    }
    // A settings path may itself contain a colon or an em dash.
    if let Some((path, reason)) = message.rsplit_once(" — ") {
        return format!("{path} — {}", diagnostic(reason));
    }
    if message.contains(": ") {
        return message
            .split(": ")
            .map(diagnostic)
            .collect::<Vec<_>>()
            .join(": ");
    }
    for (prefix, translated) in [
        (
            "Unsupported image operation at line ",
            "Operazione non supportata sull’immagine alla riga ",
        ),
        ("Invalid value for ", "Valore non valido per "),
        ("Invalid offset at step ", "Offset non valido al passaggio "),
        ("Unknown numeric symbol ", "Simbolo numerico sconosciuto "),
        ("Unknown module or symbol ", "Modulo o simbolo sconosciuto "),
        ("Unknown module ", "Modulo sconosciuto "),
        ("Ambiguous module ", "Modulo ambiguo "),
        ("Cyclic symbol ", "Riferimento ciclico al simbolo "),
        (
            "Duplicate or incomplete table symbol ",
            "Simbolo duplicato o incompleto ",
        ),
        ("Invalid definition of ", "Definizione non valida di "),
        (
            "Missing or oversized definition of ",
            "Definizione mancante o troppo lunga per ",
        ),
        ("Null pointer at ", "Puntatore nullo a "),
        ("Invalid instruction at ", "Istruzione non valida a "),
        ("Truncated instruction at ", "Istruzione troncata a "),
        ("Partial write at ", "Scrittura parziale a "),
        (
            "Outside readable game data at ",
            "Indirizzo non disponibile · ",
        ),
        ("Cannot read ", "Impossibile leggere "),
        ("No readable code at ", "Nessun codice leggibile a "),
        (
            "No valid x86/x86-64 instruction at ",
            "Nessuna istruzione x86/x86-64 valida a ",
        ),
        (
            "Instruction does not access memory · ",
            "L’istruzione non accede alla memoria · ",
        ),
        (
            "Instruction accesses several addresses at once · ",
            "L’istruzione accede a più indirizzi insieme · ",
        ),
    ] {
        if let Some(rest) = message.strip_prefix(prefix) {
            return format!("{translated}{}", tr(rest));
        }
    }
    if let Some((written, total)) = message
        .strip_suffix(" bytes written")
        .and_then(|s| s.split_once(" of "))
    {
        return format!("scritti {written} di {total} byte");
    }
    if let Some((at, len)) = message
        .strip_prefix("The code at ")
        .and_then(|s| s.split_once(" ends after "))
        .and_then(|(at, s)| Some((at, s.split_once(" bytes, too few")?.0)))
    {
        return format!(
            "Il codice a {at} finisce dopo {len} byte, troppo pochi per un salto di 5. Scegli un’istruzione precedente"
        );
    }
    if let Some(rest) = message.strip_prefix("Need at least ")
        && let Some((_, at)) = rest.split_once(" at ")
        && let Some((at, len)) = at.split_once(" (decoded only ")
    {
        let len = len.trim_end_matches(')');
        return format!("Troppo poche istruzioni valide a {at}: {len} byte invece di almeno 5");
    }
    if let Some(n) = message.strip_suffix(" nested entries") {
        return format!("{n} voci annidate");
    }
    let translated = tr(message);
    if translated != message {
        return translated.to_owned();
    }
    if let Some(name) = message.strip_prefix("Unsupported type · ") {
        return format!("Tipo non supportato · {name}");
    }
    for kind in cheat_star::scan::Kind::ALL {
        let Some(details) = message
            .strip_prefix(kind.name())
            .and_then(|s| s.strip_prefix(" · "))
        else {
            continue;
        };
        let mut result = tr(kind.name()).to_owned();
        for part in details.split(" · ") {
            result.push_str(" · ");
            let (prefix, data) = [
                ("symbol or module ", "simbolo o modulo "),
                ("module ", "modulo "),
                ("table ", "tabella "),
            ]
            .into_iter()
            .find_map(|(prefix, localized)| part.strip_prefix(prefix).map(|name| (localized, name)))
            .unwrap_or(("", part));
            result.push_str(prefix);
            result.push_str(data);
        }
        return result;
    }
    message.to_owned()
}

const NATIVE_HEADER: &str = "\nNative APIs (calls | total ms | max ms)\n";

pub fn split_native_profile(message: &str) -> (&str, &str) {
    message.rsplit_once(NATIVE_HEADER).unwrap_or((message, ""))
}

pub fn native_profile_rows(rows: &str) -> String {
    if italian() {
        rows.replace(" · CPU user ", " · CPU utente ")
    } else {
        rows.to_owned()
    }
}

/// Only localize the runtime's watchdog fields. Ordinary Lua errors and
/// script output can contain arbitrary table text.
pub fn lua_diagnostic(message: &str) -> String {
    if !italian() {
        return message.to_owned();
    }
    let Some(start) = [
        "Lua wall time limit exceeded · ",
        "Lua instruction limit exceeded · ",
        "Lua execution cancelled · ",
    ]
    .iter()
    .filter_map(|prefix| message.find(prefix))
    .min() else {
        return message.to_owned();
    };
    // A timer may prefix the diagnostic. Keep that prefix and the original
    // stack trace verbatim, including strings that resemble timing fields.
    let (prefix, rest) = message.split_at(start);
    let (summary, context) = rest.split_at(rest.find('\n').unwrap_or(rest.len()));
    let mut text = summary.to_owned();
    for (en, it) in [
        (
            "Lua wall time limit exceeded · ",
            "Tempo limite Lua superato · ",
        ),
        (
            "Lua instruction limit exceeded · ",
            "Limite di istruzioni Lua superato · ",
        ),
        ("Lua execution cancelled · ", "Esecuzione Lua annullata · "),
        (" · initialization", " · inizializzazione"),
        (" · timers · ", " · timer · "),
        (" · elapsed ", " · tempo trascorso "),
        (" · limit ", " · limite "),
        (" · UI wait ", " · attesa dialoghi "),
        (" · memory search ", " · ricerca in memoria "),
        (" · counted ", " · tempo conteggiato "),
        (" · preparation ", " · preparazione "),
        (" · CPU user ", " · CPU utente "),
        (" · execution CPU ", " · CPU di esecuzione "),
        (" · execution ", " · esecuzione "),
        (" · sleep calls ", " · chiamate a sleep "),
        (" · instructions ", " · istruzioni "),
        (" · instruction limit ", " · limite di istruzioni "),
    ] {
        if text.contains(en) {
            text = text.replace(en, it);
        }
    }
    let (context, rows) = split_native_profile(context);
    let mut localized = format!("{prefix}{text}{context}");
    if !rows.is_empty() {
        localized.push_str("\nAPI native (chiamate | totale ms | max ms)\n");
        localized.push_str(&native_profile_rows(rows));
    }
    localized
}

pub fn engine(error: &anyhow::Error) -> String {
    use cheat_star::scan::AccessError::*;
    if italian()
        && let Some(kind) = error.downcast_ref::<cheat_star::scan::AccessError>()
    {
        return match kind {
            Denied => "Accesso alla memoria negato".into(),
            Closed => "Processo terminato".into(),
            Replaced => "Il processo è cambiato. Selezionalo di nuovo.".into(),
            Missing(at) => format!("Indirizzo non disponibile · {at:X}"),
            Ambiguous(name) => format!("Modulo ambiguo · {name}"),
            Cancelled => "Scansione annullata".into(),
            ReadOnly => "Sessione in sola lettura. Abilita esplicitamente le scritture.".into(),
            Busy(msg) => format!("Processo occupato: {}", diagnostic(msg)),
            Unsupported(msg) => format!("Operazione non supportata: {}", diagnostic(msg)),
            StaleBytes => "I byte in memoria non corrispondono a quelli attesi".into(),
            Timeout => "Tempo scaduto in attesa del fermo del thread".into(),
            PartialWrite {
                address,
                written,
                total,
            } => format!("Scrittura parziale a {address:X}: scritti {written} di {total} byte"),
        };
    }
    diagnostic(&format!("{error:#}"))
}
