//! Renders pages of the demo project offscreen, for looking at the UI without a window.
//!
//! `cargo run -p backline-ui --example shot -- OUT_DIR [page[:song[:scene[:block]]] ...]`

use backline_app::{App, Page};
use backline_engine::Engine;
use backline_model::Settings;
use std::sync::{Arc, Mutex};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = std::path::PathBuf::from(args.first().ok_or("usage: shot OUT_DIR [pages]")?);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let dir = std::env::temp_dir().join("backline-shot");
    let _ = std::fs::remove_dir_all(&dir);
    backline_app::demo::write(&dir)?;
    let settings = Settings::default();
    let app = Arc::new(Mutex::new(App::open(&dir, settings.clone(), Engine::offline(&settings))?));
    let pages =
        if args.len() > 1 { args[1..].to_vec() } else { vec!["home".into(), "instruments".into(), "songs".into()] };
    for spec in pages {
        let parts: Vec<&str> = spec.split(':').collect();
        {
            let mut a = app.lock().map_err(|e| e.to_string())?;
            let page: Page = serde_json::from_value(serde_json::json!(parts[0])).map_err(|e| e.to_string())?;
            a.ui.page = page;
            if page == Page::Instruments {
                a.ui.preset = parts.get(1).map(|s| s.to_string()).or(a.ui.preset.clone());
                a.ui.device = parts.get(2).map(|s| s.to_string());
            }
            if page == Page::Songs || page == Page::Stage {
                if let Some(song) = parts.get(1) {
                    a.cue(Some(song), parts.get(2).filter(|s| !s.is_empty()).copied());
                }
                a.ui.block = parts.get(3).and_then(|b| b.parse().ok());
            }
            a.sync();
        }
        let mut shell = backline_ui::Shell::new(Arc::clone(&app), backline_ui::Services::default());
        let mut harness = egui_kittest::Harness::builder()
            .with_size([1400.0, 900.0])
            .with_accessibility_check(false)
            .wgpu()
            .build_ui(|ui| {
                backline_ui::install(ui.ctx());
                shell.ui(ui);
            });
        harness.run_steps(6);
        let img = harness.render()?;
        let name = spec.replace([':', ' '], "_");
        img.save(out.join(format!("{name}.png"))).map_err(|e| e.to_string())?;
        println!("{}", out.join(format!("{name}.png")).display());
    }
    Ok(())
}
