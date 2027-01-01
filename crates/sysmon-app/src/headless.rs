//! Runs the program without a window, for tests and screenshots. Input events are the same as
//! in the real window. Time is made up, so that everything is repeatable.

use egui::{
    ClippedPrimitive, ColorImage, Context, Event, Pos2, RawInput, Rect, Vec2, ViewportId, accesskit,
};
#[cfg(test)]
use egui::{Key, Modifiers, PointerButton, Role, pos2};

use crate::app::App;
use crate::raster::{Textures, paint};

const FRAME_SECONDS: f64 = 1.0 / 60.0;
/// Animations are over after this many frames.
const MAX_FRAMES: u32 = 120;

/// The program without a window.
pub(crate) struct Headless {
    ctx: Context,
    pub(crate) app: App,
    pub(crate) size: Vec2,
    scale: f32,
    time: f64,
    textures: Textures,
    picture: Vec<ClippedPrimitive>,
    /// The last text that was copied.
    #[cfg(test)]
    pub(crate) copied: Option<String>,
    /// What the window was told to do.
    #[cfg(test)]
    pub(crate) commands: Vec<egui::ViewportCommand>,
    /// What a screen reader would see.
    nodes: Vec<(accesskit::NodeId, accesskit::Node)>,
}

impl Headless {
    pub(crate) fn new(size: Vec2, scale: f32) -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut headless = Self {
            app: App::new(&ctx),
            ctx,
            size,
            scale,
            time: 0.0,
            textures: Textures::default(),
            picture: Vec::new(),
            nodes: Vec::new(),
            #[cfg(test)]
            copied: None,
            #[cfg(test)]
            commands: Vec::new(),
        };
        headless.settle();
        headless
    }

    /// Gives the program some input events in one frame. Returns whether it wants another frame.
    pub(crate) fn frame(&mut self, events: Vec<Event>) -> bool {
        self.time += FRAME_SECONDS;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            predicted_dt: FRAME_SECONDS as f32,
            events,
            ..Default::default()
        };
        if let Some(viewport) = input.viewports.get_mut(&ViewportId::ROOT) {
            viewport.native_pixels_per_point = Some(self.scale);
        }
        let app = &mut self.app;
        let output = self.ctx.run_ui(input, |ui| app.ui(ui));
        self.textures.update(output.textures_delta);
        self.picture = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        #[cfg(test)]
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied = Some(text.clone());
            }
        }
        if let Some(update) = output.platform_output.accesskit_update {
            self.nodes = update.nodes;
        }
        let root = output.viewport_output.get(&ViewportId::ROOT);
        #[cfg(test)]
        if let Some(viewport) = root {
            self.commands.extend(viewport.commands.iter().cloned());
        }
        root.is_some_and(|viewport| viewport.repaint_delay.is_zero())
    }

    #[cfg(test)]
    /// Gives the program events, one frame each, and waits for all animations.
    pub(crate) fn input(&mut self, events: impl IntoIterator<Item = Event>) {
        for event in events {
            self.frame(vec![event]);
        }
        self.settle();
    }

    fn settle(&mut self) {
        // The first frame may not know yet that another one is needed.
        self.frame(Vec::new());
        for _ in 0..MAX_FRAMES {
            if !self.frame(Vec::new()) {
                break;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn click(&mut self, pos: Pos2) {
        self.click_with(pos, PointerButton::Primary);
    }

    #[cfg(test)]
    pub(crate) fn right_click(&mut self, pos: Pos2) {
        self.click_with(pos, PointerButton::Secondary);
    }

    #[cfg(test)]
    fn click_with(&mut self, pos: Pos2, which: PointerButton) {
        let press = [true, false].map(|pressed| button(pos, which, pressed));
        let mut events = vec![Event::PointerMoved(pos)];
        events.extend(press);
        self.input(events);
        // So that the next click is not taken for a double click.
        self.time += 1.0;
    }

    #[cfg(test)]
    pub(crate) fn key(&mut self, key: Key) {
        self.input([true, false].map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }));
    }

    /// Waits until the scan is done.
    pub(crate) fn wait(&mut self) {
        self.app.finish_scan();
        self.settle();
    }

    #[cfg(test)]
    /// The middle of the button with this text.
    pub(crate) fn button(&self, label: &str) -> Option<Pos2> {
        self.place(label, |role| role == Role::Button)
    }

    #[cfg(test)]
    /// Whether the button with this text is there, but cannot be used.
    pub(crate) fn grey(&self, label: &str) -> bool {
        let mut nodes = self.nodes.iter().map(|(_, node)| node);
        nodes.any(|node| {
            node.role() == Role::Button && node.label() == Some(label) && node.is_disabled()
        })
    }

    #[cfg(test)]
    /// The middle of anything with this text.
    pub(crate) fn text(&self, label: &str) -> Option<Pos2> {
        self.place(label, |_| true)
    }

    #[cfg(test)]
    /// The middle of the box to tick with this text.
    pub(crate) fn tick(&self, label: &str) -> Option<Pos2> {
        self.place(label, |role| role == Role::CheckBox)
    }

    #[cfg(test)]
    fn place(&self, label: &str, role: impl Fn(Role) -> bool) -> Option<Pos2> {
        let mut nodes = self.nodes.iter().map(|(_, node)| node);
        let node =
            nodes.find(|node| role(node.role()) && node.label().or(node.value()) == Some(label))?;
        middle(node)
    }

    /// All texts that a screen reader would read.
    #[cfg(test)]
    pub(crate) fn texts(&self) -> Vec<&str> {
        let nodes = self.nodes.iter();
        nodes
            .filter_map(|(_, node)| node.label().or(node.value()))
            .collect()
    }

    pub(crate) fn screenshot(&self) -> ColorImage {
        let [width, height] = (self.size * self.scale).round().into();
        let size = [width as usize, height as usize];
        paint(&self.picture, &self.textures, size, self.scale)
    }
}

#[cfg(test)]
fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

#[cfg(test)]
fn middle(node: &accesskit::Node) -> Option<Pos2> {
    let bounds = node.bounds()?;
    Some(pos2(
        ((bounds.x0 + bounds.x1) / 2.0) as f32,
        ((bounds.y0 + bounds.y1) / 2.0) as f32,
    ))
}
