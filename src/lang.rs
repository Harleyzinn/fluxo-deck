//! Texts in Portuguese and English. The code holds both side by side; the setting picks one.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn set(english: bool) {
    ENGLISH.store(english, Ordering::Relaxed);
}

/// `tr!("Sair", "Quit")`
macro_rules! tr {
    ($pt:literal, $en:literal) => {
        if $crate::lang::english() { $en } else { $pt }
    };
}

/// `format!` in the language on screen: `trf!("{n} dias", "{n} days")`
macro_rules! trf {
    ($pt:literal, $en:literal $($args:tt)*) => {
        if $crate::lang::english() { format!($en $($args)*) } else { format!($pt $($args)*) }
    };
}

/// Decimal separator of the language on screen, for a number written with a point.
pub fn decimal(s: String) -> String {
    if english() { s } else { s.replace('.', ",") }
}

/// Names kept in constants or in the user's files, always in Portuguese there.
pub fn named(pt: &str) -> &str {
    if english() { in_english(pt) } else { pt }
}

fn in_english(pt: &str) -> &str {
    match pt {
        "Seg" => "Mon",
        "Ter" => "Tue",
        "Qua" => "Wed",
        "Qui" => "Thu",
        "Sex" => "Fri",
        "Sáb" => "Sat",
        "Dom" => "Sun",
        "Janeiro" => "January",
        "Fevereiro" => "February",
        "Março" => "March",
        "Abril" => "April",
        "Maio" => "May",
        "Junho" => "June",
        "Julho" => "July",
        "Agosto" => "August",
        "Setembro" => "September",
        "Outubro" => "October",
        "Novembro" => "November",
        "Dezembro" => "December",
        "Não repete" => "Does not repeat",
        "Diário" => "Daily",
        "Semanal" => "Weekly",
        "Mensal" => "Monthly",
        "Anual" => "Yearly",
        "Relógio" => "Clock",
        "Rede" => "Network",
        "Tarefas" => "Tasks",
        "Clima" => "Weather",
        "Cotações" => "Rates",
        "Próximos eventos" => "Next events",
        "Notícias" => "News",
        "Tempo de uso" => "Screen time",
        "Contagem regressiva" => "Countdown",
        "Mídia" => "Media",
        "Disco" => "Disk",
        "Latência" => "Latency",
        "Hábitos" => "Habits",
        "Baterias" => "Batteries",
        "Gastos" => "Expenses",
        "Foco" => "Focus",
        "Memória" => "Memory",
        "Dólar" => "US dollar",
        "Libra" => "Pound",
        "Peso argentino" => "Argentine peso",
        "Iene" => "Yen",
        "Dólar canadense" => "Canadian dollar",
        "Franco suíço" => "Swiss franc",
        "Comida" => "Food",
        "Transporte" => "Transport",
        "Casa" => "Home",
        "Lazer" => "Leisure",
        "Jogos" => "Games",
        "Saúde" => "Health",
        "Compras" => "Shopping",
        "Outros" => "Other",
        "Entrada" => "Income",
        "receptor 2.4 GHz" => "2.4 GHz receiver",
        "HID padrão" => "standard HID",
        "Backup restaurado. Os dados anteriores também foram guardados." => {
            "Backup restored. The previous data was kept too."
        }
        "Roblox, tempo de uso e periféricos" => "Roblox, screen time and peripherals",
        "Estudo e foco" => "Study and focus",
        "Pomodoro e tempo de uso do PC" => "Pomodoro and PC screen time",
        "Dinheiro" => "Money",
        "Gastos e cotações" => "Expenses and rates",
        "Ficar por dentro" => "Stay informed",
        "Notícias dos seus sites" => "News from your sites",
        "Cuidar do PC" => "Take care of the PC",
        "Sistema, hardware, disco e baterias" => "System, hardware, disk and batteries",
        "Ver uma IA treinando" => "Watch an AI train",
        "Rede neural ao vivo" => "Live neural network",
        "Fundo" => "Background",
        "Painéis" => "Panels",
        "Texto" => "Text",
        "Texto fraco" => "Faint text",
        "Destaque" => "Accent",
        "Segundo destaque" => "Second accent",
        "Todos" => "All",
        "Favoritos" => "Favorites",
        "Meus" => "Mine",
        "Do Deck" => "From the Deck",
        "Animes" => "Anime",
        "Atmosferas" => "Moods",
        "Música" => "Music",
        "Cinema" => "Movies",
        "Preto e branco" => "Black and white",
        "Grafite" => "Graphite",
        "Meia-noite" => "Midnight",
        "Floresta" => "Forest",
        "Vinho" => "Wine",
        "Roxo" => "Purple",
        "Terminal âmbar" => "Amber terminal",
        "Claro" => "Light",
        "Do tema" => "From the theme",
        "Cinza claro" => "Light gray",
        "Cinza" => "Gray",
        "Azul" => "Blue",
        "Verde" => "Green",
        "Amarelo" => "Yellow",
        "Laranja" => "Orange",
        "Rosa" => "Pink",
        "Lilás" => "Lilac",
        "pol" => "in",
        "pés" => "ft",
        "jardas" => "yd",
        "nós" => "knots",
        "dias" => "days",
        "semanas" => "weeks",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The setting is global, so the tests never turn English on; they look at the table itself.
    #[test]
    fn names() {
        assert_eq!((tr!("Sair", "Quit"), trf!("{} dias", "{} days", 2)), ("Sair", "2 dias".to_string()));
        assert_eq!((named("Seg"), in_english("Seg"), in_english("Mercado")), ("Seg", "Mon", "Mercado"));
        assert_eq!(decimal("1.5".into()), "1,5");
        for (_, label) in crate::tabs::home::CARDS {
            assert!(in_english(label).is_ascii(), "{label}");
        }
        for t in crate::theme::THEMES.iter().map(|t| t.name).chain(crate::theme::ACCENTS.map(|a| a.0)) {
            assert_ne!(in_english(t), t);
        }
    }
}
