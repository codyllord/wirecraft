//! 3D view of the antenna: orthographic, drag to turn, scroll to zoom.

mod camera;
mod draw;
mod scene;

pub use camera::View;

use egui::{PointerButton, Rect, Sense, Ui, Vec2};
use model::Antenna;

pub fn show(ui: &mut Ui, antenna: &Antenna, view: &mut View) {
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
        draw::scene(&painter, response.rect, antenna, *view, &colours);
    }
    let corner = response.rect.right_top();
    let toggle = Rect::from_min_max(corner - Vec2::new(90.0, 0.0), corner + Vec2::new(0.0, 22.0));
    let checkbox = egui::Checkbox::new(&mut view.close_up, "Close up");
    if ui.put(toggle, checkbox).changed() {
        // the old zoom and position mean nothing in the new framing
        view.reset();
    }
}
