mod ast;
mod interpreter;
mod lexer;
mod parser;
mod server;
mod value;

use interpreter::Interpreter;
use lexer::Lexer;
use parser::Parser;
use std::env;
use std::fs;
use std::process;
use value::{RadrArray, Value};

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        print_usage();
        process::exit(1);
    }

    match args[1].as_str() {
        "run" => {
            if args.len() < 3 {
                eprintln!("Error: Tentukan path file .radr yang ingin dijalankan.");
                print_usage();
                process::exit(1);
            }
            run_file(&args[2]);
        }
        "serve" => {
            let mut dir = ".".to_string();
            let mut port: u16 = 8080;

            let mut i = 2;
            while i < args.len() {
                if args[i] == "--port" || args[i] == "-p" {
                    if i + 1 < args.len() {
                        port = args[i + 1].parse().unwrap_or_else(|_| {
                            eprintln!("Error: Nomor port tidak valid '{}'", args[i + 1]);
                            process::exit(1);
                        });
                        i += 2;
                        continue;
                    }
                } else {
                    dir = args[i].clone();
                }
                i += 1;
            }

            if let Err(e) = server::start_server(&dir, port) {
                eprintln!("{}", e);
                process::exit(1);
            }
        }
        "--help" | "-h" => print_usage(),
        file_path if file_path.ends_with(".radr") => {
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

fn print_usage() {
    println!("Radr Language Runtime v0.1.0");
    println!("Penggunaan:");
    println!("  radr run <file.radr>              Jalankan file .radr di terminal");
    println!("  radr <file.radr>                  Jalan pintas menjalankan file .radr");
    println!("  radr serve [folder] [--port 8080] Jalankan built-in HTTP server");
}