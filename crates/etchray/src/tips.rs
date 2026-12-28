//! Hover tooltips that stay clear of the mouse pointer.

use eframe::egui::{self, accesskit::Role, Rect, Response, WidgetText};

/// A desktop arrow cursor has its hotspot at the top-left and its bitmap grows right and down.
/// Standard themes use a 24-32 px bitmap (scaled with the desktop): reserve that much room after
/// the pointer so the help text never appears under the cursor.
const CURSOR_EXTENT: egui::Vec2 = egui::vec2(24.0, 28.0);
/// Space between the reserved cursor box and the help text.
const CURSOR_GAP: f32 = 6.0;

pub trait Tip {
    /// Show `text` as hover help for an enabled widget, placed clear of the cursor.
    fn tip<T: Into<WidgetText>>(self, text: T) -> Self;
    /// Show `text` as hover help while the widget is disabled, placed clear of the cursor.
    fn disabled_tip<T: Into<WidgetText>>(self, text: T) -> Self;
}

impl Tip for Response {
    fn tip<T: Into<WidgetText>>(self, text: T) -> Self {
        show(&self, true, text.into());
        self
    }

    fn disabled_tip<T: Into<WidgetText>>(self, text: T) -> Self {
        show(&self, false, text.into());
        self
    }
}

fn show(response: &Response, when_enabled: bool, text: WidgetText) {
    describe(response, text.text());
    let mut tooltip = if when_enabled { egui::Tooltip::for_enabled(response) } else { egui::Tooltip::for_disabled(response) };
    // Anchor to the space the cursor occupies instead of the widget's rectangle: an icon's edge
    // can sit right under the pointer, which puts the help text on top of the cursor bitmap.
    if let Some(pos) = response.ctx.pointer_hover_pos() {
        tooltip.popup = tooltip.popup.anchor(Rect::from_min_size(pos, CURSOR_EXTENT)).gap(CURSOR_GAP);
    }
    tooltip.show(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.add(egui::Label::new(text));
    });
}

/// The same accessible description/name that `Response::on_hover_text` gives widgets.
fn describe(response: &Response, text: &str) {
    if response.ctx.has_accesskit_node(response.id) {
        response.ctx.accesskit_node_builder(response.id, |node| {
            if node.description().is_none() {
                node.set_description(text);
            }
            if node.role() != Role::Label && node.labelled_by().is_empty() && node.label().is_none_or(str::is_empty) {
                node.set_label(text);
            }
        });
    }
}
