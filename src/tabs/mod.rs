//! One module per sidebar tab plus the shared per-frame context.

use crate::sysmon::SysSnapshot;
use crate::theme::{Icon, Palette};
use std::sync::Arc;

pub mod focus;
pub mod hardware;
pub mod media;
pub mod home;
pub mod neural;
pub mod notes;
pub mod settings;
pub mod system;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    System,
    Neural,
    Focus,
    Notes,
    Media,
    Hardware,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 8] =
        [Tab::Home, Tab::System, Tab::Neural, Tab::Focus, Tab::Notes, Tab::Media, Tab::Hardware, Tab::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Home => "Home",
            Tab::System => "Sistema",
            Tab::Neural => "Neural",
            Tab::Focus => "Foco",
            Tab::Notes => "Notas",
            Tab::Media => "Mídia",
            Tab::Hardware => "Hardware",
            Tab::Settings => "Config",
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
            Tab::Settings => Icon::Gear,
        }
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
