//! Desktop app and command line.
//!
//! ```text
//! backline [PROJECT]              open the app (default: the last project, else the demo)
//! backline mcp [PROJECT] [--audio] MCP server on stdin/stdout, without a window
//! backline demo DIR               write the demo project into DIR
//! ```

use backline_app::{App, demo, load_settings, mcp, settings_path, share};
use backline_engine::Engine;
use backline_model::brand;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("{} {}", brand::NAME, env!("CARGO_PKG_VERSION"));
            0
        }
        Some("--help" | "-h") => {
            println!(
                "{}",
                include_str!("main.rs")
                    .lines()
                    .skip(2)
                    .take(5)
                    .map(|l| l.trim_start_matches("//! "))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            0
        }
        Some("demo") => match args.get(1) {
            Some(dir) => report(demo::write(&PathBuf::from(dir))),
            None => report(Err("usage: demo DIR".into())),
        },
        Some("mcp") => {
            let dir = args.iter().skip(1).find(|a| !a.starts_with("--")).map(PathBuf::from);
            report(serve_mcp(dir, args.iter().any(|a| a == "--audio")))
        }
        dir => report(desktop(dir.map(PathBuf::from))),
    };
    std::process::exit(code);
}

fn report(r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// Where "Open demo" writes the demo project.
fn demo_dir() -> Option<PathBuf> {
    settings_path().and_then(|p| p.parent().map(|d| d.join("Demo")))
}

/// The folder to open: the argument, else the last project, else the demo (written on first use).
fn project_dir(arg: Option<PathBuf>, last: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(dir) = arg.or(last.filter(|p| p.is_dir())) {
        return Ok(dir);
    }
    let dir = demo_dir().unwrap_or_else(|| std::env::temp_dir().join("backline-demo"));
    if !dir.join("project.json").is_file() {
        demo::write(&dir)?;
    }
    Ok(dir)
}

fn serve_mcp(dir: Option<PathBuf>, audio: bool) -> Result<(), String> {
    let settings = load_settings();
    let dir = project_dir(dir, settings.last_project.clone())?;
    let engine = if audio { Engine::new(&settings) } else { Engine::offline(&settings) };
    let mut app = App::open(&dir, settings, engine)?;
    app.settings_file = settings_path();
    app.save_settings();
    let app = Arc::new(Mutex::new(app));
    share::start(Arc::clone(&app), || {});
    mcp::serve_stdio(&app);
    app.lock().map_err(|e| e.to_string())?.save();
    Ok(())
}

/// Shows a file in the system's file manager.
fn reveal(path: &std::path::Path) {
    let opened = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else if cfg!(windows) {
        std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn()
    } else {
        // xdg-open shows folders: a file's folder, then.
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        std::process::Command::new("xdg-open").arg(dir).spawn()
    };
    if let Err(e) = opened {
        log::warn!("cannot show {}: {e}", path.display());
    }
}

struct Desktop {
    shell: backline_ui::Shell,
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.shell.ui(ui);
        if let Ok(app) = self.shell.app().try_lock() {
            let title = format!("{} — {}", brand::NAME, app.project.name());
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    /// Transparent: the corners outside the window's rounded frame show what is behind it.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self) {
        if let Ok(mut app) = self.shell.app().lock() {
            app.engine.stop();
            app.save();
        }
    }
}

fn desktop(arg: Option<PathBuf>) -> Result<(), String> {
    let settings = load_settings();
    let dir = project_dir(arg, settings.last_project.clone())?;
    let engine = Engine::new(&settings);
    let mcp_port = settings.mcp_port;
    let mut app = match App::open(&dir, settings.clone(), engine) {
        Ok(app) => app,
        Err(e) => {
            log::error!("{e}; opening the demo instead");
            let demo = project_dir(None, None)?;
            App::open(&demo, settings.clone(), Engine::new(&settings))?
        }
    };
    app.settings_file = settings_path();
    app.save_settings();
    let app = Arc::new(Mutex::new(app));
    let services = backline_ui::Services {
        pick_folder: Some(Box::new(|title: &str| rfd::FileDialog::new().set_title(title).pick_folder())),
        pick_file: Some(Box::new(|title: &str| rfd::FileDialog::new().set_title(title).pick_file())),
        reveal: Some(Box::new(reveal)),
        demo_dir: demo_dir(),
        touch: false,
        frameless: true,
    };
    let shell = backline_ui::Shell::new(Arc::clone(&app), services);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(brand::NAME)
            .with_inner_size([1400.0, 900.0])
            .with_min_inner_size([900.0, 600.0])
            .with_decorations(false)
            .with_transparent(true),
        ..Default::default()
    };
    let result = eframe::run_native(
        brand::ID,
        options,
        Box::new(move |cc| {
            backline_ui::install(&cc.egui_ctx);
            if let Some(port) = mcp_port {
                let ctx = cc.egui_ctx.clone();
                match mcp::serve_http(Arc::clone(&app), port, move || ctx.request_repaint()) {
                    Ok(()) => log::info!("MCP on http://127.0.0.1:{port}/mcp"),
                    Err(e) => log::warn!("MCP server: {e}"),
                }
            }
            let ctx = cc.egui_ctx.clone();
            share::start(Arc::clone(&app), move || ctx.request_repaint());
            Ok(Box::new(Desktop { shell }))
        }),
    );
    backline_devices::shutdown();
    result.map_err(|e| e.to_string())
}
