//! Drives a screen with real egui frames: finds a text on it, clicks, types.

use crate::theme::Palette;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Shape, Ui, vec2};

pub struct Screen {
    ctx: egui::Context,
    time: f64,
    texts: Vec<(String, Pos2)>,
}

impl Screen {
    pub fn new() -> Self {
        Self { ctx: egui::Context::default(), time: 0.0, texts: vec![] }
    }

    pub fn frame(&mut self, events: Vec<Event>, mut show: impl FnMut(&mut Ui)) {
        self.time += 0.5; // far apart, so two clicks are never a double click
        let rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 700.0));
        let input = egui::RawInput { events, time: Some(self.time), screen_rect: Some(rect), ..Default::default() };
        let mut out = self.ctx.run_ui(input, |ui| show(ui));
        out.textures_delta.clear();
        fn collect(s: &Shape, to: &mut Vec<(String, Pos2)>) {
            match s {
                Shape::Text(t) => to.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                Shape::Vec(v) => v.iter().for_each(|s| collect(s, to)),
                _ => {}
            }
        }
        self.texts.clear();
        out.shapes.iter().for_each(|s| collect(&s.shape, &mut self.texts));
    }

    pub fn has(&self, text: &str) -> bool {
        self.texts.iter().any(|t| t.0.contains(text))
    }

    pub fn click_at(&mut self, pos: Pos2, mut show: impl FnMut(&mut Ui)) {
        let button =
            |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for e in [Event::PointerMoved(pos), button(true), button(false)] {
            self.frame(vec![e], &mut show);
        }
        self.frame(vec![], show);
    }

    pub fn pos(&self, text: &str) -> Pos2 {
        let found = self.texts.iter().find(|t| t.0 == text);
        found.unwrap_or_else(|| panic!("{text:?} is not on screen: {:?}", self.texts)).1
    }

    pub fn click(&mut self, text: &str, show: impl FnMut(&mut Ui)) {
        self.click_at(self.pos(text), show);
    }

    pub fn write(&mut self, text: &str, show: impl FnMut(&mut Ui)) {
        self.frame(vec![Event::Text(text.into())], show);
    }

    pub fn enter(&mut self, mut show: impl FnMut(&mut Ui)) {
        let key = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![key], &mut show);
        self.frame(vec![], show);
    }
}

pub fn cx() -> crate::tabs::Cx {
    let pal = Palette::new(&crate::store::Settings::default());
    crate::tabs::Cx { pal, sys: Default::default(), now: chrono::Local::now() }
}
