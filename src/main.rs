mod ast;
mod config;
mod desktop;
mod interpreter;
mod lexer;
mod parser;
mod server;
mod value;

use config::{DesktopConfig, RadrConfig};
use interpreter::Interpreter;
use lexer::Lexer;
use parser::Parser;
use std::env;
use std::fs;
use std::process;
use value::{RadrArray, Value};

/// Versi binary — satu sumber kebenaran dari `Cargo.toml`.
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_version() {
    println!("rshp {}", VERSION);
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let cfg = RadrConfig::load_from_exe_dir();

    // Jika dijalankan tanpa argumen (misal klik dua kali rshp.exe), ikuti "mode" di settings.json
    if args.len() < 2 {
        match cfg.mode.as_str() {
            "desktop" => {
                let mut desk_cfg = cfg.desktop;
                desk_cfg.entry = RadrConfig::resolve_relative_to_exe(&desk_cfg.entry)
                    .to_string_lossy()
                    .into_owned();
                if let Err(e) = desktop::launch_desktop(&desk_cfg) {
                    eprintln!("{}", e);
                    process::exit(1);
                }
                return;
            }
            "serve" => {
                let root_dir = RadrConfig::resolve_relative_to_exe(&cfg.server.root);
                if let Err(e) = server::start_server(
                    &cfg.server.host,
                    &root_dir.to_string_lossy(),
                    cfg.server.port,
                ) {
                    eprintln!("{}", e);
                    process::exit(1);
                }
                return;
            }
            _ => {
                print_usage();
                process::exit(1);
            }
        }
    }

    match args[1].as_str() {
        "run" => {
            if args.len() < 3 {
                eprintln!("Error: Tentukan path file .rshp yang ingin dijalankan.");
                print_usage();
                process::exit(1);
            }
            run_file(&args[2]);
        }
        "serve" => {
            let mut host = cfg.server.host;
            let mut dir = cfg.server.root;
            let mut port: u16 = cfg.server.port;

            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--port" | "-p" if i + 1 < args.len() => {
                        port = args[i + 1].parse().unwrap_or_else(|_| {
                            eprintln!("Error: Nomor port tidak valid '{}'", args[i + 1]);
                            process::exit(1);
                        });
                        i += 2;
                    }
                    "--host" if i + 1 < args.len() => {
                        host = args[i + 1].clone();
                        i += 2;
                    }
                    _ => {
                        dir = args[i].clone();
                        i += 1;
                    }
                }
            }

            if let Err(e) = server::start_server(&host, &dir, port) {
                eprintln!("{}", e);
                process::exit(1);
            }
        }
        "desktop" => {
            let mut desk_cfg: DesktopConfig = cfg.desktop;
            let mut i = 2;

            // Jika argumen ke-2 bukan flag (--...), jadikan entry file
            if i < args.len() && !args[i].starts_with('-') {
                desk_cfg.entry = args[i].clone();
                i += 1;
            } else {
                desk_cfg.entry = RadrConfig::resolve_relative_to_exe(&desk_cfg.entry)
                    .to_string_lossy()
                    .into_owned();
            }

            while i < args.len() {
                match args[i].as_str() {
                    "--title" | "-t" if i + 1 < args.len() => {
                        desk_cfg.title = args[i + 1].clone();
                        i += 2;
                    }
                    "--width" | "-w" if i + 1 < args.len() => {
                        desk_cfg.width = args[i + 1].parse().unwrap_or(desk_cfg.width);
                        i += 2;
                    }
                    "--height" | "-h" if i + 1 < args.len() => {
                        desk_cfg.height = args[i + 1].parse().unwrap_or(desk_cfg.height);
                        i += 2;
                    }
                    "--frameless" => {
                        desk_cfg.frameless = true;
                        i += 1;
                    }
                    "--maximized" => {
                        desk_cfg.maximized = true;
                        i += 1;
                    }
                    "--fullscreen" => {
                        desk_cfg.fullscreen = true;
                        i += 1;
                    }
                    "--no-resize" => {
                        desk_cfg.resizable = false;
                        i += 1;
                    }
                    "--always-on-top" => {
                        desk_cfg.always_on_top = true;
                        i += 1;
                    }
                    "--devtools" => {
                        desk_cfg.devtools = true;
                        i += 1;
                    }
                    _ => {
                        i += 1;
                    }
                }
            }

            if let Err(e) = desktop::launch_desktop(&desk_cfg) {
                eprintln!("{}", e);
                process::exit(1);
            }
        }
        "init" => {
            let dir = args.get(2).map(|s| s.as_str()).unwrap_or(".");
            init_project(dir);
        }
        "--help" | "-h" => print_usage(),
        "--version" | "-V" => print_version(),
        file_path if file_path.ends_with(".rshp") => {
            run_file(file_path);
        }
        unknown => {
            eprintln!("Perintah tidak dikenal: '{}'\n", unknown);
            print_usage();
            process::exit(1);
        }
    }
}

fn run_file(path: &str) {
    let source = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) => {
            eprintln!("[File Error] Gagal membaca '{}': {}", path, e);
            process::exit(1);
        }
    };

    let mut lexer = Lexer::new(&source);
    let tokens = match lexer.tokenize() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{}", e);
            process::exit(1);
        }
    };

    let mut parser = Parser::new(tokens);
    let ast = match parser.parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{}", e);
            process::exit(1);
        }
    };

    let mut interpreter = Interpreter::new();
    interpreter.set_current_file(std::path::Path::new(path));
    interpreter.set_global("_GET", Value::Array(RadrArray::new()));
    interpreter.set_global("_POST", Value::Array(RadrArray::new()));
    interpreter.set_global("_REQUEST", Value::Array(RadrArray::new()));
    interpreter.set_global("_SERVER", Value::Array(RadrArray::new()));

    match interpreter.run(&ast) {
        Ok(output) => print!("{}", output),
        Err(e) if e == "__RADR_EXIT__" => print!("{}", interpreter.output),
        Err(e) => {
            eprintln!("{}", e);
            process::exit(1);
        }
    }
}

fn init_project(dir: &str) {
    let base = std::path::Path::new(dir);
    let public = base.join("public");
    if let Err(e) = fs::create_dir_all(&public) {
        eprintln!("[Init Error] Gagal membuat folder '{}': {}", public.display(), e);
        process::exit(1);
    }
    let settings = base.join("settings.json");
    if !settings.exists() {
        let _ = fs::write(&settings, "{\n  \"mode\": \"serve\",\n  \"server\": { \"host\": \"127.0.0.1\", \"port\": 8080, \"root\": \"public\" }\n}\n");
    }
    let index = public.join("index.rshp");
    if !index.exists() {
        let _ = fs::write(&index, "<h1>Hello from rshp</h1>\n<p><?rshp echo \"It works!\"; ?></p>\n");
    }
    println!("RSHP project initialized at {}", base.display());
    println!("Run: rshp serve {}", public.display());
}

fn print_usage() {
    println!("RAD Rust Hypertext Preprocessor (rshp) v{} — EXPERIMENTAL", VERSION);
    println!("Penggunaan:");
    println!("  rshp run <file.rshp>                     Jalankan file .rshp di terminal");
    println!("  rshp <file.rshp>                         Jalan pintas menjalankan file .rshp");
    println!("  rshp serve [folder] [--port 8080]        Jalankan built-in HTTP server");
    println!("  rshp desktop [file.rshp] [opsi...]       Buka file .rshp sebagai Desktop GUI");
    println!("  rshp init [folder]                       Buat skeleton proyek (settings.json + public/)");
    println!("  rshp --help, -h                          Tampilkan bantuan ini");
    println!("  rshp --version, -V                       Tampilkan versi");
    println!("\nOpsi Desktop (bisa juga diatur via settings.json):");
    println!("  --title, -t <teks>     Judul jendela aplikasi");
    println!("  --width, -w <angka>    Lebar jendela (default: 1024)");
    println!("  --height, -h <angka>   Tinggi jendela (default: 720)");
    println!("  --frameless            Hilangkan title bar bawaan OS (custom HTML titlebar)");
    println!("  --maximized            Buka jendela dalam ukuran penuh layar kerja");
    println!("  --fullscreen           Mode layar penuh penuh tanpa taskbar");
    println!("  --no-resize            Kunci ukuran jendela");
    println!("  --always-on-top        Selalu tampil di atas jendela lain");
    println!("  --devtools             Aktifkan Inspect Element (F12)");
}