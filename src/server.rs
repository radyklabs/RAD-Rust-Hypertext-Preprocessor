use crate::interpreter::Interpreter;
use crate::lexer::Lexer;
use crate::parser::Parser;
use crate::value::{ArrayKey, RadrArray, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};

pub fn start_server(host: &str, root_dir: &str, start_port: u16) -> Result<(), String> {
    let root_path = PathBuf::from(root_dir);
    if !root_path.exists() || !root_path.is_dir() {
        return Err(format!(
            "[Server Error] Direktori '{}' tidak ditemukan",
            root_dir
        ));
    }

    let (listener, active_port) = if start_port == 0 {
        let l = TcpListener::bind(format!("{}:0", host))
            .map_err(|e| format!("[Server Error] Gagal membuka port acak: {}", e))?;
        let p = l.local_addr().map_err(|e| e.to_string())?.port();
        (l, p)
    } else {
        let mut bound = None;
        for candidate in start_port..start_port.saturating_add(50) {
            if let Ok(l) = TcpListener::bind(format!("{}:{}", host, candidate)) {
                bound = Some((l, candidate));
                break;
            }
        }
        bound.ok_or_else(|| {
            format!(
                "[Server Error] Tidak ditemukan port kosong di {}:{}",
                host, start_port
            )
        })?
    };

    if start_port != 0 && active_port != start_port {
        println!(
            "Info: Port {} sedang digunakan, beralih otomatis ke port {}.",
            start_port, active_port
        );
    }

    let display_host = if host == "0.0.0.0" { "localhost" } else { host };
    println!("RSHP Server berjalan di http://{}:{} (bind: {})", display_host, active_port, host);
    println!("Document root: {}", root_path.display());
    println!("Tekan Ctrl+C untuk berhenti.\n");

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Err(e) = handle_connection(stream, &root_path) {
                    eprintln!("[HTTP Error] {}", e);
                }
            }
            Err(e) => eprintln!("[Connection Error] {}", e),
        }
    }

    Ok(())
}

pub fn start_background_server(host: &str, port: u16, root_dir: &Path) -> Result<u16, String> {
    if !root_dir.exists() || !root_dir.is_dir() {
        return Err(format!(
            "[Server Error] Direktori '{}' tidak ditemukan",
            root_dir.display()
        ));
    }

    let listener = TcpListener::bind(format!("{}:{}", host, port))
        .map_err(|e| format!("[Server Error] Gagal mengikat {}:{}: {}", host, port, e))?;

    let assigned_port = listener
        .local_addr()
        .map_err(|e| format!("[Server Error] Gagal membaca alamat lokal: {}", e))?
        .port();

    let root_clone = root_dir.to_path_buf();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = handle_connection(stream, &root_clone);
        }
    });

    Ok(assigned_port)
}

fn handle_connection(mut stream: TcpStream, root_dir: &Path) -> Result<(), String> {
    let mut reader = BufReader::new(&mut stream);
    let mut request_line = String::new();
    reader
        .read_line(&mut request_line)
        .map_err(|e| format!("Gagal membaca request: {}", e))?;

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }

    let method = parts[0].to_string();
    let raw_uri = parts[1].to_string();

    // Baca HTTP Headers sampai baris kosong
    let mut content_length: usize = 0;
    let mut content_type = String::new();
    loop {
        let mut header_line = String::new();
        reader
            .read_line(&mut header_line)
            .map_err(|e| format!("Gagal membaca header: {}", e))?;
        let trimmed = header_line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("Content-Length") {
                content_length = v.trim().parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("Content-Type") {
                content_type = v.trim().to_string();
            }
        }
    }

    // Baca HTTP Request Body jika ada
    let mut raw_body = String::new();
    if content_length > 0 {
        let mut body_buf = vec![0u8; content_length];
        reader
            .read_exact(&mut body_buf)
            .map_err(|e| format!("Gagal membaca request body: {}", e))?;
        raw_body = String::from_utf8_lossy(&body_buf).into_owned();
    }

    let (raw_path, query_str) = match raw_uri.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_uri.as_str(), ""),
    };

    let target_file = match resolve_safe_path(root_dir, raw_path) {
        Some(path) => path,
        None => {
            send_response(
                &mut stream,
                403,
                &[("Content-Type".to_string(), "text/plain; charset=utf-8".to_string())],
                b"403 Forbidden",
            )?;
            return Ok(());
        }
    };

    if !target_file.exists() || !target_file.is_file() {
        println!("[404] {} {}", method, raw_uri);
        let body = format!(
            "<h1>404 Not Found</h1><p>File <code>{}</code> tidak ditemukan.</p>",
            raw_path
        );
        send_response(
            &mut stream,
            404,
            &[("Content-Type".to_string(), "text/html; charset=utf-8".to_string())],
            body.as_bytes(),
        )?;
        return Ok(());
    }

    let ext = target_file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");

    if ext == "rshp" {
        let source = fs::read_to_string(&target_file)
            .map_err(|e| format!("Gagal membaca file .rshp: {}", e))?;

        let get_array = parse_query_string(query_str);
        let post_array = if content_type.contains("application/x-www-form-urlencoded") {
            parse_query_string(&raw_body)
        } else {
            RadrArray::new()
        };

        let mut request_array = get_array.clone();
        for (k, v) in &post_array.entries {
            request_array.set(k.clone(), v.clone());
        }

        let mut server_array = RadrArray::new();
        server_array.set(
            ArrayKey::Str("REQUEST_METHOD".to_string()),
            Value::String(method.clone()),
        );
        server_array.set(
            ArrayKey::Str("REQUEST_URI".to_string()),
            Value::String(raw_uri.clone()),
        );
        server_array.set(
            ArrayKey::Str("CONTENT_TYPE".to_string()),
            Value::String(content_type),
        );
        server_array.set(
            ArrayKey::Str("RAW_BODY".to_string()),
            Value::String(raw_body),
        );
        server_array.set(
            ArrayKey::Str("SCRIPT_FILENAME".to_string()),
            Value::String(target_file.display().to_string()),
        );

        match execute_radr_web(
            &source,
            &target_file,
            get_array,
            post_array,
            request_array,
            server_array,
        ) {
            Ok((status, mut headers, body)) => {
                println!("[{}] {} {}", status, method, raw_uri);
                if !headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("Content-Type"))
                {
                    headers.push((
                        "Content-Type".to_string(),
                        "text/html; charset=utf-8".to_string(),
                    ));
                }
                send_response(&mut stream, status, &headers, body.as_bytes())?;
            }
            Err(err_msg) => {
                println!("[500] {} {}", method, raw_uri);
                eprintln!("{}", err_msg);
                let error_html = format!(
                    "<pre style=\"background:#1e1e1e;color:#ff6b6b;padding:16px;border-radius:6px;\">{}</pre>",
                    escape_html(&err_msg)
                );
                send_response(
                    &mut stream,
                    500,
                    &[("Content-Type".to_string(), "text/html; charset=utf-8".to_string())],
                    error_html.as_bytes(),
                )?;
            }
        }
    } else {
        println!("[200] {} {} (static)", method, raw_uri);
        let bytes = fs::read(&target_file)
            .map_err(|e| format!("Gagal membaca file statis: {}", e))?;
        let mime = detect_mime_type(ext);
        send_response(
            &mut stream,
            200,
            &[("Content-Type".to_string(), mime.to_string())],
            &bytes,
        )?;
    }

    Ok(())
}

type WebExecResult = Result<(u16, Vec<(String, String)>, String), String>;

fn execute_radr_web(
    source: &str,
    script_path: &Path,
    get_vars: RadrArray,
    post_vars: RadrArray,
    request_vars: RadrArray,
    server_vars: RadrArray,
) -> WebExecResult {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;

    let mut parser = Parser::new(tokens);
    let ast = parser.parse()?;

    let mut interpreter = Interpreter::new();
    interpreter.set_current_file(script_path);
    interpreter.set_global("_GET", Value::Array(get_vars));
    interpreter.set_global("_POST", Value::Array(post_vars));
    interpreter.set_global("_REQUEST", Value::Array(request_vars));
    interpreter.set_global("_SERVER", Value::Array(server_vars));
    interpreter.set_global("_SESSION", Value::Array(RadrArray::new()));

    match interpreter.run(&ast) {
        Ok(output) => {
            // persist $_SESSION back to session store
            if interpreter.session_started && let Some(ref id) = interpreter.session_id && let Ok(Value::Array(arr)) = interpreter.get_var("_SESSION") {
                let map: HashMap<String, Value> = arr.entries.into_iter().map(|(k,v)| match k { ArrayKey::Str(s)=>(s,v), ArrayKey::Int(i)=>(i.to_string(),v) }).collect();
                interpreter.session_data.insert(id.clone(), map);
            }
            Ok((interpreter.response_status, interpreter.response_headers, output))
        }
        Err(e) if e == "__RADR_EXIT__" => Ok((
            interpreter.response_status,
            interpreter.response_headers,
            interpreter.output,
        )),
        Err(e) => Err(e),
    }
}

fn resolve_safe_path(root_dir: &Path, raw_path: &str) -> Option<PathBuf> {
    let trimmed = raw_path.trim_start_matches('/');
    let mut full_path = root_dir.to_path_buf();

    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => full_path.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }

    if full_path.is_dir() {
        let index_radr = full_path.join("index.rshp");
        if index_radr.exists() {
            return Some(index_radr);
        }
        let index_html = full_path.join("index.html");
        if index_html.exists() {
            return Some(index_html);
        }
    }

    Some(full_path)
}

fn parse_query_string(query: &str) -> RadrArray {
    let mut arr = RadrArray::new();
    if query.is_empty() {
        return arr;
    }

    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_k, raw_v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        let key = url_decode(raw_k);
        let val = url_decode(raw_v);
        arr.set(ArrayKey::Str(key), Value::String(val));
    }

    arr
}

fn url_decode(input: &str) -> String {
    let replaced = input.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte_val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(byte_val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

fn detect_mime_type(ext: &str) -> &'static str {
    match ext.to_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "200 OK",
        201 => "201 Created",
        400 => "400 Bad Request",
        401 => "401 Unauthorized",
        403 => "403 Forbidden",
        404 => "404 Not Found",
        405 => "405 Method Not Allowed",
        500 => "500 Internal Server Error",
        _ => "200 OK",
    }
}

fn send_response(
    stream: &mut TcpStream,
    status_code: u16,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<(), String> {
    let mut header_block = format!("HTTP/1.1 {}\r\n", status_text(status_code));
    for (k, v) in headers {
        header_block.push_str(&format!("{}: {}\r\n", k, v));
    }
    header_block.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));

    stream
        .write_all(header_block.as_bytes())
        .map_err(|e| format!("Gagal mengirim header: {}", e))?;
    stream
        .write_all(body)
        .map_err(|e| format!("Gagal mengirim body: {}", e))?;
    stream
        .flush()
        .map_err(|e| format!("Gagal flush stream: {}", e))?;
    Ok(())
}