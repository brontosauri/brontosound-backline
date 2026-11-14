//! Renders pages of the demo project offscreen, for looking at the UI without a window.
//!
//! `cargo run -p backline-ui --example shot -- OUT_DIR [page[:song[:scene[:block]]] ...]`
//!
//! `SHOT_SIZE=1194x834` sets the window, `SHOT_TOUCH=1` lays out for touch, `SHOT_CLICK=Share`
//! clicks what has that label first (several: comma-separated), `SHOT_LIGHT=1` uses light colors,
//! `SHOT_FRAME=1` draws the desktop window's own frame.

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
    let settings = Settings { light: std::env::var_os("SHOT_LIGHT").is_some(), ..Settings::default() };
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
            a.ui.open = None;
            if page == Page::Songs || page == Page::Stage {
                if let Some(song) = parts.get(1) {
                    a.ui.open = Some(song.to_string());
                    a.cue(Some(song), parts.get(2).filter(|s| !s.is_empty()).copied());
                }
                a.ui.blocks =
                    parts.get(3).map(|b| b.split(',').filter_map(|b| b.parse().ok()).collect()).unwrap_or_default();
            }
            a.sync();
        }
        let touch = std::env::var_os("SHOT_TOUCH").is_some();
        let frameless = std::env::var_os("SHOT_FRAME").is_some();
        let services = backline_ui::Services { touch, frameless, ..Default::default() };
        let mut shell = backline_ui::Shell::new(Arc::clone(&app), services);
        let size = std::env::var("SHOT_SIZE").unwrap_or_else(|_| "1440x960".into());
        let (w, h) = size.split_once('x').ok_or("SHOT_SIZE is WxH")?;
        let size = [w.parse::<f32>().map_err(|e| e.to_string())?, h.parse::<f32>().map_err(|e| e.to_string())?];
        let mut harness =
            egui_kittest::Harness::builder().with_size(size).with_accessibility_check(false).wgpu().build_ui(|ui| {
                backline_ui::install(ui.ctx());
                shell.ui(ui);
            });
        harness.run_steps(6);
        for label in std::env::var("SHOT_CLICK").unwrap_or_default().split(',').filter(|l| !l.is_empty()) {
            use egui_kittest::kittest::Queryable as _;
            harness.get_by_label(label).click();
            harness.run_steps(6);
        }
        let img = harness.render()?;
        let name = spec.replace([':', ' '], "_");
        img.save(out.join(format!("{name}.png"))).map_err(|e| e.to_string())?;
        println!("{}", out.join(format!("{name}.png")).display());
    }
    Ok(())
}
