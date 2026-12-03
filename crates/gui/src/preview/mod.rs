//! 3D view of the antenna: orthographic, drag to turn, scroll to zoom.

mod camera;
mod draw;
mod overlay;

use view::{current, pattern, scene};

pub use camera::View;

use egui::{PointerButton, Rect, Sense, Ui, Vec2};
use model::Antenna;
use nec::FreqResult;

/// What to lay over the wires.
#[derive(Clone, Copy)]
pub struct Layers {
    pub pattern: bool,
    pub current: bool,
    /// Give the view the whole middle of the window.
    pub large: bool,
    /// Wire to pick out, for the editor.
    pub highlight: Option<usize>,
}

impl Default for Layers {
    fn default() -> Self {
        Layers {
            pattern: true,
            current: false,
            large: false,
            highlight: None,
        }
    }
}

/// A solution and the antenna it belongs to, for the overlays.
pub type Solved<'a> = Option<(&'a Antenna, &'a FreqResult)>;

pub fn show(
    ui: &mut Ui,
    antenna: &Antenna,
    solved: Solved<'_>,
    view: &mut View,
    layers: &mut Layers,
) {
    let size = ui.available_size().max(Vec2::new(200.0, 160.0));
    let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
    let drag = response.drag_delta();
    if response.dragged_by(PointerButton::Primary) {
        view.turn(f64::from(drag.x), f64::from(drag.y));
    } else {
        view.pan_by(drag);
    }
    if response.hovered() {
        view.zoom_by(f64::from(ui.input(|i| i.smooth_scroll_delta.y)));
    }
    if response.double_clicked() {
        view.reset();
    }
    if !antenna.wires.is_empty() {
        let colours = draw::Colours::from(ui.visuals());
        draw::scene(
            &painter,
            response.rect,
            antenna,
            solved,
            *view,
            *layers,
            &colours,
        );
    }
    toggles(ui, response.rect, view, layers);
}

fn toggles(ui: &mut Ui, rect: Rect, view: &mut View, layers: &mut Layers) {
    let corner = rect.right_top();
    let area = Rect::from_min_max(
        corner - Vec2::new(110.0, 0.0),
        corner + Vec2::new(0.0, 92.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        // the old zoom and position mean nothing in the other framing
        if ui.checkbox(&mut view.close_up, "Close up").changed() {
            view.reframe();
        }
        ui.checkbox(&mut layers.pattern, "Pattern");
        ui.checkbox(&mut layers.current, "Current");
        ui.checkbox(&mut layers.large, "Large view");
    });
}
