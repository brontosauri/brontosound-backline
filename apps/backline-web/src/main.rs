//! The app in the browser: the demo project in memory, built-in devices, WebAudio output.
//! Build with `trunk serve --release` in this folder.

#[cfg(target_arch = "wasm32")]
fn main() {
    use backline_app::{App, demo};
    use backline_engine::Engine;
    use backline_model::Settings;
    use std::sync::{Arc, Mutex};
    use wasm_bindgen::JsCast as _;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    wasm_bindgen_futures::spawn_local(async {
        let Some(canvas) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("app"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        else {
            log::error!("missing <canvas id=\"app\">");
            return;
        };
        let runner = eframe::WebRunner::new();
        let start = runner.start(
            canvas,
            eframe::WebOptions::default(),
            Box::new(|cc| {
                backline_ui::install(&cc.egui_ctx);
                let settings = Settings::default();
                let project = demo::project(std::path::Path::new(""));
                let app = App::in_memory(project, settings.clone(), Engine::new(&settings));
                let shell = backline_ui::Shell::new(Arc::new(Mutex::new(app)), backline_ui::Services::default());
                Ok(Box::new(Web(shell)))
            }),
        );
        if let Err(e) = start.await {
            log::error!("cannot start: {e:?}");
        }
    });
}

#[cfg(target_arch = "wasm32")]
struct Web(backline_ui::Shell);

#[cfg(target_arch = "wasm32")]
impl eframe::App for Web {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("backline-web runs in the browser: `trunk serve --release` in apps/backline-web");
}
