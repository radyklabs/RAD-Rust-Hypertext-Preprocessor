use crate::config::{DesktopConfig, RadrConfig};
use crate::server;
use std::fs;
use std::path::Path;
use tao::dpi::LogicalSize;
use tao::event::{ElementState, Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::keyboard::{Key, ModifiersState};
use tao::window::{Fullscreen, Icon, Theme, WindowBuilder};
use wry::WebViewBuilder;

enum UserEvent {
    DragWindow,
    Minimize,
    ToggleMaximize,
    Close,
    SetTitle(String),
}

pub fn launch_desktop(cfg: &DesktopConfig) -> Result<(), String> {
    let script_path = Path::new(&cfg.entry);
    if !script_path.exists() || !script_path.is_file() {
        return Err(format!(
            "[Desktop Error] File '{}' tidak ditemukan",
            cfg.entry
        ));
    }

    let canon_script = fs::canonicalize(script_path)
        .map_err(|e| format!("[Desktop Error] Gagal memvalidasi path: {}", e))?;

    let root_dir = canon_script
        .parent()
        .ok_or("[Desktop Error] Gagal menentukan direktori induk aplikasi")?;

    let file_name = canon_script
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("[Desktop Error] Nama file tidak valid")?;

    let port = server::start_background_server(&cfg.host, cfg.port, root_dir)?;
    // WebView di PC lokal tetap mengakses via 127.0.0.1 meskipun bind ke 0.0.0.0
    let start_url = format!("http://127.0.0.1:{}/{}", port, file_name);

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let ipc_proxy = event_loop.create_proxy();
    let title_proxy = event_loop.create_proxy();

    let win_theme = match cfg.theme.to_lowercase().as_str() {
        "dark" => Some(Theme::Dark),
        "light" => Some(Theme::Light),
        _ => None,
    };

    let mut win_builder = WindowBuilder::new()
        .with_title(&cfg.title)
        .with_inner_size(LogicalSize::new(cfg.width, cfg.height))
        .with_decorations(!cfg.frameless)
        .with_maximized(cfg.maximized)
        .with_resizable(cfg.resizable)
        .with_always_on_top(cfg.always_on_top)
        .with_theme(win_theme);

    if let Some(ref icon_path_str) = cfg.icon {
        let resolved_icon = RadrConfig::resolve_relative_to_exe(icon_path_str);
        match load_window_icon(&resolved_icon) {
            Ok(icon) => win_builder = win_builder.with_window_icon(Some(icon)),
            Err(e) => eprintln!("[Icon Warning] {}", e),
        }
    }

    if cfg.fullscreen {
        win_builder = win_builder.with_fullscreen(Some(Fullscreen::Borderless(None)));
    }

    let window = win_builder
        .build(&event_loop)
        .map_err(|e| format!("[Desktop Error] Gagal membuat jendela OS: {}", e))?;

    let enable_dynamic_title = cfg.dynamic_title;

    let builder = WebViewBuilder::new()
        .with_url(&start_url)
        .with_devtools(cfg.devtools)
        .with_document_title_changed_handler(move |new_title| {
            if enable_dynamic_title && !new_title.trim().is_empty() {
                let _ = title_proxy.send_event(UserEvent::SetTitle(new_title));
            }
        })
        .with_ipc_handler(move |req| match req.body().as_str() {
            "drag" => {
                let _ = ipc_proxy.send_event(UserEvent::DragWindow);
            }
            "minimize" => {
                let _ = ipc_proxy.send_event(UserEvent::Minimize);
            }
            "maximize" => {
                let _ = ipc_proxy.send_event(UserEvent::ToggleMaximize);
            }
            "close" => {
                let _ = ipc_proxy.send_event(UserEvent::Close);
            }
            _ => {}
        });

    #[cfg(not(target_os = "linux"))]
    let webview = builder
        .build(&window)
        .map_err(|e| format!("[Desktop Error] Gagal menginisialisasi WebView: {}", e))?;

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .ok_or("[Desktop Error] Gagal mengambil container GTK")?;
        builder
            .build_gtk(vbox)
            .map_err(|e| format!("[Desktop Error] Gagal menginisialisasi WebKitGTK: {}", e))?
    };

    let mut webview_opt = Some(webview);
    let mut window_opt = Some(window);
    let mut modifiers = ModifiersState::empty();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::NewEvents(StartCause::Init) => {
                println!("Aplikasi Desktop RSHP aktif -> {}", start_url);
            }
            Event::UserEvent(UserEvent::DragWindow) => {
                if let Some(ref win) = window_opt {
                    let _ = win.drag_window();
                }
            }
            Event::UserEvent(UserEvent::Minimize) => {
                if let Some(ref win) = window_opt {
                    win.set_minimized(true);
                }
            }
            Event::UserEvent(UserEvent::ToggleMaximize) => {
                if let Some(ref win) = window_opt {
                    win.set_maximized(!win.is_maximized());
                }
            }
            Event::UserEvent(UserEvent::SetTitle(new_title)) => {
                if let Some(ref win) = window_opt {
                    win.set_title(&new_title);
                }
            }
            Event::UserEvent(UserEvent::Close) => {
                webview_opt.take();
                window_opt.take();
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                webview_opt.take();
                window_opt.take();
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::ModifiersChanged(m),
                ..
            } => {
                modifiers = m;
            }
            Event::WindowEvent {
                event:
                    WindowEvent::KeyboardInput {
                        event:
                            tao::event::KeyEvent {
                                logical_key: Key::Character(ch),
                                state: ElementState::Pressed,
                                ..
                            },
                        ..
                    },
                ..
            } if modifiers.super_key() && ch.eq_ignore_ascii_case("q") => {
                webview_opt.take();
                window_opt.take();
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                webview_opt.take();
                window_opt.take();
            }
            _ => (),
        }
    });
}

fn load_window_icon(path: &Path) -> Result<Icon, String> {
    let img = image::open(path)
        .map_err(|e| format!("Gagal memuat ikon '{}': {}", path.display(), e))?
        .into_rgba8();
    let (width, height) = img.dimensions();
    Icon::from_rgba(img.into_raw(), width, height)
        .map_err(|e| format!("Format RGBA ikon tidak valid: {}", e))
}