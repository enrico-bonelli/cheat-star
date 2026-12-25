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
