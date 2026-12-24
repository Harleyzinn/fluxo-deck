//! Unit conversion for the command box: "10 km em milhas", "72 f para c", "2,5kg em lb".

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Length,
    Mass,
    Volume,
    Speed,
    Area,
    Time,
    Data,
    /// not a plain factor, see `to_celsius`
    Temp,
}

struct Unit {
    /// first name is the one shown
    names: &'static [&'static str],
    kind: Kind,
    /// value of 1 unit in the base unit of its kind
    factor: f64,
}

const fn u(kind: Kind, factor: f64, names: &'static [&'static str]) -> Unit {
    Unit { names, kind, factor }
}

/// Names are matched lowercase and without accents. Data sizes are 1024-based, like Windows shows them.
const UNITS: &[Unit] = &[
    u(Kind::Length, 0.001, &["mm", "milimetro", "milimetros", "millimeter", "millimeters"]),
    u(Kind::Length, 0.01, &["cm", "centimetro", "centimetros", "centimeter", "centimeters"]),
    u(Kind::Length, 1.0, &["m", "metro", "metros", "meter", "meters"]),
    u(Kind::Length, 1000.0, &["km", "quilometro", "quilometros", "kilometer", "kilometers"]),
    u(Kind::Length, 0.0254, &["pol", "polegada", "polegadas", "in", "inch", "inches", "\""]),
    u(Kind::Length, 0.3048, &["pés", "pes", "pe", "ft", "foot", "feet"]),
    u(Kind::Length, 0.9144, &["jardas", "jarda", "yd", "yard", "yards"]),
    u(Kind::Length, 1609.344, &["mi", "milha", "milhas", "mile", "miles"]),
    u(Kind::Mass, 0.001, &["mg", "miligrama", "miligramas"]),
    u(Kind::Mass, 1.0, &["g", "grama", "gramas", "gram", "grams"]),
    u(Kind::Mass, 1000.0, &["kg", "quilo", "quilos", "kilo", "kilos"]),
    u(Kind::Mass, 1_000_000.0, &["t", "tonelada", "toneladas", "ton", "tons"]),
    u(Kind::Mass, 28.349523125, &["oz", "onca", "oncas", "ounce", "ounces"]),
    u(Kind::Mass, 453.59237, &["lb", "lbs", "libra", "libras", "pound", "pounds"]),
    u(Kind::Volume, 0.001, &["ml", "mililitro", "mililitros"]),
    u(Kind::Volume, 1.0, &["L", "l", "litro", "litros", "liter", "liters"]),
    u(Kind::Volume, 1000.0, &["m³", "m3"]),
    u(Kind::Volume, 3.785411784, &["gal", "galao", "galoes", "gallon", "gallons"]),
    u(Kind::Speed, 1.0, &["km/h", "kmh"]),
    u(Kind::Speed, 3.6, &["m/s", "ms"]),
    u(Kind::Speed, 1.609344, &["mph"]),
    u(Kind::Speed, 1.852, &["nós", "nos", "no", "knot", "knots"]),
    u(Kind::Area, 1.0, &["m²", "m2"]),
    u(Kind::Area, 10_000.0, &["ha", "hectare", "hectares"]),
    u(Kind::Area, 1_000_000.0, &["km²", "km2"]),
    u(Kind::Time, 1.0, &["s", "seg", "segundo", "segundos", "sec", "second", "seconds"]),
    u(Kind::Time, 60.0, &["min", "minuto", "minutos", "minute", "minutes"]),
    u(Kind::Time, 3600.0, &["h", "hora", "horas", "hour", "hours"]),
    u(Kind::Time, 86_400.0, &["dias", "dia", "d", "day", "days"]),
    u(Kind::Time, 604_800.0, &["semanas", "semana", "week", "weeks"]),
    u(Kind::Data, 1.0, &["B", "b", "byte", "bytes"]),
    u(Kind::Data, 1024.0, &["KB", "kb"]),
    u(Kind::Data, 1_048_576.0, &["MB", "mb", "mega", "megas"]),
    u(Kind::Data, 1_073_741_824.0, &["GB", "gb", "giga", "gigas"]),
    u(Kind::Data, 1_099_511_627_776.0, &["TB", "tb", "tera", "teras"]),
    u(Kind::Temp, 0.0, &["°C", "c", "celsius", "°c"]),
    u(Kind::Temp, 1.0, &["°F", "f", "fahrenheit", "°f"]),
    u(Kind::Temp, 2.0, &["K", "k", "kelvin"]),
];

fn find(name: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| u.names.contains(&name))
}

fn to_celsius(v: f64, unit: f64) -> f64 {
    match unit as u8 {
        0 => v,
        1 => (v - 32.0) / 1.8,
        _ => v - 273.15,
    }
}

fn from_celsius(v: f64, unit: f64) -> f64 {
    match unit as u8 {
        0 => v,
        1 => v * 1.8 + 32.0,
        _ => v + 273.15,
    }
}

/// "1,500.5" <-> "1.500,5"
fn swap_separators(s: &str) -> String {
    let swap = |c| match c {
        ',' => '.',
        '.' => ',',
        c => c,
    };
    s.chars().map(swap).collect()
}

/// Brazilian or plain number, or the English way round when that is the language: "1.500,5", "1.500" (thousands), "2,5", "2.5".
pub fn number(s: &str) -> Option<f64> {
    let swapped: String;
    let s = if crate::lang::english() {
        swapped = swap_separators(s);
        &swapped
    } else {
        s
    };
    let groups = |s: &str| {
        let mut parts = s.trim_start_matches('-').split('.');
        let first = parts.next().unwrap_or("");
        let mut rest = parts.peekable();
        (1..=3).contains(&first.len()) && !first.starts_with('0') && rest.peek().is_some() && rest.all(|p| p.len() == 3)
    };
    let plain = match s.split_once(',') {
        Some((int, dec)) if !int.contains('.') || groups(int) => format!("{}.{dec}", int.replace('.', "")),
        Some(_) => return None,
        None if groups(s) => s.replace('.', ""),
        None => s.to_string(),
    };
    plain.parse().ok()
}

/// "10 km em milhas" -> (10, "km", "milhas")
pub fn split(text: &str) -> Option<(f64, &str, &str)> {
    let (left, to) =
        [" em ", " para ", " to "].iter().find_map(|s| text.split_once(s)).or_else(|| text.rsplit_once(" in "))?;
    let left = left.trim();
    let end = left.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-')))?;
    Some((number(&left[..end])?, left[end..].trim(), to.trim()))
}

/// `text` must already be lowercase without accents. Returns (value, name of the target unit).
pub fn convert(text: &str) -> Option<(f64, &'static str)> {
    let (v, from, to) = split(text)?;
    let (from, to) = (find(from)?, find(to)?);
    if from.kind != to.kind {
        return None;
    }
    let r = if from.kind == Kind::Temp {
        from_celsius(to_celsius(v, from.factor), to.factor)
    } else {
        v * from.factor / to.factor
    };
    r.is_finite().then_some((r, to.names[0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts() {
        for (text, want, unit) in [
            ("10 km em milhas", 6.213712, "mi"),
            ("2,5kg em lb", 5.511557, "lb"),
            ("72 f para c", 22.222222, "°C"),
            ("-40 c em f", -40.0, "°F"),
            ("0 c em k", 273.15, "K"),
            ("100 km/h em m/s", 27.777778, "m/s"),
            ("2 gb em mb", 2048.0, "MB"),
            ("90 min em horas", 1.5, "h"),
            ("5 pes em m", 1.524, "m"),
            ("1.500 m em km", 1.5, "km"),
            ("1.234,5 m em km", 1.2345, "km"),
            ("0.500 kg em g", 500.0, "g"),
            ("10 miles in kilometers", 16.09344, "km"),
            ("10 in in cm", 25.4, "cm"),
            ("3 feet to inches", 36.0, "pol"),
        ] {
            let (v, u) = convert(text).unwrap_or_else(|| panic!("{text}"));
            assert!((v - want).abs() < 1e-5 && u == unit, "{text} = {v} {u}");
        }
        for bad in ["", "km em mi", "10 km", "10 km em kg", "10 xyz em km", "1.2.3 km em m", "tarefa ir em casa"] {
            assert_eq!(convert(bad), None, "{bad}");
        }
    }

    #[test]
    fn english_numbers() {
        for (text, want) in [("1,500.5", 1500.5), ("1,500", 1500.0), ("25.50", 25.5), ("25,50", 25.5), ("0.500", 0.5)] {
            assert_eq!(number(&swap_separators(text)), Some(want), "{text}");
        }
    }

    #[test]
    fn unit_names_are_unique() {
        let mut all: Vec<&str> = UNITS.iter().flat_map(|u| u.names.iter().copied()).collect();
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
    }
}
