//! One module per sidebar tab plus the shared per-frame context.

use crate::sysmon::SysSnapshot;
use crate::theme::{Icon, Palette};
use std::sync::Arc;

pub mod agenda;
pub mod disk;
pub mod focus;
pub mod hardware;
pub mod home;
pub mod market;
pub mod media;
pub mod money;
pub mod neural;
pub mod news;
pub mod notes;
pub mod peripherals;
pub mod roblox;
pub mod settings;
pub mod system;
pub mod tools;
pub mod usage;
pub mod weather;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    System,
    Neural,
    Focus,
    Notes,
    Media,
    Hardware,
    Peripherals,
    Weather,
    Agenda,
    Disk,
    Tools,
    Market,
    News,
    Usage,
    Settings,
    Roblox,
    Money,
}

impl Tab {
    /// The settings file keeps positions in this list, so new tabs go at the end.
    pub const ALL: [Tab; 18] = [
        Tab::Home,
        Tab::System,
        Tab::Hardware,
        Tab::Media,
        Tab::Weather,
        Tab::Agenda,
        Tab::Disk,
        Tab::Tools,
        Tab::Peripherals,
        Tab::Neural,
        Tab::Focus,
        Tab::Notes,
        Tab::Market,
        Tab::News,
        Tab::Usage,
        Tab::Settings,
        Tab::Roblox,
        Tab::Money,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Home => "Home",
            Tab::System => "Sistema",
            Tab::Neural => "Neural",
            Tab::Focus => "Foco",
            Tab::Notes => "Notas",
            Tab::Media => "Mídia",
            Tab::Hardware => "Hardware",
            Tab::Peripherals => "Periféricos",
            Tab::Weather => "Clima",
            Tab::Agenda => "Agenda",
            Tab::Disk => "Disco",
            Tab::Tools => "Ferramentas",
            Tab::Market => "Cotações",
            Tab::News => "Notícias",
            Tab::Usage => "Uso do PC",
            Tab::Settings => "Config",
            Tab::Roblox => "Roblox",
            Tab::Money => "Gastos",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Tab::Home => Icon::Home,
            Tab::System => Icon::Chart,
            Tab::Neural => Icon::Neuron,
            Tab::Focus => Icon::Clock,
            Tab::Notes => Icon::Note,
            Tab::Media => Icon::Play,
            Tab::Hardware => Icon::Chip,
            Tab::Peripherals => Icon::Mouse,
            Tab::Weather => Icon::Cloud,
            Tab::Agenda => Icon::Calendar,
            Tab::Disk => Icon::Disk,
            Tab::Tools => Icon::Tools,
            Tab::Market => Icon::Trend,
            Tab::News => Icon::News,
            Tab::Usage => Icon::Hourglass,
            Tab::Settings => Icon::Gear,
            Tab::Roblox => Icon::Blocks,
            Tab::Money => Icon::Coin,
        }
    }

    /// Name used in the settings file.
    pub fn key(self) -> String {
        format!("{self:?}").to_lowercase()
    }

    /// Side menu as the user arranged it: Home always first and Config always last, so neither gets lost.
    pub fn menu(s: &crate::store::Settings) -> Vec<Tab> {
        let mut v: Vec<Tab> = Tab::movable().into_iter().filter(|t| !s.tabs_hidden.contains(&t.key())).collect();
        crate::store::arrange(&mut v, &s.tabs_order, |t| t.key());
        v.insert(0, Tab::Home);
        v.push(Tab::Settings);
        v
    }

    pub fn movable() -> Vec<Tab> {
        Tab::ALL.into_iter().filter(|t| !matches!(t, Tab::Home | Tab::Settings)).collect()
    }

    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Tab {
        Tab::ALL.get(i).copied().unwrap_or(Tab::Home)
    }
}

/// Read-only data every tab needs each frame.
pub struct Cx {
    pub pal: Palette,
    pub sys: Arc<SysSnapshot>,
    pub now: chrono::DateTime<chrono::Local>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Settings;

    #[test]
    fn menu_follows_the_user() {
        let m = Tab::menu(&Settings::default());
        assert_eq!((m.len(), m[0], m[m.len() - 1]), (Tab::ALL.len(), Tab::Home, Tab::Settings));
        assert_eq!(Tab::from_index(15), Tab::Settings); // saved by older versions
        let s = Settings {
            tabs_order: ["notes", "sumiu", "media"].map(String::from).to_vec(),
            tabs_hidden: ["neural", "home", "settings"].map(String::from).to_vec(),
            ..Settings::default()
        };
        let m = Tab::menu(&s);
        assert_eq!(m[..4], [Tab::Home, Tab::Notes, Tab::Media, Tab::System]);
        assert_eq!((m.len(), m.last()), (Tab::ALL.len() - 1, Some(&Tab::Settings)));
        assert!(!m.contains(&Tab::Neural));
    }
}
