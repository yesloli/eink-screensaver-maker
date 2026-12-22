//! N01 application skeleton: an empty eframe window.

use eframe::egui;

/// Root application state (extended by later nodes).
#[derive(Default)]
pub struct EsmApp;

impl EsmApp {
    /// Build the app state for a new window.
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self
    }
}

impl eframe::App for EsmApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| {
                ui.label(format!("{} {}", esm_core::APP_NAME, esm_core::APP_VERSION));
            });
        });
    }
}
